use std::path::PathBuf;
use std::sync::mpsc;

use app_core::command::HistoryLabel;
use app_core::media::MediaPath;
use app_core::{Clip, ClipFields, Document, MediaId, Rational, Speed, VisualProps};

use super::*;
use crate::jobs::JobHost;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/engine/tests/fixtures/media")
        .join(name)
}

fn asset(path: &Path) -> MediaAsset {
    let probed = engine::media::probe(path).unwrap();
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: engine::media::fingerprint(path).unwrap(),
        info: probed.info,
    }
}

/// The 2 s panned-face clip (320 x 180, a 90 px head moving right by 105 px/s on a flat
/// background) on the main track, whole.
fn project() -> (Project, ClipId) {
    let asset = asset(&fixture("face-pan-2s.mkv"));
    let mut project = Project::new("Objects");
    let duration = asset.info.duration.unwrap();
    let clip = Clip::from(ClipFields {
        id: ClipId::new(),
        name: "pan".into(),
        start: Time::ZERO,
        duration,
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

/// The head's centre x (source pixels) at `t` seconds.
fn head_x(t: f64) -> f64 {
    55.0 + 105.0 * t
}

/// The box around the head at 1 s.
fn head_request(clip: ClipId) -> Request {
    Request {
        clip,
        at: Time::from_seconds(1),
        center: Vec2 {
            x: (head_x(1.0) / 320.0) as f32,
            y: 0.5,
        },
        size: Vec2 {
            x: 90.0 / 320.0,
            y: 0.5,
        },
    }
}

fn report(host: &FakeHost, id: JobId) -> Option<ObjectTrackingReport> {
    host.events().into_iter().find_map(|e| match e {
        Recorded::ObjectTracking(r) if r.job_id == id => Some(r),
        _ => None,
    })
}

fn result(host: &FakeHost, id: JobId) -> Result<(), IpcError> {
    host.events()
        .into_iter()
        .find_map(|e| match e {
            Recorded::Finished(f) if f.job_id == id => Some(f.result),
            _ => None,
        })
        .expect("finished")
}

fn run_job(host: &Arc<FakeHost>, rx: &mpsc::Receiver<JobId>, request: Request) -> JobId {
    let jobs = JobManager::with_workers(host.clone(), 1);
    let id = start(&jobs, Arc::default(), host.snapshot().into(), request).unwrap();
    while wait_finished(rx) != id {}
    assert_eq!(
        jobs.output(id),
        report(host, id).map(JobOutput::Tracked),
        "a client that asks by id gets the same"
    );
    id
}

#[test]
fn the_head_is_tracked_both_ways_and_stored_in_one_history_entry() {
    let (host, rx) = FakeHost::new();
    let (project, clip) = project();
    *host.document.lock().unwrap() = Document::new(project);
    let id = run_job(&host, &rx, head_request(clip));
    assert_eq!(result(&host, id), Ok(()));
    let r = report(&host, id).expect("report");
    assert_eq!(r.failure, None);
    let region = r.region.expect("stored");
    let (start, end) = (r.covered_start.unwrap(), r.covered_end.unwrap());
    assert!(
        start <= Time::from_flicks(FLICKS_PER_SECOND / 10),
        "{start:?}"
    );
    assert!(
        end >= Time::from_flicks(FLICKS_PER_SECOND * 18 / 10),
        "{end:?}"
    );
    let doc = host.document.lock().unwrap();
    assert_eq!(doc.undo_label(), Some(HistoryLabel::TrackObject));
    assert_eq!(doc.history_len(), 1);
    let stored = doc.project().tracked_region(region).unwrap();
    assert_eq!((stored.kind, stored.number), (TrackedRegionKind::Object, 1));
    for seconds in [0.3, 1.5] {
        let t = Time::from_flicks((seconds * FLICKS_PER_SECOND as f64) as i64);
        let (center, size) = stored.track.value_at(t);
        let x = f64::from(center.x) * 320.0;
        // A frame either way: Matroska stores millisecond timestamps.
        assert!(
            (x - head_x(seconds)).abs() <= 3.5 + 105.0 / 30.0,
            "{seconds}: {x}"
        );
        assert!((f64::from(size.x) * 320.0 - 90.0).abs() < 9.0, "{size:?}");
    }
    let progress = host.events().iter().any(|e| {
        matches!(e, Recorded::Progress(p) if p.job_id == id && p.stage == JobStage::TrackingObject)
    });
    assert!(progress);
}

#[test]
fn a_flat_box_reports_no_detail_and_stores_nothing() {
    let (host, rx) = FakeHost::new();
    let (project, clip) = project();
    *host.document.lock().unwrap() = Document::new(project);
    let request = Request {
        center: Vec2 { x: 0.08, y: 0.12 },
        size: Vec2 { x: 0.1, y: 0.15 },
        ..head_request(clip)
    };
    let id = run_job(&host, &rx, request);
    assert_eq!(result(&host, id), Ok(()));
    let r = report(&host, id).unwrap();
    assert_eq!(
        (r.region, r.failure),
        (None, Some(TrackingFailure::NoDetail))
    );
    assert_eq!(host.document.lock().unwrap().history_len(), 0);
}

#[test]
fn bad_requests_fail_at_once() {
    let (host, _rx) = FakeHost::new();
    let jobs = JobManager::with_workers(host.clone(), 1);
    let (project, clip) = project();
    let project = Arc::new(project);
    let check =
        |request: Request| start(&jobs, Arc::default(), Arc::clone(&project).into(), request);
    let good = head_request(clip);
    let invalid = |r: Result<JobId, IpcError>| matches!(r, Err(IpcError::InvalidEdit(_)));
    assert!(invalid(check(Request {
        size: Vec2 { x: 0.01, y: 0.5 },
        ..good
    })));
    assert!(invalid(check(Request {
        center: Vec2 { x: 0.95, y: 0.5 },
        ..good
    })));
    assert!(invalid(check(Request {
        center: Vec2 {
            x: f32::NAN,
            y: 0.5
        },
        ..good
    })));
    assert!(invalid(check(Request {
        at: Time::from_seconds(5),
        ..good
    })));
    assert!(invalid(check(Request {
        clip: ClipId::new(),
        ..good
    })));

    let mut locked = (*project).clone();
    let main = locked.main_index().unwrap();
    locked.tracks[main].locked = true;
    let r = start(&jobs, Arc::default(), Arc::new(locked).into(), good);
    assert!(matches!(r, Err(IpcError::TrackLocked(_))), "{r:?}");

    let slot = Arc::new(TrackingSlot::default());
    *slot.running.lock().unwrap() = Some(JobId(uuid::Uuid::nil()));
    let r = start(&jobs, slot, Arc::clone(&project).into(), good);
    assert!(matches!(r, Err(IpcError::Busy(_))), "{r:?}");
}

#[test]
fn the_grid_has_about_thirty_steps_per_timeline_second() {
    let (project, _) = project();
    let mut asset = project.media[0].clone();
    let with_rate = |asset: &mut MediaAsset, num: i64, den: i64| {
        asset.info.video.as_mut().unwrap().frame_rate = Some(Rational::new(num, den).unwrap());
    };
    let f = FLICKS_PER_SECOND;
    with_rate(&mut asset, 30, 1);
    assert_eq!(grid(&asset, 100), Time::from_flicks(f / 30));
    with_rate(&mut asset, 60, 1);
    assert_eq!(grid(&asset, 100), Time::from_flicks(f / 30));
    assert_eq!(grid(&asset, 50), Time::from_flicks(f / 60));
    with_rate(&mut asset, 120, 1);
    assert_eq!(grid(&asset, 25), Time::from_flicks(f / 120));
    assert_eq!(grid(&asset, 400), Time::from_flicks(16 * f / 120));
    with_rate(&mut asset, 30000, 1001);
    assert_eq!(grid(&asset, 100), Time::from_flicks(f * 1001 / 30000));
    asset.info.video.as_mut().unwrap().frame_rate = None;
    assert_eq!(grid(&asset, 100), Time::from_flicks(f / 30));
}

#[test]
fn coverage_maps_media_time_to_the_timeline() {
    let (project, clip) = project();
    let (_, clip) = project.clip(clip).unwrap();
    let s = Time::from_seconds;
    let half = Time::from_flicks(FLICKS_PER_SECOND / 2);
    assert_eq!(covered(clip, (half, s(1))), Some((half, s(1))));
    // Twice as fast from 0: media 0.5..1 s plays at 0.25..0.5 s.
    let mut fast = clip.clone();
    if let ClipSource::Media { speed, .. } = &mut fast.source {
        *speed = Speed::new(200).unwrap();
    }
    fast.duration = s(1);
    let quarter = Time::from_flicks(FLICKS_PER_SECOND / 4);
    assert_eq!(covered(&fast, (half, s(1))), Some((quarter, half)));
    // Reversed: the end of the media plays first.
    let mut reversed = clip.clone();
    if let ClipSource::Media { reverse, .. } = &mut reversed.source {
        *reverse = true;
    }
    reversed.duration = s(2);
    let (a, b) = covered(&reversed, (Time::ZERO, half)).unwrap();
    let one = Time::from_flicks(1);
    assert_eq!((a, b), (s(1) + half - one, s(2) - one));
    assert_eq!(covered(clip, (s(5), s(6))), None);
}

#[test]
fn a_clip_inside_a_compound_is_tracked_after_the_user_left_it() {
    let (host, rx) = FakeHost::new();
    let (project, clip) = project();
    *host.document.lock().unwrap() = Document::new(project);
    let timeline = host.inside_compound(vec![clip]);
    let jobs = JobManager::with_workers(host.clone(), 1);
    let id = start(&jobs, Arc::default(), timeline, head_request(clip)).unwrap();
    while wait_finished(&rx) != id {}
    assert_eq!(result(&host, id), Ok(()));
    let r = report(&host, id).expect("report");
    assert!(r.covered_start.is_some(), "found inside the compound");
    let doc = host.document.lock().unwrap();
    assert!(doc.open_path().is_empty());
    assert!(doc.root().tracked_region(r.region.unwrap()).is_some());
}
