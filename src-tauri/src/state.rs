//! Application state shared by commands, the media protocol and the preview.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use app_core::command::{
    ApplyClipAttributes, Batch, ClipAttributes, ClipboardContent, Command, CommandError,
    DeleteClips, HistoryLabel, PasteClips,
};
use app_core::footage_rate::{FirstFootage, FootageRates, match_first_footage};
use app_core::serialization::CURRENT_SCHEMA_VERSION;
use app_core::{
    ClipId, Document, FrameRate, HistoryPosition, MAX_IPC_FLICKS, Project, ProjectId, Time,
};
use arc_swap::ArcSwap;
use engine::budget::{BudgetInputs, budgets};
use engine::media::mattes::MatteStore;
use engine::playback::{Playback, ShuttleKey};
use engine::transport::SeekMode;
use tauri::AppHandle;
use tauri_specta::Event;

use crate::autosave::{AutosaveHandle, Msg};
use crate::cutout::Cutouts;
use crate::derived::{self, Derived, OpenMedia, RenderGpu, ShownTimeline};
use crate::export::{EncoderProbe, ExportSlot, ExportedCover, ExportedFiles};
use crate::fonts::Fonts;
use crate::ipc::IpcError;
use crate::ipc::events::{FrameRateNotice, PlaybackTick, PreviewLayout, ProjectChanged};
use crate::ipc::types::ProjectState;
use crate::ipc::types::{JobId, MediaStatus, PlaybackTarget};
use crate::jobs::{HoldReason, JobManager, OpenTimeline};
use crate::media_status::{self, MediaStatuses, StatusKey, StatusUpdate};
use crate::preferences::{Preferences, Startup};
use crate::preview::Preview;
use crate::previews::{self, Previews};
use crate::recent::{RecentEntry, RecentStore};
use crate::recovery::{RecoveryStore, Restored};
use crate::sound_jobs::SoundJob;

#[derive(Debug)]
pub struct AppState {
    session: Mutex<Session>,
    /// Latest project snapshot, shared with the engine (the preview thread). Lock-free reads;
    /// engine threads never take the document lock (ADR-0004 §2).
    snapshot: Arc<ArcSwap<Project>>,
    /// Serializes saves, so two saves never write the same file at once or mark clean out of order.
    save_lock: tauri::async_runtime::Mutex<()>,
    /// Set once in `setup` ([`AppState::with_preview`]); `None` without a GPU and in tests.
    pub preview: Option<Preview>,
    /// This process's recovery directory and session id.
    recovery: RecoveryStore,
    /// Set in `setup` once the autosave thread runs; tests run without it.
    autosave: OnceLock<AutosaveHandle>,
    /// Background work (import, previews, the encoder probe, export).
    pub jobs: Arc<JobManager>,
    /// Posters, filmstrips and waveforms for the media panel (`media://`).
    pub previews: Arc<Previews>,
    /// Proxies for the preview (design `performance.md` §4); set in `setup` when there is a
    /// preview, `None` in tests.
    pub derived: Option<Arc<Derived>>,
    preferences: PreferencesState,
    /// Recent projects for the home screen (design `home-screen.md` §4).
    recent: RecentStore,
    /// Serializes every read-modify-write of the recent list.
    recent_lock: tauri::async_runtime::Mutex<()>,
    /// The running media check, cancelled when another project replaces the open one.
    media_check: Mutex<Option<JobId>>,
    /// The session's export encoder probe (export.md §4.4).
    pub encoder_probe: Arc<EncoderProbe>,
    /// The running export (one at a time, export.md §5.1).
    pub exports: Arc<ExportSlot>,
    /// The files this session's exports produced (`reveal_exported_file`, `open_exported_file`).
    pub exported_files: Arc<ExportedFiles>,
    /// The font library of the preview and every export (ADR-0009 §4).
    pub fonts: Fonts,
    /// The installed effect packages (ADR-0008, design `effects.md` §3.1): immutable per session,
    /// shared by `list_effects`, the `media://effect` route and, from task 0540, the render plan.
    pub effects: Arc<app_core::effects::EffectCatalog>,
    /// The open project's parsed LUTs (task 0540 §B), shared with the preview and exports.
    /// Filled when a project opens and on `import_lut` / `relink_lut`.
    pub luts: engine::render::LutStore,
    /// The mattes of the cutouts (ADR-0018), shared with the preview, exports and the render cache.
    /// [`Derived`] attaches its files.
    pub mattes: MatteStore,
    /// The cutout job and what the UI knows about the cutouts; `None` without a video cache.
    pub cutouts: Option<Arc<Cutouts>>,
    /// The user's `adjust` presets (`presets.json`, task 0540 §F).
    pub presets: crate::presets::PresetStore,
    /// The running transcription (one at a time, design `captions.md` §4.1).
    pub transcription: Arc<crate::captions::TranscriptionSlot>,
    /// The silence analysis: the running one and the last result (design `speech-tools.md` §6.1).
    pub silence: crate::silence::SilenceState,
    /// The running beat detection (design `beats.md` §6).
    pub beats: Arc<crate::beats::BeatSlot>,
    /// The running sync by audio (design `audio-sync.md` §5).
    pub audio_sync: Arc<crate::audio_sync::SyncSlot>,
    /// The running face blur (one at a time, design `face-tracking.md` §5.6).
    pub face_blur: Arc<crate::face_blur::FaceBlurSlot>,
    /// The running object tracking (one at a time, design `region-tracking.md` §4.2).
    pub object_tracking: Arc<crate::object_tracking::TrackingSlot>,
    /// The running object removal (one at a time, design `object-removal.md` §5).
    pub object_removal: Arc<crate::object_removal::RemovalSlot>,
    /// The running upscale (one at a time, design `video-upscaling.md` §5.2).
    pub upscale: Arc<crate::upscale::UpscaleSlot>,
    /// The search by content: its job, indexes and text model (design `content-search.md`).
    pub content_search: Arc<crate::content_search::ContentSearch>,
    /// The running scene detection, stabilisation and reframe (design `motion-analysis.md` §8).
    pub motion: crate::motion_analysis::MotionSlots,
    /// The running cover search and the last one's pictures (design `auto-enhance-cover.md` §3).
    pub cover_suggestions: Arc<crate::cover_suggestion::CoverSuggestions>,
    /// The highlight search: the running job and the last analysis (design `auto-highlights-edit.md`).
    pub highlights: crate::highlights::HighlightState,
    /// The auto edit: the running analysis and the last one.
    pub auto_edit: crate::auto_edit::AutoEditState,
    /// What both found in the media of this project.
    pub moments: Arc<crate::moments::MomentCache>,
    /// The Voiceover panel's recorder (design `audio-basics.md` §5.5).
    pub recorder: crate::recorder::RecorderSlot,
    /// The running `measureLoudness` job (design `audio-polish.md` §5.2.3).
    pub loudness: crate::loudness::LoudnessSlot,
    /// The running normalising or noise job (design `pro-audio.md` §5).
    pub sound_jobs: Arc<crate::jobs::JobSlot>,
    /// The running archive job (design `versions-archive.md` §4).
    pub archive: Arc<crate::jobs::JobSlot>,
}

/// The preferences in effect and where they live (design `preferences.md` §4).
#[derive(Debug)]
pub struct PreferencesState {
    current: RwLock<Preferences>,
    /// `preferences.json` in the app config directory.
    path: PathBuf,
    /// The app's cache directory, used when `cacheDir` is not set.
    app_cache_dir: PathBuf,
    /// The effective cache root (`.../cutframe-cache`).
    cache_root: RwLock<PathBuf>,
    /// The file came from another schema version: the next write keeps it as a backup.
    backup_of_version: Mutex<Option<u32>>,
    /// Serializes writes of the file and changes of the cache root.
    write_lock: tauri::async_runtime::Mutex<()>,
}

impl PreferencesState {
    pub fn new(startup: Startup, path: PathBuf, app_cache_dir: PathBuf) -> Self {
        let cache_root = startup.preferences.cache_root(&app_cache_dir);
        Self {
            current: RwLock::new(startup.preferences),
            path,
            app_cache_dir,
            cache_root: RwLock::new(cache_root),
            backup_of_version: Mutex::new(startup.backup_of_version),
            write_lock: tauri::async_runtime::Mutex::new(()),
        }
    }

    pub fn get(&self) -> Preferences {
        self.current
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn app_cache_dir(&self) -> &Path {
        &self.app_cache_dir
    }

    pub fn cache_root(&self) -> PathBuf {
        self.cache_root
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Hold this while writing the file or using the cache root.
    pub fn write_lock(&self) -> &tauri::async_runtime::Mutex<()> {
        &self.write_lock
    }

    /// The backup to make on the next write (see [`crate::preferences::write`]).
    pub fn backup_of_version(&self) -> Option<u32> {
        *self
            .backup_of_version
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Records that `preferences` were written and the cache root exists. Returns the previous
    /// preferences.
    pub fn replace(&self, preferences: Preferences, cache_root: PathBuf) -> Preferences {
        *self
            .backup_of_version
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        *self
            .cache_root
            .write()
            .unwrap_or_else(PoisonError::into_inner) = cache_root;
        std::mem::replace(
            &mut *self.current.write().unwrap_or_else(PoisonError::into_inner),
            preferences,
        )
    }
}

/// What a save writes, taken under the lock and written without it.
#[derive(Debug, Clone)]
pub struct SaveSnapshot {
    /// The committed state: an open gesture's base, never its live value (ADR-0006 §3). Always
    /// the whole project, also while a compound clip is open.
    pub project: Arc<Project>,
    /// History position of `project`; the document is clean again only while it stays there.
    position: HistoryPosition,
    /// Which document the snapshot came from; a save that finishes after new/open marks nothing.
    generation: u64,
    pub file_path: Option<PathBuf>,
    /// Schema version the open file was loaded from.
    pub source_version: u32,
    /// Unsaved changes at the time of the snapshot.
    pub dirty: bool,
}

impl SaveSnapshot {
    /// The schema version to back up before writing `path`: only when overwriting the file that
    /// was loaded from an older version (ADR-0002 §4).
    pub fn backup_of_version(&self, path: &Path) -> Option<u32> {
        (self.source_version < CURRENT_SCHEMA_VERSION && self.file_path.as_deref() == Some(path))
            .then_some(self.source_version)
    }

    /// Identifies the saved state: equal keys mean equal content (generation, history position).
    pub fn key(&self) -> (u64, HistoryPosition) {
        (self.generation, self.position)
    }
}

impl AppState {
    pub fn new(
        project: Project,
        recovery: RecoveryStore,
        jobs: impl Into<Arc<JobManager>>,
        previews: Arc<Previews>,
    ) -> Self {
        let luts = engine::render::LutStore::default();
        let session = Session::new(project, luts.clone());
        let snapshot = Arc::new(ArcSwap::new(session.document.snapshot()));
        Self {
            session: Mutex::new(session),
            snapshot,
            save_lock: tauri::async_runtime::Mutex::new(()),
            preview: None,
            recovery,
            autosave: OnceLock::new(),
            jobs: jobs.into(),
            previews,
            derived: None,
            preferences: PreferencesState::new(
                Startup {
                    preferences: Preferences::default(),
                    backup_of_version: None,
                },
                PathBuf::new(),
                PathBuf::new(),
            ),
            recent: RecentStore::new(Path::new("")),
            recent_lock: tauri::async_runtime::Mutex::new(()),
            media_check: Mutex::new(None),
            encoder_probe: Arc::default(),
            exports: Arc::default(),
            exported_files: Arc::default(),
            fonts: Fonts::default(),
            effects: Arc::new(app_core::effects::EffectCatalog::default()),
            luts,
            mattes: MatteStore::default(),
            cutouts: None,
            presets: crate::presets::PresetStore::new(PathBuf::new()),
            transcription: Arc::default(),
            silence: crate::silence::SilenceState::default(),
            beats: Arc::default(),
            audio_sync: Arc::default(),
            face_blur: Arc::default(),
            object_tracking: Arc::default(),
            object_removal: Arc::default(),
            upscale: Arc::default(),
            content_search: Arc::default(),
            motion: crate::motion_analysis::MotionSlots::default(),
            highlights: crate::highlights::HighlightState::default(),
            auto_edit: crate::auto_edit::AutoEditState::default(),
            moments: Arc::default(),
            recorder: crate::recorder::RecorderSlot::default(),
            cover_suggestions: Arc::default(),
            loudness: crate::loudness::LoudnessSlot::default(),
            sound_jobs: Arc::default(),
            archive: Arc::default(),
        }
    }

    /// Uses `fonts` (started in `setup`) instead of the empty library.
    pub fn with_fonts(mut self, fonts: Fonts) -> Self {
        self.fonts = fonts;
        self
    }

    /// Uses the catalogue read from the bundled `effects/` folder in `setup`.
    pub fn with_effects(mut self, effects: Arc<app_core::effects::EffectCatalog>) -> Self {
        self.lock().catalog = Arc::clone(&effects);
        self.effects = effects;
        self
    }

    /// Keeps the user presets in `path` (`presets.json` in the app config folder).
    pub fn with_presets(mut self, path: PathBuf) -> Self {
        self.presets = crate::presets::PresetStore::new(path);
        self
    }

    /// Replaces the LUT store's contents (a project opened, restored or created; task 0540 §B)
    /// and redraws the preview.
    pub fn set_luts(&self, luts: Vec<(app_core::LutId, Arc<app_core::lut::CubeLut>)>) {
        crate::luts::replace(&self.luts, luts);
        self.redraw_preview();
    }

    /// Adds or replaces one parsed LUT (import, relink) and redraws the preview.
    pub fn insert_lut(&self, id: app_core::LutId, lut: Arc<app_core::lut::CubeLut>) {
        self.luts.insert(id, lut);
        self.redraw_preview();
    }

    /// Asks the preview to draw again although the project did not change (a new font library
    /// generation, a LUT). Does nothing without a preview.
    pub fn redraw_preview(&self) {
        if let Some(derived) = &self.derived {
            derived.timeline_changed();
        }
        if let Some(preview) = &self.preview {
            preview.redraw();
        }
    }

    /// Attaches the preview, which must have been created with [`AppState::shared_snapshot`].
    pub fn with_preview(mut self, preview: Option<Preview>) -> Self {
        self.preview = preview;
        self
    }

    pub fn with_derived(mut self, derived: Option<Arc<Derived>>) -> Self {
        self.derived = derived;
        self
    }

    pub fn with_cutouts(mut self, cutouts: Option<Arc<Cutouts>>) -> Self {
        self.cutouts = cutouts;
        self
    }

    /// The snapshot the engine reads; [`AppState::publish`] stores every new project into it.
    pub fn shared_snapshot(&self) -> Arc<ArcSwap<Project>> {
        Arc::clone(&self.snapshot)
    }

    /// Keeps the recent list in `store` instead of the working directory.
    pub fn with_recent(mut self, store: RecentStore) -> Self {
        self.recent = store;
        self
    }

    pub fn recent(&self) -> &RecentStore {
        &self.recent
    }

    /// Hold this while using [`AppState::recent`].
    pub fn recent_lock(&self) -> &tauri::async_runtime::Mutex<()> {
        &self.recent_lock
    }

    /// Records an open or save of `path` in the recent list. A failure is only logged: it never
    /// fails the open or save.
    pub async fn record_recent(&self, entry: RecentEntry) {
        let _recording = self.recent_lock.lock().await;
        let store = self.recent.clone();
        let recorded = tauri::async_runtime::spawn_blocking(move || store.record(entry)).await;
        match recorded {
            Ok(Ok(())) => {}
            Ok(Err(err)) => tracing::warn!(%err, "cannot record the recent project"),
            Err(err) => tracing::warn!(%err, "cannot record the recent project"),
        }
    }

    /// Keeps the home-screen cover of a finished export (task 0650, export-extended.md §4.4):
    /// writes `covers/<id>.jpg` and sets `customCover` on the recent entry of the project's
    /// file. For a project without a file (also if it got one meanwhile: then its current file)
    /// the id waits on the session until the first save records the entry, as long as the
    /// session still holds the same project. Failures are only logged. Blocking: call it off the
    /// main thread and outside async code (the export thread does).
    pub fn record_export_cover(&self, cover: ExportedCover) {
        let _recording = self.recent_lock.blocking_lock();
        let id = match self.recent.write_custom_cover(&cover.jpeg) {
            Ok(id) => id,
            Err(err) => {
                tracing::warn!(%err, "cannot keep the export cover");
                return;
            }
        };
        let file = match cover.project_file {
            Some(file) => file,
            None => {
                let mut session = self.lock();
                if session.document.project().id != cover.project {
                    tracing::debug!("the exported project is no longer open; cover dropped");
                    return;
                }
                match session.file_path.clone() {
                    Some(file) => file,
                    None => {
                        session.cover_override = Some(id);
                        return;
                    }
                }
            }
        };
        match self.recent.set_custom_cover(&file.to_string_lossy(), &id) {
            Ok(true) => tracing::debug!(cover = %id, "export cover recorded"),
            Ok(false) => tracing::debug!("the exported project has no recent entry"),
            Err(err) => tracing::warn!(%err, "cannot record the export cover"),
        }
    }

    /// The export cover waiting for the first save of `project` (see
    /// [`AppState::record_export_cover`]); taken, so it is written once.
    pub fn take_cover_override(&self, project: ProjectId) -> Option<String> {
        let mut session = self.lock();
        if session.document.project().id != project {
            return None;
        }
        session.cover_override.take()
    }

    /// The open project's file, if it has one.
    pub fn open_file(&self) -> Option<PathBuf> {
        self.lock().file_path.clone()
    }

    /// Uses the preferences read at startup instead of the defaults.
    pub fn with_preferences(mut self, preferences: PreferencesState) -> Self {
        self.preferences = preferences;
        self
    }

    pub fn preferences(&self) -> &PreferencesState {
        &self.preferences
    }

    /// Tells the autosave thread the new interval (`None` = off, which also deletes the own
    /// autosave).
    pub fn set_autosave_interval(&self, interval: Option<Duration>) {
        self.notify_autosave(Msg::SetInterval(interval));
    }

    /// Starts the background preview job for `ids` (after an import), or for every asset of the
    /// open project (`None`, after open), and lets automatic proxies run for them.
    pub fn prefetch_previews(&self, ids: Option<Vec<app_core::MediaId>>) {
        previews::start_prefetch(&self.jobs, Arc::clone(&self.previews), ids);
        if let Some(derived) = &self.derived {
            derived.media_arrived();
        }
    }

    /// Starts the background media check (`checkingMedia`) for the open project, cancelling one
    /// still running for a project opened before.
    pub fn check_media(&self) {
        let id = media_status::start_check(&self.jobs);
        let previous = self
            .media_check
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(id);
        if let Some(previous) = previous {
            self.jobs.cancel(previous);
        }
    }

    /// Records media statuses (design §6.6). Bumps the revision and emits `projectChanged` only
    /// when one changed.
    pub fn set_media_status(
        &self,
        app: &AppHandle,
        updates: Vec<StatusUpdate>,
    ) -> Result<(), IpcError> {
        let state = {
            let mut session = self.lock();
            if !session.set_media_status(updates) {
                return Ok(());
            }
            session.state()
        };
        // Media that is offline or changed has no proxy.
        if let Some(derived) = &self.derived {
            derived.queue_sync();
        }
        if let Some(cutouts) = &self.cutouts {
            cutouts.queue_update();
        }
        ProjectChanged(state).emit(app)?;
        Ok(())
    }

    /// A decoder or preview generator found `asset`'s file gone: it is `offline` from now on.
    pub fn report_missing(&self, app: &AppHandle, asset: &app_core::MediaAsset) {
        let update = (StatusKey::of(asset), MediaStatus::Offline);
        if let Err(err) = self.set_media_status(app, vec![update]) {
            tracing::warn!(%err, "failed to emit project-changed for offline media");
        }
    }

    pub fn recovery(&self) -> &RecoveryStore {
        &self.recovery
    }

    /// Connects the autosave thread. Only the first call has an effect.
    pub fn set_autosave(&self, handle: AutosaveHandle) {
        let _ = self.autosave.set(handle);
    }

    /// Clean exit: lets the autosave thread delete this session's recovery files (waits ≤ 2 s).
    pub fn shutdown_autosave(&self) {
        if let Some(autosave) = self.autosave.get() {
            autosave.shutdown();
        }
    }

    fn notify_autosave(&self, msg: Msg) {
        if let Some(autosave) = self.autosave.get() {
            autosave.send(msg);
        }
    }

    /// Unsaved changes in the open project.
    pub fn is_dirty(&self) -> bool {
        self.lock().dirty()
    }

    /// Hold this while saving (see [`AppState::save_snapshot`] and [`AppState::mark_saved`]).
    pub fn save_lock(&self) -> &tauri::async_runtime::Mutex<()> {
        &self.save_lock
    }

    /// The state to save. Cheap: clones an `Arc`.
    pub fn save_snapshot(&self) -> SaveSnapshot {
        self.lock().save_snapshot()
    }

    /// Records that `saved` was written to `path`, and notifies the UI (`filePath` and `dirty`
    /// change). Edits made during the write keep the project dirty.
    pub fn mark_saved(
        &self,
        app: &AppHandle,
        saved: &SaveSnapshot,
        path: PathBuf,
    ) -> Result<(), IpcError> {
        let state = {
            let mut session = self.lock();
            if !session.mark_saved(saved, path) {
                return Ok(());
            }
            session.state()
        };
        // The user's file has it now. If edits came in during the write, the next tick rewrites.
        self.notify_autosave(Msg::Discard);
        ProjectChanged(state).emit(app)?;
        Ok(())
    }

    pub fn project_state(&self) -> ProjectState {
        self.lock().state()
    }

    /// The open timeline, as the UI and the preview show it: while a compound clip is open, a
    /// project with that compound's tracks (design `compound-group-speed-curves.md` §4.2). Never
    /// save, export or measure this one: that is [`AppState::root_snapshot`]. The media, LUTs and
    /// settings are the same in both.
    pub fn snapshot(&self) -> Arc<Project> {
        self.snapshot.load_full()
    }

    /// The whole project, whatever compound clip is open.
    pub fn root_snapshot(&self) -> Arc<Project> {
        self.lock().document.root_snapshot()
    }

    /// The whole project and the statuses of its media, read together.
    pub fn open_media(&self) -> OpenMedia {
        let session = self.lock();
        OpenMedia {
            project: session.document.root_snapshot(),
            statuses: session.media_status.clone(),
        }
    }

    /// What the preview shows and draws with, read together with its revision.
    pub fn shown_timeline(&self) -> ShownTimeline {
        let (project, revision) = {
            let session = self.lock();
            // The published `Arc`: the preview compares it by identity.
            (self.snapshot.load_full(), session.revision)
        };
        let gpu = self.preview.as_ref().and_then(|preview| {
            let device = preview.gpu_info().device_type;
            let inputs = BudgetInputs {
                device,
                vram: None,
                ram_total: None,
            };
            Some(RenderGpu {
                context: preview.gpu()?,
                heavy_threshold: budgets(&inputs).heavy_threshold,
            })
        });
        ShownTimeline {
            project,
            revision,
            luts: self.luts.clone(),
            mattes: self.mattes.clone(),
            fonts: self.fonts.handle.clone(),
            catalog: Arc::clone(&self.effects),
            gpu,
        }
    }

    /// The playhead of the timeline; 0 without a preview or while a media item plays on its own.
    pub fn playhead(&self) -> Time {
        self.playback()
            .map(|playback| playback.status())
            .ok()
            .filter(|status| status.target == engine::playback::PlaybackTarget::Timeline)
            .map_or(Time::ZERO, |status| status.time)
    }

    /// The whole project together with the revision it has (both read under the session lock, so
    /// they belong together).
    pub fn root_at_revision(&self) -> (Arc<Project>, u64) {
        let session = self.lock();
        (session.document.root_snapshot(), session.revision)
    }

    /// Starts measuring the loudness of the whole project (`measure_loudness`).
    pub fn measure_loudness(&self) -> JobId {
        let (project, revision) = self.root_at_revision();
        self.loudness.start(&self.jobs, project, revision)
    }

    /// Starts bringing the whole project to `target` LUFS (`normalize_loudness`).
    pub fn normalize_loudness(&self, target: f32) -> Result<JobId, IpcError> {
        let timeline = OpenTimeline {
            project: self.root_at_revision().0,
            path: Vec::new(),
        };
        self.start_sound_job(timeline, SoundJob::NormalizeTimeline { target })
    }

    /// Starts a job on clips of the open timeline (`normalize_clips`, `reduce_noise`).
    pub fn start_clip_sound_job(&self, job: SoundJob) -> Result<JobId, IpcError> {
        self.start_sound_job(self.open_timeline(), job)
    }

    fn start_sound_job(&self, timeline: OpenTimeline, job: SoundJob) -> Result<JobId, IpcError> {
        crate::sound_jobs::start(&self.sound_jobs, &self.jobs, timeline, job)
    }

    /// The open timeline and where it is, for a job that edits its clips when it finishes.
    pub fn open_timeline(&self) -> OpenTimeline {
        let session = self.lock();
        OpenTimeline {
            project: session.document.snapshot(),
            path: session.document.open_path().to_vec(),
        }
    }

    /// The committed state of the open timeline: an open gesture's base, never its live value
    /// (ADR-0006 §3).
    pub fn committed(&self) -> Arc<Project> {
        self.lock().document.committed()
    }

    /// Runs `edit` on the document, publishes the new snapshot and notifies the UI.
    ///
    /// `edit` returns `Ok(None)` when nothing changed (e.g. undo with an empty history); then the
    /// revision stays the same and no event is emitted.
    pub fn edit<T>(
        &self,
        app: &AppHandle,
        edit: impl FnOnce(&mut Document) -> Result<Option<T>, CommandError>,
    ) -> Result<Option<T>, IpcError> {
        self.edit_session(app, |session| session.edit(edit).map_err(IpcError::from))
    }

    /// Copies `clips` and their linked members to the clip clipboard (design §6.3). Not an edit:
    /// no history entry, no event.
    pub fn copy_clips(&self, clips: &[ClipId]) -> Result<(), IpcError> {
        self.lock().copy(clips)
    }

    /// Copies `clips` to the clipboard and deletes them, as one history entry (`cutClips`).
    pub fn cut_clips(&self, app: &AppHandle, clips: Vec<ClipId>) -> Result<(), IpcError> {
        self.edit_session(app, |session| session.cut(clips))?;
        Ok(())
    }

    /// Pastes the clipboard at `at` (`pasteClips`) and returns the new clips' ids.
    pub fn paste_clips(&self, app: &AppHandle, at: Time) -> Result<Vec<ClipId>, IpcError> {
        Ok(self
            .edit_session(app, |session| session.paste(at))?
            .unwrap_or_default())
    }

    /// Remembers `clip`'s attributes for `pasteClipAttributes` (F2.96). Not an edit.
    pub fn copy_clip_attributes(&self, clip: ClipId) -> Result<(), IpcError> {
        self.lock().copy_attributes(clip)
    }

    /// Applies the attribute clipboard to `clips` as one history entry (`pasteClipAttributes`).
    pub fn paste_clip_attributes(
        &self,
        app: &AppHandle,
        clips: Vec<ClipId>,
    ) -> Result<(), IpcError> {
        self.edit_session(app, |session| session.paste_attributes(clips))?;
        Ok(())
    }

    /// Runs `edit` on the session; publishes and notifies like [`AppState::edit`].
    fn edit_session<T>(
        &self,
        app: &AppHandle,
        edit: impl FnOnce(&mut Session) -> Result<Option<T>, IpcError>,
    ) -> Result<Option<T>, IpcError> {
        self.apply(edit)?
            .map(|applied| applied.emit(app))
            .transpose()
    }

    /// Runs the edit `build` makes for an edit that puts media on the timeline. While the user has
    /// not chosen a frame rate, the first footage on the empty timeline sets the project's, in the
    /// same undo step (design `project-lifecycle.md` §12). Returns what `build` gave and the rate set.
    ///
    /// `build` gets the open timeline and may run twice, the second time with the new rate: it rounds
    /// to the frames of the project it is given. It runs under the session lock.
    pub fn edit_adding<T>(
        &self,
        app: &AppHandle,
        build: impl Fn(&Project) -> Result<(Box<dyn Command>, T), IpcError>,
    ) -> Result<(T, Option<FrameRate>), IpcError> {
        self.apply_adding(build)?.emit(app)
    }

    /// [`AppState::edit_adding`] without the events.
    fn apply_adding<T>(
        &self,
        build: impl Fn(&Project) -> Result<(Box<dyn Command>, T), IpcError>,
    ) -> Result<Applied<(T, Option<FrameRate>)>, IpcError> {
        let mut session = self.lock();
        let before = Before::of(&session);
        let FirstFootage {
            command,
            value,
            matched,
        } = session.first_footage(build)?;
        session.edit(|doc| doc.execute(command).map(Some))?;
        Ok(self.finish_edit(&mut session, before, matched.is_some(), (value, matched)))
    }

    /// The user chose the project's frame rate although it did not change (`set_project_format` with
    /// the current `fps`): footage no longer sets it.
    pub fn keep_frame_rate(&self) {
        self.lock().rate_open = false;
    }

    /// Runs `edit` and publishes the result: everything of [`AppState::edit_session`] but the
    /// events. When undo or redo opens another compound (or leaves one), playback pauses and the
    /// playhead stays where it is, within the new timeline.
    fn apply<T>(
        &self,
        edit: impl FnOnce(&mut Session) -> Result<Option<T>, IpcError>,
    ) -> Result<Option<Applied<T>>, IpcError> {
        let mut session = self.lock();
        let before = Before::of(&session);
        let Some(result) = edit(&mut session)? else {
            return Ok(None);
        };
        Ok(Some(self.finish_edit(&mut session, before, false, result)))
    }

    /// Publishes the edited document. `matched`: the edit set the frame rate to that of the first
    /// footage.
    fn finish_edit<T>(
        &self,
        session: &mut Session,
        before: Before,
        matched: bool,
        result: T,
    ) -> Applied<T> {
        if session.document.open_path() == before.path {
            self.publish(&session.document);
        } else {
            self.publish_elsewhere(&session.document, |playhead| playhead);
        }
        Applied {
            result,
            notice: session.frame_rate_notice(before.frame_rate, matched),
            state: session.state(),
        }
    }

    /// Opens the compound clip at `path` for editing inside it (clip ids from the main timeline
    /// inwards; empty = back to the main timeline) and notifies the UI. Not an edit: no history
    /// entry, and the project stays as clean as it was. Pauses and moves the playhead to the
    /// moment on screen in the other timeline. Nothing happens when `path` is open already.
    pub fn open_compound(&self, app: &AppHandle, path: Vec<ClipId>) -> Result<(), IpcError> {
        if let Some(state) = self.open_path(path)? {
            ProjectChanged(state).emit(app)?;
        }
        Ok(())
    }

    /// [`AppState::open_compound`] without the event.
    fn open_path(&self, path: Vec<ClipId>) -> Result<Option<ProjectState>, IpcError> {
        let mut session = self.lock();
        let from = session.document.open_path().to_vec();
        if !session.document.set_open_path(path)? {
            return Ok(None);
        }
        session.revision += 1;
        let document = &session.document;
        // Opening is about the timeline: a media item played on its own ends.
        if let Ok(playback) = self.playback() {
            let _ = playback.set_target(engine::playback::PlaybackTarget::Timeline);
        }
        self.publish_elsewhere(document, |playhead| {
            document
                .root()
                .playhead_between(&from, document.open_path(), playhead)
        });
        Ok(Some(session.state()))
    }

    /// [`AppState::publish`] when another timeline was opened: pauses, and moves the playhead of
    /// the old one to `playhead` of it (clamped to the new one). The preview wakes only then, so
    /// it never shows the new timeline at the old time.
    fn publish_elsewhere(&self, document: &Document, playhead: impl FnOnce(Time) -> Time) {
        self.note_activity();
        // While a media item plays on its own, the timeline's playhead waits (and is clamped).
        let playback = self.playback().ok().filter(|playback| {
            playback.status().target == engine::playback::PlaybackTarget::Timeline
        });
        let time = playback.map(|playback| {
            playback.pause();
            playback.set_skim(None);
            playback.status().time
        });
        self.store_snapshot(document);
        if let (Some(playback), Some(time)) = (playback, time) {
            playback.seek(playhead(time), SeekMode::Exact);
        }
        if let Some(preview) = &self.preview {
            preview.snapshot_changed();
        }
    }

    /// Replaces the open document with `project` (new or opened project) and notifies the UI.
    /// The history starts empty, the project is clean, and the revision keeps counting up.
    /// `rate_open`: nobody has chosen the frame rate, so the first footage may set it
    /// ([`AppState::edit_adding`]); only for a new project.
    pub fn replace_project(
        &self,
        app: &AppHandle,
        project: Project,
        file_path: Option<PathBuf>,
        source_version: u32,
        rate_open: bool,
    ) -> Result<(), IpcError> {
        let state = self.publish_replaced(|session| {
            session.replace_new(project, file_path, source_version, rate_open);
        });
        self.notify_autosave(Msg::Discard);
        ProjectChanged(state).emit(app)?;
        Ok(())
    }

    /// Replaces the document with `replace` and publishes it, on its main timeline, paused at 0.
    fn publish_replaced(&self, replace: impl FnOnce(&mut Session)) -> ProjectState {
        let state = {
            let mut session = self.lock();
            replace(&mut session);
            self.publish(&session.document);
            session.state()
        };
        self.silence.clear(&self.jobs);
        self.highlights.clear(&self.jobs);
        self.auto_edit.clear(&self.jobs);
        self.moments.clear();
        self.sound_jobs.cancel(&self.jobs);
        if let Some(cutouts) = &self.cutouts {
            cutouts.cancel();
        }
        self.reset_transport();
        state
    }

    /// Replaces the open document with the recovery entry `old` and notifies the UI. Like
    /// [`AppState::replace_project`], but the project stays dirty until it is saved, and the
    /// autosave thread takes the entry over (writes it as this session's, deletes `old`).
    pub fn replace_restored(
        &self,
        app: &AppHandle,
        restored: Restored,
        old: uuid::Uuid,
    ) -> Result<(), IpcError> {
        let state = self.publish_replaced(|session| {
            session.replace_restored(
                restored.project,
                restored.file_path,
                restored.source_version,
            );
        });
        self.notify_autosave(Msg::Adopt { old });
        ProjectChanged(state).emit(app)?;
        Ok(())
    }

    /// Hands the document's current state to the engine: stores the snapshot, then wakes the
    /// preview thread (render on change). Never blocks.
    fn publish(&self, document: &Document) {
        self.note_activity();
        self.store_snapshot(document);
        if let Some(preview) = &self.preview {
            preview.snapshot_changed();
        }
    }

    /// Publishes the snapshot; the render cache follows, and proxies when its media files are others (import, remove,
    /// relink, their undo, another project).
    fn store_snapshot(&self, document: &Document) {
        let previous = self.snapshot.swap(document.snapshot());
        if let Some(derived) = &self.derived {
            if derived::media_differs(&previous, document.project()) {
                derived.queue_sync();
            }
            derived.timeline_changed();
        }
        if let Some(cutouts) = &self.cutouts {
            cutouts.queue_update();
        }
    }

    /// The user edits or moves through the timeline: proxies and rendered previews wait for 1 s
    /// (design `performance.md` §3.2).
    fn note_activity(&self) {
        self.jobs.hold(HoldReason::Activity, true);
    }

    /// Moves the playhead (the `seek` command). Returns the new seek generation. `time` outside
    /// ±2^53 flicks is `invalidEdit`; no preview engine is `unavailable`.
    pub fn seek(&self, time: Time, mode: SeekMode) -> Result<u32, IpcError> {
        check_ipc_time(time, "seek")?;
        self.note_activity();
        Ok(self.playback()?.seek(time, mode))
    }

    /// The transport of the preview engine; `unavailable` without one.
    fn playback(&self) -> Result<&std::sync::Arc<Playback>, IpcError> {
        match &self.preview {
            Some(preview) if preview.is_available() => Ok(preview.playback()),
            _ => Err(IpcError::Unavailable("no preview engine".into())),
        }
    }

    /// Play at 1x or pause (`toggle_playback`).
    pub fn toggle_playback(&self) -> Result<(), IpcError> {
        self.playback()?.toggle();
        Ok(())
    }

    pub fn pause_playback(&self) -> Result<(), IpcError> {
        self.playback()?.pause();
        Ok(())
    }

    /// J/K/L (`shuttle`).
    pub fn shuttle(&self, key: ShuttleKey) -> Result<(), IpcError> {
        self.playback()?.shuttle(key);
        Ok(())
    }

    /// Pause and move whole frames (`step_frames`). Returns the new seek generation.
    pub fn step_frames(&self, frames: i32) -> Result<u32, IpcError> {
        self.note_activity();
        Ok(self.playback()?.step(frames))
    }

    /// Loop on or off (`set_loop`); without a preview engine nothing happens.
    pub fn set_loop(&self, on: bool) {
        if let Ok(playback) = self.playback() {
            playback.set_loop(on);
        }
    }

    /// Skim (`set_skim`): while paused the preview shows `time` instead of the playhead; `None`
    /// shows the playhead again. `time` outside ±2^53 flicks is `invalidEdit`; without a preview
    /// engine nothing happens.
    pub fn set_skim(&self, time: Option<Time>) -> Result<(), IpcError> {
        if let Some(time) = time {
            check_ipc_time(time, "skim")?;
            self.note_activity();
        }
        if let Ok(playback) = self.playback() {
            playback.set_skim(time);
        }
        Ok(())
    }

    /// What the preview plays (`set_playback_target`). Returns the new seek generation. Media
    /// that is not in the project is `invalidEdit`; no preview engine is `unavailable`.
    pub fn set_playback_target(&self, target: PlaybackTarget) -> Result<u32, IpcError> {
        self.playback()?
            .set_target(target.into())
            .map_err(|err| IpcError::InvalidEdit(err.to_string()))
    }

    /// The transport now (`get_playback`).
    pub fn playback_tick(&self) -> PlaybackTick {
        self.playback()
            .map_or(PlaybackTick::IDLE, |playback| playback.status().into())
    }

    /// The last layout of the paused frame on screen (`get_preview_layout`); empty without a
    /// preview engine.
    pub fn preview_layout(&self) -> PreviewLayout {
        self.preview
            .as_ref()
            .map_or_else(PreviewLayout::default, |preview| {
                PreviewLayout::from(&*preview.layout())
            })
    }

    /// A new, opened or restored project: pause, playhead 0, a new seek generation.
    fn reset_transport(&self) {
        if let Ok(playback) = self.playback() {
            playback.reset();
        }
    }

    /// A state without a window, preview or files.
    #[cfg(test)]
    pub fn for_tests(project: Project) -> Self {
        Self::new(
            project,
            RecoveryStore::new(PathBuf::new(), uuid::Uuid::now_v7()),
            JobManager::for_tests(),
            Arc::new(Previews::new(None)),
        )
    }

    #[cfg(test)]
    pub fn test_edit(&self, edit: impl FnOnce(&mut Document) -> Result<Option<()>, CommandError>) {
        self.apply(|session| session.edit(edit).map_err(IpcError::from))
            .expect("edit");
    }

    /// [`AppState::test_edit`] that gives the state the UI would get (for measurements).
    #[cfg(test)]
    pub fn test_edit_state(
        &self,
        edit: impl FnOnce(&mut Document) -> Result<Option<()>, CommandError>,
    ) -> ProjectState {
        self.apply(|session| session.edit(edit).map_err(IpcError::from))
            .expect("edit")
            .expect("the edit changes something")
            .state
    }

    /// [`AppState::edit_adding`] without a window.
    #[cfg(test)]
    pub fn test_adding<T>(
        &self,
        build: impl Fn(&Project) -> Result<(Box<dyn Command>, T), IpcError>,
    ) -> (T, Option<FrameRate>) {
        self.apply_adding(build).expect("edit").result
    }

    /// [`AppState::open_compound`] without a window.
    #[cfg(test)]
    pub fn test_open(&self, path: Vec<ClipId>) -> Result<Option<ProjectState>, IpcError> {
        self.open_path(path)
    }

    #[cfg(test)]
    pub fn test_replace(&self, project: Project, file_path: Option<PathBuf>, source_version: u32) {
        self.publish_replaced(|session| session.replace(project, file_path, source_version));
    }

    #[cfg(test)]
    pub fn test_replace_restored(
        &self,
        project: Project,
        file_path: Option<PathBuf>,
        source_version: u32,
    ) {
        self.publish_replaced(|session| {
            session.replace_restored(project, file_path, source_version);
        });
    }

    #[cfg(test)]
    pub fn test_mark_saved(&self, saved: &SaveSnapshot, path: PathBuf) {
        assert!(self.lock().mark_saved(saved, path));
    }

    fn lock(&self) -> MutexGuard<'_, Session> {
        // A panic while holding the lock leaves a consistent document: commands mutate a draft
        // and swap it in only on success.
        self.session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// What [`AppState::finish_edit`] compares with.
struct Before {
    path: Vec<ClipId>,
    frame_rate: FrameRate,
}

impl Before {
    fn of(session: &Session) -> Self {
        Self {
            path: session.document.open_path().to_vec(),
            frame_rate: session.document.root().settings.frame_rate,
        }
    }
}

/// A published edit and what the UI has to hear about it.
#[derive(Debug)]
struct Applied<T> {
    result: T,
    state: ProjectState,
    notice: Option<FrameRateNotice>,
}

impl<T> Applied<T> {
    /// Call outside the lock. Events may arrive out of order; the UI orders them by revision.
    fn emit(self, app: &AppHandle) -> Result<T, IpcError> {
        ProjectChanged(self.state).emit(app)?;
        if let Some(notice) = self.notice {
            notice.emit(app)?;
        }
        Ok(self.result)
    }
}

/// The open document and the session-wide revision. They share one lock, so every
/// [`ProjectState`] carries the revision of exactly the state it was built from.
#[derive(Debug)]
struct Session {
    document: Document,
    /// Increases on every change and is monotonic for the whole app session (ADR-0003 §6): it
    /// is never reset when the document is replaced, so the UI's "keep the highest revision" rule
    /// keeps working across new/open project.
    revision: u64,
    /// The file the project was opened from or last saved to.
    file_path: Option<PathBuf>,
    /// History position at the last save or open: the project is clean while it stays there.
    /// `None` for a restored autosave until its first save: no undo or redo makes it clean.
    saved_at: Option<HistoryPosition>,
    /// `schemaVersion` the open file was loaded from; current after the first save.
    source_version: u32,
    /// Increases when the document is replaced. History positions of different documents are
    /// not comparable.
    generation: u64,
    /// Whether each media file is reachable (design §6.6). Not part of the document.
    media_status: MediaStatuses,
    /// Copied clips (design §6.3). Media ids belong to a project, so replacing the document
    /// clears it.
    clipboard: Option<ClipboardContent>,
    /// The id of an export cover (`covers/<id>.jpg`) made while the project had no file; the
    /// first save sets it as the recent entry's `customCover` (task 0650).
    cover_override: Option<String>,
    /// Copied clip attributes (F2.96). Cleared with the document like the clip clipboard.
    attributes: Option<ClipAttributes>,
    /// The installed packages, for the view's `missing` flags.
    catalog: Arc<app_core::effects::EffectCatalog>,
    /// The parsed LUTs, for `LutView.missing` (shared with `AppState::luts`).
    luts: engine::render::LutStore,
    /// Nobody has chosen the project's frame rate yet, so the first footage may set it (design
    /// `project-lifecycle.md` §12.3). Once `false` it stays so until another project.
    rate_open: bool,
    /// Footage rates that did not suit the project at some time: the user knows of them.
    known_rates: Vec<FrameRate>,
}

/// `time` within ±2^53 flicks (ADR-0003 §3), else `invalidEdit` naming `what`.
fn check_ipc_time(time: Time, what: &str) -> Result<(), IpcError> {
    if time.flicks().unsigned_abs() > MAX_IPC_FLICKS.unsigned_abs() {
        return Err(IpcError::InvalidEdit(format!(
            "{what} time {} is outside ±2^53 flicks",
            time.flicks()
        )));
    }
    Ok(())
}

/// The footage rates on the timeline that do not suit the project, longest first.
fn unsuited_rates(root: &Project) -> Vec<FrameRate> {
    FootageRates::of(root).unsuited(root.settings.frame_rate)
}

impl Session {
    fn new(project: Project, luts: engine::render::LutStore) -> Self {
        let document = Document::new(project);
        Self {
            rate_open: true,
            known_rates: unsuited_rates(document.root()),
            saved_at: Some(document.position()),
            document,
            revision: 0,
            file_path: None,
            source_version: CURRENT_SCHEMA_VERSION,
            generation: 0,
            media_status: MediaStatuses::default(),
            clipboard: None,
            cover_override: None,
            attributes: None,
            catalog: Arc::default(),
            luts,
        }
    }

    fn state(&self) -> ProjectState {
        ProjectState::new(
            &self.document,
            self.revision,
            self.file_path.as_deref(),
            self.dirty(),
            &self.media_status,
            &self.catalog,
            &self.luts,
        )
    }

    /// The edit `build` makes for the open timeline, matching the frame rate while nobody has chosen
    /// it. With a compound open the main timeline is not empty, so there is nothing to match.
    fn first_footage<T>(
        &self,
        build: impl Fn(&Project) -> Result<(Box<dyn Command>, T), IpcError>,
    ) -> Result<FirstFootage<T>, IpcError> {
        if self.rate_open && self.document.open_path().is_empty() {
            return match_first_footage(self.document.root(), build);
        }
        let (command, value) = build(self.document.project())?;
        Ok(FirstFootage {
            command,
            value,
            matched: None,
        })
    }

    /// What to tell the user about frame rates after an edit in a project that had `before`, once per
    /// footage rate. `matched`: the edit took the rate of the first footage.
    fn frame_rate_notice(&mut self, before: FrameRate, matched: bool) -> Option<FrameRateNotice> {
        let root = self.document.root();
        let (project, project_rate) = (root.id, root.settings.frame_rate);
        let changed = project_rate != before;
        if changed {
            self.rate_open = false;
        }
        if self.document.has_gesture() {
            return None;
        }
        let mut new = unsuited_rates(root);
        new.retain(|rate| !self.known_rates.contains(rate));
        self.known_rates.extend(&new);
        if changed && !matched {
            // The user has just decided (or undid it).
            return None;
        }
        let footage_rate = new.first().copied();
        if footage_rate.is_some() {
            self.rate_open = false;
        }
        (matched || footage_rate.is_some()).then_some(FrameRateNotice {
            project,
            project_rate,
            matched,
            footage_rate,
        })
    }

    /// Bumps the revision if a status changed.
    fn set_media_status(&mut self, updates: Vec<StatusUpdate>) -> bool {
        let changed = self.media_status.apply(updates);
        if changed {
            self.revision += 1;
        }
        changed
    }

    fn dirty(&self) -> bool {
        self.saved_at != Some(self.document.position()) || self.document.has_gesture()
    }

    fn save_snapshot(&self) -> SaveSnapshot {
        // With an open gesture, `root_committed()` is its base and `position()` still the base's
        // position (gesture updates record nothing), so the pair always matches.
        SaveSnapshot {
            project: self.document.root_committed(),
            position: self.document.position(),
            generation: self.generation,
            file_path: self.file_path.clone(),
            source_version: self.source_version,
            dirty: self.dirty(),
        }
    }

    /// Returns `false` (and changes nothing) if the document was replaced since `saved` was taken.
    fn mark_saved(&mut self, saved: &SaveSnapshot, path: PathBuf) -> bool {
        if saved.generation != self.generation {
            return false;
        }
        self.saved_at = Some(saved.position);
        self.file_path = Some(path);
        self.source_version = CURRENT_SCHEMA_VERSION;
        self.revision += 1;
        true
    }

    /// Runs `edit`; bumps the revision only if it reports a change.
    fn edit<T>(
        &mut self,
        edit: impl FnOnce(&mut Document) -> Result<Option<T>, CommandError>,
    ) -> Result<Option<T>, CommandError> {
        let result = edit(&mut self.document)?;
        if result.is_some() {
            self.revision += 1;
        }
        Ok(result)
    }

    fn copy(&mut self, clips: &[ClipId]) -> Result<(), IpcError> {
        self.clipboard = Some(ClipboardContent::copy(self.document.project(), clips)?);
        Ok(())
    }

    /// Copy, then a delete labelled `cutClips`; the clipboard changes only if the delete works.
    fn cut(&mut self, clips: Vec<ClipId>) -> Result<Option<()>, IpcError> {
        let content = ClipboardContent::copy(self.document.project(), &clips)?;
        self.edit(|doc| doc.execute(Box::new(DeleteClips::cut(clips))).map(Some))?;
        self.clipboard = Some(content);
        Ok(Some(()))
    }

    fn paste(&mut self, at: Time) -> Result<Option<Vec<ClipId>>, IpcError> {
        let content = self
            .clipboard
            .clone()
            .ok_or_else(|| IpcError::InvalidEdit("the clipboard is empty".into()))?;
        let command = PasteClips::new(content, at);
        let ids = command.clip_ids().to_vec();
        self.edit(|doc| doc.execute(Box::new(command)).map(Some))?;
        Ok(Some(ids))
    }

    /// Remembers `clip`'s attributes (F2.96). Not an edit.
    fn copy_attributes(&mut self, clip: ClipId) -> Result<(), IpcError> {
        let clip = self
            .document
            .project()
            .clip(clip)
            .map(|(_, clip)| clip)
            .ok_or_else(|| IpcError::InvalidEdit(format!("clip {clip:?} does not exist")))?;
        self.attributes = Some(ClipAttributes::of(clip));
        Ok(())
    }

    /// Applies the attribute clipboard to `clips` as one history entry.
    fn paste_attributes(&mut self, clips: Vec<ClipId>) -> Result<Option<()>, IpcError> {
        let attributes = self
            .attributes
            .clone()
            .ok_or_else(|| IpcError::InvalidEdit("the attribute clipboard is empty".into()))?;
        if clips.is_empty() {
            return Err(IpcError::InvalidEdit("no clips to paste onto".into()));
        }
        let commands: Vec<Box<dyn Command>> = clips
            .into_iter()
            .map(|clip| {
                Box::new(ApplyClipAttributes::new(clip, attributes.clone())) as Box<dyn Command>
            })
            .collect();
        self.edit(|doc| {
            doc.execute(Box::new(Batch::new(
                HistoryLabel::PasteAttributes,
                commands,
            )))
            .map(Some)
        })?;
        Ok(Some(()))
    }

    fn replace(&mut self, project: Project, file_path: Option<PathBuf>, source_version: u32) {
        self.document = Document::new(project);
        self.rate_open = false;
        self.known_rates = unsuited_rates(self.document.root());
        self.saved_at = Some(self.document.position());
        self.file_path = file_path;
        self.source_version = source_version;
        self.generation += 1;
        self.revision += 1;
        // Until the check of the new project says otherwise, its media counts as online.
        self.media_status.clear();
        self.clipboard = None;
        self.cover_override = None;
        self.attributes = None;
    }

    /// [`Session::replace`], with the frame rate left to the first footage when `rate_open`.
    fn replace_new(
        &mut self,
        project: Project,
        file_path: Option<PathBuf>,
        source_version: u32,
        rate_open: bool,
    ) {
        self.replace(project, file_path, source_version);
        self.rate_open = rate_open;
    }

    /// [`Session::replace`] for a restored autosave: dirty until the first explicit save.
    fn replace_restored(
        &mut self,
        project: Project,
        file_path: Option<PathBuf>,
        source_version: u32,
    ) {
        self.replace(project, file_path, source_version);
        self.saved_at = None;
    }
}

#[cfg(test)]
mod frame_rate_tests;

#[cfg(test)]
mod tests {
    use app_core::command::{AddTrack, HistoryLabel, RemoveTrack, RenameProject};
    use app_core::{TrackId, TrackKind};
    use engine::preview::{PreviewHandle, Wake, WakeProbe};

    use super::*;

    fn rename(session: &mut Session, name: &str) {
        session
            .edit(|doc| doc.execute(Box::new(RenameProject::new(name))).map(Some))
            .expect("rename");
    }

    fn app_state() -> AppState {
        AppState::for_tests(Project::new("Test"))
    }

    #[test]
    fn an_edit_holds_background_work_and_a_no_op_does_not() {
        let state = app_state();
        state.test_edit(|_| Ok(None));
        assert!(!state.jobs.is_held());
        state.test_edit(|doc| doc.execute(Box::new(RenameProject::new("New"))).map(Some));
        assert!(state.jobs.is_held());
    }

    #[test]
    fn an_export_cover_goes_to_the_recent_entry_or_waits_for_the_first_save() {
        let dir = tempfile::tempdir().unwrap();
        let store = RecentStore::new(dir.path());
        let state = app_state().with_recent(store.clone());
        let project = state.snapshot();
        let cover = |file: Option<PathBuf>| ExportedCover {
            project: project.id,
            project_file: file,
            jpeg: b"jpeg".to_vec(),
        };

        // A saved project: straight to its entry.
        let saved = dir.path().join("Saved.cutframe");
        store
            .record(RecentEntry::new(&project, &saved))
            .expect("record");
        state.record_export_cover(cover(Some(saved.clone())));
        let entries: Vec<RecentEntry> = store.list().into_iter().map(|l| l.entry).collect();
        let id = entries[0].custom_cover.clone().expect("a custom cover");
        assert!(store.covers_dir().join(format!("{id}.jpg")).is_file());
        assert_eq!(state.take_cover_override(project.id), None, "nothing waits");

        // An unsaved project: the id waits on the session for this project only.
        state.record_export_cover(cover(None));
        assert_eq!(state.take_cover_override(ProjectId::new()), None);
        let waiting = state.take_cover_override(project.id).expect("waits");
        assert_ne!(waiting, id, "a fresh id per export");
        assert_eq!(state.take_cover_override(project.id), None, "taken once");

        // Replacing the document drops a waiting cover.
        state.record_export_cover(cover(None));
        state.test_replace(Project::clone(&project), None, CURRENT_SCHEMA_VERSION);
        assert_eq!(state.take_cover_override(project.id), None);

        // The project got a file during the export: its entry gets the cover.
        let later = dir.path().join("Later.cutframe");
        store
            .record(RecentEntry::new(&project, &later))
            .expect("record");
        state.test_replace(
            Project::clone(&project),
            Some(later.clone()),
            CURRENT_SCHEMA_VERSION,
        );
        state.record_export_cover(cover(None));
        let entries: Vec<RecentEntry> = store.list().into_iter().map(|l| l.entry).collect();
        assert!(entries[0].custom_cover.is_some(), "{entries:?}");
        assert_eq!(state.take_cover_override(project.id), None);

        // Another project is open now: the cover is not kept for it.
        state.test_replace(Project::new("Other"), None, CURRENT_SCHEMA_VERSION);
        state.record_export_cover(cover(None));
        let other = state.snapshot().id;
        assert_eq!(state.take_cover_override(other), None);
    }

    #[test]
    fn replacing_preferences_clears_the_pending_backup() {
        let app_cache = std::env::temp_dir();
        let prefs = PreferencesState::new(
            Startup {
                preferences: Preferences::default(),
                backup_of_version: Some(7),
            },
            PathBuf::from("preferences.json"),
            app_cache.clone(),
        );
        assert_eq!(
            prefs.cache_root(),
            Preferences::default().cache_root(&app_cache)
        );
        assert_eq!(prefs.backup_of_version(), Some(7));
        let next = Preferences {
            autosave_interval: None,
            ..Preferences::default()
        };
        let previous = prefs.replace(next.clone(), PathBuf::from("/c/cutframe-cache"));
        assert_eq!(previous, Preferences::default());
        assert_eq!(prefs.get(), next);
        assert_eq!(prefs.cache_root(), PathBuf::from("/c/cutframe-cache"));
        assert_eq!(prefs.backup_of_version(), None);
    }

    #[test]
    fn media_status_bumps_the_revision_and_is_cleared_by_replace() {
        use app_core::media::samples;
        let mut project = Project::new("Test");
        project.media.push(samples::video(1));
        let asset = project.media[0].clone();
        let mut session = Session::new(project.clone(), Default::default());
        let offline = || vec![(StatusKey::of(&asset), MediaStatus::Offline)];

        assert_eq!(session.state().project.media[0].status, MediaStatus::Online);
        assert!(session.set_media_status(offline()));
        assert_eq!(session.state().revision, 1);
        assert_eq!(
            session.state().project.media[0].status,
            MediaStatus::Offline
        );
        assert!(!session.dirty(), "status is not an edit");
        assert!(!session.set_media_status(offline()), "no change");
        assert_eq!(session.state().revision, 1);

        session.replace(project, None, CURRENT_SCHEMA_VERSION);
        assert_eq!(session.state().project.media[0].status, MediaStatus::Online);
    }

    #[test]
    fn revision_increases_only_when_something_changed() {
        let mut session = Session::new(Project::new("Test"), Default::default());
        assert_eq!(session.state().revision, 0);

        rename(&mut session, "A");
        assert_eq!(session.state().revision, 1);

        // Nothing to redo: no change, no new revision.
        let redone = session.edit(|doc| Ok(doc.redo().then_some(()))).unwrap();
        assert_eq!(redone, None);
        assert_eq!(session.state().revision, 1);

        // A rejected edit leaves the revision alone.
        let failed = session.edit(|doc| {
            doc.execute(Box::new(RemoveTrack::new(TrackId::new())))
                .map(Some)
        });
        assert!(failed.is_err());
        assert_eq!(session.state().revision, 1);

        session.edit(|doc| Ok(doc.undo().then_some(()))).unwrap();
        assert_eq!(session.state().revision, 2);
    }

    #[test]
    fn every_gesture_step_bumps_the_revision() {
        let mut session = Session::new(Project::new("Test"), Default::default());
        for (i, name) in ["A", "AB", "ABC"].into_iter().enumerate() {
            session
                .edit(|doc| {
                    doc.gesture_update(Box::new(RenameProject::new(name)))
                        .map(Some)
                })
                .unwrap();
            assert_eq!(session.state().revision, i as u64 + 1);
            assert_eq!(
                session.state().project.name,
                name,
                "live state is published"
            );
        }

        let cancelled = session.edit(|doc| Ok(doc.gesture_cancel().then_some(())));
        assert_eq!(cancelled.unwrap(), Some(()));
        assert_eq!(session.state().revision, 4);
        assert_eq!(session.state().project.name, "Test");

        // Nothing left to cancel: no change, no new revision.
        let cancelled = session.edit(|doc| Ok(doc.gesture_cancel().then_some(())));
        assert_eq!(cancelled.unwrap(), None);
        assert_eq!(session.state().revision, 4);
    }

    #[test]
    fn replacing_the_document_never_lowers_the_revision() {
        let mut session = Session::new(Project::new("First"), Default::default());
        let mut emitted = vec![session.state().revision];
        for name in ["A", "B", "C"] {
            rename(&mut session, name);
            emitted.push(session.state().revision);
        }
        session
            .edit(|doc| Ok(doc.undo().then_some(())))
            .unwrap()
            .expect("undo");
        emitted.push(session.state().revision);
        let highest = *emitted.iter().max().unwrap();

        assert!(session.state().dirty);

        session.replace(
            Project::new("Second"),
            Some(PathBuf::from("/projects/second.cutframe")),
            CURRENT_SCHEMA_VERSION,
        );
        let state = session.state();
        assert!(state.revision > highest, "{} <= {highest}", state.revision);
        assert_eq!(state.project.name, "Second");
        assert!(!state.history.can_undo && !state.history.can_redo);
        assert!(!state.dirty, "a just-opened project is clean");
        assert!(state.file_path.is_some());

        // Edits on the new document keep counting from there.
        session
            .edit(|doc| {
                doc.execute(Box::new(AddTrack::new(TrackKind::Video, None)))
                    .map(Some)
            })
            .unwrap();
        assert_eq!(session.state().revision, state.revision + 1);
    }

    fn jump(session: &mut Session, index: usize) -> Option<()> {
        session
            .edit(|doc| Ok(doc.jump_to(index)?.then_some(())))
            .expect("jump")
    }

    #[test]
    fn a_history_jump_is_one_revision_and_keeps_dirty_tracking() {
        let mut session = Session::new(Project::new("Test"), Default::default());
        for name in ["A", "B", "C"] {
            rename(&mut session, name);
        }
        save(&mut session, "/p/a.cutframe");
        let before = session.state().revision;

        // Three undo steps, one change.
        assert_eq!(jump(&mut session, 0), Some(()));
        let state = session.state();
        assert_eq!(state.revision, before + 1);
        assert_eq!(state.project.name, "Test");
        assert_eq!(state.history.current, 0);
        assert_eq!(
            state
                .history
                .entries
                .iter()
                .map(|e| e.label)
                .collect::<Vec<_>>(),
            [HistoryLabel::RenameProject; 3]
        );
        assert!(state.dirty);

        // Already there: no change, no revision.
        assert_eq!(jump(&mut session, 0), None);
        assert_eq!(session.state().revision, before + 1);

        // Back to the saved point is clean again.
        assert_eq!(jump(&mut session, 3), Some(()));
        let state = session.state();
        assert_eq!(state.revision, before + 2);
        assert_eq!((state.history.current, state.dirty), (3, false));

        // Out of range: rejected, nothing changes.
        assert_eq!(
            session.edit(|doc| Ok(doc.jump_to(4)?.then_some(()))),
            Err(CommandError::HistoryOutOfRange { index: 4, len: 3 })
        );
        assert_eq!(session.state().revision, before + 2);
    }

    fn save(session: &mut Session, path: &str) -> SaveSnapshot {
        let saved = session.save_snapshot();
        assert!(session.mark_saved(&saved, PathBuf::from(path)));
        saved
    }

    #[test]
    fn a_new_session_is_clean_and_has_no_file() {
        let session = Session::new(Project::new("Test"), Default::default());
        let state = session.state();
        assert!(!state.dirty);
        assert_eq!(state.file_path, None);
    }

    #[test]
    fn saving_marks_clean_and_undo_back_to_the_save_is_clean() {
        let mut session = Session::new(Project::new("Test"), Default::default());
        rename(&mut session, "A");
        assert!(session.state().dirty);

        let before = session.state().revision;
        save(&mut session, "/p/a.cutframe");
        let state = session.state();
        assert!(!state.dirty);
        assert!(state.revision > before, "save emits a new state");
        assert_eq!(state.file_path.as_deref(), Some("/p/a.cutframe"));

        rename(&mut session, "B");
        assert!(session.state().dirty);
        session.edit(|doc| Ok(doc.undo().then_some(()))).unwrap();
        assert!(!session.state().dirty, "back at the saved point");
        session.edit(|doc| Ok(doc.undo().then_some(()))).unwrap();
        assert!(session.state().dirty, "before the saved point");
    }

    #[test]
    fn an_edit_during_the_write_keeps_the_project_dirty() {
        let mut session = Session::new(Project::new("Test"), Default::default());
        rename(&mut session, "Saved");
        let saved = session.save_snapshot();
        rename(&mut session, "Edited while writing");
        assert!(session.mark_saved(&saved, PathBuf::from("/p/a.cutframe")));
        assert!(session.state().dirty);
        assert_eq!(saved.project.name, "Saved");

        session.edit(|doc| Ok(doc.undo().then_some(()))).unwrap();
        assert!(!session.state().dirty, "the written state is clean");
    }

    #[test]
    fn saving_during_a_gesture_writes_the_base_and_stays_dirty() {
        let mut session = Session::new(Project::new("Base"), Default::default());
        session
            .edit(|doc| {
                doc.gesture_update(Box::new(RenameProject::new("Live")))
                    .map(Some)
            })
            .unwrap();
        let saved = save(&mut session, "/p/a.cutframe");
        assert_eq!(saved.project.name, "Base");
        assert!(session.state().dirty, "the open gesture is unsaved");

        session
            .edit(|doc| Ok(doc.gesture_cancel().then_some(())))
            .unwrap();
        assert!(!session.state().dirty, "cancel returns to the saved base");
    }

    #[test]
    fn a_save_that_finishes_after_a_replace_marks_nothing() {
        let mut session = Session::new(Project::new("First"), Default::default());
        let saved = session.save_snapshot();
        session.replace(Project::new("Second"), None, CURRENT_SCHEMA_VERSION);
        rename(&mut session, "Edited");
        let revision = session.state().revision;

        assert!(!session.mark_saved(&saved, PathBuf::from("/p/first.cutframe")));
        let state = session.state();
        assert!(state.dirty);
        assert_eq!(state.file_path, None);
        assert_eq!(state.revision, revision);
    }

    #[test]
    fn a_restored_session_is_dirty_until_saved() {
        let mut session = Session::new(Project::new("Test"), Default::default());
        let original = PathBuf::from("/p/original.cutframe");
        session.replace_restored(Project::new("Restored"), Some(original.clone()), 0);
        let state = session.state();
        assert!(state.dirty);
        assert!(!state.history.can_undo && !state.history.can_redo);
        assert_eq!(state.file_path.as_deref(), Some("/p/original.cutframe"));
        assert_eq!(
            session.save_snapshot().backup_of_version(&original),
            Some(0),
            "the first save still backs up the older file"
        );

        rename(&mut session, "A");
        session.edit(|doc| Ok(doc.undo().then_some(()))).unwrap();
        assert!(session.state().dirty, "undo does not make it clean");
        session.edit(|doc| Ok(doc.redo().then_some(()))).unwrap();
        assert!(session.state().dirty, "redo does not make it clean");
        session.edit(|doc| Ok(doc.undo().then_some(()))).unwrap();

        save(&mut session, "/p/original.cutframe");
        assert!(!session.state().dirty);
        rename(&mut session, "B");
        session.edit(|doc| Ok(doc.undo().then_some(()))).unwrap();
        assert!(!session.state().dirty, "clean at the saved point again");
    }

    #[test]
    fn snapshot_key_and_dirty_follow_the_document() {
        let mut session = Session::new(Project::new("Test"), Default::default());
        let clean = session.save_snapshot();
        assert!(!clean.dirty);
        rename(&mut session, "A");
        let edited = session.save_snapshot();
        assert!(edited.dirty);
        assert_ne!(edited.key(), clean.key());
        session
            .edit(|doc| {
                doc.gesture_update(Box::new(RenameProject::new("Live")))
                    .map(Some)
            })
            .unwrap();
        assert_eq!(
            session.save_snapshot().key(),
            edited.key(),
            "gesture keeps the base key"
        );
        session.replace(Project::new("Other"), None, CURRENT_SCHEMA_VERSION);
        assert_ne!(session.save_snapshot().key().0, edited.key().0);
    }

    #[test]
    fn backups_only_when_overwriting_an_older_version_file() {
        let mut session = Session::new(Project::new("Test"), Default::default());
        let opened = PathBuf::from("/p/old.cutframe");
        session.replace(Project::new("Old"), Some(opened.clone()), 0);
        let saved = session.save_snapshot();
        assert_eq!(saved.backup_of_version(&opened), Some(0));
        assert_eq!(
            saved.backup_of_version(Path::new("/p/other.cutframe")),
            None
        );

        session.mark_saved(&saved, opened.clone());
        assert_eq!(session.save_snapshot().backup_of_version(&opened), None);

        session.replace(
            Project::new("Current"),
            Some(opened.clone()),
            CURRENT_SCHEMA_VERSION,
        );
        assert_eq!(session.save_snapshot().backup_of_version(&opened), None);
    }

    /// An `AppState` whose preview has no render thread: the probe sees what it would receive.
    fn app_state_with_preview() -> (AppState, WakeProbe) {
        let state = app_state();
        let (engine, probe) = PreviewHandle::detached(state.shared_snapshot());
        (state.with_preview(Some(Preview::detached(engine))), probe)
    }

    const WAIT: Duration = Duration::from_millis(200);

    #[test]
    fn publishing_stores_the_snapshot_then_wakes_the_render_thread() {
        let (state, probe) = app_state_with_preview();
        let engine_snapshot = state.shared_snapshot();
        state.test_edit(|doc| {
            doc.execute(Box::new(RenameProject::new("Renamed")))
                .map(Some)
        });
        assert_eq!(probe.next(WAIT), Some(Wake::SnapshotChanged));
        // The wake follows the store, so the engine reads the new project.
        assert_eq!(engine_snapshot.load().name, "Renamed");
        assert_eq!(probe.next(WAIT), None, "one wake per publish");
    }

    #[test]
    fn seek_returns_increasing_generations_and_wakes_the_preview() {
        let (state, probe) = app_state_with_preview();
        assert_eq!(state.seek(Time::from_seconds(3), SeekMode::Scrub), Ok(1));
        assert_eq!(
            probe.next(WAIT),
            Some(Wake::Seek {
                generation: 1,
                mode: SeekMode::Scrub
            })
        );
        assert_eq!(state.seek(Time::ZERO, SeekMode::Exact), Ok(2));
        assert_eq!(state.seek(Time::ZERO, SeekMode::Exact), Ok(3));
        assert_eq!(
            probe.next(WAIT),
            Some(Wake::Seek {
                generation: 2,
                mode: SeekMode::Exact
            })
        );
    }

    #[test]
    fn seek_rejects_times_outside_the_ipc_range() {
        let (state, probe) = app_state_with_preview();
        for flicks in [MAX_IPC_FLICKS + 1, -MAX_IPC_FLICKS - 1, i64::MAX, i64::MIN] {
            assert!(
                matches!(
                    state.seek(Time(flicks), SeekMode::Exact),
                    Err(IpcError::InvalidEdit(_))
                ),
                "{flicks}"
            );
        }
        assert_eq!(probe.next(WAIT), None, "a rejected seek changes nothing");
        // The bounds themselves are accepted (and clamped to the timeline).
        assert_eq!(state.seek(Time(MAX_IPC_FLICKS), SeekMode::Exact), Ok(1));
        assert_eq!(state.seek(Time(-MAX_IPC_FLICKS), SeekMode::Exact), Ok(2));
    }

    #[test]
    fn seek_without_a_preview_engine_is_unavailable() {
        assert!(matches!(
            app_state().seek(Time::ZERO, SeekMode::Exact),
            Err(IpcError::Unavailable(_))
        ));
    }

    #[test]
    fn transport_commands_without_a_preview_engine_are_unavailable() {
        let state = app_state();
        let unavailable = |result: Result<(), IpcError>| {
            assert!(
                matches!(result, Err(IpcError::Unavailable(_))),
                "{result:?}"
            );
        };
        unavailable(state.toggle_playback());
        unavailable(state.pause_playback());
        unavailable(state.shuttle(ShuttleKey::Forward));
        unavailable(state.step_frames(1).map(|_| ()));
        state.set_loop(true);
        assert_eq!(state.playback_tick(), PlaybackTick::IDLE);
        assert_eq!(state.preview_layout(), PreviewLayout::default());
    }

    #[test]
    fn skim_is_validated_and_needs_no_engine() {
        let state = app_state();
        assert_eq!(state.set_skim(Some(Time::ZERO)), Ok(()));
        assert_eq!(state.set_skim(None), Ok(()));
        let (state, probe) = app_state_with_preview();
        for flicks in [MAX_IPC_FLICKS + 1, i64::MIN] {
            assert!(matches!(
                state.set_skim(Some(Time(flicks))),
                Err(IpcError::InvalidEdit(_))
            ));
        }
        assert_eq!(probe.next(WAIT), None, "a rejected skim changes nothing");
    }

    #[test]
    fn playback_targets_switch_and_report_through_ticks() {
        let (state, probe) = app_state_with_preview();
        let mut project = timeline_of(10);
        let video = app_core::media::samples::video(1);
        let media = video.id;
        project.media.push(video);
        state.test_replace(project, None, CURRENT_SCHEMA_VERSION);
        state.seek(Time::from_seconds(7), SeekMode::Exact).unwrap();
        while probe.next(WAIT).is_some() {}

        let unknown = app_core::MediaId::new();
        assert!(matches!(
            state.set_playback_target(PlaybackTarget::Media { media: unknown }),
            Err(IpcError::InvalidEdit(_))
        ));
        assert_eq!(state.playback_tick().target, PlaybackTarget::Timeline);

        let generation = state
            .set_playback_target(PlaybackTarget::Media { media })
            .unwrap();
        assert!(
            matches!(probe.next(WAIT), Some(Wake::Seek { generation: g, .. }) if g == generation)
        );
        let tick = state.playback_tick();
        assert_eq!(tick.target, PlaybackTarget::Media { media });
        assert_eq!(tick.time, Time::ZERO, "media time");
        assert_eq!(tick.seek, generation);

        state.set_playback_target(PlaybackTarget::Timeline).unwrap();
        let tick = state.playback_tick();
        assert_eq!(tick.target, PlaybackTarget::Timeline);
        assert_eq!(
            tick.time,
            Time::from_seconds(7),
            "the timeline playhead is kept"
        );

        assert!(matches!(
            app_state().set_playback_target(PlaybackTarget::Timeline),
            Err(IpcError::Unavailable(_))
        ));
    }

    /// A project of `seconds` of colour on the main track.
    fn timeline_of(seconds: i64) -> Project {
        let mut project = Project::new("Timeline");
        let main = project.main_index().unwrap();
        project.tracks[main].clips.push(app_core::Clip::color(
            "C",
            Time::ZERO,
            Time::from_seconds(seconds),
            app_core::Rgba8::BLACK,
        ));
        project
    }

    #[test]
    fn transport_commands_drive_the_engine_and_report_through_ticks() {
        use crate::ipc::types::TransportStateView;
        let (state, probe) = app_state_with_preview();
        state.test_replace(timeline_of(10), None, CURRENT_SCHEMA_VERSION);
        while probe.next(WAIT).is_some() {}

        state.toggle_playback().unwrap();
        assert_eq!(probe.next(WAIT), Some(Wake::Transport));
        let tick = state.playback_tick();
        assert_eq!(tick.state, TransportStateView::Playing);
        assert_eq!(tick.rate, 1);

        state.shuttle(ShuttleKey::Forward).unwrap();
        assert_eq!(state.playback_tick().rate, 2);
        state.set_loop(true);
        assert!(state.playback_tick().looping);

        let before = state.playback_tick().seek;
        let generation = state.step_frames(3).unwrap();
        assert!(generation > before);
        let tick = state.playback_tick();
        assert_eq!(tick.state, TransportStateView::Paused);
        assert_eq!(tick.seek, generation);
        assert_eq!(tick.time, Time(3 * app_core::FLICKS_PER_SECOND / 30));
        state.pause_playback().unwrap();
        assert!(state.seek(Time::from_seconds(5), SeekMode::Exact).unwrap() > generation);
    }

    #[test]
    fn replacing_the_project_resets_the_transport() {
        let (state, probe) = app_state_with_preview();
        state.test_replace(timeline_of(10), None, CURRENT_SCHEMA_VERSION);
        state.seek(Time::from_seconds(4), SeekMode::Exact).unwrap();
        state.toggle_playback().unwrap();
        while probe.next(WAIT).is_some() {}
        let before = state.playback_tick().seek;
        state.reset_transport();
        let tick = state.playback_tick();
        assert_eq!(tick.time, Time::ZERO);
        assert_eq!(tick.state, crate::ipc::types::TransportStateView::Paused);
        assert_eq!(tick.seek, before + 1);
        assert_eq!(
            probe.next(WAIT),
            Some(Wake::Seek {
                generation: before + 1,
                mode: SeekMode::Exact
            })
        );
    }

    /// A project with two colour cards on the main track.
    fn with_clips() -> (Session, [ClipId; 2]) {
        use app_core::command::{AddClips, NewClipSource, Placement};
        let mut session = Session::new(Project::new("Clips"), Default::default());
        let color = NewClipSource::Color {
            color: app_core::Rgba8::BLACK,
        };
        let add = AddClips::new(vec![color.clone(), color], Placement::Append);
        let ids = [add.clip_ids()[0], add.clip_ids()[1]];
        session
            .edit(|doc| doc.execute(Box::new(add)).map(Some))
            .unwrap();
        (session, ids)
    }

    fn main_ids(session: &Session) -> Vec<ClipId> {
        let project = session.document.project();
        project.main().unwrap().clips.iter().map(|c| c.id).collect()
    }

    #[test]
    fn copy_then_paste_adds_new_clips_and_keeps_the_clipboard() {
        let (mut session, [a, b]) = with_clips();
        let revision = session.revision;
        session.copy(&[a]).unwrap();
        assert_eq!(session.revision, revision, "copy is not an edit");
        assert_eq!(session.document.history_len(), 1);

        let pasted = session.paste(Time::ZERO).unwrap().unwrap();
        assert_eq!(pasted.len(), 1);
        assert_eq!(main_ids(&session), vec![pasted[0], a, b]);
        assert_eq!(
            session.document.undo_label(),
            Some(HistoryLabel::PasteClips)
        );
        let again = session.paste(Time::ZERO).unwrap().unwrap();
        assert_ne!(again, pasted, "every paste makes new clips");
    }

    #[test]
    fn cut_deletes_in_one_entry_and_fills_the_clipboard() {
        let (mut session, [a, b]) = with_clips();
        session.cut(vec![a]).unwrap();
        assert_eq!(main_ids(&session), vec![b]);
        assert_eq!(session.document.undo_label(), Some(HistoryLabel::CutClips));
        assert_eq!(session.document.history_len(), 2);
        let pasted = session.paste(Time::ZERO).unwrap().unwrap();
        assert_eq!(main_ids(&session), vec![pasted[0], b]);
    }

    #[test]
    fn a_failed_cut_leaves_the_clipboard_alone() {
        let (mut session, [a, _]) = with_clips();
        session.copy(&[a]).unwrap();
        let copied = session.clipboard.clone();
        assert!(session.cut(vec![ClipId::new()]).is_err());
        assert_eq!(session.clipboard, copied);
    }

    #[test]
    fn paste_with_an_empty_clipboard_is_an_invalid_edit() {
        let (mut session, _) = with_clips();
        assert!(matches!(
            session.paste(Time::ZERO),
            Err(IpcError::InvalidEdit(_))
        ));
    }

    #[test]
    fn new_open_and_restore_clear_the_clipboard() {
        let (mut session, [a, _]) = with_clips();
        session.copy(&[a]).unwrap();
        session.replace(Project::new("New"), None, CURRENT_SCHEMA_VERSION);
        assert!(session.clipboard.is_none());
        assert!(session.paste(Time::ZERO).is_err());

        let (mut session, [a, _]) = with_clips();
        session.copy(&[a]).unwrap();
        session.replace_restored(Project::new("Restored"), None, CURRENT_SCHEMA_VERSION);
        assert!(session.clipboard.is_none());
    }

    #[test]
    fn attributes_are_pasted_onto_many_clips_in_one_entry() {
        use app_core::{Clip, Rgba8};

        let mut project = Project::new("Attributes");
        let main = project.main_index().unwrap();
        let mut first = Clip::color("A", Time::ZERO, Time::from_seconds(2), Rgba8::BLACK);
        first.visual.as_mut().unwrap().opacity.value = 0.5;
        let second = Clip::color(
            "B",
            Time::from_seconds(2),
            Time::from_seconds(2),
            Rgba8::BLACK,
        );
        let (source, target) = (first.id, second.id);
        project.tracks[main].clips.extend([first, second]);
        assert_eq!(project.validate(), Ok(()));
        let mut session = Session::new(project, Default::default());

        let revision = session.revision;
        session.copy_attributes(source).unwrap();
        assert_eq!(session.revision, revision, "copy is not an edit");
        assert_eq!(session.document.history_len(), 0);

        session.paste_attributes(vec![target]).unwrap().unwrap();
        assert_eq!(
            session.document.undo_label(),
            Some(HistoryLabel::PasteAttributes)
        );
        assert_eq!(session.document.history_len(), 1);
        let clip = session.document.project().clip(target).unwrap().1;
        assert_eq!(clip.visual.as_ref().unwrap().opacity.value, 0.5);

        session
            .edit(|doc| Ok(doc.undo().then_some(())))
            .unwrap()
            .expect("undo");
        let clip = session.document.project().clip(target).unwrap().1;
        assert_eq!(clip.visual.as_ref().unwrap().opacity.value, 1.0);
    }

    #[test]
    fn an_empty_attribute_clipboard_is_an_invalid_edit_and_replace_clears_it() {
        let (mut session, [a, b]) = with_clips();
        assert!(matches!(
            session.paste_attributes(vec![b]),
            Err(IpcError::InvalidEdit(_))
        ));
        session.copy_attributes(a).unwrap();
        session.replace(Project::new("New"), None, CURRENT_SCHEMA_VERSION);
        assert!(session.attributes.is_none());
        assert!(session.paste_attributes(vec![b]).is_err());
    }
}
