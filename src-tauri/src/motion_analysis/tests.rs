use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use app_core::command::HistoryLabel;
use app_core::media::MediaPath;
use app_core::props::FitMode;
use app_core::tracking::{RegionSample, TrackedRegion, TrackedRegionKind};
use app_core::{ClipFields, FLICKS_PER_SECOND, MediaId, Vec2, VisualProps};
use engine::media::picture::RgbImage;
use vision::VisionError;

use super::*;
use crate::jobs::JobHost;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

fn asset(name: &str) -> MediaAsset {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/engine/tests/fixtures/media")
        .join(name);
    let probed = engine::media::probe(&path).unwrap();
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: engine::media::fingerprint(&path).unwrap(),
        info: probed.info,
    }
}

/// The whole of `name` on the main track of a 30 fps project.
fn project(name: &str) -> (Project, ClipId) {
    let asset = asset(name);
    let mut project = Project::new("Motion");
    let clip = Clip::from(ClipFields {
        id: ClipId::new(),
        name: name.into(),
        start: Time::ZERO,
        duration: asset.info.duration.unwrap(),
        source: ClipSource::media_at(asset.id, Time::ZERO),
        link: None,
        group: None,
        visual: Some(VisualProps::default()),
        audio: None,
        color: None,
        markers: Vec::new(),
        animations: app_core::effects::ClipAnimations::default(),
        effects: Vec::new(),
        transition: None,
    });
    let id = clip.id;
    project.media.push(asset);
    let main = project.main_index().unwrap();
    project.tracks[main].clips = vec![clip];
    project.validate().unwrap();
    (project, id)
}

fn host(project: &Project) -> (Arc<FakeHost>, mpsc::Receiver<JobId>, JobManager) {
    let (host, rx) = FakeHost::new();
    *host.document.lock().unwrap() = Document::new(project.clone());
    let jobs = JobManager::with_workers(host.clone(), 1);
    (host, rx, jobs)
}

fn seconds(s: f64) -> Time {
    Time::from_flicks((s * FLICKS_PER_SECOND as f64) as i64)
}

fn result(host: &FakeHost, rx: &mpsc::Receiver<JobId>, id: JobId) -> Result<(), IpcError> {
    while wait_finished(rx) != id {}
    host.events()
        .into_iter()
        .find_map(|e| match e {
            Recorded::Finished(f) if f.job_id == id => Some(f.result),
            _ => None,
        })
        .expect("finished")
}

fn event<T>(host: &FakeHost, pick: impl Fn(Recorded) -> Option<T>) -> T {
    host.events().into_iter().find_map(pick).expect("a report")
}

fn visual_of(host: &FakeHost, id: ClipId) -> VisualProps {
    let project = host.snapshot();
    let (_, clip) = project.clip(id).expect("the clip");
    clip.visual.clone().expect("a picture")
}

/// Shortens `clip` to one second.
fn trim(host: &FakeHost, clip: ClipId) {
    let mut project = (*host.snapshot()).clone();
    let main = project.main_index().unwrap();
    let clip = project.tracks[main].clips.iter_mut().find(|c| c.id == clip);
    clip.unwrap().duration = Time::from_seconds(1);
    *host.document.lock().unwrap() = Document::new(project);
}

#[test]
fn a_clip_is_split_at_its_scene_cuts_in_one_edit() {
    let (project, clip) = project("scene-cuts.mp4");
    let (host, rx, jobs) = host(&project);
    let slots = MotionSlots::default();
    let id = start_scene_detection(&jobs, &slots, host.snapshot().into(), clip).unwrap();
    assert_eq!(result(&host, &rx, id), Ok(()));
    let report = event(&host, |e| match e {
        Recorded::SceneDetection(r) => Some(r),
        _ => None,
    });
    assert_eq!((report.job_id, report.clip, report.cuts), (id, clip, 2));
    let after = host.snapshot();
    let main = after.main_index().unwrap();
    let starts: Vec<Time> = after.tracks[main].clips.iter().map(|c| c.start).collect();
    assert_eq!(starts, [0, 1, 2].map(Time::from_seconds));
    let doc = host.document.lock().unwrap();
    assert_eq!(doc.undo_label(), Some(HistoryLabel::SplitAtSceneCuts));
    assert_eq!(doc.history_len(), 1);
}

#[test]
fn the_cuts_of_a_part_of_a_video_are_listed_without_an_edit() {
    let (project, _) = project("scene-cuts.mp4");
    let (host, rx, jobs) = host(&project);
    let slots = MotionSlots::default();
    let asset = &project.media[0];
    let listed = |range| {
        let id = start_scene_listing(&jobs, &slots, asset, range, None).unwrap();
        assert_eq!(result(&host, &rx, id), Ok(()));
        match jobs.output(id) {
            Some(JobOutput::Scenes(scenes)) => scenes,
            other => panic!("{other:?}"),
        }
    };
    let whole = listed(Time::ZERO..Time::from_seconds(100));
    assert_eq!(whole.cuts, [1, 2].map(Time::from_seconds));
    assert_eq!(whole.range.end, asset.info.duration.unwrap());
    assert_eq!((whole.media, whole.split), (asset.id, None));
    let part = listed(seconds(1.5)..seconds(2.5));
    assert_eq!(part.cuts, [Time::from_seconds(2)]);
    assert_eq!(host.document.lock().unwrap().history_len(), 0);

    let refused =
        |asset: &MediaAsset, range| start_scene_listing(&jobs, &slots, asset, range, None);
    let whole = Time::ZERO..Time::from_seconds(3);
    assert!(matches!(
        refused(asset, seconds(50.0)..seconds(60.0)),
        Err(IpcError::InvalidEdit(_))
    ));
    let mut gone = asset.clone();
    gone.path = MediaPath::absolute("C:\\nowhere\\gone.mp4");
    assert!(matches!(
        refused(&gone, whole),
        Err(IpcError::Unavailable(_))
    ));
}

#[test]
fn a_video_of_one_scene_is_not_split() {
    let (project, clip) = project("face-pan-2s.mkv");
    let (host, rx, jobs) = host(&project);
    let slots = MotionSlots::default();
    let id = start_scene_detection(&jobs, &slots, host.snapshot().into(), clip).unwrap();
    assert_eq!(result(&host, &rx, id), Ok(()));
    let cuts = event(&host, |e| match e {
        Recorded::SceneDetection(r) => Some(r.cuts),
        _ => None,
    });
    assert_eq!(cuts, 0);
    assert_eq!(host.document.lock().unwrap().history_len(), 0);
}

#[test]
fn cuts_of_a_clip_trimmed_meanwhile_are_stale_but_moving_it_is_fine() {
    let (project, clip) = project("scene-cuts.mp4");
    let (host, rx, jobs) = host(&project);
    let slots = MotionSlots::default();
    let before = host.snapshot();
    trim(&host, clip);
    let id = start_scene_detection(&jobs, &slots, before.into(), clip).unwrap();
    let end = result(&host, &rx, id);
    assert!(matches!(end, Err(IpcError::Stale(_))), "{end:?}");

    let target = Target::of(&project, clip).unwrap();
    let mut moved = project.clone();
    let main = moved.main_index().unwrap();
    moved.tracks[main].clips[0].start = Time::from_seconds(4);
    assert!(target.unchanged(&moved));
}

/// How far the picture jumps between frames, summed over the clip, in picture heights.
fn jitter(project: &Project, clip: ClipId) -> f64 {
    let (_, clip) = project.clip(clip).unwrap();
    let path = project.motion_path(clip).expect("a path");
    let shown: Vec<(f64, f64)> = path
        .samples
        .as_slice()
        .iter()
        .map(|s| {
            let map = app_core::motion::stabilize_map(project, clip, s.time);
            // Where the content at the middle of the first frame is seen, near enough for small turns.
            let (cx, cy) = map.map_or((0.0, 0.0), |m| {
                let (x, y) = m.to_source.apply((0.5, 0.5));
                (f64::from(x) - 0.5, f64::from(y) - 0.5)
            });
            (s.dx - cx * 16.0 / 9.0, s.dy - cy)
        })
        .collect();
    shown
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .sum()
}

#[test]
fn a_shaky_clip_becomes_steady_and_its_motion_is_kept() {
    let (project, clip) = project("shaky.mkv");
    let (host, rx, jobs) = host(&project);
    let slots = MotionSlots::default();
    let level = StabilizeLevel::Medium;
    let id = start_stabilization(&jobs, &slots, host.snapshot().into(), clip, level).unwrap();
    assert_eq!(result(&host, &rx, id), Ok(()));
    let report = event(&host, |e| match e {
        Recorded::Stabilization(r) => Some(r),
        _ => None,
    });
    assert_eq!((report.job_id, report.clip), (id, clip));
    assert!(
        report.zoom > 1.03 && report.zoom <= level.max_zoom(),
        "{}",
        report.zoom
    );

    let steady = host.snapshot();
    let set = visual_of(&host, clip).stabilize.unwrap();
    assert_eq!((set.level, set.zoom), (level, report.zoom));
    assert!(steady.motion_covered(steady.clip(clip).unwrap().1));
    let mut raw = (*steady).clone();
    let main = raw.main_index().unwrap();
    raw.tracks[main].clips[0].visual.as_mut().unwrap().stabilize = None;
    let (before, after) = (jitter(&raw, clip), jitter(&steady, clip));
    assert!(after < before / 5.0, "{before} -> {after}");

    // Another level and off need no analysis; both are edits.
    let mut doc = host.document.lock().unwrap();
    assert_eq!(doc.history_len(), 1);
    set_stabilization(&mut doc, clip, Some(StabilizeLevel::Light)).unwrap();
    assert_eq!(doc.undo_label(), Some(HistoryLabel::StabilizeClip));
    set_stabilization(&mut doc, clip, None).unwrap();
    assert_eq!(doc.undo_label(), Some(HistoryLabel::RemoveStabilization));
    let (_, now) = doc.project().clip(clip).unwrap();
    assert_eq!(now.visual.as_ref().unwrap().stabilize, None);
    assert!(doc.project().motion_covered(now));
}

#[test]
fn the_motion_fits_a_clip_trimmed_meanwhile_but_not_a_deleted_one() {
    let (project, clip) = project("shaky.mkv");
    let (host, rx, jobs) = host(&project);
    let slots = MotionSlots::default();
    let before = host.snapshot();
    trim(&host, clip);
    let level = StabilizeLevel::Light;
    let id = start_stabilization(&jobs, &slots, before.clone().into(), clip, level).unwrap();
    assert_eq!(result(&host, &rx, id), Ok(()));
    assert!(visual_of(&host, clip).stabilize.is_some());

    let mut empty = (*before).clone();
    let main = empty.main_index().unwrap();
    empty.tracks[main].clips.clear();
    *host.document.lock().unwrap() = Document::new(empty);
    let id = start_stabilization(&jobs, &slots, before.into(), clip, level).unwrap();
    let end = result(&host, &rx, id);
    assert!(matches!(end, Err(IpcError::Stale(_))), "{end:?}");
}

#[test]
fn a_clip_inside_a_compound_is_stabilised_after_the_user_left_it() {
    let (project, clip) = project("shaky.mkv");
    let (host, rx, jobs) = host(&project);
    let slots = MotionSlots::default();
    let timeline = host.inside_compound(vec![clip]);
    let path = timeline.path.clone();
    let id = start_stabilization(&jobs, &slots, timeline, clip, StabilizeLevel::Strong).unwrap();
    assert_eq!(result(&host, &rx, id), Ok(()));
    let doc = host.document.lock().unwrap();
    let nested = doc.root().opened_at(&path).expect("the compound");
    let (_, inside) = nested.clip(clip).unwrap();
    assert!(inside.visual.as_ref().unwrap().stabilize.is_some());
    assert!(nested.motion_covered(inside));
}

/// A detector that finds one face where the head of `face-pan-2s.mkv` is, seen by its call count.
struct Fake(Arc<AtomicUsize>);

impl Detect for Fake {
    fn detect(&mut self, picture: &RgbImage) -> Result<Vec<Face>, VisionError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        // The head is the only bright thing on the dark background.
        let row = picture.height / 2;
        let bright: Vec<u32> = (0..picture.width)
            .filter(|&x| picture.pixel(x, row)[0] > 90)
            .collect();
        let middle = bright.iter().sum::<u32>() as f32 / bright.len().max(1) as f32;
        Ok(vec![Face {
            center: Vec2 {
                x: middle / picture.width as f32,
                y: 0.5,
            },
            size: Vec2 { x: 0.2, y: 0.4 },
            score: 0.9,
        }])
    }
}

fn faces(cache: Option<Arc<PreviewCache>>) -> (FaceSource, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let load: Arc<LoadDetector> =
        Arc::new(move || Ok(Box::new(Fake(Arc::clone(&counter))) as Box<dyn Detect>));
    (FaceSource { cache, load }, calls)
}

/// The pan in a 9:16 canvas.
fn upright() -> (Project, ClipId) {
    let (mut project, clip) = project("face-pan-2s.mkv");
    (project.settings.width, project.settings.height) = (1080, 1920);
    (project, clip)
}

fn reframe_report(host: &FakeHost, id: JobId) -> AutoReframeReport {
    event(host, |e| match e {
        Recorded::AutoReframe(r) if r.job_id == id => Some(r),
        _ => None,
    })
}

#[test]
fn a_wide_clip_follows_the_face_in_an_upright_canvas() {
    let dir = std::env::temp_dir().join(format!("cutframe-reframe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = Arc::new(PreviewCache::open(&dir, 1 << 30).unwrap());
    let (project, clip) = upright();
    let (host, rx, jobs) = host(&project);
    let slots = MotionSlots::default();
    let (source, calls) = faces(Some(Arc::clone(&cache)));
    let run = |host: &Arc<FakeHost>| {
        let snapshot = host.snapshot().into();
        start_auto_reframe(&jobs, &slots, source.clone(), snapshot, &[clip], None).unwrap()
    };
    let id = run(&host);
    assert_eq!(result(&host, &rx, id), Ok(()));
    let report = reframe_report(&host, id);
    assert_eq!(report.reframed, [clip]);
    assert!(report.without_subject.is_empty() && report.unchanged.is_empty());
    let visual = visual_of(&host, clip);
    assert_eq!(visual.fit, FitMode::Fill);
    // The head moves to the right, so the picture moves to the left: fill makes it 3413 pixels wide.
    let x = |t: f64| f64::from(visual.position.at(seconds(t)).x);
    assert!(
        x(0.2) > 0.3 && x(1.8) < x(1.0) && x(1.0) < x(0.2),
        "{} {}",
        x(0.2),
        x(1.8)
    );
    // In the middle of the clip the head is well inside the canvas.
    let head = (55.0 + 105.0) / 320.0 - 0.5;
    let seen = head * 3413.0 / 1080.0 + x(1.0);
    assert!(seen.abs() < 0.25, "{seen}");
    assert_eq!(
        host.document.lock().unwrap().undo_label(),
        Some(HistoryLabel::AutoReframe)
    );

    // The second run finds every face in the cache and changes nothing.
    let looked = calls.load(Ordering::Relaxed);
    assert!((28..=31).contains(&looked), "{looked}");
    let id = run(&host);
    assert_eq!(result(&host, &rx, id), Ok(()));
    assert_eq!(calls.load(Ordering::Relaxed), looked);
    assert_eq!(host.document.lock().unwrap().history_len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_tracked_object_is_followed_without_an_analysis() {
    let (mut project, clip) = upright();
    let region = TrackedRegion {
        id: TrackedRegionId::new(),
        media: project.media[0].id,
        kind: TrackedRegionKind::Object,
        number: 1,
        name: None,
        track: RegionTrack {
            samples: vec![RegionSample {
                time: Time::ZERO,
                center: Vec2 { x: 0.3, y: 0.5 },
                size: Vec2 { x: 0.1, y: 0.1 },
            }],
        },
    };
    project.tracked_regions.push(region.clone());
    let (host, rx, jobs) = host(&project);
    let slots = MotionSlots::default();
    let (source, calls) = faces(None);
    let start = |region| {
        let snapshot = host.snapshot().into();
        start_auto_reframe(
            &jobs,
            &slots,
            source.clone(),
            snapshot,
            &[clip],
            Some(region),
        )
    };
    let id = start(region.id).unwrap();
    assert_eq!(result(&host, &rx, id), Ok(()));
    assert_eq!(reframe_report(&host, id).reframed, [clip]);
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let x = visual_of(&host, clip).position.at(Time::ZERO).x;
    assert!((x - 0.2 * 3413.0 / 1080.0).abs() < 0.01, "{x}");
    let unknown = start(TrackedRegionId::new());
    assert!(
        matches!(unknown, Err(IpcError::InvalidEdit(_))),
        "{unknown:?}"
    );
}

#[test]
fn a_clip_of_the_canvas_ratio_is_left_alone() {
    let (project, clip) = project("face-pan-2s.mkv");
    let (host, rx, jobs) = host(&project);
    let slots = MotionSlots::default();
    let (source, _) = faces(None);
    let snapshot = host.snapshot().into();
    let id = start_auto_reframe(&jobs, &slots, source, snapshot, &[clip, clip], None).unwrap();
    assert_eq!(result(&host, &rx, id), Ok(()));
    let report = reframe_report(&host, id);
    assert_eq!((report.reframed.len(), report.unchanged), (0, vec![clip]));
    assert_eq!(host.document.lock().unwrap().history_len(), 0);
}

#[test]
fn unsuitable_clips_are_refused_at_once() {
    let (project, clip) = project("shaky.mkv");
    let (_host, _rx, jobs) = host(&project);
    let refused_with = |slots: &MotionSlots, edit: &dyn Fn(&mut Project, usize)| {
        let mut project = project.clone();
        let main = project.main_index().unwrap();
        edit(&mut project, main);
        let project = Arc::new(project);
        let (source, _) = faces(None);
        let level = StabilizeLevel::Light;
        [
            start_scene_detection(&jobs, slots, Arc::clone(&project).into(), clip),
            start_stabilization(&jobs, slots, Arc::clone(&project).into(), clip, level),
            start_auto_reframe(&jobs, slots, source, project.into(), &[clip], None),
        ]
        .map(|r| r.expect_err("refused"))
    };
    let refused = |edit: &dyn Fn(&mut Project, usize)| refused_with(&MotionSlots::default(), edit);
    for err in refused(&|p, main| p.tracks[main].locked = true) {
        assert!(matches!(err, IpcError::TrackLocked(_)), "{err:?}");
    }
    for err in refused(&|p, main| p.tracks[main].clips.clear()) {
        assert!(matches!(err, IpcError::InvalidEdit(_)), "{err:?}");
    }
    for err in refused(&|p, _| p.media[0].path = MediaPath::absolute("/nowhere/a.mp4")) {
        assert!(matches!(err, IpcError::Unavailable(_)), "{err:?}");
    }
    let freeze = |p: &mut Project, main: usize| {
        p.tracks[main].clips[0].source = ClipSource::Freeze {
            media: p.media[0].id,
            source_time: Time::ZERO,
        };
    };
    for err in refused(&freeze) {
        assert!(matches!(err, IpcError::InvalidEdit(_)), "{err:?}");
    }
    let slots = MotionSlots::default();
    for slot in [&slots.scenes, &slots.stabilization, &slots.reframe] {
        *slot.running.lock().unwrap() = Some(JobId(uuid::Uuid::nil()));
    }
    for err in refused_with(&slots, &|_, _| ()) {
        assert!(matches!(err, IpcError::Busy(_)), "{err:?}");
    }
}
