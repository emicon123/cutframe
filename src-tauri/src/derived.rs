//! Proxies in the shell (design `docs/design/performance.md` §4.1-4.5): the owner of the store of
//! derived video files, the rule that makes proxies without being asked, and the one place that
//! tells the preview which files to read. The render cache is in [`render`].
//!
//! - The mattes of cutouts live in the same store: [`Slot`] attaches the app's [`MatteStore`] to it and
//!   tells it when files were deleted. Which mattes there have to be is up to [`crate::cutout`].
//! - Everything follows from [`Derived::sync`]: it compares the open project, the media statuses,
//!   the preferences and the files in the store, publishes [`PreviewSources`], stops jobs nobody
//!   needs any more and starts automatic ones. It runs on a worker whenever one of these changed,
//!   never on the main thread (it reads the disk). There is no other state to keep in step.
//! - Files and jobs are keyed by the content hash of the original, so undo, relinks to the same
//!   content and other projects find them again. Media that is `offline` or `changed` never has a
//!   proxy: its original must look missing.
//! - A proxy is not project data: no undo step, and the project never becomes dirty.
//! - Pins go before sources ([`DerivedStore::set_pinned`]), and a file is deleted only after
//!   sources without it were published. The preview closes it a moment later, so deleting retries
//!   for up to [`CLOSE_WAIT`] (Windows cannot delete an open file).
//!
//! Lock order: the store slot, then the state, then the locks of `JobManager`. The session lock of
//! `AppState` may be taken under the store slot, never the other way round, and no lock is held
//! while a proxy is encoded.

mod render;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use app_core::media::MediaKind;
use app_core::{MediaAsset, MediaId, Project, Time};
use engine::export::encoders::EncoderCandidate;
use engine::export::plan::VideoCodec;
use engine::export::run::run_export;
use engine::media::MediaErrorKind;
use engine::media::derived::{DerivedFile, DerivedKind, DerivedStore, PartialFile, StoreError};
use engine::media::mattes::MatteStore;
use engine::media::proxy::{
    Eligibility, ProxyError, ProxyObserver, eligibility, estimated_bytes, make_proxy,
};
use engine::media::readers::PreviewSources;
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::export::EncoderProbe;
use crate::ipc::IpcError;
use crate::ipc::events::{ProxyStatesChanged, RenderCacheChanged};
use crate::ipc::types::{
    JobId, JobKind, JobStage, MediaProxy, MediaStatus, ProxyState, ProxyStates,
};
use crate::jobs::{JobContext, JobManager, JobRequest, Priority};
use crate::media_status::{self, MediaStatuses, StatusKey};
use crate::preferences::Preferences;
use crate::state::AppState;

pub use render::{RenderGpu, ShownTimeline};
use render::{RenderState, SegmentMaker};

/// How long deleting waits for the preview (and a cancelled job) to close the files.
const CLOSE_WAIT: Duration = Duration::from_secs(2);
const CLOSE_RETRY: Duration = Duration::from_millis(20);

/// An automatic proxy may take at most this share of the size limit.
const AUTO_SHARE: u64 = 4;

/// The open project and what is known about its files, read together.
#[derive(Debug, Clone)]
pub struct OpenMedia {
    /// The whole project, whatever compound clip is open.
    pub project: Arc<Project>,
    pub statuses: MediaStatuses,
}

/// What this module needs from the app. Called on worker threads.
pub trait DerivedHost: Send + Sync + 'static {
    /// `None` while the app starts.
    fn media(&self) -> Option<OpenMedia>;
    /// Hands the preview the files it may read from now on. Must not block.
    fn publish(&self, sources: PreviewSources);
    fn states_changed(&self, event: ProxyStatesChanged);
    /// The timeline the preview shows; `None` while the app starts.
    fn shown(&self) -> Option<ShownTimeline>;
    /// Where the timeline's playhead is.
    fn playhead(&self) -> Time;
    fn render_cache_changed(&self, event: RenderCacheChanged);
    /// Matte files may have come or gone, or have another store. Must not block.
    fn matte_files_changed(&self);
}

/// The app: [`AppState`], its preview and Tauri events.
#[derive(Debug)]
pub struct TauriDerivedHost {
    app: AppHandle,
}

impl TauriDerivedHost {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

impl DerivedHost for TauriDerivedHost {
    fn media(&self) -> Option<OpenMedia> {
        Some(self.app.try_state::<AppState>()?.open_media())
    }

    fn publish(&self, sources: PreviewSources) {
        if let Some(state) = self.app.try_state::<AppState>()
            && let Some(preview) = &state.preview
        {
            preview.set_sources(sources);
        }
    }

    fn states_changed(&self, event: ProxyStatesChanged) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit proxy-states-changed");
        }
    }

    fn shown(&self) -> Option<ShownTimeline> {
        Some(self.app.try_state::<AppState>()?.shown_timeline())
    }

    fn playhead(&self) -> Time {
        self.app
            .try_state::<AppState>()
            .map_or(Time::ZERO, |state| state.playhead())
    }

    fn render_cache_changed(&self, event: RenderCacheChanged) {
        if let Err(err) = event.emit(&self.app) {
            tracing::warn!(%err, "failed to emit render-cache-changed");
        }
    }

    fn matte_files_changed(&self) {
        if let Some(state) = self.app.try_state::<AppState>()
            && let Some(cutouts) = &state.cutouts
        {
            cutouts.queue_update();
        }
    }
}

/// Makes one proxy: [`make_proxy`] in the app, a fake in tests.
type Maker = dyn Fn(
        &MediaAsset,
        &[EncoderCandidate],
        PartialFile,
        &dyn ProxyObserver,
    ) -> Result<DerivedFile, ProxyError>
    + Send
    + Sync;

/// The preferences this module follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Settings {
    use_proxies: bool,
    auto_proxies: bool,
    auto_render_cache: bool,
    /// Bytes.
    limit: u64,
}

impl From<&Preferences> for Settings {
    fn from(preferences: &Preferences) -> Self {
        Self {
            use_proxies: preferences.use_proxies,
            auto_proxies: preferences.auto_proxies,
            auto_render_cache: preferences.auto_render_cache,
            limit: u64::from(preferences.video_cache_limit_gb) << 30,
        }
    }
}

/// How a job ended, as far as later decisions care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Made,
    Cancelled,
    /// The media cannot be decoded or no encoder made the file: not tried again without being
    /// asked.
    Failed,
    DiskFull,
    CacheFull,
    /// Says nothing about the media: it left the project or its file is gone.
    Moot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Queued,
    Running,
    Ended(End),
}

/// Shared by a job's body and [`State::jobs`]. Its lock is held only to read or write the phase.
#[derive(Debug, Default)]
struct Ticket {
    phase: Mutex<Phase>,
    /// Cancelled by this module, not by the user.
    withdrawn: AtomicBool,
}

impl Ticket {
    fn phase(&self) -> Phase {
        *lock(&self.phase)
    }
}

/// Owned by the job body: a body that never runs (cancelled while queued) or panics still ends its
/// ticket.
struct Token {
    derived: Arc<Derived>,
    ticket: Arc<Ticket>,
}

impl Token {
    fn set(&self, phase: Phase) {
        *lock(&self.ticket.phase) = phase;
    }
}

impl Drop for Token {
    // May run while the state is locked (a job dropped in `start_long` or `cancel`), so it only
    // queues the sync.
    fn drop(&mut self) {
        let end = match self.ticket.phase() {
            Phase::Queued => End::Cancelled,
            Phase::Running => End::Failed,
            Phase::Ended(_) => return,
        };
        self.set(Phase::Ended(end));
        self.derived.queue_sync();
    }
}

#[derive(Debug)]
struct ProxyJob {
    id: JobId,
    by_user: bool,
    ticket: Arc<Ticket>,
}

impl ProxyJob {
    fn is_withdrawn(&self) -> bool {
        self.ticket.withdrawn.load(Ordering::Relaxed)
    }

    fn withdraw(&self, jobs: &JobManager) {
        if !self.ticket.withdrawn.swap(true, Ordering::Relaxed) {
            jobs.cancel(self.id);
        }
    }
}

/// Why automatic work (proxies and rendered segments) stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// For the session.
    DiskFull,
    /// Until the limit is raised, or media is imported or opened.
    CacheFull,
}

struct State {
    settings: Settings,
    /// Unfinished proxy jobs by content hash.
    jobs: HashMap<String, ProxyJob>,
    /// Content whose proxy is on disk and can be used, as of the last sync.
    ready: HashSet<String>,
    /// Content whose proxy could not be made or read this session.
    failed: HashSet<String>,
    /// Content whose proxy the user cancelled or removed this session.
    declined: HashSet<String>,
    stop: Option<Stop>,
    /// The cache was cleared or moved: nothing automatic until the next import or open.
    suspended: bool,
    /// [`Derived::clear`] is deleting: the preview gets no files.
    clearing: bool,
    published: PreviewSources,
    reported: ProxyStates,
    render: RenderState,
}

impl State {
    fn stop_for(&mut self, end: End) {
        match end {
            End::DiskFull => self.stop = Some(Stop::DiskFull),
            End::CacheFull if self.stop.is_none() => self.stop = Some(Stop::CacheFull),
            _ => {}
        }
    }

    /// Takes over how finished jobs ended.
    fn settle(&mut self) {
        let mut ends = self.render.settle();
        let Self {
            jobs,
            failed,
            declined,
            ..
        } = self;
        jobs.retain(|hash, job| {
            let Phase::Ended(end) = job.ticket.phase() else {
                return true;
            };
            match end {
                End::Cancelled if !job.is_withdrawn() => {
                    declined.insert(hash.clone());
                }
                End::Failed => {
                    failed.insert(hash.clone());
                }
                End::Made => {
                    failed.remove(hash);
                }
                End::Cancelled | End::DiskFull | End::CacheFull | End::Moot => {}
            }
            ends.push(end);
            false
        });
        for end in ends {
            self.stop_for(end);
        }
    }

    fn automatic(&self) -> bool {
        self.settings.use_proxies
            && self.settings.auto_proxies
            && self.stop.is_none()
            && !self.suspended
            && !self.clearing
    }

    fn withdraw_all(&self, jobs: &JobManager) {
        for job in self.jobs.values() {
            job.withdraw(jobs);
        }
        self.render.withdraw_all(jobs);
    }

    fn proxy_state(&self, asset: &MediaAsset, status: MediaStatus) -> ProxyState {
        if status != MediaStatus::Online || eligible(asset) == Eligibility::No {
            return ProxyState::NotEligible;
        }
        let hash = asset.fingerprint.hash.as_str();
        let phase = self
            .jobs
            .get(hash)
            .filter(|job| !job.is_withdrawn())
            .map(|job| job.ticket.phase());
        match phase {
            Some(Phase::Queued) => ProxyState::Queued,
            Some(Phase::Running) => ProxyState::Generating,
            _ if self.ready.contains(hash) => ProxyState::Ready,
            _ if self.failed.contains(hash) => ProxyState::Failed,
            _ => ProxyState::None,
        }
    }
}

/// The store and where it is. Opened (and cleaned up) by its first use, so before any job writes.
struct Slot {
    root: PathBuf,
    store: Option<DerivedStore>,
    /// Follows `store`: it reads and writes the mattes there.
    mattes: MatteStore,
    /// The mattes got another store, or some were deleted, since the host was told last.
    mattes_changed: bool,
}

impl Slot {
    fn open(&mut self, limit: u64) -> io::Result<&DerivedStore> {
        if self.store.is_none() {
            let store = DerivedStore::open(&self.root, limit)
                .inspect_err(|err| tracing::error!(%err, root = %self.root.display(), "cannot open the video cache"))?;
            store.clean_up();
            tracing::info!(dir = %store.dir().display(), "video cache");
            self.mattes.attach(store.clone());
            self.mattes_changed = true;
            self.store = Some(store);
        }
        Ok(self.store.as_ref().expect("opened above"))
    }

    /// [`DerivedStore::make_room`] of the open store.
    fn make_room(&mut self, incoming: u64) -> Result<(), StoreError> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        let freed = store.make_room(incoming);
        // Also when it was not enough: something may be gone.
        if !matches!(freed, Ok(0)) {
            self.mattes_deleted();
        }
        freed.map(drop)
    }

    /// Files were deleted, maybe mattes too.
    fn mattes_deleted(&mut self) {
        let before = self.mattes.generation();
        self.mattes.refresh();
        self.mattes_changed |= self.mattes.generation() != before;
    }
}

/// See the module docs.
pub struct Derived {
    host: Box<dyn DerivedHost>,
    jobs: Arc<JobManager>,
    probe: Arc<EncoderProbe>,
    maker: Box<Maker>,
    segment_maker: Box<SegmentMaker>,
    /// Held during store I/O, so syncs, evictions and deletions run one after another. Never
    /// taken on the main thread or while encoding.
    slot: Mutex<Slot>,
    state: Mutex<State>,
    /// Held while proxy states are compared and sent, so two threads send them in the order of
    /// their revisions. Taken before `state`.
    reporting: Mutex<()>,
    /// A sync waits in the pool.
    sync_queued: AtomicBool,
    /// [`Derived::timeline_changed`] waits in the pool.
    follow_queued: AtomicBool,
}

impl std::fmt::Debug for Derived {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Derived").finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn eligible(asset: &MediaAsset) -> Eligibility {
    if asset.kind == MediaKind::Video {
        eligibility(&asset.info)
    } else {
        Eligibility::No
    }
}

/// The media that can have a proxy now, by content hash. Content that is offline or changed under
/// any of its items is left out.
fn usable(media: &OpenMedia) -> HashMap<&str, &MediaAsset> {
    let (online, away): (Vec<_>, Vec<_>) = media
        .project
        .media
        .iter()
        .filter(|asset| eligible(asset) != Eligibility::No)
        .partition(|asset| media.statuses.get(asset) == MediaStatus::Online);
    let mut usable: HashMap<&str, &MediaAsset> = online
        .into_iter()
        .map(|asset| (asset.fingerprint.hash.as_str(), asset))
        .collect();
    for asset in away {
        usable.remove(asset.fingerprint.hash.as_str());
    }
    usable
}

/// The project's media in the order automatic proxies are made: what the timeline uses (also
/// inside compounds) first, each part in import order.
fn timeline_first(project: &Project) -> Vec<&MediaAsset> {
    let used: HashSet<MediaId> = project
        .all_clips()
        .filter_map(|clip| clip.source.media())
        .collect();
    // A patch is small, and only right pixel by pixel.
    let mut media: Vec<_> = project
        .media
        .iter()
        .filter(|asset| !project.is_patch(asset.id))
        .collect();
    media.sort_by_key(|asset| !used.contains(&asset.id));
    media
}

/// Whether the two projects have different media files (ids, paths or contents).
pub fn media_differs(a: &Project, b: &Project) -> bool {
    let same = |a: &MediaAsset, b: &MediaAsset| {
        a.id == b.id
            && a.fingerprint.hash == b.fingerprint.hash
            && a.path.absolute == b.path.absolute
    };
    a.media.len() != b.media.len() || !a.media.iter().zip(&b.media).all(|(a, b)| same(a, b))
}

/// Deletes the file of `hash` once the preview closed it. Sources without it must be published.
fn delete_closed(store: &DerivedStore, kind: DerivedKind, hash: &str) -> io::Result<()> {
    let deadline = Instant::now() + CLOSE_WAIT;
    loop {
        match store.remove(kind, hash) {
            Err(_) if Instant::now() < deadline => std::thread::sleep(CLOSE_RETRY),
            // The sidecar goes first: a video that stays open is not served again, and the next
            // look at it or the next start deletes it.
            result => return result,
        }
    }
}

/// Why a job made nothing.
struct Problem(End, IpcError);

impl Problem {
    fn cancelled() -> Self {
        Self(End::Cancelled, IpcError::Cancelled("cancelled".into()))
    }
}

impl From<StoreError> for Problem {
    fn from(err: StoreError) -> Self {
        let message = err.to_string();
        match err {
            StoreError::DiskFull => Self(End::DiskFull, IpcError::DiskFull(message)),
            StoreError::CacheFull => Self(End::CacheFull, IpcError::CacheFull(message)),
            StoreError::Io(_) => Self(End::Failed, IpcError::Io(message)),
        }
    }
}

impl From<ProxyError> for Problem {
    fn from(err: ProxyError) -> Self {
        let message = err.to_string();
        match err {
            ProxyError::Cancelled => Self::cancelled(),
            ProxyError::Store(err) => err.into(),
            ProxyError::NotEligible => Self(End::Failed, IpcError::InvalidEdit(message)),
            ProxyError::Encoder(_) => Self(End::Failed, IpcError::Unavailable(message)),
            ProxyError::Media(err) if err.kind == MediaErrorKind::FileNotFound => {
                Self(End::Moot, IpcError::FileNotFound(message))
            }
            ProxyError::Media(_) => Self(End::Failed, IpcError::Io(message)),
        }
    }
}

/// A job as the makers of preview copies and of larger videos see it.
pub(crate) struct Observer<'a>(pub &'a JobContext);

impl ProxyObserver for Observer<'_> {
    fn cancel_flag(&self) -> &AtomicBool {
        self.0.cancel_flag()
    }

    fn progress(&self, done: f32) {
        self.0.set_progress((done * 1000.0) as usize, 1000);
    }

    fn checkpoint(&self) {
        // Also when the app closes, which does not set the flag.
        if self.0.checkpoint().is_err() {
            self.0.cancel_flag().store(true, Ordering::Relaxed);
        }
    }
}

impl Derived {
    /// Does nothing (not even open the store) until the first [`Self::queue_sync`].
    pub fn new(
        host: impl DerivedHost,
        jobs: Arc<JobManager>,
        probe: Arc<EncoderProbe>,
        preferences: &Preferences,
        cache_root: PathBuf,
        mattes: MatteStore,
    ) -> Arc<Self> {
        Self::with_maker(
            host,
            jobs,
            probe,
            preferences,
            cache_root,
            mattes,
            (Box::new(make_proxy), Box::new(run_export)),
        )
    }

    fn with_maker(
        host: impl DerivedHost,
        jobs: Arc<JobManager>,
        probe: Arc<EncoderProbe>,
        preferences: &Preferences,
        cache_root: PathBuf,
        mattes: MatteStore,
        (maker, segment_maker): (Box<Maker>, Box<SegmentMaker>),
    ) -> Arc<Self> {
        Arc::new(Self {
            host: Box::new(host),
            jobs,
            probe,
            maker,
            segment_maker,
            slot: Mutex::new(Slot {
                root: cache_root,
                store: None,
                mattes,
                mattes_changed: false,
            }),
            reporting: Mutex::default(),
            state: Mutex::new(State {
                settings: preferences.into(),
                jobs: HashMap::new(),
                ready: HashSet::new(),
                failed: HashSet::new(),
                declined: HashSet::new(),
                stop: None,
                suspended: false,
                clearing: false,
                published: PreviewSources::default(),
                reported: ProxyStates::default(),
                render: RenderState::default(),
            }),
            sync_queued: AtomicBool::new(false),
            follow_queued: AtomicBool::new(false),
        })
    }

    /// The project's media or their statuses changed: [`Self::sync`] soon, on the pool. Cheap;
    /// calls before it runs count as one.
    pub fn queue_sync(self: &Arc<Self>) {
        if self.sync_queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let this = Arc::clone(self);
        self.jobs.spawner().run(Priority::Interactive, move || {
            // Before reading anything: a later change queues another sync.
            this.sync_queued.store(false, Ordering::Release);
            this.sync();
        });
    }

    /// Media was imported or relinked, or a project was opened: automatic work may run again
    /// after a cleared or full cache.
    pub fn media_arrived(self: &Arc<Self>) {
        {
            let mut state = lock(&self.state);
            state.suspended = false;
            state.render.suspended = false;
            if state.stop == Some(Stop::CacheFull) {
                state.stop = None;
            }
        }
        self.queue_sync();
    }

    /// Brings the preview's sources, the jobs and the reported states in line with the project,
    /// the preferences and the store. Blocks on disk I/O.
    fn sync(self: &Arc<Self>) {
        self.sync_without(&mut lock(&self.slot), &HashSet::new());
    }

    /// [`Self::sync`] as if the files of `leaving` did not exist (they are deleted next).
    fn sync_without(self: &Arc<Self>, slot: &mut Slot, leaving: &HashSet<String>) {
        let Some(media) = self.host.media() else {
            return;
        };
        let usable = usable(&media);
        let (settings, wanted, wanted_segments) = {
            let mut state = lock(&self.state);
            state.settle();
            let automatic = state.automatic();
            for (hash, job) in &state.jobs {
                if !usable.contains_key(hash.as_str()) || !(job.by_user || automatic) {
                    job.withdraw(&self.jobs);
                }
            }
            let wanted: Vec<String> = usable
                .keys()
                .filter(|&&hash| {
                    !state.clearing && !state.failed.contains(hash) && !leaving.contains(hash)
                })
                .map(|&hash| hash.to_owned())
                .collect();
            state.stop_unwanted_render(&self.jobs);
            let mut segments = state.render.look_up(&media, leaving);
            if state.clearing {
                segments.clear();
            }
            (state.settings, wanted, segments)
        };
        let _ = slot.open(settings.limit);
        if std::mem::take(&mut slot.mattes_changed) {
            self.host.matte_files_changed();
        }
        let store = slot.store.as_ref();
        let look_up = |kind, hashes: Vec<String>| -> HashMap<String, DerivedFile> {
            hashes
                .into_iter()
                .filter_map(|hash| Some((store?.get(kind, &hash)?, hash)))
                .map(|(file, hash)| (hash, file))
                .collect()
        };
        let ready = look_up(DerivedKind::Proxy, wanted);
        let segments = look_up(DerivedKind::Render, wanted_segments);

        let mut state = lock(&self.state);
        state.ready = ready.keys().cloned().collect();
        state.render.set_ready(segments);
        let proxies = if settings.use_proxies {
            ready
        } else {
            HashMap::new()
        };
        self.publish(store, &mut state, proxies);
        if store.is_some() && state.automatic() {
            for asset in timeline_first(&media.project) {
                let hash = asset.fingerprint.hash.as_str();
                if eligible(asset) == Eligibility::Heavy
                    && usable.contains_key(hash)
                    && estimated_bytes(&asset.info) <= settings.limit / AUTO_SHARE
                    && !leaving.contains(hash)
                    && !state.ready.contains(hash)
                    && !state.jobs.contains_key(hash)
                    && !state.failed.contains(hash)
                    && !state.declined.contains(hash)
                {
                    self.start(&mut state, asset, false);
                }
            }
        }
        drop(state);
        self.report_for(&media);
        self.report_render();
        self.follow_timeline();
    }

    /// Hands the preview `proxies` and the segments that are ready, if that is a change. The
    /// caller holds the slot, so files are pinned before anything can evict them.
    fn publish(
        &self,
        store: Option<&DerivedStore>,
        state: &mut State,
        proxies: HashMap<String, DerivedFile>,
    ) {
        let sources = PreviewSources {
            proxies,
            segments: state.render.segment_map(),
        };
        // Pinned before published. Pins belong to the store, which may be a new one.
        if let Some(store) = store {
            store.set_pinned(DerivedKind::Proxy, sources.proxies.keys().cloned());
            store.set_pinned(DerivedKind::Render, state.render.ready_hashes().cloned());
        }
        if state.published != sources {
            state.published = sources.clone();
            self.host.publish(sources);
        }
    }

    /// Sends the states of all media if one changed.
    fn report(&self) {
        if let Some(media) = self.host.media() {
            self.report_for(&media);
        }
    }

    fn report_for(&self, media: &OpenMedia) {
        let _in_order = lock(&self.reporting);
        let states = {
            let mut state = lock(&self.state);
            let now: Vec<MediaProxy> = media
                .project
                .media
                .iter()
                .map(|asset| MediaProxy {
                    id: asset.id,
                    state: state.proxy_state(asset, media.statuses.get(asset)),
                })
                .collect();
            if state.reported.media == now {
                return;
            }
            state.reported.revision += 1;
            state.reported.media = now;
            state.reported.clone()
        };
        self.host.states_changed(ProxyStatesChanged(states));
    }

    /// The states last sent as `proxy-states-changed`.
    pub fn states(&self) -> ProxyStates {
        lock(&self.state).reported.clone()
    }

    /// Queues the proxy job of `asset`, or moves the live one to the front for the user.
    fn start(self: &Arc<Self>, state: &mut State, asset: &MediaAsset, by_user: bool) -> JobId {
        let hash = asset.fingerprint.hash.clone();
        let ticket = Arc::new(Ticket::default());
        let token = Token {
            derived: Arc::clone(self),
            ticket: Arc::clone(&ticket),
        };
        let request = JobRequest::new(JobKind::Proxy, JobStage::MakingProxy)
            .subject(Some(asset.file_name().to_owned()))
            .key(hash.clone())
            .priority(if by_user {
                Priority::Interactive
            } else {
                Priority::Background
            });
        let content = hash.clone();
        let id = self.jobs.start_long(request, move |ctx| {
            Arc::clone(&token.derived).run(ctx, &token, &content);
        });
        match state.jobs.get_mut(&hash) {
            Some(job) if job.id == id => job.by_user |= by_user,
            // The body was dropped unused: `id` is a job that is just finishing.
            _ if ticket.phase() == Phase::Ended(End::Cancelled) => {}
            _ => {
                state.jobs.insert(
                    hash,
                    ProxyJob {
                        id,
                        by_user,
                        ticket,
                    },
                );
            }
        }
        id
    }

    /// The job, on the thread of the derived lane.
    fn run(self: &Arc<Self>, ctx: JobContext, token: &Token, hash: &str) {
        token.set(Phase::Running);
        self.report();
        let (end, result) = match self.make(&ctx, hash) {
            Ok(()) => (End::Made, Ok(())),
            Err(Problem(end, err)) => (end, Err(err)),
        };
        token.set(Phase::Ended(end));
        // Published before `job-finished`.
        self.sync();
        ctx.finish(result);
    }

    fn make(&self, ctx: &JobContext, hash: &str) -> Result<(), Problem> {
        // The project may have been relinked while the job waited.
        let media = self.host.media();
        let asset = media
            .as_ref()
            .and_then(|media| usable(media).get(hash).copied())
            .ok_or_else(|| {
                let message = "the media is not in the project any more";
                Problem(End::Moot, IpcError::Cancelled(message.into()))
            })?;
        // The file is stored under the content the project expects, so it must be made from it.
        self.check_original(ctx, asset)?;
        let encoders = self.encoders(ctx)?;
        let (store, out) = {
            let mut slot = lock(&self.slot);
            if ctx.is_cancelled() {
                return Err(Problem::cancelled());
            }
            let limit = lock(&self.state).settings.limit;
            let store = slot.open(limit).map_err(StoreError::from)?.clone();
            if store.get(DerivedKind::Proxy, hash).is_some() {
                return Ok(());
            }
            slot.make_room(estimated_bytes(&asset.info))?;
            let out = store
                .begin(DerivedKind::Proxy, hash)
                .map_err(StoreError::from)?;
            (store, out)
        };
        (self.maker)(asset, &encoders, out, &Observer(ctx))?;
        // Cancelled during the last frames, or the original was overwritten meanwhile.
        let kept = if ctx.is_cancelled() {
            Err(Problem::cancelled())
        } else {
            self.check_original(ctx, asset)
        };
        if kept.is_err()
            && let Err(err) = store.remove(DerivedKind::Proxy, hash)
        {
            tracing::warn!(%err, hash, "cannot delete an unwanted proxy");
        }
        kept
    }

    /// The H.264 encoders to try, in order; never an empty list. Waits for the session's probe.
    fn encoders(&self, ctx: &JobContext) -> Result<Vec<EncoderCandidate>, Problem> {
        let report = self
            .probe
            .report_or_start(&self.jobs)
            .or_else(|| self.probe.wait(|| ctx.is_cancelled()))
            .ok_or_else(Problem::cancelled)?;
        let encoders = report.candidates(VideoCodec::H264, None);
        if encoders.is_empty() {
            let message = "no H.264 encoder is available";
            return Err(Problem(End::Failed, IpcError::Unavailable(message.into())));
        }
        Ok(encoders)
    }

    /// `Err` (and the media's status recorded) unless the original is there and unchanged.
    fn check_original(&self, ctx: &JobContext, asset: &MediaAsset) -> Result<(), Problem> {
        let status = media_status::check(asset);
        let path = &asset.path.absolute;
        let error = match status {
            MediaStatus::Online => return Ok(()),
            MediaStatus::Offline => IpcError::FileNotFound(format!("{path} is missing")),
            MediaStatus::Changed => IpcError::Unavailable(format!("{path} has other content")),
        };
        ctx.host()
            .media_status(vec![(StatusKey::of(asset), status)]);
        Err(Problem(End::Moot, error))
    }

    /// `ids` in the project, each once. An empty list or an unknown id is `invalidEdit`.
    fn assets<'a>(media: &'a OpenMedia, ids: &[MediaId]) -> Result<Vec<&'a MediaAsset>, IpcError> {
        if ids.is_empty() {
            return Err(IpcError::InvalidEdit("no media given".into()));
        }
        let mut seen = HashSet::new();
        ids.iter()
            .filter(|&&id| seen.insert(id))
            .map(|&id| {
                media.project.media_asset(id).ok_or_else(|| {
                    IpcError::InvalidEdit(format!("media {id} is not in the project"))
                })
            })
            .collect()
    }

    fn open_media(&self) -> Result<OpenMedia, IpcError> {
        self.host
            .media()
            .ok_or_else(|| IpcError::Unavailable("the app is starting".into()))
    }

    /// Makes proxies because the user asked (`generate_proxies`): ahead of automatic jobs, and
    /// whatever failed or was cancelled before. Returns the jobs; media whose proxy is ready has
    /// none. Does no file I/O.
    pub fn generate(self: &Arc<Self>, ids: &[MediaId]) -> Result<Vec<JobId>, IpcError> {
        let media = self.open_media()?;
        let assets = Self::assets(&media, ids)?;
        for asset in &assets {
            if eligible(asset) == Eligibility::No {
                let message = format!("media {} cannot have a proxy", asset.id);
                return Err(IpcError::InvalidEdit(message));
            }
            if media.statuses.get(asset) != MediaStatus::Online {
                let message = format!("the file of media {} is missing or changed", asset.id);
                return Err(IpcError::Unavailable(message));
            }
        }
        let mut started = Vec::new();
        {
            let mut state = lock(&self.state);
            if state.clearing {
                return Err(IpcError::Busy("the cache is being cleared".into()));
            }
            state.settle();
            for asset in assets {
                let hash = &asset.fingerprint.hash;
                if state.ready.contains(hash) {
                    continue;
                }
                state.declined.remove(hash);
                state.failed.remove(hash);
                started.push(self.start(&mut state, asset, true));
            }
        }
        self.report();
        Ok(started)
    }

    /// Deletes the proxies of `ids` and stops their jobs (`remove_proxies`); they are not made
    /// again this session without being asked. Blocks: call it on a worker.
    pub fn remove(self: &Arc<Self>, ids: &[MediaId]) -> Result<(), IpcError> {
        let media = self.open_media()?;
        let hashes: HashSet<String> = Self::assets(&media, ids)?
            .into_iter()
            .filter(|asset| eligible(asset) != Eligibility::No)
            .map(|asset| asset.fingerprint.hash.clone())
            .collect();
        {
            let mut state = lock(&self.state);
            for hash in &hashes {
                state.declined.insert(hash.clone());
                state.failed.remove(hash);
                if let Some(job) = state.jobs.get(hash) {
                    job.withdraw(&self.jobs);
                }
            }
        }
        let mut slot = lock(&self.slot);
        self.sync_without(&mut slot, &hashes);
        self.delete(&slot, DerivedKind::Proxy, &hashes);
        self.sync_without(&mut slot, &HashSet::new());
        Ok(())
    }

    /// Deletes files the published sources do not name any more.
    fn delete(&self, slot: &Slot, kind: DerivedKind, hashes: &HashSet<String>) {
        let Some(store) = &slot.store else {
            return;
        };
        for hash in hashes {
            if let Err(err) = delete_closed(store, kind, hash) {
                tracing::warn!(%err, ?kind, hash, "cannot delete a derived file yet");
            }
        }
    }

    /// The preview could not read the proxy or segment `hash` and draws without it: deletes it on
    /// the pool. It is not made again this session without being asked. Never blocks.
    pub fn file_failed(self: &Arc<Self>, hash: String) {
        tracing::warn!(hash, "the preview cannot read a derived file");
        let this = Arc::clone(self);
        self.jobs.spawner().run(Priority::Interactive, move || {
            let kind = {
                let mut state = lock(&this.state);
                if state.render.knows(&hash) {
                    state.render.fail(&hash);
                    DerivedKind::Render
                } else {
                    state.failed.insert(hash.clone());
                    DerivedKind::Proxy
                }
            };
            let mut slot = lock(&this.slot);
            this.sync_without(&mut slot, &HashSet::new());
            this.delete(&slot, kind, &HashSet::from([hash]));
        });
    }

    /// New preferences are in effect; `cache_root` is the folder they give. Blocks: call it on a
    /// worker. The proxies of another cache folder stay there, unused.
    pub fn apply(self: &Arc<Self>, preferences: &Preferences, cache_root: &Path) {
        self.apply_settings(preferences.into(), cache_root);
    }

    fn apply_settings(self: &Arc<Self>, settings: Settings, cache_root: &Path) {
        let mut slot = lock(&self.slot);
        let moved = slot.root != cache_root;
        let previous = {
            let mut state = lock(&self.state);
            let previous = std::mem::replace(&mut state.settings, settings);
            if settings.limit > previous.limit && state.stop == Some(Stop::CacheFull) {
                state.stop = None;
            }
            if moved {
                state.suspended = true;
                state.render.suspended = true;
                state.withdraw_all(&self.jobs);
            }
            previous
        };
        if moved {
            slot.root = cache_root.to_owned();
            slot.store = None;
        }
        if let Some(store) = &slot.store {
            store.set_limit(settings.limit);
        }
        self.sync_without(&mut slot, &HashSet::new());
        // After the sync: files that proxies turned off just now are not pinned any more.
        if settings.limit < previous.limit
            && let Some(store) = &slot.store
        {
            match store.evict(0) {
                Ok(0) => {}
                Ok(bytes) => {
                    tracing::info!(bytes, "video cache trimmed to the new limit");
                    slot.mattes_deleted();
                    self.sync_without(&mut slot, &HashSet::new());
                }
                Err(err) => tracing::warn!(%err, "cannot trim the video cache"),
            }
        }
    }

    /// Clear cache: stops the jobs, takes the files from the preview, waits until both let go of
    /// them, deletes them, then runs `delete` (the rest of the cache folder). Automatic proxies
    /// wait for the next import or open, or clearing would fill the disk again. Blocks.
    pub fn clear<T>(self: &Arc<Self>, delete: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        {
            let mut state = lock(&self.state);
            state.clearing = true;
            state.suspended = true;
            state.render.suspended = true;
            state.withdraw_all(&self.jobs);
        }
        self.sync();
        let deadline = Instant::now() + CLOSE_WAIT;
        // Without the slot: a job may be waiting for it.
        while self.has_jobs() && Instant::now() < deadline {
            std::thread::sleep(CLOSE_RETRY);
        }
        let mut slot = lock(&self.slot);
        if let Some(store) = slot.store.take() {
            while let Err(err) = store.clear() {
                if Instant::now() >= deadline {
                    tracing::warn!(%err, "some video cache files are still in use");
                    break;
                }
                std::thread::sleep(CLOSE_RETRY);
            }
        }
        let result = delete();
        slot.mattes_deleted();
        lock(&self.state).clearing = false;
        // Opens the store again: `delete` removed its folders.
        self.sync_without(&mut slot, &HashSet::new());
        result
    }

    fn has_jobs(&self) -> bool {
        let mut state = lock(&self.state);
        state.settle();
        !state.jobs.is_empty() || state.render.has_jobs()
    }
}

#[cfg(test)]
pub(crate) mod tests;
