//! The rules of [`Derived`] with a fake proxy maker, and one real proxy through the job lane.

use std::sync::OnceLock;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::Receiver;

use app_core::command::{AddMedia, RemoveMedia};
use app_core::media::{MediaPath, samples};
use app_core::{Clip, Document, Timeline};
use engine::export::encoders::{EncoderFilter, EncoderKind, OptionSet, ProbeReport};
use engine::media::mattes::{ChunkBuilder, MatteKey, Need, chunk_start};

use super::*;
use crate::ipc::events::JobFinished;
use crate::ipc::types::RenderCacheView;
use crate::jobs::HoldReason;
use crate::jobs::tests::{FakeHost, Recorded};
use crate::media_status::tests::asset_for;

pub(crate) fn open_h264(_: &EncoderFilter) -> ProbeReport {
    ProbeReport::run_with(&EncoderFilter::default(), |kind, _| match kind {
        EncoderKind::OpenH264 => Ok(OptionSet::Full),
        _ => Err(engine::export::encoders::EncoderError::NotInBuild("fake")),
    })
}

pub(crate) fn test_gpu() -> Arc<engine::render::GpuContext> {
    static GPU: OnceLock<Arc<engine::render::GpuContext>> = OnceLock::new();
    let new = || engine::render::GpuContext::for_tests().expect("the test GPU");
    Arc::clone(GPU.get_or_init(|| Arc::new(new())))
}

/// [`DerivedHost`] over the document of a [`FakeHost`].
#[derive(Clone)]
pub(super) struct Host {
    pub app: Arc<FakeHost>,
    pub published: Arc<Mutex<Vec<PreviewSources>>>,
    states: Arc<Mutex<Vec<ProxyStates>>>,
    /// The render cache does nothing without one.
    pub gpu: Option<RenderGpu>,
    pub revision: Arc<AtomicU64>,
    pub playhead: Arc<Mutex<Time>>,
    pub luts: engine::render::LutStore,
    pub mattes: MatteStore,
    /// How often it heard that matte files changed.
    pub matte_changes: Arc<AtomicU64>,
    pub views: Arc<Mutex<Vec<RenderCacheView>>>,
}

impl Host {
    pub fn new(app: Arc<FakeHost>, gpu: Option<RenderGpu>) -> Self {
        Self {
            app,
            gpu,
            published: Arc::default(),
            states: Arc::default(),
            revision: Arc::new(AtomicU64::new(1)),
            playhead: Arc::default(),
            luts: Default::default(),
            mattes: Default::default(),
            matte_changes: Arc::default(),
            views: Arc::default(),
        }
    }
}

impl DerivedHost for Host {
    fn media(&self) -> Option<OpenMedia> {
        Some(OpenMedia {
            project: lock(&self.app.document).root_snapshot(),
            statuses: lock(&self.app.statuses).clone(),
        })
    }

    fn publish(&self, sources: PreviewSources) {
        let segments = sources.segments.iter().flat_map(|map| &map.ready);
        for file in sources.proxies.values().chain(segments.map(|(_, f)| f)) {
            assert!(file.path.is_file(), "published files exist");
        }
        lock(&self.published).push(sources);
    }

    fn states_changed(&self, event: ProxyStatesChanged) {
        lock(&self.states).push(event.0);
    }

    fn shown(&self) -> Option<ShownTimeline> {
        Some(ShownTimeline {
            project: lock(&self.app.document).snapshot(),
            revision: self.revision.load(Ordering::Relaxed),
            luts: self.luts.clone(),
            mattes: self.mattes.clone(),
            fonts: engine::text::FontLibraryHandle::empty(),
            catalog: Arc::default(),
            gpu: self.gpu.clone(),
        })
    }

    fn playhead(&self) -> Time {
        *lock(&self.playhead)
    }

    fn render_cache_changed(&self, event: RenderCacheChanged) {
        lock(&self.views).push(event.0);
    }

    fn matte_files_changed(&self) {
        self.matte_changes.fetch_add(1, Ordering::Relaxed);
    }
}

/// What the fake maker does.
#[derive(Default)]
struct Script {
    /// Names of the media made, in order.
    made: Mutex<Vec<String>>,
    /// While set, a job stays inside the maker (and can be cancelled there).
    hold: AtomicBool,
    fail: Mutex<Option<fn() -> ProxyError>>,
}

fn fake_maker(script: Arc<Script>) -> Box<Maker> {
    Box::new(move |asset, encoders, out, obs| {
        assert!(!encoders.is_empty());
        lock(&script.made).push(asset.file_name().to_owned());
        while script.hold.load(Ordering::Relaxed) {
            if obs.cancel_flag().load(Ordering::Relaxed) {
                return Err(ProxyError::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        obs.checkpoint();
        if let Some(fail) = *lock(&script.fail) {
            return Err(fail());
        }
        std::fs::write(out.path(), b"a proxy").expect("write");
        out.commit(Time::ZERO, (1920, 1080), 1)
            .map_err(ProxyError::Store)
    })
}

struct Fixture {
    dir: tempfile::TempDir,
    host: Host,
    jobs: Arc<JobManager>,
    derived: Arc<Derived>,
    script: Arc<Script>,
    preferences: Preferences,
    _finished: Receiver<JobId>,
}

impl Fixture {
    fn new() -> Self {
        let preferences = Preferences::default();
        let dir = tempfile::tempdir().unwrap();
        let (app, finished) = FakeHost::new();
        let jobs = Arc::new(JobManager::with_workers(app.clone(), 1));
        let host = Host::new(app, None);
        let script = Arc::<Script>::default();
        let derived = Derived::with_maker(
            host.clone(),
            Arc::clone(&jobs),
            Arc::new(EncoderProbe::with_runner(open_h264)),
            &preferences,
            dir.path().join("cache"),
            host.mattes.clone(),
            (
                fake_maker(Arc::clone(&script)),
                Box::new(|_, _, _| unreachable!("no GPU, no segments")),
            ),
        );
        Self {
            dir,
            host,
            jobs,
            derived,
            script,
            preferences,
            _finished: finished,
        }
    }

    /// An existing file described as 4K (heavy) or 1080p video.
    fn video(&self, name: &str, heavy: bool) -> MediaAsset {
        let path = self.dir.path().join(name);
        std::fs::write(&path, format!("content of {name}")).unwrap();
        let mut asset = asset_for(&path, 1);
        if heavy {
            let video = asset.info.video.as_mut().unwrap();
            (video.width, video.height) = (3840, 2160);
        }
        asset
    }

    fn add(&self, assets: &[MediaAsset]) {
        lock(&self.host.app.document)
            .execute(Box::new(AddMedia::new(assets.to_vec())))
            .unwrap();
    }

    fn open(&self, project: Project) {
        *lock(&self.host.app.document) = Document::new(project);
        self.derived.media_arrived();
    }

    fn import(&self, assets: &[MediaAsset]) {
        self.add(assets);
        self.derived.media_arrived();
    }

    fn set_status(&self, asset: &MediaAsset, status: MediaStatus) {
        lock(&self.host.app.statuses).apply(vec![(StatusKey::of(asset), status)]);
        self.derived.queue_sync();
    }

    /// Keeps the derived lane from starting jobs, so they stay queued.
    fn hold_lane(&self, held: bool) {
        self.jobs.hold(HoldReason::Export, held);
    }

    fn state(&self, asset: &MediaAsset) -> Option<ProxyState> {
        let states = self.derived.states();
        Some(states.media.iter().find(|m| m.id == asset.id)?.state)
    }

    fn wait_state(&self, asset: &MediaAsset, state: ProxyState) {
        until(&format!("{} is {state:?}", asset.file_name()), || {
            self.state(asset) == Some(state)
        });
    }

    fn wait_jobs_end(&self) {
        until("no proxy job", || {
            self.jobs.list().jobs.is_empty() && !self.derived.has_jobs()
        });
        self.derived.sync();
    }

    /// Hashes in the sources published last.
    fn sources(&self) -> HashSet<String> {
        lock(&self.host.published)
            .last()
            .map(|sources| sources.proxies.keys().cloned().collect())
            .unwrap_or_default()
    }

    fn made(&self) -> Vec<String> {
        lock(&self.script.made).clone()
    }

    fn file(&self, asset: &MediaAsset) -> PathBuf {
        let name = format!("{}.mp4", asset.fingerprint.hash);
        self.root().join("video/v1/proxies").join(name)
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("cache")
    }

    fn apply(&mut self, edit: impl FnOnce(&mut Preferences)) {
        edit(&mut self.preferences);
        self.derived.apply(&self.preferences, &self.root());
    }

    fn result(&self, id: JobId) -> Result<(), IpcError> {
        self.jobs
            .wait(id, Duration::from_secs(30))
            .expect("the job finished")
    }
}

pub(super) fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn hash(asset: &MediaAsset) -> String {
    asset.fingerprint.hash.clone()
}

fn hashes(assets: &[&MediaAsset]) -> HashSet<String> {
    assets.iter().map(|asset| hash(asset)).collect()
}

#[test]
fn heavy_media_gets_a_proxy_after_import_and_the_project_is_not_edited() {
    let f = Fixture::new();
    let (heavy, light) = (f.video("4k.mp4", true), f.video("hd.mp4", false));
    let song = samples::audio(9);
    f.import(&[heavy.clone(), light.clone(), song.clone()]);
    let position = lock(&f.host.app.document).position();
    f.wait_state(&heavy, ProxyState::Ready);
    assert_eq!(f.made(), ["4k.mp4"]);
    assert_eq!(f.sources(), hashes(&[&heavy]));
    assert_eq!(f.state(&light), Some(ProxyState::None));
    assert_eq!(f.state(&song), Some(ProxyState::NotEligible));
    assert_eq!(lock(&f.host.app.document).position(), position);
    assert_eq!(f.host.app.changes.load(Ordering::Relaxed), 0);

    // Every state on the way was sent, with growing revisions.
    let states = lock(&f.host.states).clone();
    assert!(states.windows(2).all(|w| w[0].revision < w[1].revision));
    let seen: Vec<_> = states.iter().map(|s| s.media[0].state).collect();
    assert!(seen.contains(&ProxyState::Generating), "{seen:?}");
}

#[test]
fn media_on_the_timeline_goes_first_also_inside_a_compound() {
    let f = Fixture::new();
    let assets: Vec<_> = ["a.mp4", "b.mp4", "c.mp4"]
        .iter()
        .map(|name| f.video(name, true))
        .collect();
    let mut project = Project::new("Test");
    project.media = assets.clone();
    let mut clip = Clip::color(
        "c",
        Time::ZERO,
        Time::from_seconds(1),
        app_core::Rgba8::BLACK,
    );
    clip.source = app_core::ClipSource::media_at(assets[2].id, Time::ZERO);
    let mut track = app_core::Track::new(app_core::TrackKind::Video, "Video 1");
    track.clips = vec![clip];
    let inner = Timeline {
        main_track: track.id,
        magnetic: false,
        tracks: vec![track],
        markers: Vec::new(),
    };
    project.tracks[0].clips = vec![Clip::compound("Compound", Time::ZERO, inner)];
    f.open(project);
    for asset in &assets {
        f.wait_state(asset, ProxyState::Ready);
    }
    assert_eq!(f.made(), ["c.mp4", "a.mp4", "b.mp4"]);
}

#[test]
fn asking_twice_gives_one_job_and_moves_it_to_the_front() {
    let f = Fixture::new();
    f.hold_lane(true);
    let (a, b) = (f.video("a.mp4", true), f.video("b.mp4", true));
    f.import(&[a.clone(), b.clone()]);
    f.wait_state(&b, ProxyState::Queued);
    let queued = f.jobs.list().jobs;
    assert_eq!(queued.len(), 2);
    let ids = f.derived.generate(&[b.id, b.id]).unwrap();
    assert_eq!(ids, [queued[1].id], "the automatic job");
    assert_eq!(f.derived.generate(&[b.id]).unwrap(), ids);
    assert_eq!(f.jobs.list().jobs.len(), 2);

    f.hold_lane(false);
    f.wait_state(&a, ProxyState::Ready);
    assert_eq!(f.made(), ["b.mp4", "a.mp4"]);
    assert_eq!(f.derived.generate(&[b.id]).unwrap(), [], "ready: no job");
}

#[test]
fn generate_rejects_what_cannot_have_a_proxy() {
    let f = Fixture::new();
    let (video, song) = (f.video("hd.mp4", false), samples::audio(9));
    f.import(&[video.clone(), song.clone()]);
    let kind = |ids: &[MediaId]| f.derived.generate(ids).unwrap_err();
    assert!(matches!(kind(&[]), IpcError::InvalidEdit(_)));
    assert!(matches!(kind(&[MediaId::new()]), IpcError::InvalidEdit(_)));
    assert!(matches!(
        kind(&[video.id, song.id]),
        IpcError::InvalidEdit(_)
    ));
    f.set_status(&video, MediaStatus::Offline);
    assert!(matches!(kind(&[video.id]), IpcError::Unavailable(_)));
    assert!(f.jobs.list().jobs.is_empty(), "all or nothing");
}

#[test]
fn a_cancelled_proxy_is_not_made_again_without_being_asked() {
    let f = Fixture::new();
    // Once while queued, once while running.
    f.hold_lane(true);
    let (a, b) = (f.video("a.mp4", true), f.video("b.mp4", true));
    f.import(&[a.clone(), b.clone()]);
    f.wait_state(&b, ProxyState::Queued);
    let jobs = f.jobs.list().jobs;
    f.jobs.cancel(jobs[0].id);
    f.wait_state(&a, ProxyState::None);
    f.script.hold.store(true, Ordering::Relaxed);
    f.hold_lane(false);
    f.wait_state(&b, ProxyState::Generating);
    until("it encodes", || !f.made().is_empty());
    f.jobs.cancel(jobs[1].id);
    f.wait_state(&b, ProxyState::None);
    assert!(matches!(f.result(jobs[1].id), Err(IpcError::Cancelled(_))));

    f.script.hold.store(false, Ordering::Relaxed);
    f.derived.media_arrived();
    f.wait_jobs_end();
    assert_eq!(f.made(), ["b.mp4"], "only the one that was cancelled");
    assert!(!f.file(&b).exists());

    let ids = f.derived.generate(&[a.id]).unwrap();
    f.result(ids[0]).unwrap();
    assert_eq!(f.state(&a), Some(ProxyState::Ready));
}

#[test]
fn a_removed_proxy_leaves_the_preview_and_the_disk_and_stays_away() {
    let f = Fixture::new();
    let a = f.video("a.mp4", true);
    f.import(std::slice::from_ref(&a));
    f.wait_state(&a, ProxyState::Ready);
    assert!(f.file(&a).is_file());
    f.derived.remove(&[a.id]).unwrap();
    assert!(!f.file(&a).exists());
    assert!(f.sources().is_empty());
    assert_eq!(f.state(&a), Some(ProxyState::None));
    f.derived.media_arrived();
    f.wait_jobs_end();
    assert_eq!(f.made().len(), 1);
    assert!(matches!(
        f.derived.remove(&[MediaId::new()]),
        Err(IpcError::InvalidEdit(_))
    ));
}

#[test]
fn removing_stops_the_running_job() {
    let f = Fixture::new();
    f.script.hold.store(true, Ordering::Relaxed);
    let a = f.video("a.mp4", true);
    f.import(std::slice::from_ref(&a));
    f.wait_state(&a, ProxyState::Generating);
    until("it encodes", || !f.made().is_empty());
    f.derived.remove(&[a.id]).unwrap();
    assert_eq!(f.state(&a), Some(ProxyState::None));
    f.wait_jobs_end();
    assert!(!f.file(&a).exists());
    assert_eq!(f.made().len(), 1);
}

#[test]
fn offline_and_changed_media_does_not_use_its_proxy_and_a_relink_does_again() {
    let f = Fixture::new();
    let a = f.video("a.mp4", true);
    f.import(std::slice::from_ref(&a));
    f.wait_state(&a, ProxyState::Ready);
    for status in [MediaStatus::Offline, MediaStatus::Changed] {
        f.set_status(&a, status);
        f.wait_state(&a, ProxyState::NotEligible);
        assert!(f.sources().is_empty(), "{status:?}");
        f.set_status(&a, MediaStatus::Online);
        f.wait_state(&a, ProxyState::Ready);
        assert_eq!(f.sources(), hashes(&[&a]));
    }

    // The same content somewhere else keeps the proxy, although the old path is offline.
    f.set_status(&a, MediaStatus::Offline);
    let moved_to = f.dir.path().join("moved.mp4");
    std::fs::rename(&a.path.absolute, &moved_to).unwrap();
    let mut moved = a.clone();
    moved.path = MediaPath::absolute(moved_to.to_string_lossy());
    let mut project = Project::new("Test");
    project.media = vec![moved.clone()];
    f.open(project.clone());
    f.wait_state(&moved, ProxyState::Ready);
    // Other content does not get the old proxy, but one of its own.
    let mut other = f.video("other.mp4", true);
    other.id = a.id;
    project.media = vec![other.clone()];
    f.open(project);
    until("the other proxy", || f.sources() == hashes(&[&other]));
    assert_eq!(f.made(), ["a.mp4", "other.mp4"]);
}

#[test]
fn a_file_that_is_gone_or_overwritten_is_found_by_the_job() {
    let f = Fixture::new();
    let (gone, changed) = (f.video("gone.mp4", true), f.video("changed.mp4", true));
    std::fs::remove_file(&gone.path.absolute).unwrap();
    std::fs::write(&changed.path.absolute, "something else entirely").unwrap();
    f.import(&[gone.clone(), changed.clone()]);
    f.wait_state(&gone, ProxyState::NotEligible);
    f.wait_state(&changed, ProxyState::NotEligible);
    f.wait_jobs_end();
    assert!(f.made().is_empty());
    let statuses = lock(&f.host.app.statuses).clone();
    assert_eq!(statuses.get(&gone), MediaStatus::Offline);
    assert_eq!(statuses.get(&changed), MediaStatus::Changed);
    // Not a failure of the proxy: it comes when the file does.
    std::fs::write(&gone.path.absolute, "content of gone.mp4").unwrap();
    f.set_status(&gone, MediaStatus::Online);
    f.wait_state(&gone, ProxyState::Ready);
}

#[test]
fn a_proxy_the_preview_cannot_read_is_deleted_and_not_remade_by_itself() {
    let f = Fixture::new();
    let a = f.video("a.mp4", true);
    f.import(std::slice::from_ref(&a));
    f.wait_state(&a, ProxyState::Ready);
    // Windows cannot delete it while the preview has it open.
    let open = std::fs::File::open(f.file(&a)).unwrap();
    f.derived.file_failed(hash(&a));
    f.wait_state(&a, ProxyState::Failed);
    assert!(f.sources().is_empty(), "gone from the preview first");
    drop(open);
    until("the file is deleted", || !f.file(&a).exists());
    f.derived.media_arrived();
    f.wait_jobs_end();
    assert_eq!(f.made().len(), 1);
    let ids = f.derived.generate(&[a.id]).unwrap();
    f.result(ids[0]).unwrap();
    assert_eq!(f.state(&a), Some(ProxyState::Ready));
}

#[test]
fn a_failed_job_is_reported_and_tried_again_only_on_request() {
    let f = Fixture::new();
    *lock(&f.script.fail) = Some(|| ProxyError::Encoder("broken".into()));
    let a = f.video("a.mp4", true);
    f.import(std::slice::from_ref(&a));
    f.wait_state(&a, ProxyState::Failed);
    f.derived.media_arrived();
    f.wait_jobs_end();
    assert_eq!(f.made().len(), 1);
    *lock(&f.script.fail) = None;
    let ids = f.derived.generate(&[a.id]).unwrap();
    f.result(ids[0]).unwrap();
    assert_eq!(f.state(&a), Some(ProxyState::Ready));
}

#[test]
fn a_full_disk_stops_automatic_proxies_for_the_session() {
    let f = Fixture::new();
    *lock(&f.script.fail) = Some(|| ProxyError::Store(StoreError::DiskFull));
    f.hold_lane(true);
    let (a, b) = (f.video("a.mp4", true), f.video("b.mp4", true));
    f.import(&[a.clone(), b.clone()]);
    f.wait_state(&b, ProxyState::Queued);
    let jobs = f.jobs.list().jobs;
    f.hold_lane(false);
    assert!(matches!(f.result(jobs[0].id), Err(IpcError::DiskFull(_))));
    assert!(matches!(f.result(jobs[1].id), Err(IpcError::Cancelled(_))));
    *lock(&f.script.fail) = None;
    f.derived.media_arrived();
    f.wait_jobs_end();
    assert_eq!(f.made(), ["a.mp4"]);
    assert_eq!(f.state(&a), Some(ProxyState::None), "not the media's fault");
    // On request it is tried.
    let ids = f.derived.generate(&[b.id]).unwrap();
    f.result(ids[0]).unwrap();
}

#[test]
fn a_full_cache_stops_automatic_proxies_until_media_arrives() {
    let f = Fixture::new();
    *lock(&f.script.fail) = Some(|| ProxyError::Store(StoreError::CacheFull));
    let a = f.video("a.mp4", true);
    f.import(std::slice::from_ref(&a));
    until("tried", || f.made().len() == 1);
    f.wait_jobs_end();
    f.derived.sync();
    f.wait_jobs_end();
    assert_eq!(f.made().len(), 1);
    *lock(&f.script.fail) = None;
    f.derived.media_arrived();
    f.wait_state(&a, ProxyState::Ready);
}

#[test]
fn very_large_media_gets_no_automatic_proxy() {
    let f = Fixture::new();
    let mut a = f.video("a.mp4", true);
    // 2 MB/s: a bit more than a quarter of 20 GiB.
    a.info.duration = Some(Time::from_seconds(3000));
    f.import(std::slice::from_ref(&a));
    f.derived.sync();
    assert_eq!(f.state(&a), Some(ProxyState::None));
    assert!(f.jobs.list().jobs.is_empty());
}

#[test]
fn the_toggles_take_effect_at_once() {
    let mut f = Fixture::new();
    let (a, b) = (f.video("a.mp4", true), f.video("b.mp4", true));
    f.import(std::slice::from_ref(&a));
    f.wait_state(&a, ProxyState::Ready);
    f.apply(|p| p.use_proxies = false);
    assert!(f.sources().is_empty());
    assert_eq!(f.state(&a), Some(ProxyState::Ready), "still on disk");
    f.import(std::slice::from_ref(&b));
    f.derived.sync();
    assert!(f.jobs.list().jobs.is_empty(), "nobody would use it");
    f.script.hold.store(true, Ordering::Relaxed);
    f.apply(|p| p.use_proxies = true);
    assert_eq!(f.sources(), hashes(&[&a]));
    f.wait_state(&b, ProxyState::Generating);

    // Turning automatic proxies off stops the running one; it is not a refusal.
    f.apply(|p| p.auto_proxies = false);
    f.wait_jobs_end();
    assert_eq!(f.state(&b), Some(ProxyState::None));
    f.script.hold.store(false, Ordering::Relaxed);
    f.apply(|p| p.auto_proxies = true);
    f.wait_state(&b, ProxyState::Ready);
}

#[test]
fn a_lower_limit_evicts_at_once_but_not_what_the_preview_reads() {
    let f = Fixture::new();
    let (a, b) = (f.video("a.mp4", true), f.video("b.mp4", true));
    f.import(&[a.clone(), b.clone()]);
    f.wait_state(&a, ProxyState::Ready);
    f.wait_state(&b, ProxyState::Ready);
    let mut project = Project::new("Test");
    project.media = vec![b.clone()];
    f.open(project);
    until("only b", || f.sources() == hashes(&[&b]));
    // Room for one of them.
    let bytes = |path: PathBuf| std::fs::metadata(path).unwrap().len();
    let settings = Settings {
        limit: bytes(f.file(&b)) + bytes(f.file(&b).with_extension("json")),
        ..Settings::from(&f.preferences)
    };
    f.derived.apply_settings(settings, &f.root());
    assert!(!f.file(&a).exists());
    assert!(f.file(&b).exists());
    // Not even when nothing fits.
    let settings = Settings {
        limit: 1,
        ..settings
    };
    f.derived.apply_settings(settings, &f.root());
    assert!(f.file(&b).exists());
    assert_eq!(f.sources(), hashes(&[&b]));
}

#[test]
fn clearing_takes_the_files_from_the_preview_before_deleting() {
    let f = Fixture::new();
    let (a, b) = (f.video("a.mp4", true), f.video("b.mp4", true));
    f.import(std::slice::from_ref(&a));
    f.wait_state(&a, ProxyState::Ready);
    f.script.hold.store(true, Ordering::Relaxed);
    f.import(std::slice::from_ref(&b));
    f.wait_state(&b, ProxyState::Generating);
    let before = crate::preferences::cache_info(&f.root()).unwrap();
    assert!(before.size_bytes >= 7, "video files count: {before:?}");
    // `Fixture::root` is not named like a real cache root, so the rest is deleted by hand.
    let root = f.root();
    let (published, derived) = (Arc::clone(&f.host.published), Arc::clone(&f.derived));
    let info = f
        .derived
        .clear(move || {
            assert!(lock(&published).last().unwrap().proxies.is_empty());
            assert!(!derived.has_jobs(), "the running job let go");
            std::fs::remove_dir_all(&root)?;
            crate::preferences::cache_info(&root)
        })
        .unwrap();
    assert_eq!(info.files, 0);
    f.script.hold.store(false, Ordering::Relaxed);
    f.wait_jobs_end();
    assert_eq!(f.state(&a), Some(ProxyState::None));
    assert_eq!(f.made().len(), 2, "clearing does not refill the disk");
    // The next import does.
    f.derived.media_arrived();
    f.wait_state(&a, ProxyState::Ready);
    f.wait_state(&b, ProxyState::Ready);
}

/// One matte that no project needs, and what asks for it.
fn matte(f: &Fixture, number: i64) -> Need {
    let (key, step) = (MatteKey::synthetic(1), Time::from_seconds(4));
    let mut chunk = ChunkBuilder::new(number, (16, 16)).unwrap();
    let start = chunk_start(number);
    chunk.push(start, false, &[255; 256]).unwrap();
    let chunk = chunk.finish().unwrap();
    f.host.mattes.commit(key, step, chunk).unwrap();
    Need {
        key,
        step,
        chunks: number..number + 1,
        range: start..start + Time(1),
    }
}

#[test]
fn the_mattes_follow_the_cache_folder() {
    let f = Fixture::new();
    f.derived.sync();
    let told = || f.host.matte_changes.load(Ordering::Relaxed);
    assert_eq!(told(), 1, "attached at the start");
    let need = matte(&f, 0);
    let there = || f.host.mattes.contains(&need);
    f.derived
        .apply(&f.preferences, &f.dir.path().join("elsewhere"));
    assert!(!there());
    f.derived.apply(&f.preferences, &f.root());
    assert!(there(), "found again");
    assert_eq!(told(), 3);

    let root = f.root();
    let delete = move || std::fs::remove_dir_all(root);
    f.derived.clear(delete).unwrap();
    assert!(!there());
    assert_eq!(told(), 4);
    let again = matte(&f, 1);
    assert!(f.host.mattes.contains(&again), "the new folder is in use");
}

#[test]
fn mattes_that_make_room_for_others_are_noticed() {
    let f = Fixture::new();
    f.derived.sync();
    let need = matte(&f, 0);
    // A lower limit.
    let settings = Settings {
        limit: 1,
        ..Settings::from(&f.preferences)
    };
    f.derived.apply_settings(settings, &f.root());
    assert!(!f.host.mattes.contains(&need));
    assert_eq!(f.host.matte_changes.load(Ordering::Relaxed), 2);

    // A proxy.
    let a = f.video("a.mp4", true);
    let settings = Settings {
        limit: estimated_bytes(&a.info) + 100,
        ..settings
    };
    f.derived.apply_settings(settings, &f.root());
    let need = matte(&f, 0);
    f.add(std::slice::from_ref(&a));
    f.derived.generate(&[a.id]).unwrap();
    f.wait_state(&a, ProxyState::Ready);
    f.wait_jobs_end();
    assert!(!f.host.mattes.contains(&need));
    until("told", || f.host.matte_changes.load(Ordering::Relaxed) == 3);
}

#[test]
fn another_cache_folder_starts_empty_and_keeps_the_old_one() {
    let f = Fixture::new();
    let a = f.video("a.mp4", true);
    f.import(std::slice::from_ref(&a));
    f.wait_state(&a, ProxyState::Ready);
    let old = f.file(&a);
    f.derived
        .apply(&f.preferences, &f.dir.path().join("elsewhere"));
    f.wait_jobs_end();
    assert!(f.sources().is_empty());
    assert_eq!(f.state(&a), Some(ProxyState::None));
    assert!(old.is_file());
    assert_eq!(f.made().len(), 1);
    f.derived.apply(&f.preferences, &f.root());
    assert_eq!(f.sources(), hashes(&[&a]), "found again");
}

#[test]
fn closing_a_project_stops_its_jobs_and_opening_it_goes_on() {
    let f = Fixture::new();
    f.script.hold.store(true, Ordering::Relaxed);
    let (a, b) = (f.video("a.mp4", true), f.video("b.mp4", true));
    let mut project = Project::new("Test");
    project.media = vec![a.clone(), b.clone()];
    f.open(project.clone());
    f.wait_state(&a, ProxyState::Generating);
    *lock(&f.host.app.document) = Document::new(Project::new("New"));
    f.derived.queue_sync();
    until("no states", || f.derived.states().media.is_empty());
    f.wait_jobs_end();
    assert!(f.sources().is_empty());
    f.script.hold.store(false, Ordering::Relaxed);
    f.open(project);
    f.wait_state(&a, ProxyState::Ready);
    f.wait_state(&b, ProxyState::Ready);
    assert_eq!(f.sources(), hashes(&[&a, &b]));
}

/// A host over a real [`AppState`].
#[derive(Default)]
struct StateHost(Arc<OnceLock<Arc<AppState>>>);

impl DerivedHost for StateHost {
    fn media(&self) -> Option<OpenMedia> {
        Some(self.0.get()?.open_media())
    }

    fn publish(&self, _: PreviewSources) {}

    fn states_changed(&self, _: ProxyStatesChanged) {}

    fn shown(&self) -> Option<ShownTimeline> {
        let gpu = RenderGpu {
            context: test_gpu(),
            heavy_threshold: 1,
        };
        Some(ShownTimeline {
            gpu: Some(gpu),
            ..self.0.get()?.shown_timeline()
        })
    }

    fn playhead(&self) -> Time {
        Time::ZERO
    }

    fn render_cache_changed(&self, _: RenderCacheChanged) {}

    fn matte_files_changed(&self) {}
}

#[test]
fn the_app_state_reports_every_change_of_the_media() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::for_tests(Project::new("Test"));
    let cell = Arc::<OnceLock<_>>::default();
    let derived = Derived::new(
        StateHost(Arc::clone(&cell)),
        Arc::clone(&state.jobs),
        Arc::new(EncoderProbe::with_runner(open_h264)),
        &Preferences::default(),
        dir.path().to_owned(),
        Default::default(),
    );
    let state = Arc::new(state.with_derived(Some(Arc::clone(&derived))));
    cell.set(Arc::clone(&state)).unwrap();
    let count = |n: usize| {
        until(&format!("{n} media"), || derived.states().media.len() == n);
    };
    let asset = samples::video(1);
    let add = AddMedia::new(vec![asset.clone()]);
    state.test_edit(|doc| doc.execute(Box::new(add)).map(Some));
    count(1);
    state.test_edit(|doc| Ok(doc.undo().then_some(())));
    count(0);
    state.test_edit(|doc| Ok(doc.redo().then_some(())));
    count(1);
    let remove = RemoveMedia::new(vec![asset.id]);
    state.test_edit(|doc| doc.execute(Box::new(remove)).map(Some));
    count(0);
    let mut project = Project::new("Other");
    project.media = vec![samples::video(2), samples::video(3)];
    state.test_replace(project, None, 1);
    count(2);
    // The render cache follows as well: what is analysed is what the preview shows.
    let follows = |what: &str| {
        until(what, || {
            let shown = state.shown_timeline();
            assert!(Arc::ptr_eq(&shown.project, &state.snapshot()));
            derived.render_cache().project_revision == shown.revision
        });
    };
    follows("the new project");
    state.redraw_preview();
    follows("the same project");
    assert!(!state.is_dirty());
}

/// The whole way without fakes: a job of the derived lane encodes a real file, stores and
/// publishes it.
#[test]
fn a_real_proxy_goes_through_the_job_lane_to_the_preview() {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/engine/tests/fixtures/media/h264-aac.mp4"
    ));
    let mut asset = asset_for(source, 1);
    let probed = engine::media::probe(source).expect("probe");
    asset.info = probed.info;
    let (app, _finished) = FakeHost::new();
    let jobs = Arc::new(JobManager::with_workers(app.clone(), 1));
    let host = Host::new(app, None);
    let derived = Derived::new(
        host.clone(),
        Arc::clone(&jobs),
        Arc::new(EncoderProbe::with_runner(open_h264)),
        &Preferences::default(),
        dir.path().to_owned(),
        Default::default(),
    );
    lock(&host.app.document)
        .execute(Box::new(AddMedia::new(vec![asset.clone()])))
        .unwrap();
    let id = derived.generate(&[asset.id]).unwrap()[0];
    jobs.wait(id, Duration::from_secs(60))
        .expect("finished")
        .expect("made");

    let published = lock(&host.published).last().cloned().expect("published");
    let file = &published.proxies[&asset.fingerprint.hash];
    assert_eq!((file.meta.width, file.meta.height), (64, 64));
    assert_eq!(file.meta.frames, 30);
    let proxy = engine::media::probe(&file.path).expect("a playable file");
    assert!(proxy.info.audio.is_empty());
    assert_eq!(proxy.info.video.expect("video").codec, "h264");
    assert_eq!(derived.states().media[0].state, ProxyState::Ready);
    let finished = |e: &Recorded| matches!(e, Recorded::Finished(JobFinished { job_id, result: Ok(()) }) if *job_id == id);
    assert_eq!(host.app.events().iter().filter(|e| finished(e)).count(), 1);
    let moving = |e: &Recorded| matches!(e, Recorded::Progress(p) if p.job_id == id && p.stage == JobStage::MakingProxy);
    assert!(host.app.events().iter().any(moving));
}
