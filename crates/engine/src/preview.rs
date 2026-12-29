//! The preview thread. It owns the preview surface and renders the preview either into a native
//! window (Windows: a child window over the UI's preview area; macOS: a `CAMetalLayer` view over
//! it) or into offscreen frames that the UI pulls (`frames` mode: the macOS fallback and the
//! legacy Linux build, ADR-0005 amendments).
//!
//! All communication goes through a channel, so callers never block on rendering.
//!
//! **What it draws** (render-graph.md §4, §7, §8): the frame of what plays ([`PlaySource`]: the
//! timeline, or one media item, task 0340) at the playhead, or at the skim time while paused
//! ([`Playback::set_skim`]). [`build_plan`] at that time and the render size of
//! [`preview_render_size`] (the canvas fitted into the window or scaled by the zoom, at most the
//! canvas, divided by the [`PreviewQuality`]), then the shared [`Compositor`] with
//! `FetchPolicy::BestAvailable` on the thread's own [`ReaderPool`], then a present pass that
//! scales the canvas into the `Bgra8Unorm` surface at [`present_rect`] (letterboxed at `Fit`,
//! zoomed and panned otherwise), black outside the canvas. Quality and view changes take effect
//! on the next frame, also during playback: the canvas and the converted sources are made at
//! the new size from the frames the readers hold, without restarting a reader. A layer whose
//! frame is missing (not stale) keeps the previous canvas for up to [`MISSING_HOLD`], then is
//! left out. Readers report offline media through the `on_media_unavailable` callback.
//!
//! **Render on change** (render-graph.md §7, ADR-0005 amendment): while paused the thread blocks
//! on its channel and draws once per wake message ([`PreviewHandle::snapshot_changed`],
//! [`PreviewHandle::seek`], transport changes, skim, resize, quality and view, becoming visible,
//! [`FrameReadyNotifier::notify`], [`PreviewHandle::request_redraw`] and device recreation). A
//! draw whose plan and frames equal the last composite presents nothing, unless the surface needs
//! a new frame (resize, shown, redraw request).
//!
//! **Overlay and layout** (task 0360, preview-manipulation.md §5): while paused, every present
//! draws the editing chrome of [`PreviewHandle::set_overlay`] (selection outlines, handles,
//! guides; `render::overlay`) over the picture, and the layout of the frame on screen (each
//! layer's visible quad and pivot in window pixels, the canvas rectangle, the handle clip) is
//! published through the `on_layout` callback and [`PreviewHandle::layout`] whenever it differs
//! from the last one published, so at most once per composite. A changed overlay presents the
//! last canvas again without a new composite. During playback neither is drawn nor published;
//! the first paused draw publishes again.
//!
//! **Playback** (playback.md §5, §7; render-graph.md §7 "Playing"): while the transport plays the
//! thread is vsync-paced. Every vsync it asks the [`AudioSink`] for the audible time, shows the
//! frame `floor((t_audible + lead x rate) / frame)` with `lead` = 2 measured refresh intervals
//! ([`FramePicker`]), composites only when that frame or the plan changed (the compositor skips
//! the rest) and always presents. It ends preroll (first frame ready and ring filled, or
//! [`PREROLL_TIMEOUT`]), detects the end of the timeline, counts dropped frames, primes readers
//! for clips that start within the lookahead ([`scheduler::lookahead`], `ReaderPool::prime`),
//! hands the readers the transport rate (`ReaderPool::set_rate`: keyframes only above 2x, or
//! above an effective 4x with clip speed; reversed clips on GOP-reverse readers), and emits `playback-tick`s through the tick callback (at
//! most 60 Hz while playing, once after every change). With the preview hidden it wakes every
//! [`HIDDEN_PLAYBACK_WAKE`] for ticks and end detection and presents nothing.
//!
//! **Render cache** (performance.md §4.4, [`render_cache`]): while playing forward at 1x or 2x, a
//! frame inside a rendered segment of this very snapshot is shown from its file instead of being
//! composited. Paused, scrubbing, in reverse, compared, or when the file's frame is late, it is
//! composited live.
//!
//! **Memory** (performance.md §6, `crate::budget`): the thread picks its cache and reader limits
//! for the machine, reads the GPU memory once a second while it is awake, and under pressure
//! shrinks its caches, then its hardware readers, lookahead and playing resolution. The shell
//! hears of a new level through `on_memory_pressure`. While a level other than `Normal` holds, an
//! idle preview wakes once a second to read again (it presents nothing), because the shell holds
//! background work until the level ends.
//!
//! **Inputs:** what plays ([`PlaySource`] over the project snapshot `Arc<ArcSwap<Project>>`,
//! published by the shell after every change) and the [`TransportShared`] atomics are read
//! lock-free when drawing. The engine never
//! takes the document lock (ADR-0004 §2).
//!
//! **GPU:** the thread creates the [`GpuContext`] (so the adapter can present to the window,
//! ADR-0005) and shares it as `Arc<GpuContext>` ([`PreviewHandle::gpu`]). When the device is lost
//! (driver reset, TDR), the thread recreates the context on the same window following
//! [`after_device_loss`], publishes the **new** `Arc` and reports the new GPU through the
//! `on_gpu_changed` callback. Holders of the old `Arc` (readers, compositor state, an export) must
//! drop every resource created on the old device and take the new context; `Arc::ptr_eq` tells
//! whether a held context is still the current one.

mod render_cache;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use app_core::media::MediaId;
use app_core::{Project, Time};
use arc_swap::{ArcSwap, ArcSwapOption};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};

use crate::budget::{self, BudgetInputs, Budgets, MemoryReading, Pressure, VramReader};
use crate::media::readers::{PreviewSources, ReaderEvent, ReaderOptions, ReaderPool};
use crate::playback::pacing::{
    FramePicker, PREROLL_TIMEOUT, RefreshEstimate, TickDue, TickThrottle, reached_end,
};
use crate::playback::scheduler::{self, Need};
use crate::playback::{
    AudioSink, EngineAudio, NoAudio, PlaySource, Playback, PlaybackTarget, PlaybackTicks,
    ProjectSource, Rate, Timeline, TransportWake,
};
use crate::render::overlay::{self, OverlayPass, PreviewLayout, PreviewOverlay};
use crate::render::present::PresentPass;
use crate::render::{
    AdapterMode, Compositor, CompositorConfig, FallbackReason, GpuContext, GpuError, GpuInfo,
    LutStore, MissingLayers, OUTPUT_FORMAT, OffscreenFrame, PreviewQuality, PreviewView, Readback,
    RenderPlan, StepTimes, build_plan_with, create_canvas, present_rect, preview_render_size,
    render_size,
};
use crate::text::FontLibraryHandle;
use crate::transport::{PlayState, SeekMode, TransportShared};

/// Called on the preview thread after the GPU changed at runtime: the new report, and whether the
/// preview still renders (`false` = it gave up after repeated device losses).
pub type GpuChanged = Box<dyn Fn(GpuInfo, bool) + Send>;

/// Called from reader threads, once per media, when a media file the preview needs is missing
/// or unreadable (render-graph.md §10). The shell marks the media offline (media-import.md
/// §6.6).
pub type MediaUnavailable = Arc<dyn Fn(MediaId) + Send + Sync>;

/// Called on the preview thread, once per failure, with the hash of a derived file (a proxy)
/// that cannot be read. The preview already reads the original again; the shell deletes the file
/// and publishes sources without it ([`PreviewHandle::set_sources`]). Must not block.
pub type DerivedFailed = Arc<dyn Fn(String) + Send + Sync>;

/// Called on the preview thread when the number of visible video layers drawn from proxies
/// changes (the "Proxy" badge shows while it is not 0). Must not block.
pub type ProxyLayers = Box<dyn Fn(u32) + Send>;

/// Called on the preview thread with a new layout of the paused frame on screen (see the module
/// docs); the shell emits `preview-layout`. Must not block.
pub type LayoutChanged = Box<dyn Fn(Arc<PreviewLayout>) + Send>;

/// Called on the preview thread when the memory pressure changes ([`Pressure::holds_derived_work`]:
/// the shell holds its proxy and render-cache jobs). Starts at `Normal` without a call; a preview
/// that gives up its GPU reports `Normal`. Must not block.
pub type PressureChanged = Box<dyn Fn(Pressure) + Send>;

/// How long a layer whose frame is missing keeps the previous canvas on screen (render-graph.md
/// §7), so cut points and scrubs do not flash black.
pub const MISSING_HOLD: Duration = Duration::from_millis(250);

/// While playing with the preview hidden, the render thread wakes this often for ticks and end
/// detection (playback.md §8).
pub const HIDDEN_PLAYBACK_WAKE: Duration = Duration::from_millis(16);

/// How often the GPU memory is read.
const MEMORY_INTERVAL: Duration = Duration::from_secs(1);

/// What the preview starts with: the project, the transport and the audio path it plays with,
/// and the callbacks to the shell.
pub struct PreviewSetup {
    /// What to show: the shell's project snapshot (the shell stores new snapshots into it and
    /// calls [`PreviewHandle::snapshot_changed`]), or a media item of it.
    pub played: Arc<PlaySource>,
    /// The transport atomics, shared with the audio path.
    pub transport: Arc<TransportShared>,
    /// The audio path and master clock ([`NoAudio`]: no sound, a wall clock).
    pub audio: Arc<dyn AudioSink>,
    pub on_gpu_changed: GpuChanged,
    pub on_media_unavailable: MediaUnavailable,
    /// `playback-tick`s, on the render thread.
    pub on_tick: PlaybackTicks,
    /// New layouts of the paused frame on screen, on the render thread.
    pub on_layout: LayoutChanged,
    /// The fonts titles are drawn with (empty: titles draw no glyphs). The shell passes its
    /// library and calls [`PreviewHandle::request_redraw`] when a new generation is published.
    pub fonts: crate::text::FontLibraryHandle,
    /// The effect packages clip animations and effects resolve against (empty: none).
    pub catalog: Arc<app_core::effects::EffectCatalog>,
    /// The project's parsed LUTs (task 0540 §B); the shell fills it and calls
    /// [`PreviewHandle::request_redraw`] after a change.
    pub luts: crate::render::LutStore,
    /// The mattes of cutouts (F4.01). The preview draws again when one appears: it takes the store's
    /// wake callback ([`crate::media::mattes::MatteStore::set_wake`]).
    pub mattes: crate::media::mattes::MatteStore,
    /// The derived files the preview reads instead of originals (performance.md §4.3); change
    /// them with [`PreviewHandle::set_sources`]. Nothing but the preview's readers sees them.
    pub sources: PreviewSources,
    pub on_derived_failed: DerivedFailed,
    pub on_proxy_layers: ProxyLayers,
    pub on_memory_pressure: PressureChanged,
    /// Where GPU memory readings come from ([`budget::read_vram`]).
    pub vram: VramReader,
}

impl std::fmt::Debug for PreviewSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewSetup").finish_non_exhaustive()
    }
}

impl PreviewSetup {
    /// A preview of `snapshot` with sound: the audio engine on the default output device (or
    /// its null output without one). Falls back to [`Self::new`] when the feeder thread cannot
    /// start. Callbacks do nothing until replaced.
    pub fn with_sound(snapshot: Arc<ArcSwap<Project>>) -> Self {
        let silent = Self::new(snapshot);
        let played: Arc<dyn ProjectSource> = Arc::clone(&silent.played) as _;
        match EngineAudio::new(Arc::clone(&silent.transport), played) {
            Ok(audio) => Self {
                audio: Arc::new(audio),
                ..silent
            },
            Err(err) => {
                tracing::error!(%err, "cannot start the audio engine; playback is silent");
                silent
            }
        }
    }

    /// A silent preview of `snapshot` ([`NoAudio`]) whose callbacks do nothing.
    pub fn new(snapshot: Arc<ArcSwap<Project>>) -> Self {
        let transport = Arc::new(TransportShared::new());
        let played = Arc::new(PlaySource::new(snapshot));
        let audio = Arc::new(NoAudio::new(
            Arc::clone(&transport),
            Arc::clone(&played) as _,
        ));
        Self {
            played,
            transport,
            audio,
            on_gpu_changed: Box::new(|_, _| {}),
            on_media_unavailable: Arc::new(|_| {}),
            on_tick: Box::new(|_| {}),
            on_layout: Box::new(|_| {}),
            fonts: crate::text::FontLibraryHandle::empty(),
            catalog: Arc::new(app_core::effects::EffectCatalog::default()),
            luts: crate::render::LutStore::default(),
            mattes: crate::media::mattes::MatteStore::default(),
            sources: PreviewSources::default(),
            on_derived_failed: Arc::new(|_| {}),
            on_proxy_layers: Box::new(|_| {}),
            on_memory_pressure: Box::new(|_| {}),
            vram: Arc::new(budget::read_vram),
        }
    }
}

/// What to recreate after the `losses`-th device loss of this preview: the first gives the
/// (possibly reset) hardware another chance, the second uses the software rasterizer, and after
/// that the preview stops (`None`).
pub fn after_device_loss(losses: u32) -> Option<AdapterMode> {
    match losses {
        0 | 1 => Some(AdapterMode::Auto),
        2 => Some(AdapterMode::SoftwareOnly),
        _ => None,
    }
}

/// The native target to render into.
#[derive(Clone, Copy)]
enum NativeWindow {
    /// Raw handles of a native window.
    Window {
        window: RawWindowHandle,
        display: Option<RawDisplayHandle>,
    },
    /// A `CAMetalLayer` (macOS). Unlike an `NSView` handle, wgpu creates a surface from a layer
    /// on any thread, so the render thread can (re)create it.
    #[cfg(target_os = "macos")]
    MetalLayer(std::ptr::NonNull<std::ffi::c_void>),
}

// SAFETY: raw handles and the layer pointer are plain identifiers. The caller of
// `PreviewHandle::spawn_with_window` / `spawn_with_metal_layer` guarantees the window or layer
// outlives the handle; the render thread only uses them to create a surface, which the backends
// allow from any thread for these targets (a `CAMetalLayer` is thread safe).
unsafe impl Send for NativeWindow {}

enum Message {
    Resize {
        width: u32,
        height: u32,
    },
    SetVisible(bool),
    SetQuality(PreviewQuality),
    SetView(PreviewView),
    SetOverlay(Box<PreviewOverlay>),
    SetCompare(bool),
    /// The shell published a new project snapshot.
    SnapshotChanged,
    /// New [`PreviewSources`] were stored.
    SourcesChanged,
    /// The playhead moved ([`TransportShared`] already holds the new time).
    Seek {
        generation: u32,
        mode: SeekMode,
    },
    /// The transport's state, rate or loop changed.
    Transport,
    /// The skim time changed ([`TransportShared`] holds it).
    Skim,
    /// A reader decoded a frame (coalesced by [`FrameReadyNotifier`]).
    FrameReady,
    /// Draw and present once although no input changed (`--smoke-test`).
    Redraw,
    /// The device of context `generation` was lost (sent by its device-lost callback).
    DeviceLost {
        generation: u32,
    },
    RenderFrame {
        width: u32,
        height: u32,
        reply: Sender<OffscreenFrame>,
    },
    Shutdown,
}

impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Message::Resize { .. } => "Resize",
            Message::SetVisible(_) => "SetVisible",
            Message::SetQuality(_) => "SetQuality",
            Message::SetView(_) => "SetView",
            Message::SetOverlay(_) => "SetOverlay",
            Message::SetCompare(_) => "SetCompare",
            Message::SnapshotChanged => "SnapshotChanged",
            Message::SourcesChanged => "SourcesChanged",
            Message::Seek { .. } => "Seek",
            Message::Transport => "Transport",
            Message::Skim => "Skim",
            Message::FrameReady => "FrameReady",
            Message::Redraw => "Redraw",
            Message::DeviceLost { .. } => "DeviceLost",
            Message::RenderFrame { .. } => "RenderFrame",
            Message::Shutdown => "Shutdown",
        })
    }
}

/// Wakes the render thread because a reader has a new frame. Cheap to clone, never blocks, and
/// safe to call from any thread: calls between two draws coalesce into one wake (an
/// `AtomicBool` guards the channel send), so a reader may call it for every decoded frame.
#[derive(Debug, Clone)]
pub struct FrameReadyNotifier {
    /// Set by [`Self::notify`], cleared by the render thread before it draws.
    pending: Arc<AtomicBool>,
    tx: Sender<Message>,
}

impl FrameReadyNotifier {
    fn new(tx: Sender<Message>) -> Self {
        Self {
            pending: Arc::new(AtomicBool::new(false)),
            tx,
        }
    }

    /// Asks for a redraw because a frame is ready. Call it after the frame is visible to the
    /// render thread (pushed to the reader's queue).
    pub fn notify(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            // A stopped render thread needs no wake.
            let _ = self.tx.send(Message::FrameReady);
        }
    }

    /// Render thread: called before drawing, so a frame that arrives during the draw wakes it
    /// again.
    fn clear(&self) {
        self.pending.store(false, Ordering::Release);
    }
}

/// Handle to the preview thread. Dropping it stops the thread.
#[derive(Debug)]
pub struct PreviewHandle {
    tx: Sender<Message>,
    playback: Arc<Playback>,
    frame_ready: FrameReadyNotifier,
    /// The current GPU context; replaced after a device loss, `None` once the preview gave up.
    gpu: Arc<ArcSwapOption<GpuContext>>,
    /// The current GPU; replaced by the preview thread after a device loss.
    gpu_info: Arc<ArcSwap<GpuInfo>>,
    /// False once the preview gave up after repeated device losses.
    available: Arc<AtomicBool>,
    /// Frames presented to the native window so far.
    presented: Arc<AtomicU64>,
    /// The last layout published by the render thread.
    layout: Arc<ArcSwap<PreviewLayout>>,
    /// The derived files the render thread's readers may read.
    sources: Arc<ArcSwap<PreviewSources>>,
    /// Visible layers drawn from proxies in the last frame.
    proxy_layers: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl PreviewHandle {
    /// Starts the preview thread for offscreen rendering and initializes the GPU on it (see
    /// [`PreviewSetup`]).
    pub fn spawn(setup: PreviewSetup) -> Result<Self, GpuError> {
        Self::spawn_inner(setup, None)
    }

    /// Starts the preview thread rendering into a native window. The GPU adapter is chosen so
    /// that it can present to this window (see [`GpuContext::with_window`]). Nothing is drawn and
    /// the window is 1 x 1 pixels until [`Self::resize`] and [`Self::set_visible`] are called.
    /// [`Self::has_window`] reports whether the window could be attached.
    ///
    /// # Safety
    /// `window` (and `display`, if given) must be valid handles, and the window must stay alive
    /// until this `PreviewHandle` is dropped.
    pub unsafe fn spawn_with_window(
        setup: PreviewSetup,
        window: RawWindowHandle,
        display: Option<RawDisplayHandle>,
    ) -> Result<Self, GpuError> {
        Self::spawn_inner(setup, Some(NativeWindow::Window { window, display }))
    }

    /// Like [`Self::spawn_with_window`], rendering into a `CAMetalLayer` (macOS, ADR-0010
    /// decision 4). The shell owns the layer's geometry (bounds, `contentsScale`) on the main
    /// thread; the engine only sets its drawable size through the surface configuration.
    ///
    /// # Safety
    /// `layer` must point to a valid `CAMetalLayer` that stays alive until this `PreviewHandle`
    /// is dropped.
    #[cfg(target_os = "macos")]
    pub unsafe fn spawn_with_metal_layer(
        setup: PreviewSetup,
        layer: std::ptr::NonNull<std::ffi::c_void>,
    ) -> Result<Self, GpuError> {
        Self::spawn_inner(setup, Some(NativeWindow::MetalLayer(layer)))
    }

    /// The transport over the setup's atomics; its wakes go to the render thread.
    fn new_playback(setup: &PreviewSetup, tx: &Sender<Message>) -> Arc<Playback> {
        let tx = tx.clone();
        let playback = Arc::new(Playback::new(
            Arc::clone(&setup.transport),
            Arc::clone(&setup.played),
            Arc::clone(&setup.audio),
            Box::new(move |wake| {
                let message = match wake {
                    TransportWake::Changed => Message::Transport,
                    TransportWake::Seek { generation, mode } => Message::Seek { generation, mode },
                    TransportWake::Skim => Message::Skim,
                };
                // A stopped render thread needs no wake.
                let _ = tx.send(message);
            }),
        ));
        setup.audio.attach(Arc::downgrade(&playback));
        playback
    }

    fn spawn_inner(setup: PreviewSetup, window: Option<NativeWindow>) -> Result<Self, GpuError> {
        let (tx, rx) = unbounded();
        let (ready_tx, ready_rx) = bounded(1);
        let playback = Self::new_playback(&setup, &tx);
        let shared = Shared::new(setup, tx.clone(), Arc::clone(&playback));
        let mut handle = Self {
            tx,
            playback,
            frame_ready: shared.frame_ready.clone(),
            gpu: Arc::clone(&shared.gpu),
            // Replaced by the report from the render thread below.
            gpu_info: Arc::new(ArcSwap::from_pointee(detached_info())),
            available: Arc::clone(&shared.available),
            presented: Arc::clone(&shared.presented),
            layout: Arc::clone(&shared.layout.current),
            sources: Arc::clone(&shared.sources),
            proxy_layers: Arc::clone(&shared.proxy_layers),
            thread: None,
        };
        let thread = thread::Builder::new()
            .name("preview-render".into())
            .spawn(
                move || match create_gpu(window.as_ref(), AdapterMode::Auto) {
                    Ok((gpu, surface)) => {
                        let render = RenderLoop::new(Arc::new(gpu), surface, window, shared);
                        let _ = ready_tx.send(Ok(Arc::clone(&render.info)));
                        render.run(&rx);
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(err));
                    }
                },
            )
            .expect("failed to spawn the preview thread");
        handle.gpu_info = ready_rx
            .recv()
            .expect("preview thread exited during GPU initialization")?;
        handle.thread = Some(thread);
        Ok(handle)
    }

    /// The GPU in use now. Changes after a runtime device loss.
    pub fn gpu_info(&self) -> Arc<GpuInfo> {
        self.gpu_info.load_full()
    }

    /// The shared GPU context, for consumers on other threads (export). A new `Arc` after a
    /// device loss (see the module docs); `None` once the preview gave up.
    pub fn gpu(&self) -> Option<Arc<GpuContext>> {
        self.gpu.load_full()
    }

    /// Whether the native window passed to [`Self::spawn_with_window`] is rendered into.
    pub fn has_window(&self) -> bool {
        self.gpu_info.load().presents_to_window
    }

    /// False once the preview stopped after repeated device losses (nothing is drawn any more).
    pub fn is_available(&self) -> bool {
        self.available.load(Ordering::Relaxed)
    }

    /// Number of frames presented to the native window so far.
    pub fn presented_frames(&self) -> u64 {
        self.presented.load(Ordering::Relaxed)
    }

    /// The transport atomics the engine threads read.
    pub fn transport(&self) -> &Arc<TransportShared> {
        self.playback.shared()
    }

    /// The transport commands (play, pause, shuttle, step, seek, loop; playback.md §8).
    pub fn playback(&self) -> &Arc<Playback> {
        &self.playback
    }

    /// A notifier for readers: wakes the render thread when a frame is ready.
    pub fn frame_ready_notifier(&self) -> FrameReadyNotifier {
        self.frame_ready.clone()
    }

    /// New size of the attached window, in physical pixels. Redraws.
    pub fn resize(&self, width: u32, height: u32) {
        self.send(Message::Resize { width, height });
    }

    /// Stops (hidden) or allows (visible) drawing into the attached window. Becoming visible
    /// redraws.
    pub fn set_visible(&self, visible: bool) {
        self.send(Message::SetVisible(visible));
    }

    /// The preview's resolution scale (render-graph.md §8). Takes effect on the next frame,
    /// also during playback. Never blocks.
    pub fn set_quality(&self, quality: PreviewQuality) {
        self.send(Message::SetQuality(quality));
    }

    /// The preview's zoom and pan (render-graph.md §8), clamped ([`PreviewView::clamped`]).
    /// Takes effect on the next frame. Never blocks.
    pub fn set_view(&self, view: PreviewView) {
        self.send(Message::SetView(view.clamped()));
    }

    /// The before/after split (task 0540 §G): the left half without looks, the right half with
    /// them. Preview only: export never draws it. Never blocks.
    pub fn set_compare(&self, on: bool) {
        self.send(Message::SetCompare(on));
    }

    /// What to draw over the paused picture (selection, guides, pixel ratio), clamped
    /// ([`PreviewOverlay::clamped`]). Presents again while paused; never drawn during playback.
    /// Never blocks.
    pub fn set_overlay(&self, overlay: PreviewOverlay) {
        self.send(Message::SetOverlay(Box::new(overlay.clamped())));
    }

    /// The last layout of the paused frame on screen (see the module docs); the default before
    /// the first paused present.
    pub fn layout(&self) -> Arc<PreviewLayout> {
        self.layout.load_full()
    }

    /// The snapshot passed at spawn holds a new project: redraw.
    pub fn snapshot_changed(&self) {
        self.send(Message::SnapshotChanged);
    }

    /// Replaces the derived files the preview reads instead of originals, and redraws. The
    /// readers of files that are not in `sources` any more close as soon as the render thread
    /// gets to it, also while hidden, so the files can then be deleted (pin the files of
    /// `sources` first: `DerivedStore::set_pinned`). Never blocks.
    pub fn set_sources(&self, sources: PreviewSources) {
        self.sources.store(Arc::new(sources));
        self.send(Message::SourcesChanged);
    }

    /// The derived files the preview may read now.
    pub fn sources(&self) -> Arc<PreviewSources> {
        self.sources.load_full()
    }

    /// Visible video layers drawn from proxies in the last frame in the window.
    pub fn proxy_layers(&self) -> u32 {
        self.proxy_layers.load(Ordering::Relaxed)
    }

    /// Moves the playhead to `time`, clamped to `0..=duration` of the current snapshot, and
    /// redraws (see [`Playback::seek`]: `Exact` while playing prerolls again, `Scrub` pauses).
    /// Returns the new seek generation. Never blocks.
    pub fn seek(&self, time: app_core::Time, mode: SeekMode) -> u32 {
        self.playback.seek(time, mode)
    }

    /// Draws and presents once even though no input changed. For `--smoke-test`, which needs a
    /// number of presents from an otherwise idle preview.
    pub fn request_redraw(&self) {
        self.send(Message::Redraw);
    }

    /// Renders one offscreen frame of the timeline at the playhead (the compositor's canvas fitted
    /// into `width` x `height`, letterboxed). Returns `None` if the thread does not answer within
    /// `timeout`.
    pub fn render_frame(
        &self,
        width: u32,
        height: u32,
        timeout: Duration,
    ) -> Option<OffscreenFrame> {
        let (reply, response) = bounded(1);
        self.send(Message::RenderFrame {
            width,
            height,
            reply,
        });
        response.recv_timeout(timeout).ok()
    }

    /// Test-only: behaves as if the current device was lost.
    #[cfg(test)]
    fn simulate_device_lost(&self, generation: u32) {
        self.send(Message::DeviceLost { generation });
    }

    fn send(&self, message: Message) {
        if self.tx.send(message).is_err() {
            tracing::error!("preview thread is not running");
        }
    }
}

impl Drop for PreviewHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(Message::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The report of a handle without a GPU (before the render thread answers, or detached).
fn detached_info() -> GpuInfo {
    GpuInfo {
        adapter: "none".into(),
        backend: "none".into(),
        software: false,
        device_type: crate::render::DeviceKind::Other,
        driver: String::new(),
        presents_to_window: false,
        fallback: None,
    }
}

/// A wake message seen by a [`WakeProbe`].
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, PartialEq)]
pub enum Wake {
    Resize {
        width: u32,
        height: u32,
    },
    SetVisible(bool),
    SetQuality(PreviewQuality),
    SetView(PreviewView),
    SetOverlay(Box<PreviewOverlay>),
    SetCompare(bool),
    SnapshotChanged,
    SourcesChanged,
    Seek {
        generation: u32,
        mode: SeekMode,
    },
    Transport,
    Skim,
    FrameReady,
    Redraw,
    /// Device loss, offscreen frame request or shutdown.
    Other,
}

/// The receiving end of a [`PreviewHandle::detached`] handle: what a render thread would see.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug)]
pub struct WakeProbe {
    rx: Receiver<Message>,
    frame_ready: FrameReadyNotifier,
}

#[cfg(any(test, feature = "test-support"))]
impl WakeProbe {
    /// The next message sent to the render thread, or `None` after `timeout`. A `FrameReady` is
    /// consumed like the render thread does (the next notify wakes again).
    pub fn next(&self, timeout: Duration) -> Option<Wake> {
        let message = self.rx.recv_timeout(timeout).ok()?;
        Some(match message {
            Message::Resize { width, height } => Wake::Resize { width, height },
            Message::SetVisible(visible) => Wake::SetVisible(visible),
            Message::SetQuality(quality) => Wake::SetQuality(quality),
            Message::SetView(view) => Wake::SetView(view),
            Message::SetOverlay(overlay) => Wake::SetOverlay(overlay),
            Message::SetCompare(on) => Wake::SetCompare(on),
            Message::SnapshotChanged => Wake::SnapshotChanged,
            Message::SourcesChanged => Wake::SourcesChanged,
            Message::Seek { generation, mode } => Wake::Seek { generation, mode },
            Message::Transport => Wake::Transport,
            Message::Skim => Wake::Skim,
            Message::FrameReady => {
                self.frame_ready.clear();
                Wake::FrameReady
            }
            Message::Redraw => Wake::Redraw,
            Message::DeviceLost { .. } | Message::RenderFrame { .. } | Message::Shutdown => {
                Wake::Other
            }
        })
    }
}

#[cfg(any(test, feature = "test-support"))]
impl PreviewHandle {
    /// A handle without a render thread or GPU, for tests of the shell: its messages go to the
    /// returned probe. [`Self::gpu`] is `None`, offscreen frames are never rendered.
    pub fn detached(snapshot: Arc<ArcSwap<Project>>) -> (Self, WakeProbe) {
        let (tx, rx) = unbounded();
        let frame_ready = FrameReadyNotifier::new(tx.clone());
        let setup = PreviewSetup::new(snapshot);
        let playback = Self::new_playback(&setup, &tx);
        let handle = Self {
            tx,
            playback,
            frame_ready: frame_ready.clone(),
            gpu: Arc::new(ArcSwapOption::empty()),
            gpu_info: Arc::new(ArcSwap::from_pointee(detached_info())),
            available: Arc::new(AtomicBool::new(true)),
            presented: Arc::new(AtomicU64::new(0)),
            layout: Arc::new(ArcSwap::from_pointee(PreviewLayout::default())),
            sources: Arc::new(ArcSwap::from_pointee(setup.sources)),
            proxy_layers: Arc::new(AtomicU32::new(0)),
            thread: None,
        };
        (handle, WakeProbe { rx, frame_ready })
    }
}

/// Creates a context for `window` (or offscreen) restricted to `mode`.
fn create_gpu(
    window: Option<&NativeWindow>,
    mode: AdapterMode,
) -> Result<(GpuContext, Option<wgpu::Surface<'static>>), GpuError> {
    match window {
        // SAFETY: the caller of `spawn_with_window` guarantees the handles are valid and outlive
        // the preview thread.
        Some(&NativeWindow::Window { window, display }) => unsafe {
            GpuContext::with_window(
                wgpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle: display,
                    raw_window_handle: window,
                },
                mode,
            )
        },
        // SAFETY: the caller of `spawn_with_metal_layer` guarantees the layer is a valid
        // `CAMetalLayer` that outlives the preview thread.
        #[cfg(target_os = "macos")]
        Some(&NativeWindow::MetalLayer(layer)) => unsafe {
            GpuContext::with_window(
                wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(layer.as_ptr()),
                mode,
            )
        },
        None => GpuContext::new_with(mode).map(|gpu| (gpu, None)),
    }
}

/// Sends [`Message::DeviceLost`] when `gpu`'s device is lost. Our own drop (`Destroyed`) is not
/// a loss. GPU errors are logged instead of panicking: after a loss, surface calls may fail until
/// the context is recreated.
fn watch_device(gpu: &GpuContext, generation: u32, tx: &Sender<Message>) {
    let tx = tx.clone();
    gpu.device.set_device_lost_callback(move |reason, message| {
        if reason == wgpu::DeviceLostReason::Destroyed {
            return;
        }
        tracing::error!(?reason, %message, "GPU device lost");
        let _ = tx.send(Message::DeviceLost { generation });
    });
    gpu.device.on_uncaptured_error(Arc::new(|err| {
        tracing::error!(%err, "GPU error in the preview");
    }));
}

/// The parts of the render loop shared with the [`PreviewHandle`].
struct Shared {
    presented: Arc<AtomicU64>,
    available: Arc<AtomicBool>,
    /// The current context, published for [`PreviewHandle::gpu`].
    gpu: Arc<ArcSwapOption<GpuContext>>,
    /// What plays: the timeline snapshot or a media item's source project.
    played: Arc<PlaySource>,
    transport: Arc<TransportShared>,
    playback: Arc<Playback>,
    /// Cleared before every draw; the readers notify it.
    frame_ready: FrameReadyNotifier,
    /// The loop's own channel, for device-lost callbacks.
    tx: Sender<Message>,
    on_gpu_changed: GpuChanged,
    on_media_unavailable: MediaUnavailable,
    on_tick: PlaybackTicks,
    layout: LayoutPublisher,
    fonts: crate::text::FontLibraryHandle,
    catalog: Arc<app_core::effects::EffectCatalog>,
    luts: crate::render::LutStore,
    mattes: crate::media::mattes::MatteStore,
    /// Read by the scene's readers only.
    sources: Arc<ArcSwap<PreviewSources>>,
    on_derived_failed: DerivedFailed,
    proxy_layers: Arc<AtomicU32>,
    on_proxy_layers: ProxyLayers,
    on_memory_pressure: PressureChanged,
    vram: VramReader,
}

impl Shared {
    /// What the render loop of `setup` shares with its handle; `tx` is the loop's own channel.
    fn new(setup: PreviewSetup, tx: Sender<Message>, playback: Arc<Playback>) -> Self {
        let layout = Arc::new(ArcSwap::from_pointee(PreviewLayout::default()));
        let frame_ready = FrameReadyNotifier::new(tx.clone());
        let matte_ready = frame_ready.clone();
        setup.mattes.set_wake(move || matte_ready.notify());
        Self {
            presented: Arc::new(AtomicU64::new(0)),
            available: Arc::new(AtomicBool::new(true)),
            gpu: Arc::new(ArcSwapOption::empty()),
            played: setup.played,
            transport: setup.transport,
            playback,
            frame_ready,
            tx,
            on_gpu_changed: setup.on_gpu_changed,
            on_media_unavailable: setup.on_media_unavailable,
            on_tick: setup.on_tick,
            layout: LayoutPublisher::new(layout, setup.on_layout),
            fonts: setup.fonts,
            catalog: setup.catalog,
            luts: setup.luts,
            mattes: setup.mattes,
            sources: Arc::new(ArcSwap::from_pointee(setup.sources)),
            on_derived_failed: setup.on_derived_failed,
            proxy_layers: Arc::new(AtomicU32::new(0)),
            on_proxy_layers: setup.on_proxy_layers,
            on_memory_pressure: setup.on_memory_pressure,
            vram: setup.vram,
        }
    }
}

/// Publishes the layout of the paused frame on screen: only when it differs from the last one
/// published ([`Self::differs`]), into the handle's `ArcSwap` and through the callback.
struct LayoutPublisher {
    current: Arc<ArcSwap<PreviewLayout>>,
    on_layout: LayoutChanged,
    /// The next layout is published even if it equals the current one (after playback).
    stale: bool,
}

impl LayoutPublisher {
    fn new(current: Arc<ArcSwap<PreviewLayout>>, on_layout: LayoutChanged) -> Self {
        Self {
            current,
            on_layout,
            stale: false,
        }
    }

    /// Whether [`Self::publish`] would publish `layout`.
    fn differs(&self, layout: &PreviewLayout) -> bool {
        self.stale || **self.current.load() != *layout
    }

    fn publish(&mut self, layout: PreviewLayout) {
        if !self.differs(&layout) {
            return;
        }
        let layout = Arc::new(layout);
        self.current.store(Arc::clone(&layout));
        self.stale = false;
        (self.on_layout)(layout);
    }

    /// Playback started: nothing is published until it ends, then the first paused layout is.
    fn forget(&mut self) {
        self.stale = true;
    }
}

/// Surface formats the preview prefers, best first: 8-bit and **not** `*Srgb`. The working values
/// of the render graph are display-referred R'G'B' (render-graph.md §5.1), so an sRGB surface
/// would encode them a second time.
const PREFERRED_SURFACE_FORMATS: [wgpu::TextureFormat; 2] = [
    wgpu::TextureFormat::Bgra8Unorm,
    wgpu::TextureFormat::Rgba8Unorm,
];

/// The preview surface format among the `supported` ones: a preferred format, else the first
/// non-sRGB one. `Rgba16Float` is skipped: DXGI treats a float swap chain as linear scRGB.
/// `None` when every supported format is sRGB.
fn preview_surface_format(supported: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    PREFERRED_SURFACE_FORMATS
        .into_iter()
        .find(|format| supported.contains(format))
        .or_else(|| {
            supported
                .iter()
                .copied()
                .find(|format| !format.is_srgb() && *format != wgpu::TextureFormat::Rgba16Float)
        })
}

struct WindowTarget {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    present: PresentPass,
    overlay: OverlayPass,
}

impl WindowTarget {
    /// Configures `surface` for presenting. `None` (logged) if the adapter cannot present to it.
    fn new(
        gpu: &GpuContext,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
    ) -> Option<Self> {
        let Some(mut config) =
            surface.get_default_config(&gpu.adapter, width.max(1), height.max(1))
        else {
            tracing::error!("GPU adapter cannot present to the preview window");
            return None;
        };
        let capabilities = surface.get_capabilities(&gpu.adapter);
        match preview_surface_format(&capabilities.formats) {
            Some(format) => config.format = format,
            None => tracing::warn!(
                format = ?config.format, supported = ?capabilities.formats,
                "no non-sRGB preview surface format; colours will look too bright"
            ),
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        config.desired_maximum_frame_latency = 2;
        surface.configure(&gpu.device, &config);
        tracing::info!(width, height, format = ?config.format, "preview window attached");

        let present = PresentPass::new(&gpu.device, config.format);
        let overlay = OverlayPass::new(&gpu.device, config.format);
        Some(Self {
            surface,
            config,
            present,
            overlay,
        })
    }
}

/// Length of one present-rate measurement window.
const PRESENT_STATS_WINDOW: Duration = Duration::from_secs(5);
/// Intervals kept per window (preallocated once). A window that fills up is reported early, which
/// only happens above ~400 presents per second.
const PRESENT_STATS_CAPACITY: usize = 2048;
/// An interval longer than this multiple of the window's average interval counts as a long gap
/// (approximates missed vsyncs / dropped frames).
const LONG_GAP_FACTOR: f64 = 1.5;

/// The steps of a drawn frame whose CPU time the present-rate log shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Plan,
    Fetch,
    /// Only frames that were composited, like `Composite`: presents of an unchanged canvas would
    /// hide the cost behind zeros.
    Convert,
    Composite,
    /// Encode, submit and queue the present; not the wait for the surface.
    Present,
}

const STEPS: usize = Step::Present as usize + 1;

/// Median and 95th percentile (nearest rank) of a step in one window, in microseconds. Shown as
/// `p50/p95` in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Percentiles {
    p50: u32,
    p95: u32,
}

impl Percentiles {
    /// Reorders `samples`.
    fn of(samples: &mut [u32]) -> Self {
        if samples.is_empty() {
            return Self::default();
        }
        let mut rank = |percent: usize| {
            let rank = (samples.len() * percent).div_ceil(100);
            *samples.select_nth_unstable(rank - 1).1
        };
        Self {
            p50: rank(50),
            p95: rank(95),
        }
    }
}

impl std::fmt::Display for Percentiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ms = |us: u32| f64::from(us) / 1000.0;
        write!(f, "{:.2}/{:.2}", ms(self.p50), ms(self.p95))
    }
}

/// Present-rate accumulator for the preview window: fed with the time of every successful
/// present, it reports statistics once per [`PRESENT_STATS_WINDOW`] of continuous drawing.
/// [`Self::reset`] drops the current window, so pauses (idle, hidden, resized, occluded) never
/// count as gaps. No allocation after construction.
struct PresentStats {
    /// Intervals between consecutive presents in the current window.
    intervals: Vec<Duration>,
    /// Sum of `intervals`.
    total: Duration,
    /// Time of the previous present, `None` right after a reset.
    last: Option<Instant>,
    /// CPU times of each [`Step`] in the current window, in microseconds.
    steps: [Vec<u32>; STEPS],
}

/// Statistics of one measurement window.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PresentReport {
    /// Frames presented in the window (one per measured interval).
    frames: usize,
    /// Length of the window: the sum of all intervals.
    window: Duration,
    avg_fps: f64,
    max_gap: Duration,
    /// 99th percentile interval (nearest rank).
    p99_gap: Duration,
    /// Intervals longer than [`LONG_GAP_FACTOR`] times the average interval.
    long_gaps: usize,
    /// By [`Step`].
    steps: [Percentiles; STEPS],
}

impl PresentStats {
    fn new() -> Self {
        Self {
            intervals: Vec::with_capacity(PRESENT_STATS_CAPACITY),
            total: Duration::ZERO,
            last: None,
            steps: std::array::from_fn(|_| Vec::with_capacity(PRESENT_STATS_CAPACITY)),
        }
    }

    /// Records the CPU time of a step of the frame being drawn.
    fn step(&mut self, step: Step, time: Duration) {
        let samples = &mut self.steps[step as usize];
        if samples.len() < PRESENT_STATS_CAPACITY {
            samples.push(u32::try_from(time.as_micros()).unwrap_or(u32::MAX));
        }
    }

    fn clear(&mut self) {
        self.intervals.clear();
        self.total = Duration::ZERO;
        for samples in &mut self.steps {
            samples.clear();
        }
    }

    /// Drops the current window; the next present starts a new one.
    fn reset(&mut self) {
        self.clear();
        self.last = None;
    }

    /// Records a present at `now`. Returns the window's statistics when it is complete; the next
    /// window then starts at `now`.
    fn record(&mut self, now: Instant) -> Option<PresentReport> {
        let last = self.last.replace(now)?;
        let interval = now.saturating_duration_since(last);
        self.intervals.push(interval);
        self.total += interval;
        if self.total < PRESENT_STATS_WINDOW && self.intervals.len() < PRESENT_STATS_CAPACITY {
            return None;
        }
        let report = self.report();
        self.clear();
        Some(report)
    }

    /// Statistics of the non-empty current window. Reorders `intervals` and `steps`.
    fn report(&mut self) -> PresentReport {
        let frames = self.intervals.len();
        let average = self.total.as_secs_f64() / frames as f64;
        let long_threshold = average * LONG_GAP_FACTOR;
        let long_gaps = self
            .intervals
            .iter()
            .filter(|interval| interval.as_secs_f64() > long_threshold)
            .count();
        let max_gap = self.intervals.iter().copied().max().unwrap_or_default();
        let p99_rank = (frames * 99).div_ceil(100).max(1);
        let (_, &mut p99_gap, _) = self.intervals.select_nth_unstable(p99_rank - 1);
        PresentReport {
            frames,
            window: self.total,
            avg_fps: if average > 0.0 { 1.0 / average } else { 0.0 },
            max_gap,
            p99_gap,
            long_gaps,
            steps: self.steps.each_mut().map(|s| Percentiles::of(s)),
        }
    }
}

/// Milliseconds rounded to 0.1, for logs.
fn millis(duration: Duration) -> f64 {
    (duration.as_secs_f64() * 10_000.0).round() / 10.0
}

/// Retry delay after a draw that could not present because the surface was busy or outdated.
const RETRY_SOON: Duration = Duration::from_millis(16);
/// Retry delay while the window is occluded (minimised) or after a validation error.
const RETRY_LATER: Duration = Duration::from_millis(100);
/// A wait for input at least this long is a pause, not a gap in the present rate.
const IDLE_RESET: Duration = Duration::from_millis(100);

/// What a handled message asks of the loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handled {
    Done,
    /// An input of the picture changed: draw and present.
    Redraw,
    Shutdown,
}

/// An `Rgba16Float` canvas of one size.
struct Canvas {
    size: (u32, u32),
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// Holds a composited frame (false until the first composite into it).
    drawn: bool,
    /// The plan of the frame it holds (`None` until the first composite into it).
    plan: Option<RenderPlan>,
}

impl Canvas {
    /// `slot`'s canvas, recreated at `size` if it has another size.
    fn ensure<'a>(
        slot: &'a mut Option<Canvas>,
        gpu: &GpuContext,
        size: (u32, u32),
    ) -> &'a mut Canvas {
        if slot.as_ref().is_none_or(|canvas| canvas.size != size) {
            let (texture, view) = create_canvas(&gpu.device, size);
            *slot = Some(Canvas {
                size,
                texture,
                view,
                drawn: false,
                plan: None,
            });
        }
        slot.as_mut().expect("the canvas was just created")
    }
}

/// The render graph's state on the render thread: compositor, readers and the snapshot the
/// readers know. Everything is made on one device and dropped with it.
struct Scene {
    compositor: Compositor,
    readers: ReaderPool,
    project: Option<Arc<Project>>,
    /// The effect packages clip animations resolve against.
    catalog: Arc<app_core::effects::EffectCatalog>,
    /// The project frame whose missing layer keeps the previous canvas, and since when.
    missing: Option<(i64, Instant)>,
    luts: LutStore,
    fonts: FontLibraryHandle,
    /// The video layers of the frame where playback leaves the render cache next, and that frame.
    exit: Option<(i64, Vec<Need>)>,
    /// The before/after divider: a white column of [`DIVIDER_WIDTH`] x this height.
    divider: Option<wgpu::Texture>,
}

/// Width of the before/after divider in render pixels.
const DIVIDER_WIDTH: u32 = 2;

/// What [`Scene::compose`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Composed {
    /// Something was recorded into the encoder: the canvas changes.
    drawn: bool,
    /// Compose again after this long (a missing layer's hold ends).
    retry: Option<Duration>,
    /// Layers shown with a stale frame or without their frame (a reader was late).
    late_layers: u32,
    /// Drawn from the render cache.
    cached: bool,
    /// CPU time of making the plan, and of the compositor's steps.
    plan_time: Duration,
    times: StepTimes,
}

impl Scene {
    fn new(gpu: &Arc<GpuContext>, shared: &Shared, limits: &Budgets) -> Self {
        let notifier = shared.frame_ready.clone();
        let unavailable = Arc::clone(&shared.on_media_unavailable);
        let derived_failed = Arc::clone(&shared.on_derived_failed);
        // The only pool that may read derived files (performance.md §4.3).
        let readers = ReaderPool::for_preview(
            Some(Arc::clone(gpu)),
            ReaderOptions {
                max_readers: limits.max_readers,
                max_hw_readers: limits.max_hw_readers,
                image_cache_bytes: limits.image_cache,
                ..ReaderOptions::default()
            },
            Arc::clone(&shared.sources),
            move |event| match event {
                ReaderEvent::FrameReady => notifier.notify(),
                ReaderEvent::MediaUnavailable(media) => unavailable(media),
                ReaderEvent::DerivedFailed(hash) => derived_failed(hash),
            },
        );
        let mut compositor = Compositor::with_config(
            gpu,
            CompositorConfig {
                budget: limits.caches(),
                ..CompositorConfig::PREVIEW
            },
        );
        compositor.set_fonts(shared.fonts.clone());
        compositor.set_catalog(Arc::clone(&shared.catalog));
        compositor.set_luts(shared.luts.clone());
        compositor.set_mattes(shared.mattes.clone());
        Self {
            compositor,
            readers,
            project: None,
            catalog: Arc::clone(&shared.catalog),
            missing: None,
            luts: shared.luts.clone(),
            fonts: shared.fonts.clone(),
            exit: None,
            divider: None,
        }
    }

    /// Applies new limits now: caches shrink and idle readers over the limit close.
    fn set_limits(&mut self, limits: &Budgets) {
        self.compositor.set_budget(limits.caches());
        self.readers.set_limits(
            limits.max_readers,
            limits.max_hw_readers,
            limits.image_cache,
        );
    }

    /// Composites the frame at `time` of `project` into `slot`'s canvas of `size` (the render
    /// size, render-graph.md §8). `hold` applies the missing-layer rule of §7: a layer whose
    /// frame is missing keeps the previous canvas for [`MISSING_HOLD`]. `cache` allows a picture of
    /// the render cache instead of the composite ([`Self::cached`]).
    #[allow(clippy::too_many_arguments)]
    fn compose(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        slot: &mut Option<Canvas>,
        project: &Arc<Project>,
        time: Time,
        size: (u32, u32),
        hold: bool,
        cache: bool,
        compare: Option<&mut Option<Canvas>>,
    ) -> Composed {
        if self
            .project
            .as_ref()
            .is_none_or(|known| !Arc::ptr_eq(known, project))
        {
            self.readers.set_project(project);
            self.project = Some(Arc::clone(project));
            self.exit = None;
        }
        let canvas = Canvas::ensure(slot, gpu, size);
        let started = Instant::now();
        let plan = {
            let _span = tracing::trace_span!("plan").entered();
            build_plan_with(
                project,
                time,
                size,
                self.compositor.text_engine(),
                &self.catalog,
            )
        };
        let now = Instant::now();
        let plan_time = now - started;
        let since = match self.missing {
            Some((frame, since)) if frame == plan.frame => since,
            _ => now,
        };
        let keep = hold && canvas.drawn && now.duration_since(since) < MISSING_HOLD;
        let missing = if keep {
            MissingLayers::KeepCanvas
        } else {
            MissingLayers::LeaveOut
        };
        let cached = if cache && compare.is_none() {
            self.cached(project, &plan)
        } else {
            None
        };
        let from_cache = cached.is_some();
        let outcome = match cached {
            Some((cached, mut frame)) => self.compositor.render_with(
                gpu,
                encoder,
                &cached,
                &mut frame,
                &canvas.view,
                missing,
            ),
            None => self.compositor.render_with(
                gpu,
                encoder,
                &plan,
                &mut self.readers,
                &canvas.view,
                missing,
            ),
        };
        let times = self.compositor.step_times();
        let frame = plan.frame;
        if outcome.drawn
            && let Some(before) = compare
        {
            self.split(gpu, encoder, before, canvas, project, time);
        }
        if outcome.drawn {
            canvas.drawn = true;
            canvas.plan = Some(plan);
        }
        let late_layers = outcome.stale_layers + outcome.missing_layers;
        if outcome.missing_layers == 0 {
            self.missing = None;
            return Composed {
                drawn: outcome.drawn,
                retry: None,
                late_layers,
                cached: from_cache,
                plan_time,
                times,
            };
        }
        self.missing = Some((frame, since));
        tracing::trace!(
            frame,
            missing = outcome.missing_layers,
            kept = !outcome.drawn,
            "preview frame with missing layers"
        );
        Composed {
            drawn: outcome.drawn,
            // Kept: draw again without the layer when the hold ends (a `FrameReady` may come
            // first). Left out: the reader wakes the thread when the frame arrives.
            retry: (!outcome.drawn && keep)
                .then(|| MISSING_HOLD.saturating_sub(now.duration_since(since))),
            late_layers,
            cached: from_cache,
            plan_time,
            times,
        }
    }
}

impl Scene {
    /// The before/after split (task 0540 §G): composites the frame without looks
    /// (`PlanOptions::bypass_looks`) into `before`, then copies its left half over `canvas` (which
    /// holds the frame with looks) and draws the divider. The compositor's last canvas is then
    /// `before`, so the next compose of `canvas` draws again.
    ///
    /// Submits `encoder` first and goes on in a new one: the second composite writes the
    /// uniforms and the compounds' textures that the first one reads.
    fn split(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        before: &mut Option<Canvas>,
        canvas: &Canvas,
        project: &Arc<Project>,
        time: Time,
    ) {
        let size = canvas.size;
        let next = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("preview.split"),
            });
        gpu.queue
            .submit([std::mem::replace(encoder, next).finish()]);
        self.compositor.submitted(gpu);
        let slot = Canvas::ensure(before, gpu, size);
        let plan = crate::render::build_plan_options(
            project,
            time,
            size,
            self.compositor.text_engine(),
            &self.catalog,
            crate::render::PlanOptions { bypass_looks: true },
        );
        self.compositor.render_with(
            gpu,
            encoder,
            &plan,
            &mut self.readers,
            &slot.view,
            MissingLayers::LeaveOut,
        );
        let half = size.0 / 2;
        if half > 0 {
            encoder.copy_texture_to_texture(
                slot.texture.as_image_copy(),
                canvas.texture.as_image_copy(),
                wgpu::Extent3d {
                    width: half,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
            );
        }
        let divider = self.divider(gpu, size.1);
        let width = DIVIDER_WIDTH.min(size.0);
        encoder.copy_texture_to_texture(
            divider.as_image_copy(),
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d {
                    x: half.saturating_sub(width / 2).min(size.0 - width),
                    y: 0,
                    z: 0,
                },
                ..canvas.texture.as_image_copy()
            },
            wgpu::Extent3d {
                width,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
    }

    /// The white divider texture, at least `height` tall.
    fn divider(&mut self, gpu: &GpuContext, height: u32) -> &wgpu::Texture {
        if self
            .divider
            .as_ref()
            .is_none_or(|texture| texture.height() < height)
        {
            let size = wgpu::Extent3d {
                width: DIVIDER_WIDTH,
                height: height.max(1),
                depth_or_array_layers: 1,
            };
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("preview.divider"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::render::CANVAS_FORMAT,
                usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let one = crate::render::fx::f16_bits(1.0).to_le_bytes();
            let texels: Vec<u8> =
                std::iter::repeat_n(one, (DIVIDER_WIDTH * size.height * 4) as usize)
                    .flatten()
                    .collect();
            gpu.queue.write_texture(
                texture.as_image_copy(),
                &texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(DIVIDER_WIDTH * 8),
                    rows_per_image: Some(size.height),
                },
                size,
            );
            self.divider = Some(texture);
        }
        self.divider.as_ref().expect("made above")
    }
}

/// The offscreen frames of [`PreviewHandle::render_frame`]: their own canvas and read-back
/// target, so they do not disturb the window's canvas.
struct Offscreen {
    canvas: Option<Canvas>,
    /// The "before" canvas of the before/after split.
    before: Option<Canvas>,
    output: PresentPass,
    readback: Option<Readback>,
}

/// The memory limits of the preview and the pressure they answer to.
struct MemoryState {
    /// The limits of this machine without pressure.
    base: Budgets,
    pressure: Pressure,
    /// `base` under `pressure`: what is applied.
    limits: Budgets,
    reading: Option<MemoryReading>,
    /// When to read again.
    next: Instant,
}

impl MemoryState {
    /// For a new `gpu`, going on under `pressure`.
    fn new(gpu: &GpuContext, vram: &VramReader, pressure: Pressure) -> Self {
        let reading = vram(gpu);
        let inputs = BudgetInputs {
            device: gpu.info().device_type,
            vram: reading,
            ram_total: budget::ram_total(),
        };
        let base = budget::budgets(&inputs);
        tracing::info!(?inputs, ?base, "preview memory limits");
        Self {
            base,
            pressure,
            limits: budget::degraded(base, pressure),
            reading,
            next: Instant::now(),
        }
    }

    /// How long an idle preview may sleep: without pressure as long as it likes.
    fn wake_after(&self, now: Instant) -> Option<Duration> {
        (self.pressure != Pressure::Normal).then(|| self.next.saturating_duration_since(now))
    }
}

struct RenderLoop {
    gpu: Arc<GpuContext>,
    /// Adapter of `gpu`, cached for the present-rate log.
    adapter: wgpu::AdapterInfo,
    /// Increases with every recreated context; stale device-lost messages are ignored.
    generation: u32,
    /// Device losses so far (see [`after_device_loss`]).
    losses: u32,
    /// The report published to the handle.
    info: Arc<ArcSwap<GpuInfo>>,
    /// The native window, kept to recreate the surface after a device loss.
    native: Option<NativeWindow>,
    /// Last size from [`Message::Resize`], in physical pixels.
    size: (u32, u32),
    window: Option<WindowTarget>,
    visible: bool,
    /// The preview's resolution scale and zoom (render-graph.md §8).
    quality: PreviewQuality,
    view: PreviewView,
    /// Drawn over the picture while paused.
    overlay: PreviewOverlay,
    /// Created on the first draw, dropped with the device.
    scene: Option<Scene>,
    /// The canvas presented into the window.
    canvas: Option<Canvas>,
    /// The before/after split is on (task 0540 §G): preview only, never in export.
    compare: bool,
    /// The "before" canvas of the split.
    before: Option<Canvas>,
    offscreen: Option<Offscreen>,
    /// The surface needs a present even if the canvas does not change (resized, shown, redraw
    /// requested, recreated).
    force_present: bool,
    shared: Shared,
    present_stats: PresentStats,
    /// The playback run on screen; `None` while paused.
    run: Option<PlayRun>,
    refresh: RefreshEstimate,
    ticks: TickThrottle,
    /// Scratch for the scheduler's lookahead.
    needs: Vec<Need>,
    memory: MemoryState,
}

/// One playback run: from a play start (or a preroll after an exact seek) to the next
/// generation or pause.
#[derive(Debug)]
struct PlayRun {
    seek_gen: u32,
    /// When preroll started.
    since: Instant,
    picker: FramePicker,
    /// The last frame composited in this run, its loop epoch, and the rate then.
    last: Option<(i64, u32)>,
    /// Frames skipped at 1x plus frames shown late (stale or missing layers), since the play
    /// start (playback.md §5.4).
    dropped: u32,
    /// The same split up, in the current present-rate window.
    window: PlayWindow,
}

/// Playback numbers of one present-rate window (playback.md §11).
#[derive(Debug, Default, Clone, Copy)]
struct PlayWindow {
    skipped: u32,
    late: u32,
    /// Frames shown from the render cache.
    cached: u32,
    /// Largest |shown frame start - t_show| at present.
    av_offset_max: Time,
}

impl PlayRun {
    fn new(seek_gen: u32, dropped: u32) -> Self {
        Self {
            seek_gen,
            since: Instant::now(),
            picker: FramePicker::default(),
            last: None,
            dropped,
            window: PlayWindow::default(),
        }
    }
}

/// What one draw into the window did.
#[derive(Debug, Clone, Copy)]
struct Drawn {
    /// Draw again after this long: nothing could be presented, or a missing layer keeps the
    /// previous canvas.
    retry: Option<Duration>,
    /// A frame was presented.
    presented: bool,
    /// Layers of this composite that were late.
    late_layers: u32,
    /// The picture came from the render cache.
    cached: bool,
}

impl RenderLoop {
    fn new(
        gpu: Arc<GpuContext>,
        surface: Option<wgpu::Surface<'static>>,
        native: Option<NativeWindow>,
        shared: Shared,
    ) -> Self {
        let window = surface.and_then(|surface| WindowTarget::new(&gpu, surface, 1, 1));
        watch_device(&gpu, 0, &shared.tx);
        shared.gpu.store(Some(Arc::clone(&gpu)));
        let info = Arc::new(ArcSwap::from_pointee(report(&gpu, window.is_some())));
        Self {
            memory: MemoryState::new(&gpu, &shared.vram, Pressure::Normal),
            adapter: gpu.adapter.get_info(),
            gpu,
            generation: 0,
            losses: 0,
            info,
            native,
            size: (1, 1),
            window,
            // Hidden until the shell shows the window.
            visible: false,
            quality: PreviewQuality::Full,
            view: PreviewView::FIT,
            overlay: PreviewOverlay::default(),
            scene: None,
            canvas: None,
            compare: false,
            before: None,
            offscreen: None,
            force_present: true,
            shared,
            present_stats: PresentStats::new(),
            run: None,
            refresh: RefreshEstimate::default(),
            ticks: TickThrottle::default(),
            needs: Vec::new(),
        }
    }

    /// Recreates the context after a device loss, following [`after_device_loss`], and reports
    /// the result through `on_gpu_changed`. Gives up (stops drawing) when the policy says so.
    fn recover(&mut self) {
        // Everything made on the lost device goes (render-graph.md §10): readers, compositor
        // with its source cache, canvases. A window takes one swap chain at a time: drop the old
        // surface before creating a new one.
        self.window = None;
        self.scene = None;
        self.canvas = None;
        self.before = None;
        self.offscreen = None;
        self.force_present = true;
        self.present_stats.reset();
        loop {
            self.losses += 1;
            let Some(mode) = after_device_loss(self.losses) else {
                tracing::error!(
                    losses = self.losses,
                    "GPU lost repeatedly; the preview is unavailable"
                );
                self.shared.available.store(false, Ordering::Relaxed);
                self.shared.gpu.store(None);
                // Nothing reads the memory any more: do not hold the shell's work for ever.
                self.set_pressure(Pressure::Normal);
                let mut info = GpuInfo::clone(&self.info.load());
                info.presents_to_window = false;
                (self.shared.on_gpu_changed)(info, false);
                return;
            };
            match create_gpu(self.native.as_ref(), mode) {
                Ok((mut gpu, surface)) => {
                    gpu.fallback = Some(FallbackReason::DeviceLost);
                    self.generation += 1;
                    watch_device(&gpu, self.generation, &self.shared.tx);
                    // The loop's reference to the lost context is dropped here; other holders
                    // replace theirs when they see the new `Arc`.
                    self.gpu = Arc::new(gpu);
                    self.shared.gpu.store(Some(Arc::clone(&self.gpu)));
                    self.adapter = self.gpu.adapter.get_info();
                    self.memory =
                        MemoryState::new(&self.gpu, &self.shared.vram, self.memory.pressure);
                    let (width, height) = self.size;
                    self.window = surface
                        .and_then(|surface| WindowTarget::new(&self.gpu, surface, width, height));
                    let info = report(&self.gpu, self.window.is_some());
                    tracing::warn!(
                        adapter = %info.adapter, ?mode, losses = self.losses,
                        "GPU context recreated after a device loss"
                    );
                    self.info.store(Arc::new(info.clone()));
                    (self.shared.on_gpu_changed)(info, true);
                    return;
                }
                Err(err) => {
                    tracing::error!(%err, ?mode, "cannot recreate the GPU context");
                }
            }
        }
    }

    /// Reads the GPU memory when it is time to, and applies a new level of pressure.
    fn check_memory(&mut self, now: Instant) {
        if now < self.memory.next || self.gave_up() {
            return;
        }
        self.memory.next = now + MEMORY_INTERVAL;
        self.memory.reading = (self.shared.vram)(&self.gpu);
        self.set_pressure(budget::pressure(self.memory.pressure, self.memory.reading));
    }

    fn set_pressure(&mut self, pressure: Pressure) {
        let previous = std::mem::replace(&mut self.memory.pressure, pressure);
        if previous == pressure {
            return;
        }
        let limits = budget::degraded(self.memory.base, pressure);
        self.memory.limits = limits;
        if let Some(scene) = &mut self.scene {
            scene.set_limits(&limits);
        }
        tracing::info!(
            ?previous, ?pressure, reading = ?self.memory.reading, ?limits,
            "GPU memory pressure changed"
        );
        (self.shared.on_memory_pressure)(pressure);
    }

    /// The preview quality to draw with: the user's, but at most half while playing under critical
    /// memory pressure.
    fn drawn_quality(&self, playing: bool) -> PreviewQuality {
        match self.quality {
            PreviewQuality::Full if playing && self.memory.limits.half_quality => {
                PreviewQuality::Half
            }
            quality => quality,
        }
    }

    fn gave_up(&self) -> bool {
        !self.shared.available.load(Ordering::Relaxed)
    }

    /// Render on change while paused: block until a message arrives (or a pending tick is
    /// due), handle every queued message, then draw once if any of them changed the picture. A
    /// draw that could not present, or that keeps the canvas for a missing layer, is retried
    /// after a short delay (or with the next message). While playing: one frame per vsync
    /// (the surface acquire paces the loop), or a wake every [`HIDDEN_PLAYBACK_WAKE`] with the
    /// preview hidden.
    fn run(mut self, rx: &Receiver<Message>) {
        // A frame was asked for and is not on screen yet.
        let mut dirty = false;
        let mut retry: Option<Duration> = None;
        loop {
            let playing = self.shared.transport.is_playing();
            let wait = if playing {
                match retry {
                    Some(delay) => Some(delay.min(HIDDEN_PLAYBACK_WAKE)),
                    None if self.is_drawing() => Some(Duration::ZERO),
                    None => Some(HIDDEN_PLAYBACK_WAKE),
                }
            } else {
                retry
            };
            let wait = match self.ticks.poll(Instant::now(), playing) {
                TickDue::Now => Some(Duration::ZERO),
                TickDue::After(due) => Some(wait.map_or(due, |wait| wait.min(due))),
                TickDue::Idle => wait,
            };
            let wait = match self.memory.wake_after(Instant::now()) {
                Some(due) => Some(wait.map_or(due, |wait| wait.min(due))),
                None => wait,
            };
            retry = None;
            let first = match wait {
                Some(delay) if delay.is_zero() => match rx.try_recv() {
                    Ok(message) => Some(message),
                    Err(crossbeam_channel::TryRecvError::Empty) => None,
                    Err(crossbeam_channel::TryRecvError::Disconnected) => return,
                },
                Some(delay) => {
                    let idle = Instant::now();
                    let message = match rx.recv_timeout(delay) {
                        Ok(message) => Some(message),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    };
                    if idle.elapsed() >= IDLE_RESET {
                        self.present_stats.reset();
                    }
                    message
                }
                None => {
                    // Idle: no timer, no presents until an input changes.
                    let idle = Instant::now();
                    let Ok(message) = rx.recv() else {
                        return;
                    };
                    if idle.elapsed() >= IDLE_RESET {
                        self.present_stats.reset();
                    }
                    Some(message)
                }
            };
            for message in first.into_iter().chain(rx.try_iter()) {
                match self.handle(message) {
                    Handled::Done => {}
                    Handled::Redraw => dirty = true,
                    Handled::Shutdown => return,
                }
            }
            self.check_memory(Instant::now());
            if self.shared.transport.is_playing() && !self.gave_up() {
                retry = self.play_step();
                dirty = false;
            } else {
                if self.run.is_some() {
                    self.leave_playback();
                    dirty = true;
                }
                if !self.is_drawing() {
                    // Becoming visible or a new size redraws anyway.
                    dirty = false;
                } else if dirty {
                    retry = self.draw_window(self.paused_time(), false).retry;
                    dirty = retry.is_some();
                }
            }
            self.tick_if_due();
        }
    }

    /// What the paused preview shows: the skim time if any (playback.md §4.2), else the
    /// playhead.
    fn paused_time(&self) -> Time {
        let transport = &self.shared.transport;
        transport.skim().unwrap_or_else(|| transport.playhead())
    }

    /// Emits a `playback-tick` when the throttle allows one.
    fn tick_if_due(&mut self) {
        let now = Instant::now();
        let playing = self.shared.transport.is_playing();
        if self.ticks.poll(now, playing) == TickDue::Now {
            self.ticks.emitted(now);
            (self.shared.on_tick)(self.shared.playback.status());
        }
    }

    /// Back to render on change: readers stop decoding ahead, the refresh measurement pauses.
    fn leave_playback(&mut self) {
        self.run = None;
        self.refresh.pause();
        self.present_stats.reset();
        if let Some(scene) = &mut self.scene {
            scene.readers.set_rate(0);
        }
    }

    /// One playback step (playback.md §5.2, §5.3): preroll, frame choice, end detection,
    /// composite + present (when visible), dropped-frame counting and the lookahead. Returns a
    /// delay when the surface could not present.
    fn play_step(&mut self) -> Option<Duration> {
        let transport = Arc::clone(&self.shared.transport);
        let playback = Arc::clone(&self.shared.playback);
        let seek_gen = transport.seek_generation();
        let rate = Rate::new(transport.rate())?;
        if self.run.as_ref().is_none_or(|run| run.seek_gen != seek_gen) {
            // A new play start or an exact seek while playing: dropped frames count from the
            // play start (the transport resets them).
            let dropped = playback.status().dropped_frames;
            self.run = Some(PlayRun::new(seek_gen, dropped));
            self.present_stats.reset();
            self.shared.layout.forget();
        }
        let project = self.shared.played.project();
        let timeline = Timeline::of(&project);
        let looping = transport.looping();
        let drawing = self.is_drawing();
        if drawing {
            self.scene().readers.set_rate(rate.get());
        }

        let state = transport.state();
        let audible = playback
            .audio()
            .audible()
            .filter(|audible| audible.seek_gen == seek_gen);
        let (time, frame, epoch, t_show) = match (state, audible) {
            (PlayState::Playing, Some(audible)) => {
                if reached_end(audible, rate, timeline, looping) {
                    playback.end(seek_gen);
                    return None;
                }
                let lead = self.refresh.lead();
                let run = self.run.as_mut().expect("a run");
                let pick = run.picker.pick(audible, lead, rate, timeline, looping);
                (
                    pick.time,
                    Some(pick.frame),
                    audible.epoch,
                    Some(pick.t_show),
                )
            }
            // Preroll, or started and waiting for the first sample to reach the device: the
            // first frame. A clock without a reading later in the run (e.g. a rate change
            // restarting it) holds the frame on screen.
            _ => {
                let held = self.run.as_ref().is_some_and(|run| run.last.is_some());
                let time = if held {
                    transport.shown()
                } else {
                    transport.playhead()
                };
                (time, None, 0, None)
            }
        };

        let mut drawn = None;
        if drawing {
            let result = self.draw_window(time, true);
            if result.presented {
                self.refresh.presented(Instant::now());
            }
            drawn = Some(result);
        }
        if transport.seek_generation() == seek_gen {
            transport.set_shown(timeline.frame_start(time));
        }

        if state == PlayState::Prerolling {
            let run = self.run.as_ref().expect("a run");
            let cached = drawn.is_none_or(|d| d.cached);
            let scene = self.scene.as_ref();
            let first_frame = drawn.is_none_or(|d| d.late_layers == 0)
                && (cached || !scene.is_some_and(|scene| scene.has_segment(&project, time)));
            if (first_frame && playback.audio().ring_ready())
                || run.since.elapsed() >= PREROLL_TIMEOUT
            {
                tracing::debug!(
                    seek_gen,
                    preroll_ms = millis(run.since.elapsed()),
                    first_frame,
                    "preroll done"
                );
                playback.preroll_done(seek_gen);
            }
        }

        let frame_changed = {
            let run = self.run.as_mut().expect("a run");
            let key = frame.map(|frame| (frame, epoch));
            let changed = key.is_some() && run.last != key;
            if let (Some((frame, epoch)), true) = (key, changed) {
                if let Some((last, last_epoch)) = run.last
                    && rate.get() == 1
                    && last_epoch == epoch
                    && frame > last + 1
                {
                    let skipped = u32::try_from(frame - last - 1).unwrap_or(u32::MAX);
                    run.window.skipped += skipped;
                    run.dropped = run.dropped.saturating_add(skipped);
                }
                if drawn.is_some_and(|d| d.late_layers > 0)
                    && rate.get().unsigned_abs() <= 2
                    && rate.is_forward()
                {
                    run.window.late += 1;
                    run.dropped = run.dropped.saturating_add(1);
                }
                run.window.cached += u32::from(drawn.is_some_and(|d| d.cached));
                run.last = Some((frame, epoch));
                playback.set_dropped(run.dropped);
            }
            // Past the end the frame is clamped to the last one: not an A/V offset.
            if let Some(t_show) = t_show.filter(|&t| t < timeline.duration) {
                let offset = Time((time - t_show).flicks().abs());
                run.window.av_offset_max = run.window.av_offset_max.max(offset);
            }
            changed || run.last.is_none()
        };

        if drawing && frame_changed {
            let ahead = self.memory.limits.lookahead;
            scheduler::lookahead(&project, time, rate, looping, ahead, &mut self.needs);
            if let Some(scene) = &mut self.scene {
                scene.prime(&project, time, rate, looping, ahead, &self.needs);
            }
        }
        drawn.and_then(|d| d.retry.filter(|_| !d.presented))
    }

    fn is_drawing(&self) -> bool {
        self.visible
            && !self.gave_up()
            && self
                .window
                .as_ref()
                .is_some_and(|w| w.config.width > 0 && w.config.height > 0)
    }

    fn handle(&mut self, message: Message) -> Handled {
        match message {
            Message::Resize { width, height } => {
                self.size = (width.max(1), height.max(1));
                if let Some(target) = &mut self.window {
                    target.config.width = width.max(1);
                    target.config.height = height.max(1);
                    target.surface.configure(&self.gpu.device, &target.config);
                }
                self.force_present = true;
                self.present_stats.reset();
                Handled::Redraw
            }
            Message::SetVisible(visible) => {
                self.visible = visible;
                self.present_stats.reset();
                if visible {
                    self.force_present = true;
                    Handled::Redraw
                } else {
                    Handled::Done
                }
            }
            Message::SetQuality(quality) => {
                if quality == self.quality {
                    return Handled::Done;
                }
                self.quality = quality;
                self.force_present = true;
                Handled::Redraw
            }
            Message::SetView(view) => {
                if view == self.view {
                    return Handled::Done;
                }
                self.view = view;
                self.force_present = true;
                Handled::Redraw
            }
            Message::SetCompare(on) => {
                if on == self.compare {
                    return Handled::Done;
                }
                self.compare = on;
                if !on {
                    self.before = None;
                }
                // The window's canvas holds the other picture: draw it again.
                if let Some(scene) = &mut self.scene {
                    scene.compositor.invalidate();
                }
                self.force_present = true;
                Handled::Redraw
            }
            Message::SetOverlay(overlay) => {
                if *overlay == self.overlay {
                    return Handled::Done;
                }
                self.overlay = *overlay;
                // Paused: the last canvas is presented again with the new overlay.
                self.force_present = true;
                Handled::Redraw
            }
            Message::SnapshotChanged | Message::Skim => Handled::Redraw,
            Message::SourcesChanged => {
                if let Some(scene) = &mut self.scene {
                    scene.readers.refresh_sources();
                }
                Handled::Redraw
            }
            Message::Redraw => {
                self.force_present = true;
                Handled::Redraw
            }
            Message::Seek { generation, mode } => {
                tracing::trace!(generation, ?mode, "seek");
                self.ticks.request();
                Handled::Redraw
            }
            Message::Transport => {
                self.ticks.request();
                Handled::Redraw
            }
            Message::FrameReady => {
                self.shared.frame_ready.clear();
                Handled::Redraw
            }
            Message::DeviceLost { generation } => {
                if generation == self.generation && !self.gave_up() {
                    self.recover();
                    Handled::Redraw
                } else {
                    Handled::Done
                }
            }
            Message::RenderFrame {
                width,
                height,
                reply,
            } => {
                if self.gave_up() {
                    // Dropping `reply` answers "no frame" right away.
                    return Handled::Done;
                }
                if let Some(frame) = self.render_offscreen(width.max(1), height.max(1)) {
                    let _ = reply.send(frame);
                }
                Handled::Done
            }
            Message::Shutdown => Handled::Shutdown,
        }
    }

    /// The scene, created on first use.
    fn scene(&mut self) -> &mut Scene {
        let (gpu, shared, limits) = (&self.gpu, &self.shared, &self.memory.limits);
        self.scene
            .get_or_insert_with(|| Scene::new(gpu, shared, limits))
    }

    /// The frame at the playhead (or the skim time), letterboxed into `width` x `height` at full
    /// quality and read back.
    fn render_offscreen(&mut self, width: u32, height: u32) -> Option<OffscreenFrame> {
        let project = self.shared.played.project();
        let time = self.paused_time();
        let size = render_size(
            (project.settings.width, project.settings.height),
            (width, height),
            1,
        );
        let gpu = Arc::clone(&self.gpu);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("preview.offscreen"),
            });
        let offscreen = self.offscreen.get_or_insert_with(|| Offscreen {
            canvas: None,
            before: None,
            output: PresentPass::new(&gpu.device, OUTPUT_FORMAT),
            readback: None,
        });
        let mut canvas = offscreen.canvas.take();
        let mut before = offscreen.before.take();
        let compare = self.compare;
        let scene = {
            let (gpu, shared, limits) = (&self.gpu, &self.shared, &self.memory.limits);
            self.scene
                .get_or_insert_with(|| Scene::new(gpu, shared, limits))
        };
        // Another canvas than the window's: the compositor draws it whatever it drew last.
        scene.compositor.invalidate();
        scene.compose(
            &gpu,
            &mut encoder,
            &mut canvas,
            &project,
            time,
            size,
            false,
            false,
            compare.then_some(&mut before),
        );
        let offscreen = self.offscreen.as_mut()?;
        offscreen.canvas = canvas;
        offscreen.before = before;
        let canvas = offscreen.canvas.as_ref()?;
        if offscreen
            .readback
            .as_ref()
            .is_none_or(|r| r.size != (width, height))
        {
            offscreen.readback = Some(Readback::new(&gpu.device, (width, height)));
        }
        let readback = offscreen.readback.as_mut()?;
        offscreen.output.encode(
            &gpu.device,
            &gpu.queue,
            &mut encoder,
            &canvas.view,
            canvas.size,
            &readback.view,
            (width, height),
        );
        readback.encode_copy(&mut encoder);
        let submission = gpu.queue.submit([encoder.finish()]);
        if let Some(scene) = &mut self.scene {
            scene.compositor.submitted(&gpu);
        }
        let rgba = match readback.read(&gpu, submission) {
            Ok(rgba) => rgba.to_vec(),
            Err(err) => {
                tracing::error!(%err, "offscreen preview frame failed");
                return None;
            }
        };
        if let Some(scene) = &mut self.scene {
            scene.compositor.release_completed();
        }
        Some(OffscreenFrame {
            width,
            height,
            rgba,
        })
    }

    /// Composites the frame at `time` and presents it: when the canvas changed, or always with
    /// `always` (playback presents every vsync) or a pending forced present (resize, shown,
    /// redraw request, overlay). While paused (`always` false) the overlay is drawn over the
    /// picture and the layout published after the present; a layout that differs from the last
    /// one published presents too (e.g. a track lock changed the handles).
    fn draw_window(&mut self, time: Time, always: bool) -> Drawn {
        let nothing = Drawn {
            retry: None,
            presented: false,
            late_layers: 0,
            cached: false,
        };
        let Some(surface_size) = self
            .window
            .as_ref()
            .map(|target| (target.config.width, target.config.height))
        else {
            return nothing;
        };
        let project = self.shared.played.project();
        let canvas_size = (project.settings.width, project.settings.height);
        let quality = self.drawn_quality(always);
        let size = preview_render_size(canvas_size, surface_size, quality, self.view);
        let gpu = Arc::clone(&self.gpu);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("preview"),
            });
        let mut canvas = self.canvas.take();
        let mut before = self.before.take();
        let compare = self.compare;
        let composed = self.scene().compose(
            &gpu,
            &mut encoder,
            &mut canvas,
            &project,
            time,
            size,
            true,
            // Paused, the picture is always drawn live.
            always,
            compare.then_some(&mut before),
        );
        self.canvas = canvas;
        self.before = before;
        let proxy_layers = self.scene().readers.proxy_layers();
        if self
            .shared
            .proxy_layers
            .swap(proxy_layers, Ordering::Relaxed)
            != proxy_layers
        {
            (self.shared.on_proxy_layers)(proxy_layers);
        }
        self.present_stats.step(Step::Plan, composed.plan_time);
        self.present_stats.step(Step::Fetch, composed.times.fetch);
        if composed.drawn {
            self.present_stats
                .step(Step::Convert, composed.times.convert);
            self.present_stats
                .step(Step::Composite, composed.times.composite);
        }
        let late_layers = composed.late_layers;
        let rect = present_rect(canvas_size, surface_size, self.view);
        let layout = (!always).then(|| self.layout(&project, rect));
        let layout_changed = layout
            .as_ref()
            .is_some_and(|layout| self.shared.layout.differs(layout));
        if !composed.drawn && !self.force_present && !always && !layout_changed {
            // Same plan, same frames, same surface: nothing to present (render on change).
            return Drawn {
                retry: composed.retry,
                presented: false,
                late_layers,
                cached: composed.cached,
            };
        }

        let Some(target) = self.window.as_mut() else {
            return nothing;
        };
        let acquired = match target.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => Ok((frame, false)),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => Ok((frame, true)),
            wgpu::CurrentSurfaceTexture::Timeout => Err(RETRY_SOON),
            wgpu::CurrentSurfaceTexture::Occluded => Err(RETRY_LATER),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                target.surface.configure(&gpu.device, &target.config);
                Err(RETRY_SOON)
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                tracing::error!("validation error while acquiring the preview frame");
                Err(RETRY_LATER)
            }
        };
        let (frame, suboptimal) = match acquired {
            Ok(acquired) => acquired,
            Err(delay) => {
                self.present_stats.reset();
                self.refresh.pause();
                // The composite still lands on the canvas; the retry only presents it.
                if composed.drawn {
                    gpu.queue.submit([encoder.finish()]);
                    if let Some(scene) = &mut self.scene {
                        scene.compositor.submitted(&gpu);
                    }
                }
                self.force_present = true;
                return Drawn {
                    retry: Some(delay),
                    presented: false,
                    late_layers,
                    cached: composed.cached,
                };
            }
        };

        let present_span = tracing::trace_span!("present").entered();
        let started = Instant::now();
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        if let Some(canvas) = &self.canvas {
            target.present.encode_rect(
                &gpu.device,
                &gpu.queue,
                &mut encoder,
                &canvas.view,
                &view,
                rect,
            );
            // Paused: the whole overlay. Playing: only the canvas guides (task 0560).
            let vertices = match &layout {
                Some(layout) => overlay::tessellate(layout, &self.overlay),
                None => overlay::tessellate_guides(rect, &self.overlay),
            };
            target.overlay.encode(
                &gpu.device,
                &gpu.queue,
                &mut encoder,
                &view,
                surface_size,
                &vertices,
            );
        }
        gpu.queue.submit([encoder.finish()]);
        if let Some(scene) = &mut self.scene {
            scene.compositor.submitted(&gpu);
        }
        gpu.queue.present(frame);
        self.present_stats.step(Step::Present, started.elapsed());
        drop(present_span);
        self.force_present = false;
        if let Some(layout) = layout {
            self.shared.layout.publish(layout);
        }
        self.shared.presented.fetch_add(1, Ordering::Relaxed);
        if let Some(report) = self.present_stats.record(Instant::now()) {
            let play = self
                .run
                .as_mut()
                .map(|run| std::mem::take(&mut run.window))
                .unwrap_or_default();
            let audio = self.shared.playback.audio().stats();
            let [plan_ms, fetch_ms, convert_ms, composite_ms, present_ms] = report.steps;
            let mb = |bytes: u64| bytes >> 20;
            let vram = self.memory.reading;
            let (source_bytes, readers, hw_readers) = self.scene.as_ref().map_or((0, 0, 0), |s| {
                (
                    s.compositor.source_bytes(),
                    s.readers.reader_count(),
                    s.readers.hw_reader_count(),
                )
            });
            tracing::debug!(
                frames = report.frames,
                window_ms = millis(report.window),
                avg_fps = (report.avg_fps * 10.0).round() / 10.0,
                max_gap_ms = millis(report.max_gap),
                p99_gap_ms = millis(report.p99_gap),
                long_gaps = report.long_gaps,
                playing = self.run.is_some(),
                dropped = play.skipped + play.late,
                skipped = play.skipped,
                late = play.late,
                cached_frames = play.cached,
                av_offset_ms = (play.av_offset_max.as_seconds_f64() * 10_000.0).round() / 10.0,
                underruns = audio.underruns,
                ring_min_fill = audio.ring_min_fill,
                refresh_ms = millis(self.refresh.interval()),
                width = target.config.width,
                height = target.config.height,
                present_mode = ?target.config.present_mode,
                adapter = %self.adapter.name,
                kind = ?self.adapter.device_type,
                %plan_ms,
                %fetch_ms,
                %convert_ms,
                %composite_ms,
                %present_ms,
                vram_used_mb = vram.map(|v| mb(v.used)),
                vram_budget_mb = vram.map(|v| mb(v.budget)),
                pressure = ?self.memory.pressure,
                source_cache_mb = mb(source_bytes),
                readers,
                hw_readers,
                proxy_layers,
                "preview present rate"
            );
        }

        if suboptimal {
            target.surface.configure(&gpu.device, &target.config);
            self.present_stats.reset();
        }
        Drawn {
            retry: composed.retry,
            presented: true,
            late_layers,
            cached: composed.cached,
        }
    }

    /// The layout of the window's canvas drawn at `rect` with the current overlay. A source
    /// preview has no layers: nothing in it is selectable.
    fn layout(&self, project: &Project, rect: [f32; 4]) -> PreviewLayout {
        let selectable = self.shared.played.target() == PlaybackTarget::Timeline;
        let plan = self
            .canvas
            .as_ref()
            .and_then(|canvas| canvas.plan.as_ref())
            .filter(|_| selectable);
        overlay::layout(plan, project, &self.shared.catalog, rect, &self.overlay)
    }
}

/// The report for `gpu`; `presents` = it renders into the native window.
fn report(gpu: &GpuContext, presents: bool) -> GpuInfo {
    GpuInfo {
        presents_to_window: presents,
        ..gpu.info()
    }
}

#[cfg(test)]
mod memory_tests;

#[cfg(test)]
mod tests {
    use app_core::Time;

    use super::*;

    fn snapshot(project: Project) -> Arc<ArcSwap<Project>> {
        Arc::new(ArcSwap::from_pointee(project))
    }

    fn empty_project() -> Arc<ArcSwap<Project>> {
        snapshot(Project::new("Test"))
    }

    /// A project whose timeline is `seconds` long (one colour clip).
    fn project_of(seconds: i64) -> Project {
        let mut project = Project::new("Test");
        project.tracks[0].clips.push(app_core::Clip::color(
            "Colour",
            Time::ZERO,
            Time::from_seconds(seconds),
            app_core::Rgba8::BLACK,
        ));
        project
    }

    const SHORT: Duration = Duration::from_millis(50);

    #[test]
    fn surface_format_is_never_srgb() {
        use wgpu::TextureFormat::*;
        // The usual D3D12 list.
        assert_eq!(
            preview_surface_format(&[Bgra8UnormSrgb, Bgra8Unorm, Rgba8UnormSrgb, Rgba8Unorm]),
            Some(Bgra8Unorm)
        );
        assert_eq!(
            preview_surface_format(&[Rgba8UnormSrgb, Rgba8Unorm]),
            Some(Rgba8Unorm)
        );
        // No preferred format: the first non-sRGB one, never a linear float swap chain.
        assert_eq!(
            preview_surface_format(&[Bgra8UnormSrgb, Rgba16Float, Rgb10a2Unorm]),
            Some(Rgb10a2Unorm)
        );
        assert_eq!(preview_surface_format(&[Bgra8UnormSrgb]), None);
        assert_eq!(preview_surface_format(&[]), None);
    }

    #[test]
    fn seek_clamps_to_the_timeline_and_counts_generations() {
        let (preview, probe) = PreviewHandle::detached(snapshot(project_of(10)));
        assert_eq!(preview.transport().seek_generation(), 0);

        assert_eq!(preview.seek(Time::from_seconds(4), SeekMode::Scrub), 1);
        assert_eq!(preview.transport().playhead(), Time::from_seconds(4));
        assert_eq!(
            probe.next(SHORT),
            Some(Wake::Seek {
                generation: 1,
                mode: SeekMode::Scrub
            })
        );

        assert_eq!(preview.seek(Time::from_seconds(60), SeekMode::Exact), 2);
        assert_eq!(preview.transport().playhead(), Time::from_seconds(10));
        assert_eq!(preview.seek(Time(-5), SeekMode::Exact), 3);
        assert_eq!(preview.transport().playhead(), Time::ZERO);
        assert_eq!(preview.transport().seek_generation(), 3);
    }

    #[test]
    fn frame_ready_wakes_coalesce_until_the_render_thread_takes_them() {
        let (preview, probe) = PreviewHandle::detached(empty_project());
        let notifier = preview.frame_ready_notifier();
        let other = notifier.clone();
        notifier.notify();
        other.notify();
        notifier.notify();
        assert_eq!(probe.next(SHORT), Some(Wake::FrameReady));
        assert_eq!(probe.next(SHORT), None, "three notifies, one wake");

        // Taken: the next frame wakes again.
        other.notify();
        assert_eq!(probe.next(SHORT), Some(Wake::FrameReady));
    }

    #[test]
    fn inputs_send_wake_messages() {
        let (preview, probe) = PreviewHandle::detached(empty_project());
        preview.snapshot_changed();
        preview.resize(640, 360);
        preview.set_visible(true);
        preview.request_redraw();
        assert_eq!(probe.next(SHORT), Some(Wake::SnapshotChanged));
        assert_eq!(
            probe.next(SHORT),
            Some(Wake::Resize {
                width: 640,
                height: 360
            })
        );
        assert_eq!(probe.next(SHORT), Some(Wake::SetVisible(true)));
        assert_eq!(probe.next(SHORT), Some(Wake::Redraw));
        assert_eq!(probe.next(SHORT), None);
        assert!(preview.gpu().is_none());
    }

    #[test]
    fn quality_view_and_skim_wake_the_render_thread() {
        use crate::render::PreviewZoom;
        let (preview, probe) = PreviewHandle::detached(snapshot(project_of(10)));
        preview.set_quality(PreviewQuality::Half);
        preview.set_view(PreviewView {
            zoom: PreviewZoom::Percent(1000),
            pan: (2.0, f32::NAN),
        });
        preview.playback().set_skim(Some(Time::from_seconds(3)));
        assert_eq!(
            probe.next(SHORT),
            Some(Wake::SetQuality(PreviewQuality::Half))
        );
        assert_eq!(
            probe.next(SHORT),
            Some(Wake::SetView(PreviewView {
                zoom: PreviewZoom::Percent(400),
                pan: (0.5, 0.0),
            })),
            "clamped"
        );
        assert_eq!(probe.next(SHORT), Some(Wake::Skim));
        assert_eq!(probe.next(SHORT), None, "a skim sends no tick request");
    }

    #[test]
    fn overlays_are_clamped_and_wake_the_render_thread() {
        use crate::render::overlay::Guide;
        let (preview, probe) = PreviewHandle::detached(empty_project());
        assert_eq!(
            *preview.layout(),
            PreviewLayout::default(),
            "nothing drawn yet"
        );
        let clip = app_core::ClipId::new();
        preview.set_overlay(PreviewOverlay {
            selected: vec![clip],
            guides: vec![Guide::Vertical(f32::NAN), Guide::Horizontal(540.0)],
            pixel_ratio: 100.0,
            ..PreviewOverlay::default()
        });
        assert_eq!(
            probe.next(SHORT),
            Some(Wake::SetOverlay(Box::new(PreviewOverlay {
                selected: vec![clip],
                guides: vec![Guide::Horizontal(540.0)],
                pixel_ratio: crate::render::overlay::MAX_PIXEL_RATIO,
                ..PreviewOverlay::default()
            }))),
            "clamped"
        );
    }

    /// The layout is published only when it changed (so at most once per composite: one offer
    /// per present), and again after playback even if it did not change.
    #[test]
    fn layouts_are_published_once_per_change() {
        let published = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = Arc::clone(&published);
        let current = Arc::new(ArcSwap::from_pointee(PreviewLayout::default()));
        let mut publisher = LayoutPublisher::new(
            Arc::clone(&current),
            Box::new(move |layout| sink.lock().expect("sink").push(layout)),
        );
        let count = || published.lock().expect("published").len();
        let fit = PreviewLayout {
            canvas: (1920, 1080),
            canvas_rect: [0.0, 0.0, 1280.0, 720.0],
            ..PreviewLayout::default()
        };
        let zoomed = PreviewLayout {
            canvas_rect: [-320.0, -180.0, 1920.0, 1080.0],
            ..fit.clone()
        };

        assert!(!publisher.differs(&PreviewLayout::default()));
        publisher.publish(PreviewLayout::default());
        assert_eq!(count(), 0, "equal to what the handle starts with");

        publisher.publish(fit.clone());
        publisher.publish(fit.clone());
        assert_eq!(count(), 1, "unchanged: published once");
        assert_eq!(*current.load_full(), fit);

        publisher.publish(zoomed.clone());
        assert_eq!(count(), 2);
        assert_eq!(*current.load_full(), zoomed);

        // Playback: the first paused layout is published although it did not change.
        publisher.forget();
        assert!(publisher.differs(&zoomed));
        publisher.publish(zoomed.clone());
        publisher.publish(zoomed);
        assert_eq!(count(), 3);
    }

    /// The render thread shows the skim time while paused and the playhead otherwise.
    #[test]
    fn the_paused_preview_shows_the_skim_time() {
        let mut project = Project::new("Test");
        let red = app_core::Rgba8::rgb(255, 0, 0);
        let blue = app_core::Rgba8::rgb(0, 0, 255);
        project.tracks[0].clips = vec![
            app_core::Clip::color("R", Time::ZERO, Time::from_seconds(1), red),
            app_core::Clip::color("B", Time::from_seconds(1), Time::from_seconds(1), blue),
        ];
        let preview = match PreviewHandle::spawn(PreviewSetup::new(snapshot(project))) {
            Ok(preview) => preview,
            Err(err) => {
                eprintln!("skipping GPU test: {err}");
                return;
            }
        };
        let centre = |preview: &PreviewHandle| {
            let frame = preview
                .render_frame(16, 9, Duration::from_secs(30))
                .expect("a frame");
            let at = ((4 * 16 + 8) * 4) as usize;
            [frame.rgba[at], frame.rgba[at + 1], frame.rgba[at + 2]]
        };
        assert_eq!(centre(&preview), [255, 0, 0]);
        preview
            .playback()
            .set_skim(Some(Time::from_seconds(1) + Time(1)));
        assert_eq!(centre(&preview), [0, 0, 255], "the skim time");
        assert_eq!(preview.playback().status().time, Time::ZERO);
        preview.playback().set_skim(None);
        assert_eq!(centre(&preview), [255, 0, 0], "the playhead again");
    }

    /// The real render thread handles wakes while it has no window to draw into: it stays
    /// responsive, presents nothing and shares its context.
    #[test]
    fn an_offscreen_preview_wakes_but_never_presents() {
        let preview = match PreviewHandle::spawn(PreviewSetup::new(empty_project())) {
            Ok(preview) => preview,
            Err(err) => {
                eprintln!("skipping GPU test: {err}");
                return;
            }
        };
        let gpu = preview.gpu().expect("shared context");
        assert_eq!(gpu.info().adapter, preview.gpu_info().adapter);
        preview.snapshot_changed();
        preview.seek(Time::from_seconds(1), SeekMode::Exact);
        preview.frame_ready_notifier().notify();
        preview.set_visible(true);
        preview.request_redraw();
        assert!(
            preview
                .render_frame(16, 9, Duration::from_secs(30))
                .is_some()
        );
        assert_eq!(preview.presented_frames(), 0);
    }

    #[test]
    fn device_loss_policy_retries_hardware_then_software_then_stops() {
        assert_eq!(after_device_loss(1), Some(AdapterMode::Auto));
        assert_eq!(after_device_loss(2), Some(AdapterMode::SoftwareOnly));
        assert_eq!(after_device_loss(3), None);
        assert_eq!(after_device_loss(u32::MAX), None);
    }

    /// Runs the recovery path on an offscreen preview: the context is recreated, the callback
    /// reports `DeviceLost`, and frames still render. Repeated losses end with an unavailable
    /// preview that answers frame requests with `None`.
    #[test]
    fn recovers_from_a_lost_device() {
        let (changed_tx, changed) = unbounded();
        let on_changed: GpuChanged = Box::new(move |info, available| {
            let _ = changed_tx.send((info, available));
        });
        let preview = match PreviewHandle::spawn(PreviewSetup {
            on_gpu_changed: on_changed,
            ..PreviewSetup::new(empty_project())
        }) {
            Ok(preview) => preview,
            Err(err) => {
                eprintln!("skipping GPU test: {err}");
                return;
            }
        };
        assert_ne!(
            preview.gpu_info().fallback,
            Some(FallbackReason::DeviceLost)
        );
        let first = preview.gpu().expect("shared context");

        preview.simulate_device_lost(0);
        let (info, available) = changed
            .recv_timeout(Duration::from_secs(30))
            .expect("gpu changed");
        assert!(available);
        assert_eq!(info.fallback, Some(FallbackReason::DeviceLost));
        assert_eq!(*preview.gpu_info(), info);
        assert!(preview.is_available());
        let second = preview.gpu().expect("recreated context");
        assert!(
            !Arc::ptr_eq(&first, &second),
            "a new context after the loss"
        );
        assert_eq!(second.fallback, Some(FallbackReason::DeviceLost));
        let frame = preview
            .render_frame(64, 36, Duration::from_secs(30))
            .expect("frame after recovery");
        assert_eq!(frame.rgba.len(), 64 * 36 * 4);

        // A stale message from the replaced context is ignored.
        preview.simulate_device_lost(0);
        assert!(
            preview
                .render_frame(8, 8, Duration::from_secs(30))
                .is_some()
        );
        assert!(changed.try_recv().is_err());

        // Second loss: software only (may be missing on this machine, which counts as a third
        // loss); then the preview gives up.
        preview.simulate_device_lost(1);
        let (_, available) = changed
            .recv_timeout(Duration::from_secs(30))
            .expect("gpu changed");
        if available {
            assert!(preview.gpu_info().software);
            preview.simulate_device_lost(2);
            let (_, available) = changed
                .recv_timeout(Duration::from_secs(30))
                .expect("gpu changed");
            assert!(!available);
        }
        assert!(!preview.is_available());
        assert!(preview.gpu().is_none());
        assert!(
            preview
                .render_frame(8, 8, Duration::from_secs(30))
                .is_none()
        );
    }

    /// The offscreen frame is the compositor's output at the playhead, letterboxed: a 16:9
    /// colour clip in a square frame, black bars above and below.
    #[test]
    fn offscreen_frames_show_the_timeline_at_the_playhead() {
        let mut project = project_of(2);
        project.tracks[0].clips[0].source = app_core::ClipSource::Color {
            color: app_core::Rgba8::rgb(200, 40, 10),
        };
        project.background = app_core::CanvasBackground::Color {
            color: app_core::Rgba8::rgb(0, 0, 255),
        };
        let preview = match PreviewHandle::spawn(PreviewSetup::new(snapshot(project))) {
            Ok(preview) => preview,
            Err(err) => {
                eprintln!("skipping GPU test: {err}");
                return;
            }
        };
        let pixel = |frame: &OffscreenFrame, x: u32, y: u32| {
            let i = ((y * frame.width + x) * 4) as usize;
            [
                frame.rgba[i],
                frame.rgba[i + 1],
                frame.rgba[i + 2],
                frame.rgba[i + 3],
            ]
        };
        let frame = preview
            .render_frame(64, 64, Duration::from_secs(30))
            .expect("frame");
        assert_eq!(pixel(&frame, 32, 32), [200, 40, 10, 255], "the clip");
        assert_eq!(pixel(&frame, 32, 2), [0, 0, 0, 255], "letterbox");
        // After the clip: the background.
        preview.seek(Time::from_seconds(2), SeekMode::Exact);
        let frame = preview
            .render_frame(64, 64, Duration::from_secs(30))
            .expect("frame");
        assert_eq!(pixel(&frame, 32, 32), [0, 0, 255, 255], "the background");
    }

    #[test]
    fn renders_frames_on_request() {
        let preview = match PreviewHandle::spawn(PreviewSetup::new(empty_project())) {
            Ok(preview) => preview,
            Err(err) => {
                eprintln!("skipping GPU test: {err}");
                return;
            }
        };
        let frame = preview
            .render_frame(320, 180, Duration::from_secs(30))
            .expect("frame");
        assert_eq!((frame.width, frame.height), (320, 180));
        assert_eq!(frame.rgba.len(), 320 * 180 * 4);
    }

    /// Playback with the preview hidden (offscreen): preroll ends, the wall clock runs, ticks
    /// flow at most at 60 Hz, the end pauses on the last frame and that tick arrives.
    #[test]
    fn hidden_playback_ticks_and_pauses_on_the_last_frame() {
        let (tick_tx, ticks) = unbounded();
        let project = snapshot(project_of(1));
        let preview = match PreviewHandle::spawn(PreviewSetup {
            on_tick: Box::new(move |status| {
                let _ = tick_tx.send((Instant::now(), status));
            }),
            ..PreviewSetup::new(project)
        }) {
            Ok(preview) => preview,
            Err(err) => {
                eprintln!("skipping GPU test: {err}");
                return;
            }
        };
        let start = Instant::now();
        preview.playback().toggle();
        let mut seen = Vec::new();
        let last = loop {
            let (at, status) = ticks.recv_timeout(Duration::from_secs(10)).expect("a tick");
            seen.push((at, status));
            if status.state == PlayState::Paused && seen.len() > 1 {
                break status;
            }
        };
        let frame = Time(app_core::FLICKS_PER_SECOND / 30);
        assert_eq!(last.time, Time::from_seconds(1) - frame, "the last frame");
        assert_eq!(last.rate, 0);
        assert!(seen.iter().any(|(_, s)| s.state == PlayState::Playing));
        let elapsed = start.elapsed();
        assert!(elapsed >= Duration::from_millis(900), "{elapsed:?}");
        // At most 60 Hz on average (plus the ticks of the state changes).
        let span = seen.last().unwrap().0 - seen[0].0;
        let limit = (span.as_secs_f64() * 60.0).ceil() as usize + 3;
        assert!(seen.len() <= limit, "{} ticks in {span:?}", seen.len());
        // macOS CI runs on a shared paravirtual VM where 16 ms waits stretch (17 ticks in 1 s
        // on the first run, ADR-0010); the lower bound there only proves that ticks flow. The
        // tick rate on a real Mac is a manual check of task 0430.
        let min_ticks = if cfg!(target_os = "macos") { 8 } else { 20 };
        assert!(seen.len() >= min_ticks, "{} ticks in {span:?}", seen.len());
        let times: Vec<_> = seen.iter().map(|(_, s)| s.time).collect();
        assert!(times.windows(2).all(|w| w[0] <= w[1]), "{times:?}");
        // Paused: no more ticks.
        assert!(ticks.recv_timeout(Duration::from_millis(200)).is_err());
    }

    const VSYNC_60: Duration = Duration::from_micros(16_667);

    /// Presents once `interval` after `*now`, returning a finished window's report.
    fn present(
        stats: &mut PresentStats,
        now: &mut Instant,
        interval: Duration,
    ) -> Option<PresentReport> {
        *now += interval;
        stats.record(*now)
    }

    /// Presents at `interval` until a window is reported.
    fn present_until_report(
        stats: &mut PresentStats,
        now: &mut Instant,
        interval: Duration,
    ) -> PresentReport {
        loop {
            if let Some(report) = present(stats, now, interval) {
                return report;
            }
        }
    }

    #[test]
    fn steady_60_hz_has_no_long_gaps() {
        let mut stats = PresentStats::new();
        let mut now = Instant::now();
        assert_eq!(
            stats.record(now),
            None,
            "the first present only starts the window"
        );

        let report = present_until_report(&mut stats, &mut now, VSYNC_60);
        assert_eq!(report.frames, 300);
        assert!(report.window >= PRESENT_STATS_WINDOW);
        assert!((report.avg_fps - 60.0).abs() < 0.01, "{report:?}");
        assert_eq!(report.max_gap, VSYNC_60);
        assert_eq!(report.p99_gap, VSYNC_60);
        assert_eq!(report.long_gaps, 0);
    }

    #[test]
    fn one_hitch_counts_as_a_long_gap() {
        let mut stats = PresentStats::new();
        let mut now = Instant::now();
        stats.record(now);
        for _ in 0..100 {
            assert_eq!(present(&mut stats, &mut now, VSYNC_60), None);
        }
        assert_eq!(
            present(&mut stats, &mut now, Duration::from_millis(50)),
            None
        );

        let report = present_until_report(&mut stats, &mut now, VSYNC_60);
        assert_eq!(report.long_gaps, 1);
        assert_eq!(report.max_gap, Duration::from_millis(50));
        assert_eq!(
            report.p99_gap, VSYNC_60,
            "a single hitch is above the 99th percentile"
        );
        assert!(report.avg_fps < 60.0 && report.avg_fps > 59.0, "{report:?}");
    }

    #[test]
    fn windows_are_continuous() {
        let mut stats = PresentStats::new();
        let mut now = Instant::now();
        stats.record(now);
        let first = present_until_report(&mut stats, &mut now, VSYNC_60);
        // The present that closed the first window starts the second one.
        let second = present_until_report(&mut stats, &mut now, VSYNC_60);
        assert_eq!(first.frames, second.frames);
        assert_eq!(second.long_gaps, 0);
    }

    #[test]
    fn reset_drops_the_window_and_the_pause() {
        let mut stats = PresentStats::new();
        let mut now = Instant::now();
        stats.record(now);
        for _ in 0..200 {
            present(&mut stats, &mut now, VSYNC_60);
        }

        // Hidden for 2 s, then shown again.
        stats.reset();
        now += Duration::from_secs(2);
        assert_eq!(
            stats.record(now),
            None,
            "the first present after a reset starts a window"
        );

        let report = present_until_report(&mut stats, &mut now, VSYNC_60);
        assert_eq!(report.frames, 300, "frames before the reset are dropped");
        assert_eq!(report.max_gap, VSYNC_60, "the pause is not a gap");
        assert_eq!(report.long_gaps, 0);
    }

    #[test]
    fn step_times_are_reported_per_window() {
        let mut stats = PresentStats::new();
        let mut now = Instant::now();
        stats.record(now);
        for n in 1..=100 {
            stats.step(Step::Plan, Duration::from_micros(n * 10));
        }
        stats.step(Step::Convert, Duration::from_micros(1234));
        let report = present_until_report(&mut stats, &mut now, VSYNC_60);
        let plan = report.steps[Step::Plan as usize];
        assert_eq!((plan.p50, plan.p95), (500, 950));
        assert_eq!(plan.to_string(), "0.50/0.95");
        let convert = report.steps[Step::Convert as usize];
        assert_eq!((convert.p50, convert.p95), (1234, 1234), "one sample");
        let none = report.steps[Step::Present as usize];
        assert_eq!(none, Percentiles::default());

        let next = present_until_report(&mut stats, &mut now, VSYNC_60);
        assert_eq!(next.steps, [Percentiles::default(); STEPS], "a new window");
        let capacity = stats.steps[0].capacity();
        for _ in 0..2 * PRESENT_STATS_CAPACITY {
            stats.step(Step::Plan, Duration::ZERO);
        }
        assert_eq!(stats.steps[0].capacity(), capacity, "no reallocation");
    }

    #[test]
    fn a_full_buffer_reports_early() {
        let mut stats = PresentStats::new();
        let capacity = stats.intervals.capacity();
        let mut now = Instant::now();
        stats.record(now);
        let report = present_until_report(&mut stats, &mut now, Duration::from_millis(1));
        assert_eq!(report.frames, PRESENT_STATS_CAPACITY);
        assert!(report.window < PRESENT_STATS_WINDOW);
        assert!((report.avg_fps - 1000.0).abs() < 0.01, "{report:?}");
        assert_eq!(stats.intervals.capacity(), capacity, "no reallocation");
    }
}
