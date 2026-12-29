//! The rules of the render cache with a fake renderer, and one segment made for real.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use app_core::{Clip, ClipFields, ClipId, ClipSource, Document, LutId, ProjectId, Rgba8};
use engine::export::run::{ExportFailure, run_export};
use engine::media::derived::DerivedMeta;
use engine::media::readers::PreviewSources;

use super::super::tests::{Host, open_h264, test_gpu, until};
use super::super::{Settings, Stop};
use super::*;
use crate::export::EncoderProbe;
use crate::jobs::HoldReason;
use crate::jobs::tests::FakeHost;
use crate::media_status::StatusKey;
use crate::media_status::tests::asset_for;
use crate::preferences::Preferences;

/// What the fake renderer does.
#[derive(Default)]
struct Script {
    /// First frames of the segments rendered, in order.
    made: Mutex<Vec<u32>>,
    /// While set, a job stays inside the renderer (and can be cancelled there).
    hold: AtomicBool,
    fail: Mutex<Option<ExportErrorKind>>,
}

fn fake_maker(script: Arc<Script>) -> Box<SegmentMaker> {
    Box::new(move |_gpu, request, obs| {
        assert_eq!(request.output_kind, OutputKind::PreviewSegment);
        lock(&script.made).push(request.plan.first_frame);
        while script.hold.load(Ordering::Relaxed) {
            if obs.cancelled() {
                return Err(ExportError::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        obs.checkpoint();
        if obs.cancelled() {
            return Err(ExportError::Cancelled);
        }
        if let Some(kind) = *lock(&script.fail) {
            return Err(ExportError::Failed(ExportFailure {
                kind,
                media: None,
                kept_path: None,
                detail: "fake".into(),
            }));
        }
        std::fs::write(&request.output, b"a segment").expect("write");
        for _ in 0..request.plan.frames {
            obs.frame_done();
        }
        Ok(ExportSummary {
            path: request.output,
            bytes: 9,
            encoder: None,
            options: None,
            frames: request.plan.frames,
            elapsed: Duration::ZERO,
            home_cover: None,
            loudness: None,
        })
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

/// A colour for `seconds` from `start` on, another shade every 5 s so that no two segments are the
/// same: heavy with the threshold of the fixture. The clips of a colour have the same ids every
/// time, as after a move or an undo.
fn colour(start: i64, seconds: i64, colour: Rgba8) -> Vec<Clip> {
    (0..seconds)
        .step_by(5)
        .map(|at| {
            let shade = Rgba8 {
                g: 10 * at as u8,
                ..colour
            };
            let id = u128::from(u32::from_be_bytes([shade.r, shade.g, shade.b, 255]));
            Clip::from(ClipFields {
                id: ClipId(uuid::Uuid::from_u128(id)),
                ..Clip::color(
                    "C",
                    Time::from_seconds(start + at),
                    Time::from_seconds(5.min(seconds - at)),
                    shade,
                )
                .into()
            })
        })
        .collect()
}

/// Always the same project, in another state.
fn project(clips: impl IntoIterator<Item = Vec<Clip>>) -> Project {
    let mut project = Project::new("Test");
    project.id = ProjectId(uuid::Uuid::from_u128(1));
    project.magnetic = false;
    (project.settings.width, project.settings.height) = (320, 180);
    let main = project.main_index().unwrap();
    project.tracks[main].clips = clips.into_iter().flatten().collect();
    project
}

const RED: Rgba8 = Rgba8::rgb(255, 0, 0);
const BLUE: Rgba8 = Rgba8::rgb(0, 0, 255);

impl Fixture {
    fn new() -> Self {
        let script = Arc::<Script>::default();
        Self::with(fake_maker(Arc::clone(&script)), script)
    }

    fn with(maker: Box<SegmentMaker>, script: Arc<Script>) -> Self {
        let preferences = Preferences::default();
        let dir = tempfile::tempdir().unwrap();
        let (app, finished) = FakeHost::new();
        let jobs = Arc::new(JobManager::with_workers(app.clone(), 1));
        let gpu = RenderGpu {
            context: test_gpu(),
            heavy_threshold: 1,
        };
        let host = Host::new(app, Some(gpu));
        let derived = Derived::with_maker(
            host.clone(),
            Arc::clone(&jobs),
            Arc::new(EncoderProbe::with_runner(open_h264)),
            &preferences,
            dir.path().join("cache"),
            host.mattes.clone(),
            (Box::new(|_, _, _, _| unreachable!("no proxies")), maker),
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

    /// Another timeline is shown, as after an edit.
    fn show(&self, project: Project) {
        *lock(&self.host.app.document) = Document::new(project);
        self.host.revision.fetch_add(1, Ordering::Relaxed);
        self.derived.timeline_changed();
    }

    fn open(&self, project: Project) {
        self.show(project);
        self.derived.media_arrived();
    }

    fn view(&self) -> Vec<(i64, i64, RenderCacheState)> {
        let rate = lock(&self.host.app.document).project().settings.frame_rate;
        let ranges = self.derived.render_cache().ranges;
        let frame = |time: Time| time.to_frames(rate);
        ranges
            .iter()
            .map(|r| (frame(r.start), frame(r.end), r.state))
            .collect()
    }

    /// The analysis is of what is shown now and nothing runs.
    fn settle(&self) {
        until("the render cache is up to date", || {
            let idle = !lock(&self.derived.state).render.has_jobs()
                && !self.derived.follow_queued.load(Ordering::Relaxed)
                && !self.derived.sync_queued.load(Ordering::Relaxed);
            let now = self.host.revision.load(Ordering::Relaxed);
            idle && self.derived.render_cache().project_revision == now
        });
        self.derived.sync();
        until("idle", || !self.derived.has_jobs());
    }

    fn wait_rendering(&self) {
        until("it renders", || {
            let ranges = self.derived.render_cache().ranges;
            ranges
                .iter()
                .any(|r| r.state == RenderCacheState::Rendering)
        });
    }

    fn made(&self) -> Vec<u32> {
        std::mem::take(&mut lock(&self.script.made))
    }

    fn sources(&self) -> PreviewSources {
        lock(&self.host.published)
            .last()
            .cloned()
            .unwrap_or_default()
    }

    /// First frames of the segments the preview has.
    fn offered(&self) -> Vec<i64> {
        let sources = self.sources();
        let ready = sources.segments.iter().flat_map(|map| &map.ready);
        ready.map(|(segment, _)| segment.first_frame).collect()
    }

    fn files(&self) -> Vec<PathBuf> {
        let folder = self.dir.path().join("cache/video/v1/render");
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|e| e == "mp4"))
            .collect();
        files.sort();
        files
    }

    fn apply(&mut self, edit: impl FnOnce(&mut Preferences)) {
        edit(&mut self.preferences);
        let root = self.dir.path().join("cache");
        self.derived.apply(&self.preferences, &root);
    }

    fn result(&self, id: JobId) -> Result<(), IpcError> {
        self.jobs
            .wait(id, Duration::from_secs(30))
            .expect("the job finished")
    }
}

use RenderCacheState::{Needed, Ready, Rendering};

#[test]
fn heavy_parts_are_rendered_nearest_to_the_playhead_first() {
    let f = Fixture::new();
    *lock(&f.host.playhead) = Time::from_seconds(11);
    f.open(project([colour(0, 12, RED), colour(20, 3, BLUE)]));
    f.settle();
    // 5 s pieces from the start of each run; the project is 30 fps.
    assert_eq!(f.made(), [300, 150, 0, 600]);
    assert_eq!(f.view(), [(0, 360, Ready), (600, 690, Ready)]);
    assert_eq!(f.offered(), [0, 150, 300, 600]);
    let map = f.sources().segments.unwrap();
    assert!(Arc::ptr_eq(
        &map.project,
        &lock(&f.host.app.document).snapshot()
    ));

    // Every state on the way was sent, each for this revision.
    let views = lock(&f.host.views).clone();
    let states: HashSet<_> = views
        .iter()
        .flat_map(|v| v.ranges.iter().map(|r| format!("{:?}", r.state)))
        .collect();
    assert_eq!(states.len(), 3);
    assert!(views.len() <= 6, "{views:?}");
    assert!(views.iter().all(|v| v.project_revision == 2));
}

#[test]
fn an_edit_misses_and_going_back_or_moving_hits_again() {
    let f = Fixture::new();
    f.open(project([colour(0, 5, RED)]));
    f.settle();
    assert_eq!(f.made(), [0]);
    f.show(project([colour(0, 5, BLUE)]));
    f.settle();
    assert_eq!(f.made(), [0], "another picture");
    f.show(project([colour(0, 5, RED)]));
    f.settle();
    f.show(project([colour(7, 5, RED)]));
    f.settle();
    assert_eq!(f.made(), Vec::<u32>::new(), "made before");
    assert_eq!(f.offered(), [210]);
    assert_eq!(f.files().len(), 2);
}

/// The revision grows although the preview shows the very same timeline: a cancelled gesture, a
/// media status, a compound opened and closed again. The view must not look out of date for ever.
#[test]
fn the_view_follows_a_revision_that_changes_nothing() {
    let f = Fixture::new();
    let revision = |f: &Fixture| f.derived.render_cache().project_revision;
    f.open(project([colour(0, 6, RED)]));
    f.settle();
    f.made();
    // Through an edit's notification and through a media status.
    let notify: [fn(&Arc<Derived>); 2] = [Derived::timeline_changed, Derived::queue_sync];
    for notify in notify {
        let now = f.host.revision.fetch_add(1, Ordering::Relaxed) + 1;
        notify(&f.derived);
        until("the view has the new revision", || revision(&f) == now);
        assert_eq!(lock(&f.host.views).last().unwrap().project_revision, now);
    }
    assert_eq!(f.view(), [(0, 180, Ready)]);
    assert_eq!(f.made(), Vec::<u32>::new());

    // While the job renders this timeline.
    f.derived.clear_segments();
    f.script.hold.store(true, Ordering::Relaxed);
    let id = f.derived.render_now().unwrap();
    f.wait_rendering();
    let now = f.host.revision.fetch_add(1, Ordering::Relaxed) + 1;
    f.derived.timeline_changed();
    until("also during the job", || revision(&f) == now);
    f.script.hold.store(false, Ordering::Relaxed);
    f.result(id).unwrap();

    // Another timeline and back before the queued job starts.
    f.jobs.hold(HoldReason::Export, true);
    let other = Document::new(project([colour(0, 6, BLUE)]));
    let shown = std::mem::replace(&mut *lock(&f.host.app.document), other);
    f.derived.timeline_changed();
    until("a job waits", || f.derived.has_jobs());
    *lock(&f.host.app.document) = shown;
    let now = f.host.revision.fetch_add(1, Ordering::Relaxed) + 1;
    f.derived.timeline_changed();
    f.jobs.hold(HoldReason::Export, false);
    until("after there and back", || revision(&f) == now);
}

#[test]
fn nothing_heavy_means_no_segments_and_no_job_in_the_list() {
    let f = Fixture::new();
    f.open(project([]));
    f.settle();
    assert_eq!(f.view(), []);
    f.jobs.hold(HoldReason::Export, true);
    f.show(project([]));
    until("a job waits", || f.derived.has_jobs());
    assert!(f.jobs.list().jobs.is_empty(), "not listed");
    f.jobs.hold(HoldReason::Export, false);
    f.settle();
    assert!(f.sources().segments.is_none());
    let lists = lock(&f.host.app.lists).clone();
    assert!(lists.iter().all(|list| list.jobs.is_empty()));
}

#[test]
fn an_edit_cancels_the_running_job_and_the_next_one_works_on_the_new_timeline() {
    let f = Fixture::new();
    f.script.hold.store(true, Ordering::Relaxed);
    f.open(project([colour(0, 12, RED)]));
    f.wait_rendering();
    assert_eq!(f.view(), [(0, 150, Rendering), (150, 360, Needed)]);
    let listed = f.jobs.list().jobs;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].stage, JobStage::RenderingPreview);

    f.jobs.hold(HoldReason::Export, true);
    f.show(project([colour(0, 12, BLUE)]));
    assert!(matches!(
        f.result(listed[0].id),
        Err(IpcError::Cancelled(_))
    ));
    // Edits while the next one waits do not touch it.
    until("the next job waits", || f.derived.has_jobs());
    let waiting = lock(&f.derived.state).render.live().unwrap().id;
    for _ in 0..5 {
        f.show(project([colour(0, 6, BLUE)]));
        f.derived.follow_timeline();
    }
    assert_eq!(lock(&f.derived.state).render.jobs.len(), 1);
    assert_eq!(lock(&f.derived.state).render.live().unwrap().id, waiting);
    f.made();
    f.script.hold.store(false, Ordering::Relaxed);
    f.jobs.hold(HoldReason::Export, false);
    f.settle();
    assert_eq!(f.made(), [0, 150]);
    assert_eq!(f.view(), [(0, 180, Ready)]);
}

#[test]
fn without_the_preference_it_only_shows_what_is_needed_until_asked() {
    let mut f = Fixture::new();
    f.apply(|p| p.auto_render_cache = false);
    f.open(project([colour(0, 6, RED)]));
    f.settle();
    assert_eq!((f.made(), f.view()), (vec![], vec![(0, 180, Needed)]));
    let id = f.derived.render_now().unwrap();
    f.result(id).unwrap();
    assert_eq!((f.made(), f.view()), (vec![0, 150], vec![(0, 180, Ready)]));
    // Nothing is left: it ends at once.
    let id = f.derived.render_now().unwrap();
    f.result(id).unwrap();
    assert_eq!(f.made(), Vec::<u32>::new());
    f.show(project([colour(0, 6, BLUE)]));
    f.settle();
    assert_eq!(f.made(), Vec::<u32>::new());

    f.apply(|p| p.auto_render_cache = true);
    f.settle();
    assert_eq!(f.made(), [0, 150], "the toggle works at once");
}

#[test]
fn turning_it_off_stops_an_automatic_job_but_not_one_the_user_asked_for() {
    let mut f = Fixture::new();
    f.script.hold.store(true, Ordering::Relaxed);
    f.open(project([colour(0, 6, RED)]));
    f.wait_rendering();
    f.apply(|p| p.auto_render_cache = false);
    f.settle();
    assert_eq!(f.view(), [(0, 180, Needed)]);
    f.apply(|p| p.auto_render_cache = true);
    f.wait_rendering();
    let id = f.derived.render_now().unwrap();
    assert_eq!(f.derived.render_now().unwrap(), id, "the live job");
    f.apply(|p| p.auto_render_cache = false);
    f.script.hold.store(false, Ordering::Relaxed);
    f.result(id).unwrap();
    assert_eq!(f.view(), [(0, 180, Ready)]);
}

#[test]
fn asking_lists_a_waiting_job() {
    let f = Fixture::new();
    f.jobs.hold(HoldReason::Export, true);
    f.open(project([colour(0, 1, RED)]));
    until("a job waits", || f.derived.has_jobs());
    assert!(f.jobs.list().jobs.is_empty());
    let id = f.derived.render_now().unwrap();
    let listed = f.jobs.list().jobs;
    assert_eq!(listed.iter().map(|j| j.id).collect::<Vec<_>>(), [id]);
    f.jobs.hold(HoldReason::Export, false);
    f.result(id).unwrap();
}

#[test]
fn a_job_the_user_cancels_does_not_come_back_by_itself() {
    let f = Fixture::new();
    f.script.hold.store(true, Ordering::Relaxed);
    f.open(project([colour(0, 6, RED)]));
    f.wait_rendering();
    f.jobs.cancel(f.jobs.list().jobs[0].id);
    f.settle();
    f.script.hold.store(false, Ordering::Relaxed);
    f.made();
    f.show(project([colour(0, 6, BLUE)]));
    f.settle();
    assert_eq!((f.made(), f.view()), (vec![], vec![(0, 180, Needed)]));
    f.derived.media_arrived();
    f.settle();
    until("rendered", || f.view() == [(0, 180, Ready)]);
}

#[test]
fn clearing_deletes_the_files_and_suspends_automatic_rendering() {
    let f = Fixture::new();
    f.open(project([colour(0, 6, RED)]));
    f.settle();
    f.show(project([colour(0, 6, BLUE)]));
    f.settle();
    assert_eq!(f.files().len(), 4);
    f.made();
    f.derived.clear_segments();
    assert_eq!(f.files(), Vec::<PathBuf>::new(), "earlier states too");
    assert!(f.sources().segments.is_none());
    f.settle();
    assert_eq!((f.made(), f.view()), (vec![], vec![(0, 180, Needed)]));
    let id = f.derived.render_now().unwrap();
    f.result(id).unwrap();
    assert_eq!(f.files().len(), 2);

    // While one is being rendered.
    f.script.hold.store(true, Ordering::Relaxed);
    f.show(project([colour(0, 6, RED)]));
    f.wait_rendering();
    f.derived.clear_segments();
    f.settle();
    assert_eq!(f.view(), [(0, 180, Needed)]);

    // Clear cache takes them as well.
    f.script.hold.store(false, Ordering::Relaxed);
    let id = f.derived.render_now().unwrap();
    f.result(id).unwrap();
    f.derived.clear(|| Ok(())).unwrap();
    assert_eq!(f.files(), Vec::<PathBuf>::new());
    f.settle();
    assert_eq!(f.view(), [(0, 180, Needed)]);
}

#[test]
fn a_segment_the_preview_cannot_read_is_deleted_and_made_again_only_on_request() {
    let f = Fixture::new();
    f.open(project([colour(0, 6, RED)]));
    f.settle();
    f.made();
    let broken = f.sources().segments.unwrap().ready[0].0.hash.clone();
    f.derived.file_failed(broken);
    until("deleted", || f.files().len() == 1);
    f.settle();
    assert_eq!(f.offered(), [150]);
    assert_eq!(f.view(), [(0, 150, Needed), (150, 180, Ready)]);
    assert_eq!(f.made(), Vec::<u32>::new());
    let id = f.derived.render_now().unwrap();
    f.result(id).unwrap();
    assert_eq!((f.made(), f.offered()), (vec![0], vec![0, 150]));
}

#[test]
fn failures_end_automatic_work_and_are_reported() {
    let cases = [
        (ExportErrorKind::DiskFull, 1),
        (ExportErrorKind::NoEncoder, 1),
        (ExportErrorKind::Gpu, 1),
        // The segment's fault: the others are tried.
        (ExportErrorKind::DecodeFailed, 2),
    ];
    for (kind, tried) in cases {
        let f = Fixture::new();
        *lock(&f.script.fail) = Some(kind);
        f.jobs.hold(HoldReason::Export, true);
        f.open(project([colour(0, 6, RED)]));
        until("a job waits", || f.derived.has_jobs());
        let id = lock(&f.derived.state).render.live().unwrap().id;
        f.jobs.hold(HoldReason::Export, false);
        let error = f.result(id).unwrap_err();
        assert_eq!(
            matches!(error, IpcError::DiskFull(_)),
            kind == ExportErrorKind::DiskFull
        );
        f.settle();
        assert_eq!(f.made().len(), tried, "{kind:?}");
        assert_eq!(f.view(), [(0, 180, Needed)]);
        let stop = lock(&f.derived.state).stop;
        assert_eq!(
            stop,
            (kind == ExportErrorKind::DiskFull).then_some(Stop::DiskFull)
        );
        *lock(&f.script.fail) = None;
        f.derived.timeline_changed();
        f.settle();
        assert_eq!(f.made(), Vec::<u32>::new(), "{kind:?}");
        let id = f.derived.render_now().unwrap();
        f.result(id).unwrap();
        assert_eq!(f.view(), [(0, 180, Ready)]);
    }
}

#[test]
fn automatic_work_takes_at_most_half_the_limit_and_the_user_all_of_it() {
    let f = Fixture::new();
    let shown = project([colour(0, 20, RED)]);
    let piece = segment_bytes(
        &shown,
        &Segment {
            hash: String::new(),
            first_frame: 0,
            frames: 150,
            media: Vec::new(),
        },
    );
    let root = f.dir.path().join("cache");
    let settings = |limit| Settings {
        limit,
        ..Settings::from(&f.preferences)
    };
    f.derived.apply_settings(settings(piece * 5), &root);
    f.open(shown);
    f.settle();
    assert_eq!(f.made(), [0, 150], "2 of 4: 3 are more than 2.5");
    let id = f.derived.render_now().unwrap();
    f.result(id).unwrap();
    assert_eq!(f.made(), [300, 450]);

    // No room for one.
    f.derived.apply_settings(settings(piece / 2), &root);
    f.show(project([colour(0, 5, BLUE)]));
    f.settle();
    assert_eq!(f.made(), Vec::<u32>::new());
    let id = f.derived.render_now().unwrap();
    assert!(matches!(f.result(id), Err(IpcError::CacheFull(_))));
}

#[test]
fn segments_of_missing_media_are_left_out() {
    let f = Fixture::new();
    let path = f.dir.path().join("a.mp4");
    std::fs::write(&path, "content").unwrap();
    let asset = asset_for(&path, 1);
    let mut shown = project([
        colour(0, 2, RED),
        vec![Clip::from(ClipFields {
            source: ClipSource::media_at(asset.id, Time::ZERO),
            ..colour(4, 1, BLUE).remove(0).into()
        })],
    ]);
    shown.media = vec![asset.clone()];
    f.open(shown.clone());
    f.settle();
    assert_eq!(f.offered(), [0, 120]);
    let set = |status| {
        lock(&f.host.app.statuses).apply(vec![(StatusKey::of(&asset), status)]);
        f.derived.queue_sync();
    };
    for status in [MediaStatus::Offline, MediaStatus::Changed] {
        set(status);
        until("left out", || f.offered() == [0]);
        until("and from the view", || f.view() == [(0, 60, Ready)]);
        set(MediaStatus::Online);
        until("back", || f.offered() == [0, 120]);
    }

    // Overwritten, and nobody has noticed yet: the job does.
    f.settle();
    f.derived.clear_segments();
    f.made();
    std::fs::write(&path, "something else entirely").unwrap();
    let id = f.derived.render_now().unwrap();
    assert!(matches!(f.result(id), Err(IpcError::Unavailable(_))));
    assert_eq!(f.made(), [0]);
    let status = lock(&f.host.app.statuses).get(&asset);
    assert_eq!(status, MediaStatus::Changed);
    f.settle();
    assert_eq!(f.view(), [(0, 60, Ready)]);
}

#[test]
fn a_lut_that_changes_starts_over_and_a_segment_made_meanwhile_is_dropped() {
    let f = Fixture::new();
    f.script.hold.store(true, Ordering::Relaxed);
    f.open(project([colour(0, 2, RED)]));
    f.wait_rendering();
    let generation = f.host.luts.generation();
    f.host
        .luts
        .insert(LutId::new(), Arc::new(app_core::lut::CubeLut::identity(2)));
    // The renderer ends before the app says that something changed.
    f.script.hold.store(false, Ordering::Relaxed);
    f.settle();
    let map = f.sources().segments.expect("rendered again");
    assert_ne!(map.luts, generation);
    assert_eq!(map.luts, f.host.luts.generation());
    assert_eq!(f.made(), [0, 0]);
}

#[test]
fn pressure_and_playback_pause_the_job() {
    let f = Fixture::new();
    f.script.hold.store(true, Ordering::Relaxed);
    f.open(project([colour(0, 2, RED)]));
    f.wait_rendering();
    for (reason, seconds) in [(HoldReason::MemoryPressure, 3), (HoldReason::Playback, 4)] {
        f.jobs.hold(reason, true);
        f.script.hold.store(false, Ordering::Relaxed);
        until("paused", || {
            let jobs = f.jobs.list().jobs;
            jobs.first()
                .is_some_and(|j| j.state == crate::ipc::types::JobState::Paused)
        });
        f.script.hold.store(true, Ordering::Relaxed);
        f.jobs.hold(reason, false);
        f.settle();
        f.show(project([colour(0, seconds, BLUE)]));
        f.wait_rendering();
    }
}

/// The real renderer through the job, and the file a preview can use.
#[test]
fn a_real_segment_goes_through_the_job() {
    let f = Fixture::with(Box::new(run_export), Arc::default());
    f.open(project([colour(0, 1, RED)]));
    f.settle();
    let ready = f.sources().segments.expect("rendered").ready;
    let DerivedMeta {
        width,
        height,
        frames,
        ..
    } = ready[0].1.meta;
    assert_eq!((width, height, frames), (320, 180, 30));
    let probed = engine::media::probe(&ready[0].1.path).unwrap();
    assert!(probed.info.audio.is_empty());
}
