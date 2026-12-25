use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};

use app_core::command::HistoryLabel;
use app_core::media::MediaPath;
use app_core::{Clip, ClipFields, Document, MediaId, VisualProps};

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

/// The 2 s panned-face clip on the main track, whole.
fn project() -> (Project, ClipId) {
    let asset = asset(&fixture("face-pan-2s.mkv"));
    let mut project = Project::new("Faces");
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
    let main = project
        .tracks
        .iter()
        .position(|t| t.id == project.main_track)
        .unwrap();
    project.tracks[main].clips = vec![clip];
    project.validate().unwrap();
    (project, id)
}

/// Always the same faces; counts its calls; on the first call it says so on `gate.0` and waits
/// for `gate.1`.
struct Fake {
    faces: Vec<Face>,
    calls: Arc<AtomicUsize>,
    gate: Option<Gate>,
}

type Gate = (mpsc::Sender<()>, mpsc::Receiver<()>);

impl Detect for Fake {
    fn detect(&mut self, _picture: &RgbImage) -> Result<Vec<Face>, VisionError> {
        if let Some((entered, gate)) = self.gate.take() {
            entered.send(()).ok();
            gate.recv().ok();
        }
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(self.faces.clone())
    }
}

fn face(x: f32, y: f32) -> Face {
    Face {
        center: Vec2 { x, y },
        size: Vec2 { x: 0.08, y: 0.1 },
        score: 0.9,
    }
}

fn cache_dir(name: &str) -> Arc<PreviewCache> {
    let dir = std::env::temp_dir().join(format!("cutframe-faces-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Arc::new(PreviewCache::open(&dir, 1 << 30).unwrap())
}

fn blur() -> EffectRef {
    EffectRef {
        id: PRIVACY_BLUR.parse().unwrap(),
        version: 1,
    }
}

/// An env whose detector is a [`Fake`] with `faces` (and the shared call counter).
fn env(
    cache: Option<Arc<PreviewCache>>,
    faces: Vec<Face>,
    gate: Option<Gate>,
) -> (FaceBlurEnv, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let gate = Mutex::new(gate);
    let counter = Arc::clone(&calls);
    let load: Arc<LoadDetector> = Arc::new(move || {
        Ok(Box::new(Fake {
            faces: faces.clone(),
            calls: Arc::clone(&counter),
            gate: gate.lock().unwrap().take(),
        }) as Box<dyn Detect>)
    });
    (
        FaceBlurEnv {
            slot: Arc::default(),
            cache,
            load,
            effect: blur(),
        },
        calls,
    )
}

fn request(clip: ClipId) -> Request {
    Request {
        clip,
        action: Action::Blur {
            mode: FaceBlurMode::Mosaic,
            strength: 0.05,
        },
    }
}

fn find(clip: ClipId) -> Request {
    Request {
        clip,
        action: Action::Find,
    }
}

fn report(host: &FakeHost, id: JobId) -> Option<FaceBlurReport> {
    host.events().into_iter().find_map(|e| match e {
        Recorded::FaceBlur(r) if r.job_id == id => Some(r),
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

/// Runs one job to the end on a document holding `project`.
fn run_job(
    host: &Arc<FakeHost>,
    rx: &mpsc::Receiver<JobId>,
    env: FaceBlurEnv,
    clip: ClipId,
) -> JobId {
    run_request(host, rx, env, request(clip))
}

fn run_request(
    host: &Arc<FakeHost>,
    rx: &mpsc::Receiver<JobId>,
    env: FaceBlurEnv,
    request: Request,
) -> JobId {
    let jobs = JobManager::with_workers(host.clone(), 1);
    let snapshot = host.snapshot();
    let id = start(&jobs, env, snapshot.into(), request).unwrap();
    while wait_finished(rx) != id {}
    id
}

#[test]
fn faces_become_blurs_in_one_history_entry_and_the_cache_makes_a_rerun_free() {
    let (host, rx) = FakeHost::new();
    let (project, clip) = project();
    *host.document.lock().unwrap() = Document::new(project.clone());
    let cache = cache_dir("rerun");
    let (env1, calls) = env(
        Some(cache.clone()),
        vec![face(0.3, 0.4), face(0.7, 0.6)],
        None,
    );
    let id = run_job(&host, &rx, env1, clip);
    assert_eq!(result(&host, id), Ok(()));
    // 2 s at 15 fps plus one grid step on each side that exists (the one before 0 does not).
    let analysed = calls.load(Ordering::Relaxed);
    assert!((30..=32).contains(&analysed), "{analysed}");
    let r = report(&host, id).unwrap();
    assert_eq!((r.clip, r.effects.len(), r.skipped), (clip, 2, 0));
    {
        let doc = host.document.lock().unwrap();
        assert_eq!(doc.undo_label(), Some(HistoryLabel::BlurFaces));
        let (_, c) = doc.project().clip(clip).unwrap();
        assert_eq!(
            c.effects.iter().map(|e| e.id).collect::<Vec<_>>(),
            r.effects
        );
        assert_eq!(
            c.effects[0].params["mode"].value,
            ParamValue::Choice("mosaic".into())
        );
    }
    let hash = project.media[0].fingerprint.hash.clone();
    assert!(cache.get(&hash, Product::Faces).is_some());
    let progress_ended = host.events().iter().any(|e| {
        matches!(e, Recorded::Progress(p) if p.job_id == id
            && p.stage == JobStage::DetectingFaces)
    });
    assert!(progress_ended);

    // A second run reads every frame from the cache and adds another set.
    let (env2, calls2) = env(Some(cache), vec![face(0.3, 0.4)], None);
    let id2 = run_job(&host, &rx, env2, clip);
    assert_eq!(result(&host, id2), Ok(()));
    assert_eq!(
        calls2.load(Ordering::Relaxed),
        0,
        "nothing decoded or detected"
    );
    assert_eq!(
        report(&host, id2).unwrap().effects.len(),
        2,
        "the cached faces"
    );
    assert_eq!(host.document.lock().unwrap().history_len(), 2);
}

#[test]
fn no_face_reports_empty_and_adds_nothing() {
    let (host, rx) = FakeHost::new();
    let (project, clip) = project();
    *host.document.lock().unwrap() = Document::new(project);
    let (env, _) = env(None, Vec::new(), None);
    let id = run_job(&host, &rx, env, clip);
    assert_eq!(result(&host, id), Ok(()));
    assert_eq!(report(&host, id).unwrap().effects, Vec::new());
    assert_eq!(host.document.lock().unwrap().history_len(), 0);
}

#[test]
fn more_than_eight_faces_blurs_eight_and_reports_the_rest() {
    let (host, rx) = FakeHost::new();
    let (project, clip) = project();
    *host.document.lock().unwrap() = Document::new(project);
    let faces = (0..9)
        .map(|i| face(0.15 + 0.35 * (i % 3) as f32, 0.15 + 0.35 * (i / 3) as f32))
        .collect();
    let (env, _) = env(None, faces, None);
    let id = run_job(&host, &rx, env, clip);
    let r = report(&host, id).unwrap();
    assert_eq!((r.effects.len(), r.skipped), (8, 1));
}

#[test]
fn cancel_keeps_the_cache_and_changes_nothing() {
    let (host, rx) = FakeHost::new();
    let (project, clip) = project();
    *host.document.lock().unwrap() = Document::new(project.clone());
    let cache = cache_dir("cancel");
    let (open, gate) = mpsc::channel();
    let (entered_tx, entered) = mpsc::channel();
    let (env, _) = env(
        Some(cache.clone()),
        vec![face(0.5, 0.5)],
        Some((entered_tx, gate)),
    );
    let jobs = JobManager::with_workers(host.clone(), 1);
    let id = start(
        &jobs,
        env.clone(),
        Arc::new(project.clone()).into(),
        request(clip),
    )
    .unwrap();
    assert!(matches!(
        start(
            &jobs,
            env.clone(),
            Arc::new(project.clone()).into(),
            request(clip)
        ),
        Err(IpcError::Busy(_))
    ));
    // Cancel while the first frame is being detected.
    entered.recv_timeout(Duration::from_secs(30)).unwrap();
    jobs.cancel(id);
    open.send(()).unwrap();
    while wait_finished(&rx) != id {}
    assert!(matches!(result(&host, id), Err(IpcError::Cancelled(_))));
    assert!(report(&host, id).is_none());
    assert_eq!(host.document.lock().unwrap().history_len(), 0);
    let saved: FacesCache = serde_json::from_slice(
        &cache
            .get(&project.media[0].fingerprint.hash, Product::Faces)
            .unwrap(),
    )
    .unwrap();
    assert!(!saved.frames.is_empty(), "the detected frame is kept");
    assert_eq!(env.slot.running(), None);
}

#[test]
fn a_replaced_project_cancels_and_a_deleted_clip_fails() {
    // Replaced: another project id.
    let (host, rx) = FakeHost::new();
    let (project, clip) = project();
    *host.document.lock().unwrap() = Document::new(project.clone());
    let (open, gate) = mpsc::channel();
    let (env1, _) = env(None, vec![face(0.5, 0.5)], Some((mpsc::channel().0, gate)));
    let jobs = JobManager::with_workers(host.clone(), 1);
    let id = start(&jobs, env1, Arc::new(project.clone()).into(), request(clip)).unwrap();
    *host.document.lock().unwrap() = Document::new(Project::new("Other"));
    open.send(()).unwrap();
    while wait_finished(&rx) != id {}
    assert!(matches!(result(&host, id), Err(IpcError::Cancelled(_))));

    // Same project, the clip deleted meanwhile.
    let (host, rx) = FakeHost::new();
    *host.document.lock().unwrap() = Document::new(project.clone());
    let (open, gate) = mpsc::channel();
    let (env2, _) = env(None, vec![face(0.5, 0.5)], Some((mpsc::channel().0, gate)));
    let jobs = JobManager::with_workers(host.clone(), 1);
    let id = start(&jobs, env2, Arc::new(project.clone()).into(), request(clip)).unwrap();
    let mut without = project.clone();
    for track in &mut without.tracks {
        track.clips.clear();
    }
    *host.document.lock().unwrap() = Document::new(without);
    open.send(()).unwrap();
    while wait_finished(&rx) != id {}
    assert!(matches!(result(&host, id), Err(IpcError::InvalidEdit(_))));
}

#[test]
fn requests_are_checked_before_a_job_starts() {
    let (host, _rx) = FakeHost::new();
    let jobs = JobManager::with_workers(host, 1);
    let (project, clip) = project();
    let (env, _) = env(None, Vec::new(), None);
    let try_start =
        |p: &Project, r: Request| start(&jobs, env.clone(), Arc::new(p.clone()).into(), r);
    let mut weak = request(clip);
    weak.action = Action::Blur {
        mode: FaceBlurMode::Blur,
        strength: 0.5,
    };
    assert!(matches!(
        try_start(&project, weak),
        Err(IpcError::InvalidEdit(_))
    ));
    assert!(matches!(
        try_start(&project, request(ClipId::new())),
        Err(IpcError::InvalidEdit(_))
    ));
    let mut locked = project.clone();
    for track in &mut locked.tracks {
        track.locked = true;
    }
    assert!(matches!(
        try_start(&locked, request(clip)),
        Err(IpcError::TrackLocked(_))
    ));
    let mut offline = project.clone();
    offline.media[0].path = MediaPath::absolute("Z:/missing/face.mkv");
    assert!(matches!(
        try_start(&offline, request(clip)),
        Err(IpcError::Unavailable(_))
    ));
    assert_eq!(env.slot.running(), None);
}

/// The whole pipeline with the real model (design §9 "real-model integration test"): the
/// committed panned-face clip gives one blur whose centre moves left to right with the face.
#[test]
fn the_real_model_follows_the_panned_face() {
    let (host, rx) = FakeHost::new();
    let (project, clip) = project();
    *host.document.lock().unwrap() = Document::new(project);
    let env = FaceBlurEnv {
        slot: Arc::default(),
        cache: None,
        load: Arc::new(load_yunet),
        effect: blur(),
    };
    let id = run_job(&host, &rx, env, clip);
    assert_eq!(result(&host, id), Ok(()));
    let r = report(&host, id).unwrap();
    assert_eq!(r.effects.len(), 1, "one face, one track");
    let doc = host.document.lock().unwrap();
    let (_, c) = doc.project().clip(clip).unwrap();
    let blur = &c.effects[0];
    let x = |seconds: f64| match blur.params["center"].at(Time::from_flicks(
        (seconds * app_core::FLICKS_PER_SECOND as f64) as i64,
    )) {
        ParamValue::Point(p) => p,
        other => panic!("{other:?}"),
    };
    // The face (a 90 px head on a 320 px frame) moves from x 10..100 to x 220..310 px.
    let (start, middle, end) = (x(0.0), x(1.0), x(1.9));
    assert!((start.x - 55.0 / 320.0).abs() < 0.05, "{start:?}");
    assert!((end.x - 260.0 / 320.0).abs() < 0.05, "{end:?}");
    assert!(start.x < middle.x && middle.x < end.x);
    assert!((start.y - 0.5).abs() < 0.1, "{start:?}");
    assert_eq!(
        blur.mix,
        app_core::Animated::constant(1.0),
        "visible throughout"
    );
}

#[test]
fn faces_are_blurred_on_the_clip_inside_the_compound_the_user_left() {
    let (host, rx) = FakeHost::new();
    let (project, clip) = project();
    *host.document.lock().unwrap() = Document::new(project);
    let timeline = host.inside_compound(vec![clip]);
    let path = timeline.path.clone();
    let (env, _) = env(None, vec![face(0.3, 0.4)], None);
    let jobs = JobManager::with_workers(host.clone(), 1);
    let id = start(&jobs, env, timeline, request(clip)).unwrap();
    while wait_finished(&rx) != id {}
    assert_eq!(result(&host, id), Ok(()));
    let doc = host.document.lock().unwrap();
    assert!(doc.open_path().is_empty());
    let inside = doc.root().opened_at(&path).unwrap();
    assert_eq!(inside.clip(clip).unwrap().1.effects.len(), 1);
    assert_eq!(report(&host, id).unwrap().effects.len(), 1);
}

fn found(host: &FakeHost, id: JobId) -> FacesFoundReport {
    host.events()
        .into_iter()
        .find_map(|e| match e {
            Recorded::FacesFound(r) if r.job_id == id => Some(r),
            _ => None,
        })
        .expect("a report")
}

#[test]
fn finding_stores_every_face_once_and_blurs_nothing() {
    let (host, rx) = FakeHost::new();
    let (project, clip) = project();
    *host.document.lock().unwrap() = Document::new(project);
    // Nine faces: more than one run may blur, so the cap must not apply here.
    let faces: Vec<Face> = (0..9)
        .map(|i| face(0.15 + 0.35 * (i % 3) as f32, 0.15 + 0.35 * (i / 3) as f32))
        .collect();
    let (env1, _) = env(None, faces.clone(), None);
    let id = run_request(&host, &rx, env1, find(clip));
    assert_eq!(result(&host, id), Ok(()));
    let r = found(&host, id);
    assert_eq!(
        (r.faces.len(), r.added, r.skipped, r.meetings),
        (9, 9, 0, 0)
    );
    {
        let doc = host.document.lock().unwrap();
        assert_eq!(doc.undo_label(), Some(HistoryLabel::FindFaces));
        assert_eq!(doc.project().validate(), Ok(()));
        let (_, c) = doc.project().clip(clip).unwrap();
        assert!(c.effects.is_empty());
        assert_eq!(doc.project().regions_of_clip(c).count(), 9);
    }
    // Again: the same faces, no history entry.
    let (env2, _) = env(None, faces, None);
    let id = run_request(&host, &rx, env2, find(clip));
    assert_eq!(result(&host, id), Ok(()));
    let again = found(&host, id);
    assert_eq!((again.faces, again.added), (r.faces, 0));
    assert_eq!(host.document.lock().unwrap().history_len(), 1);
}

#[test]
fn finding_no_face_reports_it_and_a_freeze_frame_works() {
    let (host, rx) = FakeHost::new();
    let (mut project, clip) = project();
    let media = project.media[0].id;
    for track in &mut project.tracks {
        for c in &mut track.clips {
            c.source = ClipSource::Freeze {
                media,
                source_time: Time::from_seconds(1),
            };
        }
    }
    *host.document.lock().unwrap() = Document::new(project);
    let (none, _) = env(None, Vec::new(), None);
    let id = run_request(&host, &rx, none, find(clip));
    assert_eq!(result(&host, id), Ok(()));
    assert!(found(&host, id).faces.is_empty());
    assert_eq!(host.document.lock().unwrap().history_len(), 0);

    let (one, _) = env(None, vec![face(0.5, 0.5)], None);
    let id = run_request(&host, &rx, one, find(clip));
    let r = found(&host, id);
    let doc = host.document.lock().unwrap();
    let (_, c) = doc.project().clip(clip).unwrap();
    let ids: Vec<_> = doc.project().regions_of_clip(c).map(|r| r.id).collect();
    assert_eq!((ids.len(), &ids), (1, &r.faces));
}

/// Two faces, one chosen: only its box is blurred, wherever it is.
#[test]
fn blurring_one_found_face_leaves_the_other_alone() {
    let (host, rx) = FakeHost::new();
    let (project, clip) = project();
    *host.document.lock().unwrap() = Document::new(project);
    let (env, _) = env(None, vec![face(0.3, 0.4), face(0.7, 0.6)], None);
    let id = run_request(&host, &rx, env, find(clip));
    let chosen = found(&host, id).faces[1];
    let mut doc = host.document.lock().unwrap();
    let region = doc.project().tracked_region(chosen).unwrap().clone();
    let rate = doc.project().settings.frame_rate;
    let settings = blur_settings(FaceBlurMode::Blur, 0.04).unwrap();
    doc.execute(Box::new(AddFaceBlurs::for_regions(
        clip,
        blur(),
        settings,
        &[&region],
        rate,
    )))
    .unwrap();
    let (_, c) = doc.project().clip(clip).unwrap();
    assert_eq!(c.effects.len(), 1);
    assert_eq!(c.effects[0].region, Some(chosen));
    match c.effects[0].params["center"].at(Time::from_seconds(1)) {
        ParamValue::Point(p) => assert!((p.x - region.track.samples[0].center.x).abs() < 1e-3),
        other => panic!("{other:?}"),
    }
}
