//! Puts the engine's preview on screen.
//!
//! - Windows: a native child window over the UI's preview rectangle; the engine renders into it
//!   with the GPU, so frames never cross IPC (ADR-0001).
//! - macOS: a `CAMetalLayer` view over the UI's preview rectangle, the same contract (ADR-0010
//!   decision 4). If the view or a surface for it cannot be created, macOS falls back to the
//!   `frames` mode below (logged; the mode shows in Preferences → Performance).
//! - `frames` mode (the macOS fallback; the unmaintained Linux build): the UI pulls offscreen
//!   frames through `media://localhost/preview/frame` and draws them on a canvas.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use app_core::Project;
use arc_swap::ArcSwap;
use engine::audio::MixLevels;
use engine::media::readers::PreviewSources;
use engine::playback::{Playback, PlaybackTicks};
use engine::preview::{
    DerivedFailed, GpuChanged, LayoutChanged, MediaUnavailable, PressureChanged, PreviewHandle,
    PreviewSetup, ProxyLayers,
};
use engine::render::{
    GpuError, GpuInfo, OffscreenFrame, PreviewLayout, PreviewOverlay, PreviewQuality, PreviewView,
};
use engine::transport::PlayState;
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_specta::Event;

use crate::ipc::events::{self, AppInfoChanged, AudioLevels, PlaybackTick, ProxyLayersChanged};
use crate::ipc::types::{AppInfo, PreviewCursor, PreviewMode, PreviewRect};
use crate::jobs::HoldReason;

/// Largest frame served to the UI in `frames` mode.
const MAX_FRAME_SIZE: (u32, u32) = (1920, 1080);

#[derive(Debug)]
pub struct Preview {
    engine: PreviewHandle,
    /// Held while the resulting show/hide is dispatched, so the window and the engine see the
    /// changes in the same order as the state.
    visibility: Mutex<Visibility>,
    /// Whether the UI uses the native mode: always on Windows; on macOS only when the view exists
    /// and the engine presents to it, otherwise the `frames` fallback (ADR-0010 decision 4).
    /// Shared with the GPU-changed callback.
    native: Arc<AtomicBool>,
    #[cfg(windows)]
    child: windows::ChildWindow,
    /// `None` in the `frames` fallback.
    #[cfg(target_os = "macos")]
    view: Option<macos::MetalPreviewView>,
}

impl Preview {
    /// Starts the preview for `main`, showing the project in `snapshot` (`AppState`'s shared
    /// snapshot). Must run on the main thread (window creation). Returns `None` when no GPU is
    /// available; the app keeps working without a preview.
    pub fn create(
        main: &WebviewWindow,
        snapshot: Arc<ArcSwap<Project>>,
        fonts: engine::text::FontLibraryHandle,
        catalog: Arc<app_core::effects::EffectCatalog>,
        luts: engine::render::LutStore,
        mattes: engine::media::mattes::MatteStore,
    ) -> Option<Self> {
        let visibility = Mutex::new(Visibility::INITIAL);
        let native = Arc::new(AtomicBool::new(cfg!(windows)));
        let app = main.app_handle().clone();
        let setup = PreviewSetup {
            on_gpu_changed: report_gpu_changes(app.clone(), Arc::clone(&native)),
            on_media_unavailable: report_missing_media(app.clone()),
            on_tick: report_ticks(app.clone()),
            on_layout: report_layouts(app.clone()),
            on_derived_failed: report_failed_files(app.clone()),
            on_proxy_layers: report_proxy_layers(app.clone()),
            on_memory_pressure: hold_jobs_under_pressure(app),
            fonts,
            catalog,
            luts,
            mattes,
            ..PreviewSetup::with_sound(snapshot)
        };

        #[cfg(windows)]
        {
            // Created hidden, matching `Visibility::INITIAL`. It exists before the engine starts,
            // so the engine picks an adapter that can present to it.
            let child = match windows::ChildWindow::create(main) {
                Ok(child) => child,
                Err(err) => {
                    tracing::error!(%err, "cannot create the preview window");
                    return None;
                }
            };
            // SAFETY: the child window lives as long as the main window, which outlives the
            // engine (the app exits when the main window closes).
            let engine = unsafe {
                PreviewHandle::spawn_with_window(
                    setup,
                    child.raw_window_handle(),
                    Some(windows::raw_display_handle()),
                )
            };
            // If the engine fails, the hidden child window is left behind; it is harmless.
            let engine = start(engine)?;
            Some(Self {
                engine,
                visibility,
                native,
                child,
            })
        }

        #[cfg(target_os = "macos")]
        {
            // Created hidden, matching `Visibility::INITIAL`, before the engine starts, so the
            // engine creates its surface from the view's layer.
            let view = match macos::MetalPreviewView::create(main) {
                Ok(view) => Some(view),
                Err(err) => {
                    tracing::error!(%err, "cannot create the preview view; using the frames mode");
                    None
                }
            };
            let engine = match view {
                // SAFETY: the view and its layer are retained for the app's lifetime (see
                // `MetalPreviewView`), which outlives the engine.
                Some(view) => unsafe {
                    PreviewHandle::spawn_with_metal_layer(setup, view.metal_layer())
                },
                None => PreviewHandle::spawn(setup),
            };
            let engine = start(engine)?;
            // Without a surface (logged by the engine) the hidden view is left behind; harmless.
            let view = view.filter(|_| {
                let presents = engine.has_window();
                if !presents {
                    tracing::error!(
                        "the GPU cannot present to the preview view; using the frames mode"
                    );
                }
                presents
            });
            native.store(view.is_some(), Ordering::Relaxed);
            Some(Self {
                engine,
                visibility,
                native,
                view,
            })
        }

        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = main;
            let engine = start(PreviewHandle::spawn(setup))?;
            Some(Self {
                engine,
                visibility,
                native,
            })
        }
    }

    /// Whether the engine renders into the native preview window. False when no GPU adapter can
    /// present to it.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn has_native_window(&self) -> bool {
        self.engine.has_window()
    }

    /// Frames presented to the native preview window so far.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn presented_frames(&self) -> u64 {
        self.engine.presented_frames()
    }

    /// Draws and presents once although nothing changed (`--smoke-test`).
    #[cfg(any(windows, target_os = "macos"))]
    pub fn request_redraw(&self) {
        self.engine.request_redraw();
    }

    /// Draws again although the project did not change (a new font library generation).
    pub fn redraw(&self) {
        self.engine.request_redraw();
    }

    /// The platform's mode, or `unavailable` once the engine gave up after GPU losses.
    pub fn mode(&self) -> PreviewMode {
        preview_mode(self.is_available(), self.native.load(Ordering::Relaxed))
    }

    /// False once the engine gave up after repeated GPU losses.
    pub fn is_available(&self) -> bool {
        self.engine.is_available()
    }

    /// The GPU in use now; changes after a runtime device loss.
    pub fn gpu_info(&self) -> Arc<GpuInfo> {
        self.engine.gpu_info()
    }

    /// `AppState` published a new snapshot: the engine redraws.
    pub fn snapshot_changed(&self) {
        self.engine.snapshot_changed();
    }

    /// The derived files the engine reads instead of originals from now on (only
    /// [`crate::derived`] calls it).
    pub fn set_sources(&self, sources: PreviewSources) {
        self.engine.set_sources(sources);
    }

    /// The transport (play, pause, shuttle, step, seek, loop).
    pub fn playback(&self) -> &Arc<Playback> {
        self.engine.playback()
    }

    /// The shared GPU context for export (ADR-0004 §6); `None` once the preview gave up.
    pub fn gpu(&self) -> Option<Arc<engine::render::GpuContext>> {
        self.engine.gpu()
    }

    /// Moves the preview over `rect`. Shows it only if the UI has requested it; an empty `rect`
    /// hides it. Never shows a preview the UI has hidden (ADR-0005 §3).
    pub fn set_rect(&self, app: &AppHandle, rect: PreviewRect) {
        let mut visibility = self.visibility();
        let change = visibility.set_rect(rect);
        #[cfg(windows)]
        {
            let child = self.child;
            // Move first, then show, so the window never flashes at its old position.
            let result = app.run_on_main_thread(move || {
                child.set_rect(rect);
                if let Some(shown) = change {
                    child.set_visible(shown);
                }
            });
            if let Err(err) = result {
                tracing::error!(%err, "cannot move the preview window");
            }
            self.engine.resize(rect.width, rect.height);
        }
        #[cfg(target_os = "macos")]
        if let Some(view) = self.view {
            // Move first, then show, so the view never flashes at its old position.
            let result = app.run_on_main_thread(move || {
                view.set_rect(rect);
                if let Some(shown) = change {
                    view.set_visible(shown);
                }
            });
            if let Err(err) = result {
                tracing::error!(%err, "cannot move the preview view");
            }
            self.engine.resize(rect.width, rect.height);
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = app;
        if let Some(shown) = change {
            self.engine.set_visible(shown);
        }
    }

    /// The UI's visibility request, e.g. `false` while a dialog overlaps the preview area. The
    /// preview is shown only once the rectangle is non-empty as well.
    pub fn set_visible(&self, app: &AppHandle, visible: bool) {
        let mut visibility = self.visibility();
        let Some(shown) = visibility.request(visible) else {
            return;
        };
        #[cfg(windows)]
        {
            let child = self.child;
            if let Err(err) = app.run_on_main_thread(move || child.set_visible(shown)) {
                tracing::error!(%err, "cannot show or hide the preview window");
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(view) = self.view
            && let Err(err) = app.run_on_main_thread(move || view.set_visible(shown))
        {
            tracing::error!(%err, "cannot show or hide the preview view");
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = app;
        self.engine.set_visible(shown);
    }

    /// The preview's resolution scale (`set_preview_quality`); the next frame uses it.
    pub fn set_quality(&self, quality: PreviewQuality) {
        self.engine.set_quality(quality);
    }

    /// The before/after split (`set_preview_compare`, task 0540 §G); preview only.
    pub fn set_compare(&self, on: bool) {
        self.engine.set_compare(on);
    }

    /// The preview's zoom and pan (`set_preview_view`), clamped by the engine; the next frame
    /// uses it.
    pub fn set_view(&self, view: PreviewView) {
        self.engine.set_view(view);
    }

    /// What the engine draws over the paused picture (`set_preview_overlay`), clamped by the
    /// engine.
    pub fn set_overlay(&self, overlay: PreviewOverlay) {
        self.engine.set_overlay(overlay);
    }

    /// The last layout of the paused frame on screen (`get_preview_layout`).
    pub fn layout(&self) -> Arc<PreviewLayout> {
        self.engine.layout()
    }

    /// One offscreen frame, clamped to [`MAX_FRAME_SIZE`].
    pub fn render_frame(&self, width: u32, height: u32) -> Option<OffscreenFrame> {
        let width = width.clamp(1, MAX_FRAME_SIZE.0);
        let height = height.clamp(1, MAX_FRAME_SIZE.1);
        self.engine
            .render_frame(width, height, Duration::from_secs(5))
    }

    /// A preview around an engine handle without a window, for tests of `AppState`. Its window
    /// methods must not be called.
    #[cfg(test)]
    pub fn detached(engine: PreviewHandle) -> Self {
        Self {
            engine,
            visibility: Mutex::new(Visibility::INITIAL),
            native: Arc::new(AtomicBool::new(cfg!(windows))),
            #[cfg(windows)]
            child: windows::ChildWindow::detached(),
            #[cfg(target_os = "macos")]
            view: None,
        }
    }

    fn visibility(&self) -> MutexGuard<'_, Visibility> {
        // `Visibility` is two booleans and always consistent, so a poisoned lock is harmless.
        self.visibility
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Stores the cursor over the native preview window and shows it at once if the mouse is there
/// (`set_preview_cursor`). Windows only (ADR-0005 amendment 2026-12-15); a no-op elsewhere.
pub fn set_cursor(app: &AppHandle, cursor: PreviewCursor) {
    #[cfg(windows)]
    {
        windows::store_cursor(cursor);
        if let Err(err) = app.run_on_main_thread(windows::apply_cursor) {
            tracing::warn!(%err, "cannot set the preview cursor");
        }
    }
    #[cfg(not(windows))]
    let _ = (app, cursor);
}

/// The two inputs that decide whether the preview is on screen and rendering (ADR-0005 §3): the
/// UI's request (`set_preview_visible`) and a non-empty rectangle (`set_preview_rect`). Both must
/// allow it; a rectangle update never overrides a hide request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Visibility {
    requested: bool,
    has_area: bool,
}

impl Visibility {
    /// Not requested until the UI asks: the preview area requests visible when it mounts and
    /// hidden when it unmounts. Starting as requested would let the native window cover DOM
    /// content drawn before the preview area exists (ADR-0005 §4), e.g. a start screen.
    const INITIAL: Self = Self {
        requested: false,
        has_area: false,
    };

    fn shown(self) -> bool {
        self.requested && self.has_area
    }

    /// Records the UI's request. Returns the new shown state if it changed.
    fn request(&mut self, visible: bool) -> Option<bool> {
        self.update(Self {
            requested: visible,
            ..*self
        })
    }

    /// Records the reported rectangle. Returns the new shown state if it changed.
    fn set_rect(&mut self, rect: PreviewRect) -> Option<bool> {
        self.update(Self {
            has_area: rect.width > 0 && rect.height > 0,
            ..*self
        })
    }

    fn update(&mut self, next: Self) -> Option<bool> {
        let before = self.shown();
        *self = next;
        (next.shown() != before).then_some(next.shown())
    }
}

/// `native`: the platform presents natively (always on Windows; on macOS unless it fell back).
fn preview_mode(available: bool, native: bool) -> PreviewMode {
    if !available {
        PreviewMode::Unavailable
    } else if native {
        PreviewMode::Native
    } else {
        PreviewMode::Frames
    }
}

/// The engine's GPU-changed callback: emits `AppInfoChanged` from the preview thread.
fn report_gpu_changes(app: AppHandle, native: Arc<AtomicBool>) -> GpuChanged {
    Box::new(move |info, available| {
        let event = AppInfoChanged(AppInfo {
            version: app.package_info().version.to_string(),
            gpu: Some((&info).into()),
            preview_mode: preview_mode(available, native.load(Ordering::Relaxed)),
        });
        if let Err(err) = event.emit(&app) {
            tracing::error!(%err, "cannot report the GPU change to the UI");
        }
    })
}

/// The engine's tick callback (render thread): pauses background preview jobs while the
/// transport plays (media-import.md §6.1) and emits `playback-tick`, which never blocks; then
/// the level meters (`audio-levels`, audio-basics.md §5.2).
fn report_ticks(app: AppHandle) -> PlaybackTicks {
    let meters = Mutex::new(LevelThrottle::default());
    Box::new(move |status| {
        let state = app.try_state::<crate::state::AppState>();
        if let Some(state) = &state {
            state
                .jobs
                .pause_background(status.state != PlayState::Paused);
        }
        if let Err(err) = PlaybackTick::from(status).emit(&app) {
            tracing::warn!(%err, "cannot emit playback-tick");
        }
        let Some(preview) = state.as_ref().and_then(|state| state.preview.as_ref()) else {
            return;
        };
        // Taken also while paused: drops the frames of a stopped session.
        let taken = preview.playback().audio().take_levels();
        let playing = status.state != PlayState::Paused;
        let due = meters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .on_tick(std::time::Instant::now(), playing, taken);
        if let Some(levels) = due
            && let Err(err) = AudioLevels::from(&levels).emit(&app)
        {
            tracing::warn!(%err, "cannot emit audio-levels");
        }
    })
}

/// The shortest gap between two `audio-levels` events (at most 30 Hz).
const LEVELS_INTERVAL: Duration = Duration::from_millis(33);

/// Throttles `audio-levels` (audio-basics.md §5.2): folds the levels of the ticks in between,
/// and sends one silent event when playback stops after levels were sent.
#[derive(Debug, Default)]
struct LevelThrottle {
    pending: Option<MixLevels>,
    last: Option<std::time::Instant>,
    /// Levels were sent since the last silent event.
    sounding: bool,
}

impl LevelThrottle {
    /// The levels to emit on this tick, if any.
    fn on_tick(
        &mut self,
        now: std::time::Instant,
        playing: bool,
        taken: Option<MixLevels>,
    ) -> Option<MixLevels> {
        if !playing {
            self.pending = None;
            self.last = None;
            return std::mem::take(&mut self.sounding).then_some(MixLevels::SILENT);
        }
        if let Some(taken) = taken {
            self.pending.get_or_insert(MixLevels::SILENT).merge(&taken);
        }
        if self
            .last
            .is_some_and(|last| now.duration_since(last) < LEVELS_INTERVAL)
        {
            return None;
        }
        let levels = self.pending.take()?;
        self.last = Some(now);
        self.sounding = true;
        Some(levels)
    }
}

/// The engine's layout callback (render thread, only while paused and on change): emits
/// `preview-layout`, which never blocks.
fn report_layouts(app: AppHandle) -> LayoutChanged {
    Box::new(move |layout| {
        if let Err(err) = events::PreviewLayout::from(&*layout).emit(&app) {
            tracing::warn!(%err, "cannot emit preview-layout");
        }
    })
}

/// The engine's missing-media callback (called from reader threads): marks the media offline
/// (media-import.md §6.6, render-graph.md §10), like a preview generator that finds the file gone.
fn report_missing_media(app: AppHandle) -> MediaUnavailable {
    Arc::new(move |media| {
        let Some(state) = app.try_state::<crate::state::AppState>() else {
            return;
        };
        let snapshot = state.snapshot();
        match snapshot.media_asset(media) {
            Some(asset) => state.report_missing(&app, asset),
            None => tracing::debug!(%media, "missing media is no longer in the project"),
        }
    })
}

/// The engine's callback for a proxy or segment it cannot read (preview thread): the shell deletes it.
fn report_failed_files(app: AppHandle) -> DerivedFailed {
    Arc::new(move |hash| {
        if let Some(state) = app.try_state::<crate::state::AppState>()
            && let Some(derived) = &state.derived
        {
            derived.file_failed(hash);
        }
    })
}

/// The engine's memory-pressure callback (preview thread): proxies and rendered previews wait
/// while GPU memory is short (design `performance.md` §6.1). Never blocks.
fn hold_jobs_under_pressure(app: AppHandle) -> PressureChanged {
    Box::new(move |pressure| {
        if let Some(state) = app.try_state::<crate::state::AppState>() {
            let held = pressure.holds_derived_work();
            state.jobs.hold(HoldReason::MemoryPressure, held);
        }
    })
}

/// The engine's proxy-layer callback (preview thread, only on change): emits
/// `proxy-layers-changed`, which never blocks.
fn report_proxy_layers(app: AppHandle) -> ProxyLayers {
    Box::new(move |layers| {
        if let Err(err) = ProxyLayersChanged(layers).emit(&app) {
            tracing::warn!(%err, "cannot emit proxy-layers-changed");
        }
    })
}

/// Logs a failed engine start and syncs a started engine with `Visibility::INITIAL`.
fn start(engine: Result<PreviewHandle, GpuError>) -> Option<PreviewHandle> {
    match engine {
        Ok(engine) => {
            engine.set_visible(Visibility::INITIAL.shown());
            Some(engine)
        }
        Err(err) => {
            tracing::error!(%err, "preview unavailable");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(width: u32, height: u32) -> PreviewRect {
        PreviewRect {
            x: 10,
            y: 20,
            width,
            height,
        }
    }

    #[test]
    fn levels_are_throttled_to_30_hz_and_end_with_one_silent_event() {
        use std::time::Instant;
        let mut throttle = LevelThrottle::default();
        let t0 = Instant::now();
        let loud = |peak: f32| MixLevels {
            master: [peak, peak],
            ..MixLevels::SILENT
        };
        assert_eq!(
            throttle.on_tick(t0, true, None),
            None,
            "nothing audible yet"
        );
        assert_eq!(throttle.on_tick(t0, true, Some(loud(0.5))), Some(loud(0.5)));
        let tick = Duration::from_millis(17);
        assert_eq!(throttle.on_tick(t0 + tick, true, Some(loud(0.9))), None);
        // The next event folds the ticks in between.
        assert_eq!(
            throttle.on_tick(t0 + 2 * tick, true, Some(loud(0.2))),
            Some(loud(0.9))
        );
        assert_eq!(
            throttle.on_tick(t0 + 3 * tick, false, None),
            Some(MixLevels::SILENT),
            "one silent event on stop"
        );
        assert_eq!(throttle.on_tick(t0 + 4 * tick, false, None), None);
    }

    #[test]
    fn starts_hidden_until_requested_and_placed() {
        let mut visibility = Visibility::INITIAL;
        assert!(!visibility.shown());
        assert_eq!(visibility.set_rect(rect(640, 360)), None);
        assert!(!visibility.shown());
        assert_eq!(visibility.request(true), Some(true));
        assert!(visibility.shown());
    }

    #[test]
    fn shown_only_when_requested_and_rect_is_non_empty() {
        for requested in [false, true] {
            for (width, height) in [(0, 0), (0, 360), (640, 0), (640, 360)] {
                let mut visibility = Visibility::INITIAL;
                visibility.request(requested);
                visibility.set_rect(rect(width, height));
                assert_eq!(
                    visibility.shown(),
                    requested && width > 0 && height > 0,
                    "requested={requested} rect={width}x{height}"
                );
            }
        }
    }

    #[test]
    fn rect_updates_never_show_a_hidden_preview() {
        let mut visibility = Visibility::INITIAL;
        visibility.request(true);
        assert_eq!(visibility.set_rect(rect(640, 360)), Some(true));
        assert_eq!(visibility.request(false), Some(false));

        // e.g. the window is resized while a dialog has the preview hidden
        for (width, height) in [(800, 450), (0, 0), (1280, 720)] {
            assert_eq!(visibility.set_rect(rect(width, height)), None);
            assert!(!visibility.shown());
        }

        assert_eq!(visibility.request(true), Some(true));
    }

    #[test]
    fn empty_rect_hides_and_a_new_area_shows_again() {
        let mut visibility = Visibility::INITIAL;
        visibility.request(true);
        visibility.set_rect(rect(640, 360));
        assert_eq!(visibility.set_rect(rect(0, 0)), Some(false));
        assert_eq!(visibility.set_rect(rect(320, 180)), Some(true));
    }

    #[test]
    fn repeated_inputs_report_no_change() {
        let mut visibility = Visibility::INITIAL;
        assert_eq!(visibility.request(false), None);
        visibility.request(true);
        assert_eq!(visibility.request(true), None);
        visibility.set_rect(rect(640, 360));
        assert_eq!(visibility.set_rect(rect(700, 400)), None);
    }
}
