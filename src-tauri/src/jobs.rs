//! The shared job manager for work that can take longer than ~100 ms (ADR-0003 §8, ADR-0004,
//! `media-import.md` §6.1, `performance.md` §3).
//!
//! - A job has a [`JobKind`] with a fixed policy, and runs in one of three lanes. **Pool:**
//!   `P = clamp(available_parallelism / 4, 1, 3)` worker threads serve two FIFO queues; the
//!   interactive queue always goes before the background queue. **Own** (export, the encoder
//!   probe, transcription, face blur, tracking): a named thread of its own, at most `limit` per
//!   kind, the rest queued. **Derived** (proxies, rendered previews): one thread for both kinds.
//! - Reasons to [`JobManager::hold`] keep the derived lane from starting jobs and stop a running
//!   one at its next [`JobContext::checkpoint`]. Playback also holds the pool's background queue.
//! - A pool job is split into tasks. The registry maps each unfinished [`JobId`] to its cancel
//!   flag, progress and state; a ticker emits `job-progress` at most 10 Hz per job, only when it
//!   moved, and `jobs-changed` when the list changed.
//! - A job ends with [`JobContext::finish`], which emits `job-finished` exactly once. No
//!   `job-progress` for a job is emitted after its `job-finished`.
//! - Jobs reach the model only through [`JobHost::edit`] (a normal command under the short
//!   document lock, ADR-0004 §1). Events go through the host too, so tests run without a window.
//!
//! Lock order: the registry before the finished results; the schedule and the pool queues are
//! never held together with another lock, and no job body or closure is dropped under a lock.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use app_core::command::CommandError;
use app_core::{ClipId, Document, MediaId, Project, Time};
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::ipc::IpcError;
use crate::ipc::events::{
    ArchiveReport, AudioSyncReport, AutoReframeReport, BeatDetectionReport, ContentIndexChanged,
    CoverSuggestionReport, ExportCapabilitiesChanged, ExportReport, FaceBlurReport,
    FacesFoundReport, HighlightsAddedReport, JobFinished, JobProgress, JobsChanged, LoudnessReport,
    MediaJobReport, ObjectRemovalReport, ObjectTrackingReport, SceneDetectionReport,
    SilenceAnalysisReport, SoundJobReport, StabilizationReport, TextToSpeechReport,
    TranscriptionReport,
};
use crate::ipc::types::{
    CoverSuggestion, JobId, JobKind, JobList, JobStage, JobState, JobSummary, LoudnessMeasurement,
};
use crate::media_status::StatusUpdate;
use crate::state::AppState;

/// Minimum time between two `job-progress` events of one job.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// How long one edit, seek or gesture step holds the derived lane.
const ACTIVITY_HOLD: Duration = Duration::from_secs(1);

/// What jobs need from the app: events to the UI and edits of the document.
pub trait JobHost: Send + Sync + 'static {
    fn job_progress(&self, event: JobProgress);
    fn job_finished(&self, event: JobFinished);
    /// The job list changed (at most 10 Hz).
    fn jobs_changed(&self, event: JobsChanged);
    fn media_job_report(&self, event: MediaJobReport);
    /// The session's encoder probe finished (export.md §4.4).
    fn export_capabilities_changed(&self, event: ExportCapabilitiesChanged);
    /// How an export ended, just before its `job-finished` (export.md §5.1).
    fn export_report(&self, event: ExportReport);
    /// A finished export had a cover (task 0650): keep it as the project's home-screen cover
    /// (`AppState::record_export_cover`). Called before the export's report.
    fn export_cover(&self, cover: crate::export::ExportedCover);
    /// How a transcription ended (success only), just before its `job-finished`.
    fn transcription_report(&self, event: TranscriptionReport);
    /// A loudness measurement finished (success only), just before its `job-finished`.
    fn loudness_report(&self, event: LoudnessReport);
    /// What a sound job did (success only), just before its `job-finished`.
    fn sound_job_report(&self, event: SoundJobReport);
    /// A silence analysis finished (success only), just before its `job-finished`.
    fn silence_analysis_report(&self, event: SilenceAnalysisReport);
    /// A beat detection finished (success only), just before its `job-finished`.
    fn beat_detection_report(&self, event: BeatDetectionReport);
    /// Clips were compared by their sound (success only), just before the `job-finished`.
    fn audio_sync_report(&self, event: AudioSyncReport);
    /// A project was collected into a folder (success only), just before its `job-finished`.
    fn archive_report(&self, event: ArchiveReport);
    /// How reading texts aloud ended (success only), just before its `job-finished`.
    fn text_to_speech_report(&self, event: TextToSpeechReport);
    /// How a face blur ended (success only), just before its `job-finished`.
    fn face_blur_report(&self, event: FaceBlurReport);
    /// The faces of a clip were found (just before its `job-finished`).
    fn faces_found_report(&self, event: FacesFoundReport);
    /// How an object tracking run ended (success only), just before its `job-finished`.
    fn object_tracking_report(&self, event: ObjectTrackingReport);
    /// An object was taken out of a clip (success only), just before its `job-finished`.
    fn object_removal_report(&self, event: ObjectRemovalReport);
    /// One more medium can be searched by content, or cannot be read.
    fn content_index_changed(&self, event: ContentIndexChanged);
    /// A clip was split at its scene cuts (success only), just before its `job-finished`.
    fn scene_detection_report(&self, event: SceneDetectionReport);
    /// A clip was stabilised (success only), just before its `job-finished`.
    fn stabilization_report(&self, event: StabilizationReport);
    /// Clips were reframed (success only), just before the `job-finished`.
    fn auto_reframe_report(&self, event: AutoReframeReport);
    /// Covers were suggested (success only), just before the `job-finished`.
    fn cover_suggestion_report(&self, event: CoverSuggestionReport);
    /// Highlights were added (success only), just before the `job-finished`.
    fn highlights_added_report(&self, event: HighlightsAddedReport);
    /// Runs `edit` on the document like a command handler does: under the document lock,
    /// publishing the snapshot and emitting `project-changed` if `edit` returns `Ok(true)`.
    fn edit(
        &self,
        edit: &mut dyn FnMut(&mut Document) -> Result<bool, CommandError>,
    ) -> Result<(), IpcError>;
    /// The latest published project (lock-free for the real host).
    fn snapshot(&self) -> Arc<Project>;
    /// Media was added to the project (an import finished): start generating its previews.
    fn media_added(&self, ids: Vec<MediaId>);
    /// Records what a media job found out about files (session state, design §6.6); emits
    /// `project-changed` when a status changed.
    fn media_status(&self, updates: Vec<StatusUpdate>);
}

/// How often [`edit_when_idle`] retries while a gesture is open.
const GESTURE_RETRY: Duration = Duration::from_millis(50);

/// Runs `edit` through the host once no gesture is open (ADR-0006 §3: a job's edit never lands
/// inside a drag), retrying every 50 ms. `edit` returns its result and whether it changed the
/// document. `Ok(None)` when the job was cancelled while waiting.
pub fn edit_when_idle<T>(
    ctx: &JobContext,
    mut edit: impl FnMut(&mut Document) -> Result<(T, bool), CommandError>,
) -> Result<Option<T>, IpcError> {
    loop {
        let mut result = None;
        ctx.host().edit(&mut |doc| {
            if doc.gesture_label().is_some() {
                return Ok(false);
            }
            let (value, changed) = edit(doc)?;
            result = Some(value);
            Ok(changed)
        })?;
        if result.is_some() {
            return Ok(result);
        }
        if ctx.is_cancelled() {
            return Ok(None);
        }
        std::thread::sleep(GESTURE_RETRY);
    }
}

/// The timeline a job started on: the main one or an open compound clip.
#[derive(Debug, Clone)]
pub struct OpenTimeline {
    /// The project as it was open ([`crate::state::AppState::snapshot`]).
    pub project: Arc<Project>,
    /// Clip ids from the main timeline to the open compound; empty = the main timeline.
    pub path: Vec<ClipId>,
}

/// The main timeline.
#[cfg(test)]
impl From<Arc<Project>> for OpenTimeline {
    fn from(project: Arc<Project>) -> Self {
        Self {
            project,
            path: Vec::new(),
        }
    }
}

/// [`edit_when_idle`] in the timeline the job started on, wherever the user is by then (design
/// `compound-group-speed-curves.md` §4.8). `Ok(None)` also when the project was replaced or the
/// compound is gone.
pub fn edit_timeline_when_idle<T>(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    mut edit: impl FnMut(&mut Document) -> Result<(T, bool), CommandError>,
) -> Result<Option<T>, IpcError> {
    let edited = edit_when_idle(ctx, |doc| {
        let (root, path) = (doc.root(), &timeline.path);
        if root.id != timeline.project.id
            || (!path.is_empty() && root.nested_timeline(path).is_none())
        {
            return Ok((None, false));
        }
        let (value, changed) = doc.at_path(path, &mut edit)?;
        Ok((Some(value), changed))
    })?;
    Ok(edited.flatten())
}

/// Which queue a task goes to. In the derived lane: `Interactive` jobs go first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// Work the user waits for: import probes, `media://` misses, relink.
    Interactive,
    /// Work the user does not wait for: preview generation, media checks, automatic proxies.
    Background,
}

/// Scheduling priority of a job's own thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThreadPriority {
    Normal,
    /// `THREAD_PRIORITY_BELOW_NORMAL` (Windows): the UI, preview and audio feeder win under load
    /// (export.md §4.7).
    BelowNormal,
}

/// Where [`JobManager::start_long`] runs a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lane {
    /// Short tasks on the shared workers ([`JobManager::start`]).
    Pool,
    /// A thread of its own; at most `limit` jobs of the kind at a time.
    Own {
        limit: usize,
        thread_name: &'static str,
        priority: ThreadPriority,
    },
    /// The one below-normal thread shared by all derived kinds.
    Derived,
}

/// The fixed rules of a [`JobKind`] (design `performance.md` §3.2).
#[derive(Debug, Clone, Copy)]
struct KindPolicy {
    lane: Lane,
    /// [`JobContext::checkpoint`] waits while background work is held.
    yields: bool,
    /// Shown in the job list.
    listed: bool,
    /// The priority of a request that does not name one.
    priority: Priority,
}

impl JobKind {
    const fn policy(self) -> KindPolicy {
        const fn pool(priority: Priority, listed: bool) -> KindPolicy {
            KindPolicy {
                lane: Lane::Pool,
                yields: false,
                listed,
                priority,
            }
        }
        const fn own(name: &'static str, priority: ThreadPriority, listed: bool) -> KindPolicy {
            KindPolicy {
                lane: Lane::Own {
                    limit: 1,
                    thread_name: name,
                    priority,
                },
                yields: false,
                listed,
                priority: Priority::Interactive,
            }
        }
        use ThreadPriority::{BelowNormal, Normal};
        match self {
            Self::Import
            | Self::Relink
            | Self::ExtractAudio
            | Self::Voiceover
            | Self::Loudness
            | Self::LoudnessNormalization
            | Self::NoiseReduction => pool(Priority::Interactive, true),
            Self::MediaCheck => pool(Priority::Background, false),
            Self::Previews => pool(Priority::Background, true),
            Self::Transcription => own("transcribe", BelowNormal, true),
            Self::SilenceAnalysis => own("silence-analysis", BelowNormal, true),
            Self::BeatDetection => own("beat-detection", BelowNormal, true),
            Self::AudioSync => own("audio-sync", BelowNormal, true),
            Self::TextToSpeech => own("text-to-speech", BelowNormal, true),
            Self::FaceBlur => own("face-blur", BelowNormal, true),
            Self::ObjectTracking => own("object-tracking", BelowNormal, true),
            Self::ObjectRemoval => own("object-removal", BelowNormal, true),
            // The user does not wait for it: playback, edits and exports go first.
            Self::ContentIndex => KindPolicy {
                yields: true,
                ..own("content-index", BelowNormal, true)
            },
            Self::SceneDetection => own("scene-detection", BelowNormal, true),
            Self::Stabilization => own("stabilization", BelowNormal, true),
            Self::AutoReframe => own("auto-reframe", BelowNormal, true),
            Self::CoverSuggestion => own("cover-suggestion", BelowNormal, true),
            Self::Highlights => own("highlights", BelowNormal, true),
            Self::AutoEdit => own("auto-edit", BelowNormal, true),
            Self::Cutout => KindPolicy {
                yields: true,
                ..own("cutout", BelowNormal, true)
            },
            Self::FaceAnalysis => KindPolicy {
                yields: true,
                ..own("face-analysis", BelowNormal, true)
            },
            // Many times the length of the clip: playback, edits and exports go first.
            Self::Upscale => KindPolicy {
                yields: true,
                ..own("upscale", BelowNormal, true)
            },
            Self::Archive => own("archive", BelowNormal, true),
            Self::Export => own("export", BelowNormal, true),
            Self::EncoderProbe => own("encoder-probe", Normal, false),
            Self::Proxy | Self::RenderCache => KindPolicy {
                lane: Lane::Derived,
                yields: true,
                listed: true,
                priority: Priority::Background,
            },
        }
    }
}

/// What to start.
#[derive(Debug, Clone)]
pub struct JobRequest {
    kind: JobKind,
    stage: JobStage,
    subject: Option<String>,
    key: Option<String>,
    priority: Priority,
    quiet: bool,
}

impl JobRequest {
    /// A job of `kind` that begins in `stage`, with the kind's usual priority.
    pub fn new(kind: JobKind, stage: JobStage) -> Self {
        Self {
            kind,
            stage,
            subject: None,
            key: None,
            priority: kind.policy().priority,
            quiet: false,
        }
    }

    /// What the list shows the job works on, e.g. a file name. Never UI text.
    pub fn subject(mut self, subject: Option<String>) -> Self {
        self.subject = subject;
        self
    }

    /// While a job of the same kind and key is unfinished (and not cancelled), starting returns
    /// that one instead.
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn priority(mut self, priority: Priority) -> Self {
        self.priority = priority;
        self
    }

    /// Left out of the job list until [`JobContext::show`] or [`JobManager::raise`]: a job that
    /// may find nothing to do.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }
}

/// The file name of `path`, as a job's subject.
pub fn file_label(path: &Path) -> Option<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

/// [`file_label`] when there is exactly one path; several have no common name.
pub fn only_file_label<P: AsRef<Path>>(paths: impl IntoIterator<Item = P>) -> Option<String> {
    let mut paths = paths.into_iter();
    let first = paths.next()?;
    if paths.next().is_some() {
        return None;
    }
    file_label(first.as_ref())
}

/// Why background work waits. Reasons add up: work goes on when none is left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum HoldReason {
    /// Also holds the pool's background queue (media-import.md §6.1).
    Playback = 1,
    /// A video export runs.
    Export = 1 << 1,
    /// A voiceover take is being recorded.
    Recording = 1 << 2,
    /// The user edits, seeks or drags: ends by itself 1 s after the last call.
    Activity = 1 << 3,
    /// The preview runs out of GPU memory (`performance.md` §6.1).
    MemoryPressure = 1 << 4,
}

/// The job was cancelled, or the app is closing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

impl From<Cancelled> for IpcError {
    fn from(_: Cancelled) -> Self {
        Self::Cancelled("cancelled".into())
    }
}

/// "One at a time, `busy` otherwise", for the kinds the user must not queue up (captions, face
/// blur, tracking, export).
#[derive(Debug, Default)]
pub struct JobSlot {
    pub(crate) running: Mutex<Option<JobId>>,
    /// The job in `running` dropped its [`SlotToken`]. An atomic, not the lock: a token may be
    /// dropped while [`Self::start`] holds the lock.
    released: AtomicBool,
}

/// Held by the body of the job in a [`JobSlot`]. Dropping it frees the slot; a body that never
/// runs (cancelled while queued) drops it as well.
#[derive(Debug)]
pub struct SlotToken(Arc<JobSlot>);

impl Drop for SlotToken {
    fn drop(&mut self) {
        self.0.released.store(true, Ordering::Release);
    }
}

impl JobSlot {
    /// `running`, emptied if its job let go of the slot.
    fn current(&self) -> MutexGuard<'_, Option<JobId>> {
        let mut running = lock(&self.running);
        if self.released.swap(false, Ordering::AcqRel) {
            *running = None;
        }
        running
    }

    pub fn running(&self) -> Option<JobId> {
        *self.current()
    }

    /// Asks the running job to stop (quit).
    pub fn cancel(&self, jobs: &JobManager) {
        if let Some(id) = self.running() {
            jobs.cancel(id);
        }
    }

    /// Runs `start`, which starts a job that owns the token, unless a job has the slot
    /// (`busy`, with `message`).
    pub fn start(
        self: &Arc<Self>,
        message: &str,
        start: impl FnOnce(SlotToken) -> Result<JobId, IpcError>,
    ) -> Result<JobId, IpcError> {
        // Held until the id is stored, so two starts cannot both find the slot free.
        let mut running = self.current();
        if running.is_some() {
            return Err(IpcError::Busy(message.into()));
        }
        let id = start(SlotToken(Arc::clone(self)))?;
        *running = Some(id);
        Ok(id)
    }
}

type Task = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Queues {
    interactive: VecDeque<Task>,
    background: VecDeque<Task>,
}

/// Work done out of the total, shared by a job's tasks and the ticker.
#[derive(Debug, Default)]
struct Progress {
    done: AtomicUsize,
    /// 0 while the amount of work is not known yet.
    total: AtomicUsize,
}

impl Progress {
    fn fraction(&self) -> Option<f32> {
        let done = self.done.load(Ordering::Relaxed);
        let total = self.total.load(Ordering::Relaxed);
        (total > 0).then(|| (done as f32 / total as f32).min(1.0))
    }
}

struct JobEntry {
    kind: JobKind,
    /// Start order.
    seq: u64,
    subject: Option<String>,
    key: Option<String>,
    stage: JobStage,
    state: JobState,
    /// Its tasks wait in the pool's background queue, which playback holds.
    prefetch: bool,
    /// Not in the list yet ([`JobRequest::quiet`]).
    quiet: bool,
    cancel: Arc<AtomicBool>,
    progress: Arc<Progress>,
    /// (done, total) of the last `job-progress`, to emit only on change.
    reported: Option<(usize, usize)>,
}

impl JobEntry {
    fn listed(&self) -> bool {
        self.kind.policy().listed && !self.quiet
    }
}

/// The unfinished jobs and the revision of their list.
#[derive(Default)]
struct Registry {
    jobs: HashMap<JobId, JobEntry>,
    next_seq: u64,
    /// Counts changes of [`Registry::list`] except progress.
    revision: u32,
    /// The revision of the last `jobs-changed`.
    sent: u32,
    /// Playback holds the pool's background queue, as the list last showed it.
    prefetch_held: bool,
}

impl Registry {
    /// Changes a job; `edit` returns whether the list looks different now.
    fn update(&mut self, id: JobId, edit: impl FnOnce(&mut JobEntry) -> bool) {
        if let Some(job) = self.jobs.get_mut(&id)
            && edit(job)
            && job.listed()
        {
            self.revision += 1;
        }
    }

    /// Lists a [`JobRequest::quiet`] job from now on.
    fn show(&mut self, id: JobId) {
        self.update(id, |job| std::mem::take(&mut job.quiet));
    }

    /// Takes over whether playback holds the background queue. Read here instead of reported by
    /// [`JobManager::hold`], so the render thread never waits for this lock.
    fn sync_prefetch(&mut self, held: bool) {
        if self.prefetch_held != held {
            self.prefetch_held = held;
            if self
                .jobs
                .values()
                .any(|job| job.prefetch && job.state == JobState::Running && job.listed())
            {
                self.revision += 1;
            }
        }
    }

    fn list(&self) -> JobList {
        let mut jobs: Vec<_> = self.jobs.iter().filter(|(_, job)| job.listed()).collect();
        jobs.sort_by_key(|(_, job)| job.seq);
        JobList {
            revision: self.revision,
            jobs: jobs
                .into_iter()
                .map(|(&id, job)| JobSummary {
                    id,
                    kind: job.kind,
                    stage: job.stage,
                    state: match job.state {
                        JobState::Running if job.prefetch && self.prefetch_held => JobState::Paused,
                        state => state,
                    },
                    progress: job.progress.fraction(),
                    subject: job.subject.clone(),
                })
                .collect(),
        }
    }
}

/// A job of the own or derived lanes that has not started.
struct LongJob {
    context: JobContext,
    /// The user asked for it.
    urgent: bool,
    body: Box<dyn FnOnce(JobContext) + Send>,
}

/// The own and derived lanes.
#[derive(Default)]
struct Schedule {
    queued: VecDeque<LongJob>,
    /// Live threads per kind of the own lane.
    threads: HashMap<JobKind, usize>,
}

impl Schedule {
    fn take(&mut self, id: JobId) -> Option<LongJob> {
        let index = self.queued.iter().position(|job| job.context.id == id)?;
        self.queued.remove(index)
    }

    fn take_kind(&mut self, kind: JobKind) -> Option<LongJob> {
        let index = self.queued.iter().position(|j| j.context.kind == kind)?;
        self.queued.remove(index)
    }

    /// Asked for by the user first, proxies before rendered previews, then the oldest.
    fn next_derived(&self) -> Option<JobId> {
        self.queued
            .iter()
            .filter(|job| job.context.kind.policy().lane == Lane::Derived)
            .min_by_key(|job| (!job.urgent, job.context.kind != JobKind::Proxy))
            .map(|job| job.context.id)
    }
}

struct Inner {
    host: Arc<dyn JobHost>,
    queues: Mutex<Queues>,
    work_available: Condvar,
    registry: Mutex<Registry>,
    finished: Mutex<VecDeque<(JobId, Result<(), IpcError>)>>,
    /// What the last jobs that say so found ([`JobContext::set_output`]).
    outputs: Mutex<VecDeque<(JobId, JobOutput)>>,
    jobs_changed: Condvar,
    schedule: Mutex<Schedule>,
    /// A long job was queued or cancelled, or a hold ended.
    schedule_changed: Condvar,
    shutdown: AtomicBool,
    /// The [`HoldReason`] bits in force, without `Activity`.
    holds: AtomicU8,
    /// Until when `Activity` holds, in ms since `epoch`.
    active_until: AtomicU64,
    epoch: Instant,
}

impl Inner {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn set_hold(&self, reason: HoldReason, held: bool) {
        let bit = reason as u8;
        let released = if reason == HoldReason::Activity {
            let until = if held {
                self.now_ms() + ACTIVITY_HOLD.as_millis() as u64
            } else {
                0
            };
            // Nobody needs a wake-up for a later end: waiters look again at the old one.
            self.active_until.store(until, Ordering::Release);
            !held
        } else if held {
            self.holds.fetch_or(bit, Ordering::AcqRel);
            false
        } else {
            self.holds.fetch_and(!bit, Ordering::AcqRel) & bit != 0
        };
        if !released {
            return;
        }
        // Take each lock first, so a thread between its check and its wait gets the wake-up.
        if reason == HoldReason::Playback {
            drop(lock(&self.queues));
            self.work_available.notify_all();
        }
        self.wake_schedule();
    }

    fn wake_schedule(&self) {
        drop(lock(&self.schedule));
        self.schedule_changed.notify_all();
    }

    /// Playback holds the pool's background queue.
    fn prefetch_held(&self) -> bool {
        self.holds.load(Ordering::Acquire) & HoldReason::Playback as u8 != 0
    }

    /// `None` when nothing holds the derived lane, else how long to wait before looking again
    /// (the end of a hold wakes waiters earlier).
    fn hold_left(&self) -> Option<Duration> {
        if self.holds.load(Ordering::Acquire) != 0 {
            return Some(Duration::from_secs(3600));
        }
        let left = self
            .active_until
            .load(Ordering::Acquire)
            .saturating_sub(self.now_ms());
        (left > 0).then(|| Duration::from_millis(left))
    }

    fn is_shut_down(&self) -> bool {
        self.shutdown.load(Ordering::Relaxed)
    }
}

/// Finished jobs whose result and output are remembered.
const REMEMBERED: usize = 64;

/// What a job found or made, for clients that ask for it by the job's id instead of listening to events
/// (the MCP bridge).
#[derive(Debug, Clone, PartialEq)]
pub enum JobOutput {
    /// Where a video cuts to another scene.
    Scenes(SceneCuts),
    /// Clips put on the timeline.
    Clips(Vec<ClipId>),
    /// Frames that would make a good cover, best first.
    Covers(Vec<CoverSuggestion>),
    /// Where an object was followed, or why not.
    Tracked(ObjectTrackingReport),
    /// An object was taken out of a clip.
    Removed {
        removal: app_core::ObjectRemovalId,
        /// The part of the new picture that no frame shows, 0..=1.
        made_up: f32,
    },
    /// The beats of a clip were looked for.
    Beats(BeatDetectionReport),
    /// How loud the whole project is.
    Loudness(LoudnessMeasurement),
    /// The whole project was brought to a loudness, LUFS.
    Normalized {
        target: f32,
        /// What was reached; `None` for a silent timeline.
        integrated: Option<f32>,
    },
    /// The sound of clips was measured and changed.
    SoundClips(SoundClips),
}

/// What a sound job did to the clips it was asked for, in the order they were given.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SoundClips {
    pub changed: Vec<ClipId>,
    /// Nothing to measure, or deleted or locked meanwhile.
    pub skipped: Vec<ClipId>,
    /// Those of `changed` whose volume is at the top of its range.
    pub limited: Vec<ClipId>,
}

/// The scene cuts of a part of a video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneCuts {
    pub media: MediaId,
    /// The clip the client asked about, if it was one.
    pub clip: Option<ClipId>,
    /// Media time looked through.
    pub range: std::ops::Range<Time>,
    /// The media times of the first frames of new scenes, in order.
    pub cuts: Vec<Time>,
    /// How many of them split the clip; `None` when nothing was to be edited.
    pub split: Option<u32>,
}

/// Snapshot of a job's current state, used by the MCP bridge.
#[derive(Debug, Clone)]
pub enum JobSnapshot {
    Running {
        stage: JobStage,
        progress: Option<f32>,
    },
    Finished {
        result: Result<(), IpcError>,
    },
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Tasks never panic while holding these locks (they run outside them); recover anyway.
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The job manager. Dropping it stops its threads after their current task.
pub struct JobManager {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for JobManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobManager").finish_non_exhaustive()
    }
}

/// `clamp(available_parallelism / 4, 1, 3)`: with 2 decoder threads per task the pool uses at most
/// about 6 cores and leaves room for playback (design §6.1).
pub fn pool_size() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    (cores / 4).clamp(1, 3)
}

impl JobManager {
    /// A job manager whose events go nowhere, for tests that need an `AppState`.
    #[cfg(test)]
    pub(crate) fn for_tests() -> Self {
        let (host, _rx) = tests::FakeHost::new();
        Self::new(host)
    }

    /// Something holds the derived lane.
    #[cfg(test)]
    pub(crate) fn is_held(&self) -> bool {
        self.inner.hold_left().is_some()
    }

    pub fn new(host: Arc<dyn JobHost>) -> Self {
        Self::with_workers(host, pool_size())
    }

    pub fn with_workers(host: Arc<dyn JobHost>, workers: usize) -> Self {
        let inner = Arc::new(Inner {
            host,
            queues: Mutex::default(),
            work_available: Condvar::new(),
            registry: Mutex::default(),
            finished: Mutex::default(),
            outputs: Mutex::default(),
            jobs_changed: Condvar::new(),
            schedule: Mutex::default(),
            schedule_changed: Condvar::new(),
            shutdown: AtomicBool::new(false),
            holds: AtomicU8::new(0),
            active_until: AtomicU64::new(0),
            epoch: Instant::now(),
        });
        for n in 0..workers.max(1) {
            let inner = Arc::clone(&inner);
            std::thread::Builder::new()
                .name(format!("job-worker-{n}"))
                .spawn(move || worker(&inner))
                .expect("spawn a job worker");
        }
        let derived = Arc::clone(&inner);
        std::thread::Builder::new()
            .name("job-derived".into())
            .spawn(move || derived_lane(&derived))
            .expect("spawn the derived job thread");
        let ticker = Arc::clone(&inner);
        std::thread::Builder::new()
            .name("job-progress".into())
            .spawn(move || progress_ticker(&ticker))
            .expect("spawn the job progress ticker");
        Self { inner }
    }

    /// Registers a new job and queues `first` as its first task on the pool. Returns at once.
    pub fn start(
        &self,
        request: JobRequest,
        first: impl FnOnce(JobContext) + Send + 'static,
    ) -> JobId {
        let priority = request.priority;
        let context = match self.register(request, true) {
            Ok(context) => context,
            Err(live) => return live,
        };
        let id = context.id;
        context.spawn(priority, move |ctx| {
            ctx.set_state(JobState::Running);
            first(ctx);
        });
        id
    }

    /// Like [`Self::start`], but runs `body` off the pool, in the lane of the request's kind, for
    /// jobs that would block the pool; queued while the lane is full. Progress, `cancel` and
    /// `finish` work as usual. If `body` panics or returns before it finished the job, the job
    /// finishes with `internal`; cancelled before it started, with `cancelled`, and `body` is
    /// dropped. Returns at once.
    pub fn start_long(
        &self,
        request: JobRequest,
        body: impl FnOnce(JobContext) + Send + 'static,
    ) -> JobId {
        let (kind, urgent) = (request.kind, request.priority == Priority::Interactive);
        let lane = kind.policy().lane;
        debug_assert_ne!(lane, Lane::Pool, "{kind:?} runs on the pool");
        let context = match self.register(request, false) {
            Ok(context) => context,
            Err(live) => {
                // The user asks for what an automatic job is waiting to do.
                if urgent {
                    let mut schedule = lock(&self.inner.schedule);
                    if let Some(job) = schedule.queued.iter_mut().find(|j| j.context.id == live) {
                        job.urgent = true;
                    }
                }
                return live;
            }
        };
        let id = context.id;
        let job = LongJob {
            context,
            urgent,
            body: Box::new(body),
        };
        let mut new_thread = None;
        {
            let mut schedule = lock(&self.inner.schedule);
            // Checked under the lock: `shutdown` and `cancel` set their flag before they take it.
            if self.inner.is_shut_down() || job.context.is_cancelled() {
                drop(schedule);
                job.discard();
                return id;
            }
            schedule.queued.push_back(job);
            if let Lane::Own {
                limit,
                thread_name,
                priority,
            } = lane
            {
                let threads = schedule.threads.entry(kind).or_default();
                if *threads < limit {
                    *threads += 1;
                    new_thread = Some((thread_name, priority));
                }
            }
        }
        self.inner.schedule_changed.notify_all();
        if let Some((name, priority)) = new_thread {
            let inner = Arc::clone(&self.inner);
            let spawned = std::thread::Builder::new()
                .name(name.to_owned())
                .spawn(move || own_lane(&inner, kind, priority));
            if let Err(err) = spawned {
                self.fail_queued(kind, &err);
            }
        }
        id
    }

    /// The thread of an own lane did not start: its jobs fail instead of waiting for ever.
    fn fail_queued(&self, kind: JobKind, err: &std::io::Error) {
        let mut stranded = Vec::new();
        {
            let mut schedule = lock(&self.inner.schedule);
            let threads = schedule.threads.entry(kind).or_default();
            *threads -= 1;
            if *threads == 0 {
                stranded.extend(std::iter::from_fn(|| schedule.take_kind(kind)));
            }
        }
        for LongJob { context, body, .. } in stranded {
            drop(body);
            context.finish(Err(IpcError::Internal(format!(
                "cannot start the job thread: {err}"
            ))));
        }
    }

    /// Adds a job to the registry and returns its context, or the live job with the same key.
    fn register(&self, request: JobRequest, pool: bool) -> Result<JobContext, JobId> {
        let JobRequest {
            kind,
            stage,
            subject,
            key,
            priority,
            quiet,
        } = request;
        let id = JobId::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Progress::default());
        {
            let mut registry = lock(&self.inner.registry);
            if key.is_some()
                && let Some((&live, _)) = registry.jobs.iter().find(|(_, job)| {
                    job.kind == kind && job.key == key && !job.cancel.load(Ordering::Relaxed)
                })
            {
                return Err(live);
            }
            let seq = registry.next_seq;
            registry.next_seq += 1;
            registry.jobs.insert(
                id,
                JobEntry {
                    kind,
                    seq,
                    subject,
                    key,
                    stage,
                    state: JobState::Queued,
                    prefetch: pool && priority == Priority::Background,
                    quiet,
                    cancel: Arc::clone(&cancel),
                    progress: Arc::clone(&progress),
                    reported: None,
                },
            );
            registry.update(id, |_| true);
        }
        self.inner.jobs_changed.notify_all();
        Ok(JobContext {
            id,
            kind,
            cancel,
            progress,
            inner: Arc::clone(&self.inner),
        })
    }

    /// The user now waits for job `id`: it goes before automatic ones and is in the list.
    pub fn raise(&self, id: JobId) {
        lock(&self.inner.registry).show(id);
        self.inner.jobs_changed.notify_all();
        let mut schedule = lock(&self.inner.schedule);
        if let Some(job) = schedule.queued.iter_mut().find(|j| j.context.id == id) {
            job.urgent = true;
        }
    }

    /// A handle that queues tasks that belong to no job (no events), e.g. `media://` misses.
    pub fn spawner(&self) -> JobSpawner {
        JobSpawner {
            inner: Arc::clone(&self.inner),
        }
    }

    /// Starts or ends one reason to hold background work. `Activity` ends by itself. Cheap and
    /// idempotent: the transport calls it with every tick, the UI's gestures with every step.
    pub fn hold(&self, reason: HoldReason, held: bool) {
        self.inner.set_hold(reason, held);
    }

    /// [`HoldReason::Playback`], which also holds the pool's background tasks (preview prefetch,
    /// media checks), so playback has the CPU and the decoders (media-import.md §6.1). Running
    /// tasks finish; interactive tasks still run.
    pub fn pause_background(&self, paused: bool) {
        self.hold(HoldReason::Playback, paused);
    }

    /// Asks job `id` to stop. A long job that has not started finishes here, with `cancelled`.
    /// Idempotent: unknown or finished ids are ignored.
    pub fn cancel(&self, id: JobId) {
        match lock(&self.inner.registry).jobs.get(&id) {
            Some(job) => job.cancel.store(true, Ordering::Relaxed),
            None => return,
        }
        let queued = lock(&self.inner.schedule).take(id);
        // A job waiting in `checkpoint` looks at its flag.
        self.inner.schedule_changed.notify_all();
        if let Some(job) = queued {
            job.discard();
        }
    }

    /// The unfinished jobs in start order.
    pub fn list(&self) -> JobList {
        let mut registry = lock(&self.inner.registry);
        registry.sync_prefetch(self.inner.prefetch_held());
        registry.list()
    }

    /// Stops the manager: queued jobs never start, a job waiting in [`JobContext::checkpoint`]
    /// ends, workers stop after their current task. Idempotent; dropping the manager does it too.
    pub fn shutdown(&self) {
        self.inner.shutdown.store(true, Ordering::Relaxed);
        // Take each lock before notifying, so a thread between its check and its wait still
        // gets the wake-up.
        drop(lock(&self.inner.queues));
        self.inner.work_available.notify_all();
        let queued = std::mem::take(&mut lock(&self.inner.schedule).queued);
        self.inner.schedule_changed.notify_all();
        for job in queued {
            job.discard();
        }
        drop(lock(&self.inner.registry));
        self.inner.jobs_changed.notify_all();
    }

    /// Returns the running stage/progress or the cached outcome of a recently finished job.
    pub fn status(&self, id: JobId) -> Option<JobSnapshot> {
        let registry = lock(&self.inner.registry);
        if let Some(job) = registry.jobs.get(&id) {
            return Some(JobSnapshot::Running {
                stage: job.stage,
                progress: job.progress.fraction(),
            });
        }
        lock(&self.inner.finished)
            .iter()
            .rev()
            .find(|(jid, _)| *jid == id)
            .map(|(_, result)| JobSnapshot::Finished {
                result: result.clone(),
            })
    }

    /// What the recently finished job `id` found, if it is a kind that says so.
    pub fn output(&self, id: JobId) -> Option<JobOutput> {
        lock(&self.inner.outputs)
            .iter()
            .rev()
            .find(|(job, _)| *job == id)
            .map(|(_, output)| output.clone())
    }

    /// Blocks the calling thread until job `id` finishes or `timeout` elapses.
    /// Returns `None` on timeout or if `id` is unknown.
    pub fn wait(&self, id: JobId, timeout: Duration) -> Option<Result<(), IpcError>> {
        let deadline = Instant::now() + timeout;
        let mut registry = lock(&self.inner.registry);
        loop {
            if let Some((_, result)) = lock(&self.inner.finished)
                .iter()
                .rev()
                .find(|(jid, _)| *jid == id)
            {
                return Some(result.clone());
            }
            if !registry.jobs.contains_key(&id) || self.inner.is_shut_down() {
                return None;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let (guard, timed_out) = self
                .inner
                .jobs_changed
                .wait_timeout(registry, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            registry = guard;
            if timed_out.timed_out() {
                return lock(&self.inner.finished)
                    .iter()
                    .rev()
                    .find(|(jid, _)| *jid == id)
                    .map(|(_, result)| result.clone());
            }
        }
    }
}

impl Drop for JobManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl LongJob {
    /// Ends a job that never started. The body goes first: what it holds (a [`SlotToken`]) is
    /// free before `job-finished`, as with a job that ran.
    fn discard(self) {
        drop(self.body);
        self.context.finish(Err(IpcError::Cancelled(
            "cancelled before it started".into(),
        )));
    }

    /// Runs the job on the calling thread; it is finished afterwards.
    fn run(self) {
        let Self { context, body, .. } = self;
        let guard = context.clone();
        guard.set_state(JobState::Running);
        let run = std::panic::AssertUnwindSafe(move || body(context));
        let panicked = std::panic::catch_unwind(run).is_err();
        if panicked {
            tracing::error!(job = %guard.id.0, "a long job panicked");
        }
        if guard.is_registered() {
            guard.finish(Err(IpcError::Internal(
                if panicked {
                    "the job panicked"
                } else {
                    "the job ended without a result"
                }
                .into(),
            )));
        }
    }
}

/// Queues tasks on the pool that belong to no job: no progress, no `job-finished`. Cheap to
/// clone; tasks queued after the manager is dropped never run.
#[derive(Clone)]
pub struct JobSpawner {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for JobSpawner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobSpawner").finish_non_exhaustive()
    }
}

impl JobSpawner {
    pub fn run(&self, priority: Priority, task: impl FnOnce() + Send + 'static) {
        push(&self.inner, priority, Box::new(task));
    }
}

fn push(inner: &Inner, priority: Priority, task: Task) {
    {
        let mut queues = lock(&inner.queues);
        match priority {
            Priority::Interactive => queues.interactive.push_back(task),
            Priority::Background => queues.background.push_back(task),
        }
    }
    inner.work_available.notify_one();
}

/// What a job's tasks get: its id, cancel flag and progress, and a way to queue more tasks.
#[derive(Clone)]
pub struct JobContext {
    id: JobId,
    kind: JobKind,
    cancel: Arc<AtomicBool>,
    progress: Arc<Progress>,
    inner: Arc<Inner>,
}

impl std::fmt::Debug for JobContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobContext")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl JobContext {
    pub fn id(&self) -> JobId {
        self.id
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// The flag to hand to FFmpeg's interrupt callback.
    pub fn cancel_flag(&self) -> &AtomicBool {
        &self.cancel
    }

    /// Call between units of work that can wait. Returns at once when nothing holds background
    /// work or the job's kind does not yield; otherwise blocks until released (`paused` in the
    /// list). `Err` when the job was cancelled or the app is closing.
    pub fn checkpoint(&self) -> Result<(), Cancelled> {
        let stopped = || self.is_cancelled() || self.inner.is_shut_down();
        if stopped() {
            return Err(Cancelled);
        }
        if !self.kind.policy().yields || self.inner.hold_left().is_none() {
            return Ok(());
        }
        self.set_state(JobState::Paused);
        let result = {
            let mut schedule = lock(&self.inner.schedule);
            loop {
                if stopped() {
                    break Err(Cancelled);
                }
                let Some(left) = self.inner.hold_left() else {
                    break Ok(());
                };
                schedule = wait_timeout(&self.inner.schedule_changed, schedule, left);
            }
        };
        self.set_state(JobState::Running);
        result
    }

    /// Holds background work for `reason` until the guard is dropped.
    pub fn hold(&self, reason: HoldReason) -> HoldGuard {
        self.inner.set_hold(reason, true);
        HoldGuard {
            inner: Arc::clone(&self.inner),
            reason,
        }
    }

    pub fn host(&self) -> &dyn JobHost {
        &*self.inner.host
    }

    /// Sets the amount of work; progress is `done / total` from then on.
    pub fn set_total(&self, total: usize) {
        self.progress.total.store(total, Ordering::Relaxed);
    }

    /// Changes the stage reported by the next `job-progress` (one is sent even if the progress
    /// did not move).
    pub fn set_stage(&self, stage: JobStage) {
        lock(&self.inner.registry).update(self.id, |job| {
            let changed = job.stage != stage;
            if changed {
                job.stage = stage;
                job.reported = None;
            }
            changed
        });
    }

    /// Lists a [`JobRequest::quiet`] job: it found something to do.
    pub fn show(&self) {
        lock(&self.inner.registry).show(self.id);
    }

    fn set_state(&self, state: JobState) {
        lock(&self.inner.registry).update(self.id, |job| {
            std::mem::replace(&mut job.state, state) != state
        });
    }

    /// The job has not finished yet.
    fn is_registered(&self) -> bool {
        lock(&self.inner.registry).jobs.contains_key(&self.id)
    }

    /// Sets the work done and the total at once (byte and sample counts of one stage).
    pub fn set_progress(&self, done: usize, total: usize) {
        self.progress.total.store(total, Ordering::Relaxed);
        self.progress.done.store(done, Ordering::Relaxed);
    }

    /// Counts one unit of work as done.
    pub fn step_done(&self) {
        self.progress.done.fetch_add(1, Ordering::Relaxed);
    }

    /// Queues another task of this job.
    pub fn spawn(&self, priority: Priority, task: impl FnOnce(JobContext) + Send + 'static) {
        let context = self.clone();
        push(&self.inner, priority, Box::new(move || task(context)));
    }

    /// Remembers what the job found for [`JobManager::output`]. Call it before [`Self::finish`].
    pub fn set_output(&self, output: JobOutput) {
        let mut outputs = lock(&self.inner.outputs);
        if outputs.len() >= REMEMBERED {
            outputs.pop_front();
        }
        outputs.push_back((self.id, output));
    }

    /// Ends the job: unregisters it, then emits `job-finished`. Emit everything else first.
    pub fn finish(self, result: Result<(), IpcError>) {
        match &result {
            Ok(()) => {}
            Err(IpcError::Cancelled(_)) => tracing::info!(job = %self.id.0, "job cancelled"),
            Err(error) => tracing::warn!(job = %self.id.0, ?error, "job failed"),
        }
        {
            let mut registry = lock(&self.inner.registry);
            registry.update(self.id, |_| true);
            registry.jobs.remove(&self.id);
            let mut finished = lock(&self.inner.finished);
            if finished.len() >= REMEMBERED {
                finished.pop_front();
            }
            finished.push_back((self.id, result.clone()));
        }
        self.inner.jobs_changed.notify_all();
        self.inner.host.job_finished(JobFinished {
            job_id: self.id,
            result,
        });
    }
}

/// Ends its hold when dropped (also when the job fails or panics).
pub struct HoldGuard {
    inner: Arc<Inner>,
    reason: HoldReason,
}

impl Drop for HoldGuard {
    fn drop(&mut self) {
        self.inner.set_hold(self.reason, false);
    }
}

fn wait_timeout<'a, T>(
    condvar: &Condvar,
    guard: MutexGuard<'a, T>,
    timeout: Duration,
) -> MutexGuard<'a, T> {
    condvar
        .wait_timeout(guard, timeout)
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .0
}

/// A thread of an own lane: runs the queued jobs of `kind`, then ends.
fn own_lane(inner: &Inner, kind: JobKind, priority: ThreadPriority) {
    if priority == ThreadPriority::BelowNormal {
        engine::media::readers::lower_thread_priority();
    }
    loop {
        let job = {
            let mut schedule = lock(&inner.schedule);
            let job = schedule.take_kind(kind);
            if job.is_none() {
                // Under the same lock as the look at the queue, so a job queued next gets a
                // new thread.
                *schedule.threads.entry(kind).or_insert(1) -= 1;
            }
            job
        };
        match job {
            Some(job) => job.run(),
            None => return,
        }
    }
}

/// The thread of the derived lane: one job at a time, none started while something holds it.
fn derived_lane(inner: &Inner) {
    engine::media::readers::lower_thread_priority();
    loop {
        let job = {
            let mut schedule = lock(&inner.schedule);
            loop {
                if inner.is_shut_down() {
                    return;
                }
                let next = schedule.next_derived();
                let wait = match (next, inner.hold_left()) {
                    (Some(id), None) => break schedule.take(id),
                    (Some(_), Some(left)) => left,
                    (None, _) => Duration::from_secs(3600),
                };
                schedule = wait_timeout(&inner.schedule_changed, schedule, wait);
            }
        };
        if let Some(job) = job {
            job.run();
        }
    }
}

fn worker(inner: &Inner) {
    loop {
        let task = {
            let mut queues = lock(&inner.queues);
            loop {
                if inner.shutdown.load(Ordering::Relaxed) {
                    return;
                }
                let background = !inner.prefetch_held();
                if let Some(task) = queues
                    .interactive
                    .pop_front()
                    .or_else(|| background.then(|| queues.background.pop_front()).flatten())
                {
                    break task;
                }
                queues = inner
                    .work_available
                    .wait(queues)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        };
        // A panicking task must not take the worker down with it. Tasks that own a job's
        // completion catch their own panics so the job still finishes.
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(task)).is_err() {
            tracing::error!("a job task panicked");
        }
    }
}

fn progress_ticker(inner: &Inner) {
    loop {
        {
            let mut registry = lock(&inner.registry);
            while registry.jobs.is_empty() && registry.revision == registry.sent {
                if inner.is_shut_down() {
                    return;
                }
                registry = inner
                    .jobs_changed
                    .wait(registry)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            // Emitted under the registry lock, so `finish` (which unregisters first) can never be
            // overtaken by a late progress event of the same job.
            for (&id, job) in &mut registry.jobs {
                let done = job.progress.done.load(Ordering::Relaxed);
                let total = job.progress.total.load(Ordering::Relaxed);
                if job.reported == Some((done, total)) {
                    continue;
                }
                job.reported = Some((done, total));
                inner.host.job_progress(JobProgress {
                    job_id: id,
                    stage: job.stage,
                    progress: job.progress.fraction(),
                });
            }
            registry.sync_prefetch(inner.prefetch_held());
            if registry.revision != registry.sent {
                registry.sent = registry.revision;
                inner.host.jobs_changed(JobsChanged(registry.list()));
            }
        }
        if inner.shutdown.load(Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(PROGRESS_INTERVAL);
    }
}

/// The real host: Tauri events and the app's [`AppState`].
#[derive(Debug)]
pub struct TauriJobHost {
    app: AppHandle,
}

impl TauriJobHost {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

impl JobHost for TauriJobHost {
    fn job_progress(&self, event: JobProgress) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit job-progress");
        }
    }

    fn job_finished(&self, event: JobFinished) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit job-finished");
        }
    }

    fn jobs_changed(&self, event: JobsChanged) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit jobs-changed");
        }
    }

    fn media_job_report(&self, event: MediaJobReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit media-job-report");
        }
    }

    fn export_capabilities_changed(&self, event: ExportCapabilitiesChanged) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit export-capabilities-changed");
        }
    }

    fn export_report(&self, event: ExportReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit export-report");
        }
    }

    fn export_cover(&self, cover: crate::export::ExportedCover) {
        self.app.state::<AppState>().record_export_cover(cover);
    }

    fn transcription_report(&self, event: TranscriptionReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit transcription-report");
        }
    }

    fn loudness_report(&self, event: LoudnessReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit loudness-report");
        }
    }

    fn sound_job_report(&self, event: SoundJobReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit sound-job-report");
        }
    }

    fn silence_analysis_report(&self, event: SilenceAnalysisReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit silence-analysis-report");
        }
    }

    fn beat_detection_report(&self, event: BeatDetectionReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit beat-detection-report");
        }
    }

    fn audio_sync_report(&self, event: AudioSyncReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit audio-sync-report");
        }
    }

    fn archive_report(&self, event: ArchiveReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit archive-report");
        }
    }

    fn text_to_speech_report(&self, event: TextToSpeechReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit text-to-speech-report");
        }
    }

    fn face_blur_report(&self, event: FaceBlurReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit face-blur-report");
        }
    }

    fn faces_found_report(&self, event: FacesFoundReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit faces-found-report");
        }
    }

    fn object_tracking_report(&self, event: ObjectTrackingReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit object-tracking-report");
        }
    }

    fn object_removal_report(&self, event: ObjectRemovalReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit object-removal-report");
        }
    }

    fn content_index_changed(&self, event: ContentIndexChanged) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit content-index-changed");
        }
    }

    fn cover_suggestion_report(&self, event: CoverSuggestionReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit cover-suggestion-report");
        }
    }

    fn highlights_added_report(&self, event: HighlightsAddedReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit highlights-added-report");
        }
    }

    fn scene_detection_report(&self, event: SceneDetectionReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit scene-detection-report");
        }
    }

    fn stabilization_report(&self, event: StabilizationReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit stabilization-report");
        }
    }

    fn auto_reframe_report(&self, event: AutoReframeReport) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit auto-reframe-report");
        }
    }

    fn edit(
        &self,
        edit: &mut dyn FnMut(&mut Document) -> Result<bool, CommandError>,
    ) -> Result<(), IpcError> {
        let state = self.app.state::<AppState>();
        state.edit(&self.app, |doc| {
            edit(doc).map(|changed| changed.then_some(()))
        })?;
        Ok(())
    }

    fn snapshot(&self) -> Arc<Project> {
        self.app.state::<AppState>().snapshot()
    }

    fn media_added(&self, ids: Vec<MediaId>) {
        self.app.state::<AppState>().prefetch_previews(Some(ids));
    }

    fn media_status(&self, updates: Vec<StatusUpdate>) {
        if let Err(err) = self
            .app
            .state::<AppState>()
            .set_media_status(&self.app, updates)
        {
            tracing::warn!(%err, "failed to emit project-changed for media status");
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::media_status::MediaStatuses;

    /// Records events and edits a plain document, like `AppState` without a window.
    #[derive(Debug)]
    pub(crate) struct FakeHost {
        pub document: Mutex<Document>,
        pub events: Mutex<Vec<Recorded>>,
        pub changes: AtomicUsize,
        /// Every `jobs-changed`; apart from `events`, whose order the job tests check.
        pub lists: Mutex<Vec<JobList>>,
        /// Ids passed to `media_added`, one entry per call.
        pub added: Mutex<Vec<Vec<MediaId>>>,
        /// Media status as `AppState` would hold it.
        pub statuses: Mutex<MediaStatuses>,
        finished: Mutex<Option<mpsc::Sender<JobId>>>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum Recorded {
        Progress(JobProgress),
        Finished(JobFinished),
        Report(MediaJobReport),
        Capabilities(ExportCapabilitiesChanged),
        Export(ExportReport),
        Cover(crate::export::ExportedCover),
        Transcription(TranscriptionReport),
        Loudness(LoudnessReport),
        SoundJob(SoundJobReport),
        SilenceAnalysis(SilenceAnalysisReport),
        BeatDetection(BeatDetectionReport),
        AudioSync(AudioSyncReport),
        Archive(ArchiveReport),
        TextToSpeech(TextToSpeechReport),
        FaceBlur(FaceBlurReport),
        FacesFound(FacesFoundReport),
        ObjectTracking(ObjectTrackingReport),
        ObjectRemoval(ObjectRemovalReport),
        ContentIndex(ContentIndexChanged),
        SceneDetection(SceneDetectionReport),
        CoverSuggestion(CoverSuggestionReport),
        HighlightsAdded(HighlightsAddedReport),
        Stabilization(StabilizationReport),
        AutoReframe(AutoReframeReport),
    }

    impl FakeHost {
        pub(crate) fn new() -> (Arc<Self>, mpsc::Receiver<JobId>) {
            let (tx, rx) = mpsc::channel();
            let host = Arc::new(Self {
                document: Mutex::new(Document::new(Project::new("Test"))),
                events: Mutex::default(),
                changes: AtomicUsize::new(0),
                lists: Mutex::default(),
                added: Mutex::default(),
                statuses: Mutex::default(),
                finished: Mutex::new(Some(tx)),
            });
            (host, rx)
        }

        /// Combines `clips` of the document into a compound and returns the timeline inside it, as
        /// a job started there gets it. The main timeline is open afterwards.
        pub(crate) fn inside_compound(&self, clips: Vec<ClipId>) -> OpenTimeline {
            let mut document = lock(&self.document);
            let combine = app_core::command::CombineClips::new(clips, "Compound");
            let path = vec![combine.clip_id()];
            document.execute(Box::new(combine)).expect("combine");
            document.set_open_path(path.clone()).expect("open");
            let project = document.snapshot();
            document.set_open_path(Vec::new()).expect("back");
            OpenTimeline { project, path }
        }

        pub(crate) fn events(&self) -> Vec<Recorded> {
            lock(&self.events).clone()
        }
    }

    impl JobHost for FakeHost {
        fn job_progress(&self, event: JobProgress) {
            lock(&self.events).push(Recorded::Progress(event));
        }

        fn job_finished(&self, event: JobFinished) {
            let id = event.job_id;
            lock(&self.events).push(Recorded::Finished(event));
            if let Some(tx) = &*lock(&self.finished) {
                tx.send(id).ok();
            }
        }

        fn jobs_changed(&self, event: JobsChanged) {
            lock(&self.lists).push(event.0);
        }

        fn media_job_report(&self, event: MediaJobReport) {
            lock(&self.events).push(Recorded::Report(event));
        }

        fn export_capabilities_changed(&self, event: ExportCapabilitiesChanged) {
            lock(&self.events).push(Recorded::Capabilities(event));
        }

        fn export_report(&self, event: ExportReport) {
            lock(&self.events).push(Recorded::Export(event));
        }

        fn export_cover(&self, cover: crate::export::ExportedCover) {
            lock(&self.events).push(Recorded::Cover(cover));
        }

        fn transcription_report(&self, event: TranscriptionReport) {
            lock(&self.events).push(Recorded::Transcription(event));
        }

        fn loudness_report(&self, event: LoudnessReport) {
            lock(&self.events).push(Recorded::Loudness(event));
        }

        fn sound_job_report(&self, event: SoundJobReport) {
            lock(&self.events).push(Recorded::SoundJob(event));
        }

        fn silence_analysis_report(&self, event: SilenceAnalysisReport) {
            lock(&self.events).push(Recorded::SilenceAnalysis(event));
        }

        fn beat_detection_report(&self, event: BeatDetectionReport) {
            lock(&self.events).push(Recorded::BeatDetection(event));
        }
        fn audio_sync_report(&self, event: AudioSyncReport) {
            lock(&self.events).push(Recorded::AudioSync(event));
        }

        fn archive_report(&self, event: ArchiveReport) {
            lock(&self.events).push(Recorded::Archive(event));
        }

        fn text_to_speech_report(&self, event: TextToSpeechReport) {
            lock(&self.events).push(Recorded::TextToSpeech(event));
        }

        fn face_blur_report(&self, event: FaceBlurReport) {
            lock(&self.events).push(Recorded::FaceBlur(event));
        }

        fn faces_found_report(&self, event: FacesFoundReport) {
            lock(&self.events).push(Recorded::FacesFound(event));
        }

        fn object_tracking_report(&self, event: ObjectTrackingReport) {
            lock(&self.events).push(Recorded::ObjectTracking(event));
        }

        fn object_removal_report(&self, event: ObjectRemovalReport) {
            lock(&self.events).push(Recorded::ObjectRemoval(event));
        }

        fn content_index_changed(&self, event: ContentIndexChanged) {
            lock(&self.events).push(Recorded::ContentIndex(event));
        }

        fn cover_suggestion_report(&self, event: CoverSuggestionReport) {
            lock(&self.events).push(Recorded::CoverSuggestion(event));
        }

        fn highlights_added_report(&self, event: HighlightsAddedReport) {
            lock(&self.events).push(Recorded::HighlightsAdded(event));
        }
        fn scene_detection_report(&self, event: SceneDetectionReport) {
            lock(&self.events).push(Recorded::SceneDetection(event));
        }

        fn stabilization_report(&self, event: StabilizationReport) {
            lock(&self.events).push(Recorded::Stabilization(event));
        }

        fn auto_reframe_report(&self, event: AutoReframeReport) {
            lock(&self.events).push(Recorded::AutoReframe(event));
        }

        fn edit(
            &self,
            edit: &mut dyn FnMut(&mut Document) -> Result<bool, CommandError>,
        ) -> Result<(), IpcError> {
            if edit(&mut lock(&self.document))? {
                self.changes.fetch_add(1, Ordering::Relaxed);
            }
            Ok(())
        }

        fn snapshot(&self) -> Arc<Project> {
            lock(&self.document).snapshot()
        }

        fn media_added(&self, ids: Vec<MediaId>) {
            lock(&self.added).push(ids);
        }

        fn media_status(&self, updates: Vec<StatusUpdate>) {
            lock(&self.statuses).apply(updates);
        }
    }

    pub(crate) fn wait_finished(rx: &mpsc::Receiver<JobId>) -> JobId {
        rx.recv_timeout(Duration::from_secs(30))
            .expect("job finished in time")
    }

    #[test]
    fn pool_size_is_bounded() {
        assert!((1..=3).contains(&pool_size()));
    }

    #[test]
    fn a_job_reports_progress_then_finishes_once() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host.clone(), 2);
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let id = jobs.start(
            JobRequest::new(JobKind::Import, JobStage::Probing),
            move |ctx| {
                ctx.set_total(2);
                ctx.step_done();
                // Hold the job open until the ticker has seen half the work.
                lock(&release_rx).recv().ok();
                ctx.step_done();
                ctx.finish(Ok(()));
            },
        );

        let deadline = Instant::now() + Duration::from_secs(10);
        while !host
            .events()
            .iter()
            .any(|e| matches!(e, Recorded::Progress(p) if p.progress == Some(0.5)))
        {
            assert!(Instant::now() < deadline, "no progress event");
            std::thread::sleep(Duration::from_millis(10));
        }
        release_tx.send(()).unwrap();
        assert_eq!(wait_finished(&rx), id);
        // Give a late tick the chance to (wrongly) appear.
        std::thread::sleep(PROGRESS_INTERVAL * 2);

        let events = host.events();
        let finished: Vec<_> = events
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e, Recorded::Finished(_)))
            .collect();
        assert_eq!(finished.len(), 1);
        assert_eq!(
            finished[0].1,
            &Recorded::Finished(JobFinished {
                job_id: id,
                result: Ok(())
            })
        );
        assert_eq!(
            finished[0].0,
            events.len() - 1,
            "nothing after job-finished"
        );
        assert!(events.iter().all(|e| match e {
            Recorded::Progress(p) => p.job_id == id && p.stage == JobStage::Probing,
            _ => true,
        }));
    }

    #[test]
    fn interactive_tasks_run_before_background_tasks() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let order = Arc::new(Mutex::new(Vec::new()));
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let gate_rx = Arc::new(Mutex::new(gate_rx));
        let log = Arc::clone(&order);
        jobs.start(
            JobRequest::new(JobKind::Import, JobStage::Probing),
            move |ctx| {
                // The only worker is busy here while both queues fill up.
                lock(&gate_rx).recv().ok();
                let remaining = Arc::new(AtomicUsize::new(4));
                for (priority, name) in [
                    (Priority::Background, "background 1"),
                    (Priority::Interactive, "interactive 1"),
                    (Priority::Background, "background 2"),
                    (Priority::Interactive, "interactive 2"),
                ] {
                    let log = Arc::clone(&log);
                    let remaining = Arc::clone(&remaining);
                    ctx.spawn(priority, move |ctx| {
                        lock(&log).push(name);
                        if remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
                            ctx.finish(Ok(()));
                        }
                    });
                }
            },
        );
        gate_tx.send(()).unwrap();
        wait_finished(&rx);
        assert_eq!(
            *lock(&order),
            [
                "interactive 1",
                "interactive 2",
                "background 1",
                "background 2"
            ]
        );
    }

    #[test]
    fn paused_background_tasks_wait_until_resumed() {
        let (host, _rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        jobs.pause_background(true);
        jobs.pause_background(true);
        let (ran_tx, ran_rx) = mpsc::channel::<&str>();
        let spawner = jobs.spawner();
        let background = ran_tx.clone();
        spawner.run(Priority::Background, move || {
            background.send("background").ok();
        });
        spawner.run(Priority::Interactive, move || {
            ran_tx.send("interactive").ok();
        });
        assert_eq!(
            ran_rx.recv_timeout(Duration::from_secs(10)),
            Ok("interactive"),
            "interactive tasks still run"
        );
        assert!(
            ran_rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "the background task waits"
        );
        jobs.pause_background(false);
        assert_eq!(
            ran_rx.recv_timeout(Duration::from_secs(10)),
            Ok("background")
        );
    }

    #[test]
    fn cancel_sets_the_flag_and_ignores_unknown_ids() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host.clone(), 1);
        jobs.cancel(JobId::new());
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let id = jobs.start(
            JobRequest::new(JobKind::Import, JobStage::Probing),
            move |ctx| {
                started_tx.send(()).ok();
                let deadline = Instant::now() + Duration::from_secs(10);
                while !ctx.is_cancelled() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let result = if ctx.is_cancelled() {
                    Err(IpcError::Cancelled("cancelled".into()))
                } else {
                    Ok(())
                };
                ctx.finish(result);
            },
        );
        started_rx.recv().unwrap();
        jobs.cancel(id);
        wait_finished(&rx);
        jobs.cancel(id); // finished: ignored
        assert!(host.events().contains(&Recorded::Finished(JobFinished {
            job_id: id,
            result: Err(IpcError::Cancelled("cancelled".into())),
        })));
    }

    /// Waits until `host` recorded an event matching `pred`.
    pub(crate) fn wait_for(host: &FakeHost, what: &str, pred: impl Fn(&Recorded) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !host.events().iter().any(&pred) {
            assert!(Instant::now() < deadline, "no {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_dedicated_job_runs_on_its_own_thread_and_changes_stage() {
        let (host, rx) = FakeHost::new();
        // One worker, kept busy: the dedicated job must not need the pool.
        let jobs = JobManager::with_workers(host.clone(), 1);
        let (block_tx, block_rx) = mpsc::channel::<()>();
        jobs.spawner().run(Priority::Interactive, move || {
            block_rx.recv_timeout(Duration::from_secs(20)).ok();
        });
        let (step_tx, step_rx) = mpsc::channel::<()>();
        let (name_tx, name_rx) = mpsc::channel::<Option<String>>();
        let id = jobs.start_long(
            JobRequest::new(JobKind::Export, JobStage::ExportPreparing),
            move |ctx| {
                name_tx
                    .send(std::thread::current().name().map(str::to_owned))
                    .ok();
                step_rx.recv().ok();
                ctx.set_stage(JobStage::ExportEncoding);
                ctx.set_total(4);
                ctx.step_done();
                step_rx.recv().ok();
                ctx.set_stage(JobStage::ExportFinalizing);
                step_rx.recv().ok();
                ctx.finish(Ok(()));
            },
        );
        assert_eq!(name_rx.recv().unwrap().as_deref(), Some("export"));
        let stage_seen = |stage: JobStage| move |e: &Recorded| matches!(e, Recorded::Progress(p) if p.stage == stage);
        wait_for(&host, "preparing", stage_seen(JobStage::ExportPreparing));
        step_tx.send(()).unwrap();
        wait_for(&host, "encoding", |e| {
            matches!(e, Recorded::Progress(p)
                if p.stage == JobStage::ExportEncoding && p.progress == Some(0.25))
        });
        step_tx.send(()).unwrap();
        // The progress did not move: the stage change alone produces the next event.
        wait_for(&host, "finalizing", stage_seen(JobStage::ExportFinalizing));
        step_tx.send(()).unwrap();
        assert_eq!(wait_finished(&rx), id);
        block_tx.send(()).ok();

        let stages: Vec<JobStage> = host
            .events()
            .iter()
            .filter_map(|e| match e {
                Recorded::Progress(p) => Some(p.stage),
                _ => None,
            })
            .collect();
        let mut order = stages.clone();
        order.dedup();
        assert_eq!(
            order,
            [
                JobStage::ExportPreparing,
                JobStage::ExportEncoding,
                JobStage::ExportFinalizing
            ],
            "{stages:?}"
        );
        assert!(matches!(host.events().last(), Some(Recorded::Finished(_))));
    }

    #[test]
    fn a_panicking_dedicated_job_still_finishes_once() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host.clone(), 1);
        let id = jobs.start_long(
            JobRequest::new(JobKind::EncoderProbe, JobStage::ProbingEncoders),
            |_ctx| panic!("test panic"),
        );
        assert_eq!(wait_finished(&rx), id);
        let finished: Vec<_> = host
            .events()
            .into_iter()
            .filter_map(|e| match e {
                Recorded::Finished(f) => Some(f),
                _ => None,
            })
            .collect();
        assert_eq!(finished.len(), 1);
        assert!(matches!(finished[0].result, Err(IpcError::Internal(_))));
    }

    #[test]
    fn a_dedicated_job_can_be_cancelled() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host.clone(), 1);
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let id = jobs.start_long(
            JobRequest::new(JobKind::Export, JobStage::ExportEncoding),
            move |ctx| {
                started_tx.send(()).ok();
                let deadline = Instant::now() + Duration::from_secs(10);
                while !ctx.is_cancelled() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                ctx.finish(Err(IpcError::Cancelled("cancelled".into())));
            },
        );
        started_rx.recv().unwrap();
        jobs.cancel(id);
        assert_eq!(wait_finished(&rx), id);
        assert!(host.events().contains(&Recorded::Finished(JobFinished {
            job_id: id,
            result: Err(IpcError::Cancelled("cancelled".into())),
        })));
    }

    const LONG: Duration = Duration::from_secs(10);
    /// Long enough for a thread to do something it must not do.
    const SHORT: Duration = Duration::from_millis(100);

    fn proxy() -> JobRequest {
        JobRequest::new(JobKind::Proxy, JobStage::MakingProxy)
    }

    fn render_cache() -> JobRequest {
        JobRequest::new(JobKind::RenderCache, JobStage::RenderingPreview)
    }

    fn transcription() -> JobRequest {
        JobRequest::new(JobKind::Transcription, JobStage::Transcribing)
    }

    /// Starts a job that sends `name` when it runs, then ends when `gate` gets a message.
    fn gated(
        jobs: &JobManager,
        request: JobRequest,
        name: &'static str,
        ran: &mpsc::Sender<&'static str>,
    ) -> (JobId, mpsc::Sender<()>) {
        let (open, gate) = mpsc::channel();
        let ran = ran.clone();
        let id = jobs.start_long(request, move |ctx| {
            ran.send(name).ok();
            gate.recv_timeout(LONG).ok();
            ctx.finish(Ok(()));
        });
        (id, open)
    }

    fn state_of(jobs: &JobManager, id: JobId) -> Option<JobState> {
        let list = jobs.list();
        list.jobs.iter().find(|job| job.id == id).map(|j| j.state)
    }

    fn wait_state(jobs: &JobManager, id: JobId, state: JobState) {
        let deadline = Instant::now() + LONG;
        while state_of(jobs, id) != Some(state) {
            assert!(Instant::now() < deadline, "the job never was {state:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn is_cancelled(result: Option<Result<(), IpcError>>) -> bool {
        matches!(result, Some(Err(IpcError::Cancelled(_))))
    }

    #[test]
    fn an_own_lane_runs_one_job_per_kind_and_the_next_one_after_it() {
        let (host, _rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let (ran_tx, ran) = mpsc::channel();
        let (first, open_first) = gated(&jobs, transcription(), "first", &ran_tx);
        assert_eq!(ran.recv_timeout(LONG), Ok("first"));
        let (second, open_second) = gated(&jobs, transcription(), "second", &ran_tx);
        assert!(ran.recv_timeout(SHORT).is_err(), "limit 1");
        assert_eq!(state_of(&jobs, second), Some(JobState::Queued));
        // Another kind has its own limit.
        let face = JobRequest::new(JobKind::FaceBlur, JobStage::DetectingFaces);
        let (_, open_face) = gated(&jobs, face, "face", &ran_tx);
        assert_eq!(ran.recv_timeout(LONG), Ok("face"));

        // Waiting for a queued job does not keep it from starting.
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| jobs.wait(second, LONG));
            open_first.send(()).unwrap();
            assert_eq!(ran.recv_timeout(LONG), Ok("second"));
            open_second.send(()).unwrap();
            assert_eq!(waiter.join().unwrap(), Some(Ok(())));
        });
        assert_eq!(jobs.wait(first, LONG), Some(Ok(())));
        open_face.send(()).unwrap();
        // The lane's thread is gone or going: a later job still starts.
        let (third, open_third) = gated(&jobs, transcription(), "third", &ran_tx);
        assert_eq!(ran.recv_timeout(LONG), Ok("third"));
        open_third.send(()).unwrap();
        assert_eq!(jobs.wait(third, LONG), Some(Ok(())));
    }

    #[test]
    fn a_queued_job_can_be_cancelled_and_never_runs() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host.clone(), 1);
        let (ran_tx, ran) = mpsc::channel();
        for request in [transcription(), proxy()] {
            let (first, open) = gated(&jobs, request.clone(), "first", &ran_tx);
            assert_eq!(ran.recv_timeout(LONG), Ok("first"));
            let (queued, _open) = gated(&jobs, request, "queued", &ran_tx);
            std::thread::scope(|scope| {
                let waiter = scope.spawn(|| jobs.wait(queued, LONG));
                jobs.cancel(queued);
                assert!(is_cancelled(waiter.join().unwrap()));
            });
            assert_eq!(wait_finished(&rx), queued, "it ends while the first runs");
            assert_eq!(state_of(&jobs, queued), None);
            jobs.cancel(queued);
            open.send(()).unwrap();
            assert_eq!(wait_finished(&rx), first);
            assert!(ran.recv_timeout(SHORT).is_err(), "it never ran");
        }
    }

    #[test]
    fn a_slot_is_free_again_however_its_job_ends() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let slot = Arc::new(JobSlot::default());
        let start = |body: Box<dyn FnOnce() + Send>| {
            slot.start("busy", |token| {
                Ok(jobs.start_long(transcription(), move |ctx| {
                    body();
                    drop(token);
                    ctx.finish(Ok(()));
                }))
            })
        };
        let (ran_tx, ran) = mpsc::channel();
        let (blocker, open) = gated(&jobs, transcription(), "blocker", &ran_tx);
        assert_eq!(ran.recv_timeout(LONG), Ok("blocker"));
        // Cancelled while queued: the body never runs.
        let queued = start(Box::new(|| {})).unwrap();
        assert_eq!(slot.running(), Some(queued));
        assert!(matches!(start(Box::new(|| {})), Err(IpcError::Busy(_))));
        slot.cancel(&jobs);
        assert_eq!(slot.running(), None);
        assert_eq!(wait_finished(&rx), queued);
        open.send(()).unwrap();
        assert_eq!(wait_finished(&rx), blocker);
        // A panic, then a normal end, then a start that failed.
        let panicked = start(Box::new(|| panic!("test panic"))).unwrap();
        assert_eq!(wait_finished(&rx), panicked);
        assert_eq!(slot.running(), None);
        let done = start(Box::new(|| {})).unwrap();
        assert_eq!(wait_finished(&rx), done);
        let failed = slot.start("busy", |_token| Err(IpcError::Internal("no".into())));
        assert!(matches!(failed, Err(IpcError::Internal(_))));
        assert_eq!(slot.running(), None);
    }

    #[test]
    fn a_long_job_that_returns_without_a_result_fails() {
        let (host, _rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let id = jobs.start_long(proxy(), |_ctx| {});
        assert!(matches!(
            jobs.wait(id, LONG),
            Some(Err(IpcError::Internal(_)))
        ));
    }

    #[test]
    fn the_derived_lane_runs_one_job_at_a_time_in_order() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let (ran_tx, ran) = mpsc::channel();
        let (_, open) = gated(&jobs, render_cache(), "blocker", &ran_tx);
        assert_eq!(ran.recv_timeout(LONG), Ok("blocker"));
        let urgent = Priority::Interactive;
        for (request, name) in [
            (render_cache(), "cache 1"),
            (proxy(), "proxy 1"),
            (render_cache().priority(urgent), "asked cache"),
            (proxy().key("later asked for"), "promoted proxy"),
            (proxy(), "proxy 2"),
            (proxy().priority(urgent), "asked proxy"),
        ] {
            let ran = ran_tx.clone();
            jobs.start_long(request, move |ctx| {
                ran.send(name).ok();
                ctx.finish(Ok(()));
            });
        }
        // The user asks for a proxy that is queued as an automatic one.
        jobs.start_long(proxy().key("later asked for").priority(urgent), |_ctx| {
            panic!("a second job for the same key")
        });
        assert!(ran.recv_timeout(SHORT).is_err(), "one at a time");
        open.send(()).unwrap();
        for _ in 0..7 {
            wait_finished(&rx);
        }
        assert_eq!(
            ran.try_iter().collect::<Vec<_>>(),
            [
                "promoted proxy",
                "asked proxy",
                "asked cache",
                "proxy 1",
                "proxy 2",
                "cache 1"
            ]
        );
    }

    #[test]
    fn a_live_job_with_the_same_kind_and_key_is_returned() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let (ran_tx, ran) = mpsc::channel();
        let (first, open) = gated(&jobs, proxy().key("a"), "a", &ran_tx);
        assert_eq!(ran.recv_timeout(LONG), Ok("a"));
        assert_eq!(gated(&jobs, proxy().key("a"), "again", &ran_tx).0, first);
        let (other, _open_other) = gated(&jobs, proxy().key("b"), "b", &ran_tx);
        let (cache, _open_cache) = gated(&jobs, render_cache().key("a"), "cache", &ran_tx);
        assert!(other != first && cache != first && cache != other);
        jobs.cancel(other);
        jobs.cancel(cache);
        // A cancelled job that still runs is not the one to wait for.
        jobs.cancel(first);
        let (second, open_second) = gated(&jobs, proxy().key("a"), "second", &ran_tx);
        assert_ne!(second, first);
        open.send(()).unwrap();
        assert_eq!(ran.recv_timeout(LONG), Ok("second"));
        open_second.send(()).unwrap();
        while wait_finished(&rx) != second {}
        // A finished one neither.
        let (third, open_third) = gated(&jobs, proxy().key("a"), "third", &ran_tx);
        assert_ne!(third, second);
        open_third.send(()).unwrap();
        assert_eq!(jobs.wait(third, LONG), Some(Ok(())));
    }

    /// A job that passes one checkpoint per message and reports each result.
    fn stepping(
        jobs: &JobManager,
        request: JobRequest,
    ) -> (
        JobId,
        mpsc::Sender<()>,
        mpsc::Receiver<Result<(), Cancelled>>,
    ) {
        let (step, steps) = mpsc::channel::<()>();
        let (passed_tx, passed) = mpsc::channel();
        let id = jobs.start_long(request, move |ctx| {
            let mut result = Ok(());
            while result.is_ok() && steps.recv_timeout(LONG).is_ok() {
                result = ctx.checkpoint();
                passed_tx.send(result).ok();
            }
            ctx.finish(result.map_err(IpcError::from));
        });
        (id, step, passed)
    }

    #[test]
    fn a_checkpoint_waits_until_every_hold_ends() {
        let (host, _rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let (id, step, passed) = stepping(&jobs, proxy());
        step.send(()).unwrap();
        assert_eq!(passed.recv_timeout(LONG), Ok(Ok(())), "nothing holds");

        jobs.hold(HoldReason::Export, true);
        jobs.hold(HoldReason::Playback, true);
        jobs.hold(HoldReason::Playback, true);
        step.send(()).unwrap();
        wait_state(&jobs, id, JobState::Paused);
        jobs.hold(HoldReason::Playback, false);
        assert!(
            passed.recv_timeout(SHORT).is_err(),
            "the export still holds"
        );
        assert_eq!(state_of(&jobs, id), Some(JobState::Paused));
        jobs.hold(HoldReason::Export, false);
        assert_eq!(passed.recv_timeout(LONG), Ok(Ok(())));
        assert_eq!(state_of(&jobs, id), Some(JobState::Running));
        drop(step);
        assert_eq!(jobs.wait(id, LONG), Some(Ok(())));

        // A kind that does not yield goes on, and so does the pool's background queue.
        jobs.hold(HoldReason::MemoryPressure, true);
        let (pool_tx, pool) = mpsc::channel();
        jobs.spawner().run(Priority::Background, move || {
            pool_tx.send(()).ok();
        });
        assert_eq!(pool.recv_timeout(LONG), Ok(()));
        let (id, step, passed) = stepping(&jobs, transcription());
        step.send(()).unwrap();
        assert_eq!(passed.recv_timeout(LONG), Ok(Ok(())));
        drop(step);
        assert_eq!(jobs.wait(id, LONG), Some(Ok(())));
    }

    #[test]
    fn a_waiting_checkpoint_ends_on_cancel_and_on_shutdown() {
        let (host, _rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let paused = || {
            jobs.hold(HoldReason::Recording, false);
            let (id, step, passed) = stepping(&jobs, proxy());
            wait_state(&jobs, id, JobState::Running);
            jobs.hold(HoldReason::Recording, true);
            step.send(()).unwrap();
            wait_state(&jobs, id, JobState::Paused);
            (id, passed)
        };
        let (id, passed) = paused();
        jobs.cancel(id);
        assert_eq!(passed.recv_timeout(LONG), Ok(Err(Cancelled)));
        assert!(is_cancelled(jobs.wait(id, LONG)));

        let (_, passed) = paused();
        let (ran_tx, ran) = mpsc::channel();
        let (_, _open) = gated(&jobs, render_cache(), "queued", &ran_tx);
        jobs.shutdown();
        assert_eq!(passed.recv_timeout(LONG), Ok(Err(Cancelled)));
        jobs.hold(HoldReason::Recording, false);
        let (_, _open_late) = gated(&jobs, transcription(), "late", &ran_tx);
        assert!(ran.recv_timeout(SHORT).is_err(), "nothing starts any more");
        let deadline = Instant::now() + LONG;
        while !jobs.list().jobs.is_empty() {
            assert!(Instant::now() < deadline, "every job ended");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn dropping_the_manager_wakes_a_checkpoint() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let (id, step, _passed) = stepping(&jobs, proxy());
        wait_state(&jobs, id, JobState::Running);
        jobs.hold(HoldReason::Export, true);
        step.send(()).unwrap();
        wait_state(&jobs, id, JobState::Paused);
        drop(jobs);
        assert_eq!(wait_finished(&rx), id);
    }

    #[test]
    fn activity_keeps_a_derived_job_from_starting_for_a_second() {
        let (host, _rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let (ran_tx, ran) = mpsc::channel();
        jobs.hold(HoldReason::Activity, true);
        let started = Instant::now();
        let (id, open) = gated(&jobs, proxy(), "proxy", &ran_tx);
        assert_eq!(state_of(&jobs, id), Some(JobState::Queued));
        // Another step of the gesture moves the end.
        std::thread::sleep(Duration::from_millis(300));
        jobs.hold(HoldReason::Activity, true);
        assert_eq!(ran.recv_timeout(LONG), Ok("proxy"));
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(1290), "{waited:?}");
        open.send(()).unwrap();
        assert_eq!(jobs.wait(id, LONG), Some(Ok(())));
    }

    #[test]
    fn a_hold_guard_ends_its_hold_when_the_job_panics() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let export = JobRequest::new(JobKind::Export, JobStage::ExportPreparing);
        jobs.start_long(export, |ctx| {
            let _hold = ctx.hold(HoldReason::Export);
            panic!("test panic");
        });
        wait_finished(&rx);
        assert_eq!(jobs.inner.hold_left(), None);
    }

    #[test]
    fn the_list_shows_listed_jobs_in_start_order_and_counts_its_changes() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host.clone(), 1);
        assert_eq!(
            jobs.list(),
            JobList {
                revision: 0,
                jobs: vec![]
            }
        );
        let (ran_tx, ran) = mpsc::channel();
        // Not listed, and no reason for a new revision.
        let probe = JobRequest::new(JobKind::EncoderProbe, JobStage::ProbingEncoders);
        let (_, open_probe) = gated(&jobs, probe, "probe", &ran_tx);
        assert_eq!(ran.recv_timeout(LONG), Ok("probe"));
        open_probe.send(()).unwrap();
        wait_finished(&rx);
        assert_eq!(jobs.list().revision, 0);

        let subject = proxy().subject(file_label(Path::new("media/clip.mov")));
        let (first, open_first) = gated(&jobs, subject, "first", &ran_tx);
        assert_eq!(ran.recv_timeout(LONG), Ok("first"));
        let (second, open_second) = gated(&jobs, render_cache(), "second", &ran_tx);
        let list = jobs.list();
        assert_eq!(list.revision, 3, "added, running, added");
        assert_eq!(
            list.jobs,
            [
                JobSummary {
                    id: first,
                    kind: JobKind::Proxy,
                    stage: JobStage::MakingProxy,
                    state: JobState::Running,
                    progress: None,
                    subject: Some("clip.mov".into()),
                },
                JobSummary {
                    id: second,
                    kind: JobKind::RenderCache,
                    stage: JobStage::RenderingPreview,
                    state: JobState::Queued,
                    progress: None,
                    subject: None,
                }
            ]
        );
        open_first.send(()).unwrap();
        open_second.send(()).unwrap();
        while wait_finished(&rx) != second {}
        let last = jobs.list();
        assert_eq!((last.revision, last.jobs.len()), (6, 0));

        // `jobs-changed` ends with the empty list, and never goes back.
        let deadline = Instant::now() + LONG;
        while lock(&host.lists).last() != Some(&last) {
            assert!(Instant::now() < deadline, "no jobs-changed");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            lock(&host.lists)
                .windows(2)
                .all(|pair| pair[0].revision < pair[1].revision)
        );
    }

    #[test]
    fn preview_generation_is_listed_as_paused_during_playback() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let (go, gate) = mpsc::channel::<()>();
        let previews = JobRequest::new(JobKind::Previews, JobStage::GeneratingPreviews);
        let id = jobs.start(previews, move |ctx| {
            gate.recv_timeout(LONG).ok();
            ctx.spawn(Priority::Background, |ctx| ctx.finish(Ok(())));
        });
        wait_state(&jobs, id, JobState::Running);
        let before = jobs.list().revision;
        jobs.pause_background(true);
        assert_eq!(state_of(&jobs, id), Some(JobState::Paused));
        assert_eq!(jobs.list().revision, before + 1);
        go.send(()).unwrap();
        jobs.pause_background(false);
        assert_eq!(wait_finished(&rx), id);
    }
}
