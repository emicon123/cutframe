use std::sync::mpsc;

use app_core::beats::is_beat;
use app_core::command::HistoryLabel;
use app_core::media::MediaPath;
use app_core::{AutoEditPace, Clip, Document, MomentRef, UnusedReason};

use super::*;
use crate::jobs::JobHost;
use crate::jobs::tests::FakeHost;
use crate::moments::tests::{asset_at, fixture, host, nobody, result, watched};

/// `scene-cuts.mp4` (a cut each second), a photo, a file that is gone and 20 s of drums at 120 BPM.
struct Fixture {
    host: Arc<FakeHost>,
    rx: mpsc::Receiver<JobId>,
    jobs: JobManager,
    cache: Arc<MomentCache>,
    state: AutoEditState,
    media: Vec<MediaId>,
    music: MediaId,
    _dir: tempfile::TempDir,
}

fn settings(pace: AutoEditPace) -> AutoEditSettings {
    AutoEditSettings {
        pace,
        length: Some(Time::from_seconds(10)),
        keep_sound: false,
        excluded: Vec::new(),
    }
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let song = asset_at(&crate::beats::tests::write_track(dir.path(), true));
        let mut gone = fixture("face-pan-2s.mkv");
        gone.path = MediaPath::absolute("C:\\nowhere\\gone.mkv");
        let media = [fixture("scene-cuts.mp4"), fixture("image.png"), gone];
        let mut project = Project::new("Auto edit");
        let ids = media.iter().map(|m| m.id).collect();
        let music = song.id;
        project.media = media.into();
        project.media.push(song);
        project.validate().unwrap();
        let (host, rx, jobs) = host(&project);
        Self {
            host,
            rx,
            jobs,
            cache: Arc::default(),
            state: AutoEditState::default(),
            media: ids,
            music,
            _dir: dir,
        }
    }

    fn start(&self, load: Arc<LoadDetector>) -> Result<JobId, IpcError> {
        self.start_with(load, &self.media, self.music)
    }

    fn start_with(
        &self,
        load: Arc<LoadDetector>,
        media: &[MediaId],
        music: MediaId,
    ) -> Result<JobId, IpcError> {
        let project = self.host.snapshot();
        self.state
            .start(&self.jobs, &self.cache, load, project, media, music)
    }

    fn analysed() -> Self {
        let f = Self::new();
        let id = f.start(nobody().0.load).unwrap();
        assert_eq!(result(&f.host, &f.rx, id), Ok(()));
        f
    }

    fn plan(&self, settings: &AutoEditSettings) -> Result<AutoEditPlan, IpcError> {
        self.state.plan(&self.host.snapshot(), settings)
    }

    fn change(&self, edit: impl FnOnce(&mut Project)) {
        let mut project = (*self.host.snapshot()).clone();
        edit(&mut project);
        *self.host.document.lock().unwrap() = Document::new(project);
    }
}

#[test]
fn the_cuts_land_on_the_beats_and_no_clip_shows_a_scene_cut() {
    let f = Fixture::analysed();
    let settings = settings(AutoEditPace::Fast);
    let plan = f.plan(&settings).unwrap();
    let bpm = plan.bpm.unwrap();
    assert!((bpm - 120.0).abs() < 2.0, "{bpm}");
    assert_eq!(plan.unused.len(), 1);
    assert_eq!(plan.unused[0].media, f.media[2]);
    assert_eq!(plan.unused[0].reason, UnusedReason::Unreadable);
    assert!(plan.segments.len() >= 2 && plan.ends_early);

    let before = f.host.snapshot();
    {
        let mut doc = f.host.document.lock().unwrap();
        let command = f.state.command(doc.project(), &settings).unwrap().unwrap();
        doc.execute(Box::new(command)).unwrap();
        assert_eq!(doc.undo_label(), Some(HistoryLabel::AutoEdit));
        assert_eq!(doc.history_len(), 1);
    }
    let after = f.host.snapshot();
    let clips: &[Clip] = &after.main().unwrap().clips;
    assert_eq!(clips.len(), plan.segments.len());
    let song = after
        .clips()
        .find(|c| c.source.media() == Some(f.music))
        .unwrap();
    assert!(song.markers.iter().all(is_beat) && !song.markers.is_empty());
    let frame = after.settings.frame_rate.frame_duration().as_seconds_f64();
    for clip in clips {
        // A thump every half second of the song, the first at 0.25 s.
        let heard = (song.source_in() + (clip.end() - song.start)).as_seconds_f64();
        let off = (heard - 0.25).rem_euclid(0.5);
        assert!(off.min(0.5 - off) <= frame, "{heard}");
        if clip.source.media() == Some(f.media[0]) {
            let (from, to) = (clip.source_in(), clip.source_end().unwrap());
            for cut in [1, 2].map(Time::from_seconds) {
                assert!(cut <= from || to <= cut, "{from:?}..{to:?}");
            }
        }
    }
    let mut doc = f.host.document.lock().unwrap();
    doc.undo();
    assert_eq!(doc.project(), &*before);
}

#[test]
fn another_moment_takes_the_place_of_an_excluded_one() {
    let f = Fixture::analysed();
    let mut settings = settings(AutoEditPace::Fast);
    let first = f.plan(&settings).unwrap();
    let photo = MomentRef {
        media: f.media[1],
        sample: Time::ZERO,
    };
    assert!(first.segments.iter().any(|s| s.moment == photo));
    settings.excluded.push(photo);
    let second = f.plan(&settings).unwrap();
    assert!(second.segments.iter().all(|s| s.moment != photo));
    assert_eq!(f.plan(&settings).unwrap(), second);
    settings.length = Some(Time::ZERO);
    assert!(matches!(f.plan(&settings), Err(IpcError::InvalidEdit(_))));
}

#[test]
fn an_analysis_belongs_to_the_media_it_saw() {
    let f = Fixture::analysed();
    let settings = settings(AutoEditPace::Medium);
    let known = f.host.snapshot();
    f.change(|p| p.tracks[0].hidden = true);
    assert!(f.plan(&settings).is_ok());
    for edit in [
        (|p: &mut Project| p.media[0].fingerprint.hash = "00".repeat(16)) as fn(&mut Project),
        |p| {
            p.media.pop();
        },
        |p| p.id = ProjectId::new(),
    ] {
        f.change(edit);
        assert!(matches!(f.plan(&settings), Err(IpcError::Stale(_))));
        assert!(f.state.command(&f.host.snapshot(), &settings).is_none());
        *f.host.document.lock().unwrap() = Document::new((*known).clone());
        assert!(f.plan(&settings).is_ok());
    }
    f.state.clear(&f.jobs);
    assert!(matches!(f.plan(&settings), Err(IpcError::Stale(_))));
}

#[test]
fn a_cancelled_analysis_leaves_nothing_and_a_finished_one_is_remembered() {
    let f = Fixture::new();
    let (looking, looked) = mpsc::channel();
    let (go, wait) = mpsc::channel::<()>();
    let wait = Arc::new(Mutex::new(wait));
    let faces = watched(move || {
        looking.send(()).ok();
        // Until the test lets go.
        lock(&wait).recv().ok();
    });
    let id = f.start(faces.load).unwrap();
    looked.recv().unwrap();
    assert!(matches!(f.start(nobody().0.load), Err(IpcError::Busy(_))));
    f.state.cancel(&f.jobs);
    drop(go);
    let end = result(&f.host, &f.rx, id);
    assert!(matches!(end, Err(IpcError::Cancelled(_))), "{end:?}");
    let settings = settings(AutoEditPace::Fast);
    assert!(matches!(f.plan(&settings), Err(IpcError::Stale(_))));

    // The next run starts over, and one after that needs no look at all.
    for looks in [true, false] {
        let (faces, calls) = nobody();
        let id = f.start(faces.load).unwrap();
        assert_eq!(result(&f.host, &f.rx, id), Ok(()));
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed) > 0, looks);
    }
}

#[test]
fn what_cannot_be_analysed_is_refused_at_once() {
    let f = Fixture::new();
    let load = nobody().0.load;
    let (video, song) = (f.media[0], f.music);
    for (media, music) in [
        (vec![], song),
        (vec![song], song),
        (vec![MediaId::new()], song),
        (vec![video], video),
        (vec![video], MediaId::new()),
    ] {
        let refused = f.start_with(Arc::clone(&load), &media, music);
        assert!(matches!(refused, Err(IpcError::InvalidEdit(_))));
    }
    f.change(|p| {
        p.media.last_mut().unwrap().path = MediaPath::absolute("C:\\nowhere\\gone.wav");
    });
    let refused = f.start(Arc::clone(&load));
    assert!(matches!(refused, Err(IpcError::Unavailable(_))));
}

/// On the empty timeline of a new project the footage sets the frame rate, and the cuts lie on its frames.
#[test]
fn the_cuts_are_on_the_frames_of_a_rate_that_follows_the_footage() {
    use app_core::{FrameRate, Rational};
    let f = Fixture::analysed();
    f.change(|project| {
        let video = project.media[0].info.video.as_mut().unwrap();
        video.frame_rate = Some(Rational::new(25, 1).unwrap());
    });
    let state = crate::state::AppState::for_tests((*f.host.snapshot()).clone());
    let settings = settings(AutoEditPace::Fast);
    let ((), matched) = state.test_adding(|project| {
        let command = f.state.command(project, &settings).ok_or_else(stale)??;
        Ok((Box::new(command), ()))
    });
    assert_eq!(matched, Some(FrameRate::FPS_25));
    let project = state.snapshot();
    assert_eq!(project.settings.frame_rate, FrameRate::FPS_25);
    let clips = &project.main().unwrap().clips;
    assert!(clips.len() >= 2);
    for clip in clips {
        let frame = clip.end().to_frames(FrameRate::FPS_25);
        assert_eq!(clip.end(), Time::from_frames(frame, FrameRate::FPS_25));
    }
    state.test_edit(|doc| Ok(doc.undo().then_some(())));
    assert_eq!(*state.snapshot(), *f.host.snapshot());
}
