use std::path::PathBuf;
use std::sync::mpsc;

use app_core::effects::{EffectId, EffectRef};
use app_core::media::MediaPath;
use app_core::transition::Transition;
use app_core::{Clip, ClipFields, ClipSource, MediaAsset, MediaId, Rgba8, VisualProps};

use super::*;
use crate::derived::tests::test_gpu;
use crate::face_blur::load_yunet;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

fn asset(path: &str) -> MediaAsset {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../crates")
        .join(path);
    let probed = engine::media::probe(&path).unwrap();
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: engine::media::fingerprint(&path).unwrap(),
        info: probed.info,
    }
}

fn seconds(s: i64) -> Time {
    Time::from_seconds(s)
}

fn colour(start: i64, duration: i64) -> Clip {
    Clip::color("Black", seconds(start), seconds(duration), Rgba8::BLACK)
}

fn shown(asset: &MediaAsset, start: i64, duration: i64) -> Clip {
    Clip::from(ClipFields {
        source: ClipSource::media_at(asset.id, Time::ZERO),
        visual: Some(VisualProps::default()),
        ..colour(start, duration).into()
    })
}

/// Two seconds of black, two of the photo with three faces, two of black.
fn portrait_between_black() -> Project {
    let photo = asset("vision/tests/fixtures/faces-pd.jpg");
    let mut project = Project::new("Cover");
    (project.settings.width, project.settings.height) = (1280, 720);
    let main = project.main_index().unwrap();
    project.tracks[main].clips = vec![colour(0, 2), shown(&photo, 2, 2), colour(4, 2)];
    project.media.push(photo);
    project.validate().unwrap();
    project
}

fn env() -> Env {
    Env {
        gpu: test_gpu(),
        fonts: FontLibraryHandle::default(),
        catalog: Arc::default(),
        luts: LutStore::default(),
        mattes: Default::default(),
        load: Arc::new(load_yunet),
    }
}

struct Rig {
    host: Arc<FakeHost>,
    finished: mpsc::Receiver<JobId>,
    jobs: JobManager,
    store: Arc<CoverSuggestions>,
}

impl Rig {
    fn new() -> Self {
        let (host, finished) = FakeHost::new();
        Self {
            jobs: JobManager::with_workers(host.clone(), 1),
            host,
            finished,
            store: Arc::default(),
        }
    }

    fn start(&self, project: Project, range: Option<ExportRange>) -> Result<JobId, IpcError> {
        self.store
            .start(&self.jobs, env(), Arc::new(project), range)
    }

    fn result(&self, id: JobId) -> Result<Vec<CoverSuggestion>, IpcError> {
        while wait_finished(&self.finished) != id {}
        let events = self.host.events();
        let end = events
            .iter()
            .find_map(|e| match e {
                Recorded::Finished(f) if f.job_id == id => Some(f.result.clone()),
                _ => None,
            })
            .expect("finished");
        end.map(|()| {
            events
                .into_iter()
                .find_map(|e| match e {
                    Recorded::CoverSuggestion(r) if r.job_id == id => Some(r.covers),
                    _ => None,
                })
                .inspect(|covers| {
                    let output = self.jobs.output(id);
                    assert_eq!(output, Some(JobOutput::Covers(covers.clone())));
                })
                .expect("a report")
        })
    }
}

#[test]
fn covers_come_from_the_picture_with_faces_never_from_black() {
    let rig = Rig::new();
    let id = rig.start(portrait_between_black(), None).unwrap();
    let covers = rig.result(id).unwrap();
    assert_eq!(covers.len(), SUGGESTIONS, "{covers:?}");
    for cover in &covers {
        assert!(cover.has_face);
        assert!(cover.time >= seconds(2) && cover.time < seconds(4));
    }
    let picture = rig.store.picture(id, 0).expect("a picture");
    assert_eq!(picture[..2], [0xff, 0xd8], "a JPEG");
    assert!(rig.store.picture(id, 3).is_none());
    assert!(rig.store.picture(JobId::new(), 0).is_none());
}

#[test]
fn a_black_range_gives_no_cover_and_an_empty_one_no_job() {
    let rig = Rig::new();
    let range = |start, end| {
        Some(ExportRange {
            start: seconds(start),
            end: seconds(end),
        })
    };
    let id = rig.start(portrait_between_black(), range(4, 60)).unwrap();
    assert_eq!(rig.result(id), Ok(Vec::new()));
    for (project, range) in [
        (Project::new("Empty"), None),
        (portrait_between_black(), range(3, 3)),
        (portrait_between_black(), range(10, 12)),
    ] {
        assert!(matches!(
            rig.start(project, range),
            Err(IpcError::InvalidEdit(_))
        ));
    }
}

#[test]
fn offline_media_is_passed_over_unless_nothing_else_is_there() {
    let mut project = portrait_between_black();
    project.media[0].path = MediaPath::absolute("/nowhere/faces.jpg");
    let rig = Rig::new();
    let id = rig.start(project.clone(), None).unwrap();
    assert_eq!(rig.result(id), Ok(Vec::new()), "the rest is black");
    let photo = ExportRange {
        start: seconds(2),
        end: seconds(4),
    };
    let id = rig.start(project, Some(photo)).unwrap();
    assert!(matches!(rig.result(id), Err(IpcError::Unavailable(_))));
}

#[test]
fn a_new_search_cancels_the_one_before() {
    let rig = Rig::new();
    let first = rig.start(portrait_between_black(), None).unwrap();
    let second = rig.start(portrait_between_black(), None).unwrap();
    assert_eq!(rig.result(second).unwrap().len(), SUGGESTIONS);
    assert!(rig.store.picture(second, 0).is_some());
    assert!(rig.store.picture(first, 0).is_none());
}

#[test]
fn candidates_are_spread_and_keep_out_of_transitions() {
    let mut project = portrait_between_black();
    assert_eq!(project.settings.frame_rate, app_core::FrameRate::FPS_30);
    let frames = frame_range(&project, None).unwrap();
    assert_eq!(frames, 0..180);
    let all = candidates(&project, &frames);
    assert_eq!(all.len(), 12);
    assert_eq!((all[0], all[11]), (7, 172));

    // A second of transition around the first cut (frame 60).
    let main = project.main_index().unwrap();
    project.tracks[main].clips[0].transition = Some(Transition {
        effect: EffectRef {
            id: "dissolve".parse::<EffectId>().unwrap(),
            version: 1,
        },
        duration: seconds(1),
        params: Default::default(),
    });
    let steady = candidates(&project, &frames);
    assert!(steady.len() < all.len());
    assert!(steady.iter().all(|n| !(45..75).contains(n)), "{steady:?}");
    // On a hidden track it does not matter; with nothing else, transition frames will do.
    assert!(!candidates(&project, &(50..70)).is_empty());
    let mut covered = project.clone();
    covered.tracks[main].hidden = true;
    assert_eq!(candidates(&covered, &frames), all);

    // A long video is not looked at more closely than that.
    let mut long = Project::new("Long");
    let main = long.main_index().unwrap();
    long.tracks[main].clips = vec![colour(0, 3600)];
    let frames = frame_range(&long, None).unwrap();
    assert_eq!(candidates(&long, &frames).len() as i64, MAX_FRAMES);
    assert_eq!(candidates(&long, &(5..7)), [5, 6]);
}
