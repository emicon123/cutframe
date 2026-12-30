use std::path::PathBuf;
use std::sync::mpsc;

use app_core::Document;
use app_core::props::FitMode;

use super::*;
use crate::jobs::JobHost;
use crate::jobs::tests::{FakeHost, Recorded};
use crate::moments::tests::{asset_at, fixture, host, nobody, project_with, result, watched};

/// The three scenes of `scene-cuts.mp4`, a second each, slowed down to ten and without its tone.
fn scenes() -> (Project, ClipId) {
    let mut asset = fixture("scene-cuts.mp4");
    asset.info.audio.clear();
    project_with(asset, 10)
}

fn ten_seconds() -> HighlightSettings {
    HighlightSettings {
        max_length: Time::from_seconds(10),
        count: 3,
    }
}

struct Fixture {
    host: Arc<FakeHost>,
    rx: mpsc::Receiver<JobId>,
    jobs: JobManager,
    cache: Arc<MomentCache>,
    state: HighlightState,
    clip: ClipId,
}

impl Fixture {
    fn new((project, clip): (Project, ClipId)) -> Self {
        let (host, rx, jobs) = host(&project);
        Self {
            host,
            rx,
            jobs,
            cache: Arc::default(),
            state: HighlightState::default(),
            clip,
        }
    }

    /// Analysed, with nobody in the pictures.
    fn analysed(project: (Project, ClipId)) -> Self {
        let fixture = Self::new(project);
        let id = fixture.start(nobody().0).unwrap();
        assert_eq!(result(&fixture.host, &fixture.rx, id), Ok(()));
        fixture
    }

    fn open(&self) -> OpenTimeline {
        self.host.snapshot().into()
    }

    fn start(&self, faces: FaceSource) -> Result<JobId, IpcError> {
        let open = self.open();
        self.state
            .start(&self.jobs, &self.cache, faces, open, self.clip)
    }

    fn find(&self) -> Result<HighlightList, IpcError> {
        self.state.find(&self.open(), &ten_seconds())
    }

    fn request(&self, vertical: bool) -> AddHighlightsRequest {
        let found = self.find().unwrap().highlights;
        AddHighlightsRequest {
            clip: self.clip,
            ranges: found.iter().map(|h| h.range).collect(),
            name: "Highlight".into(),
            vertical,
        }
    }

    fn add(&self, open: OpenTimeline, request: AddHighlightsRequest) -> Result<JobId, IpcError> {
        self.state
            .start_adding(&self.jobs, nobody().0, open, request)
    }

    fn report(&self) -> HighlightsAddedReport {
        let events = self.host.events();
        let report = events.into_iter().find_map(|e| match e {
            Recorded::HighlightsAdded(r) => Some(r),
            _ => None,
        });
        report.expect("a report")
    }

    /// Changes the clip as an edit would.
    fn change(&self, edit: impl FnOnce(&mut Clip)) {
        let mut project = (*self.host.snapshot()).clone();
        let main = project.main_index().unwrap();
        edit(&mut project.tracks[main].clips[0]);
        *self.host.document.lock().unwrap() = Document::new(project);
    }
}

fn is_stale<T: std::fmt::Debug>(result: Result<T, IpcError>) -> bool {
    matches!(result, Err(IpcError::Stale(_)))
}

#[test]
fn the_scenes_of_a_silent_clip_are_found_and_added_in_one_undo_step() {
    let f = Fixture::analysed(scenes());
    let found = f.find().unwrap();
    assert!(!found.has_sound && !found.has_transcript);
    // One in each scene, and the scenes change every ten seconds.
    let mut scenes: Vec<i64> = found
        .highlights
        .iter()
        .map(|h| {
            let scene = Time::from_seconds(10).flicks();
            assert_eq!(
                h.range.start.flicks() / scene,
                (h.range.end.flicks() - 1) / scene
            );
            h.range.start.flicks() / scene
        })
        .collect();
    scenes.sort_unstable();
    assert_eq!(scenes, [0, 1, 2]);

    let before = f.host.snapshot();
    let id = f.add(f.open(), f.request(false)).unwrap();
    assert_eq!(result(&f.host, &f.rx, id), Ok(()));
    let report = f.report();
    assert_eq!((report.job_id, report.clips.len()), (id, 3));
    assert!(report.without_subject.is_empty());
    let after = f.host.snapshot();
    assert_eq!(after.settings, before.settings);
    for (id, highlight) in report.clips.iter().zip(&found.highlights) {
        let (_, copy) = after.clip(*id).unwrap();
        let earlier = found.highlights.iter().map(|h| h.range);
        let earlier = earlier.filter(|r| r.start < highlight.range.start);
        let start = earlier.fold(Time::from_seconds(30), |at, r| at + (r.end - r.start));
        assert_eq!(copy.start, start, "in time order behind the clip");
        assert_eq!(copy.duration, highlight.range.end - highlight.range.start);
    }
    // Still the analysed clip.
    assert_eq!(f.find().unwrap(), found);
    let mut doc = f.host.document.lock().unwrap();
    assert_eq!(doc.undo_label(), Some(HistoryLabel::AddHighlights));
    assert_eq!(doc.history_len(), 1);
    doc.undo();
    assert_eq!(doc.project(), &*before);
}

#[test]
fn upright_highlights_change_the_canvas_in_the_same_step() {
    let f = Fixture::analysed(scenes());
    let before = f.host.snapshot();
    let request = f.request(true);
    let id = f.add(f.open(), request.clone()).unwrap();
    assert_eq!(result(&f.host, &f.rx, id), Ok(()));
    let report = f.report();
    assert_eq!(report.without_subject, report.clips);
    let after = f.host.snapshot();
    assert_eq!((after.settings.width, after.settings.height), UPRIGHT);
    assert_eq!(after.settings.frame_rate, before.settings.frame_rate);
    for id in &report.clips {
        let (_, copy) = after.clip(*id).unwrap();
        assert_eq!(copy.visual.as_ref().unwrap().fit, FitMode::Fill);
    }
    let (_, original) = after.clip(f.clip).unwrap();
    assert_eq!(original.visual, before.clip(f.clip).unwrap().1.visual);
    {
        let mut doc = f.host.document.lock().unwrap();
        assert_eq!(doc.history_len(), 1);
        doc.undo();
        assert_eq!(doc.project(), &*before);
        doc.redo();
        assert_eq!(doc.project(), &*after);
    }

    // Again in the upright project: only the copies are added.
    let id = f.add(f.open(), request).unwrap();
    assert_eq!(result(&f.host, &f.rx, id), Ok(()));
    assert_eq!(f.host.snapshot().settings, after.settings);
    assert_eq!(f.host.document.lock().unwrap().history_len(), 2);
}

#[test]
fn an_analysis_belongs_to_what_the_clip_shows() {
    let f = Fixture::analysed(scenes());
    let request = f.request(false);
    let before = f.open();
    f.change(|c| c.start = Time::from_seconds(5));
    assert!(f.find().is_ok(), "moving is fine");
    f.change(|c| c.duration = Time::from_seconds(20));
    assert!(is_stale(f.find()));
    assert!(is_stale(f.add(f.open(), request.clone())));
    // Trimmed after the start: the job finds out when it wants to add.
    let id = f.add(before, request).unwrap();
    assert!(is_stale(result(&f.host, &f.rx, id)));
    assert_eq!(f.host.document.lock().unwrap().history_len(), 0);

    f.change(|c| c.duration = Time::from_seconds(30));
    assert!(f.find().is_ok(), "undone");
    let mut relinked = (*f.host.snapshot()).clone();
    relinked.media[0].fingerprint.hash = "00".repeat(16);
    assert!(is_stale(
        f.state.find(&Arc::new(relinked).into(), &ten_seconds())
    ));
    let mut other = (*f.host.snapshot()).clone();
    other.id = ProjectId::new();
    assert!(is_stale(
        f.state.find(&Arc::new(other).into(), &ten_seconds())
    ));
    f.state.clear(&f.jobs);
    assert!(is_stale(f.find()));
}

#[test]
fn a_cancelled_analysis_leaves_nothing_and_only_one_runs() {
    let f = Fixture::new(scenes());
    let (looking, looked) = mpsc::channel();
    let (go, wait) = mpsc::channel::<()>();
    let wait = Arc::new(Mutex::new(wait));
    let id = f
        .start(watched(move || {
            looking.send(()).ok();
            // Until the test lets go.
            lock(&wait).recv().ok();
        }))
        .unwrap();
    looked.recv().unwrap();
    assert!(matches!(f.start(nobody().0), Err(IpcError::Busy(_))));
    f.state.cancel(&f.jobs);
    drop(go);
    let end = result(&f.host, &f.rx, id);
    assert!(matches!(end, Err(IpcError::Cancelled(_))), "{end:?}");
    assert!(is_stale(f.find()));
    let id = f.start(nobody().0).unwrap();
    assert_eq!(result(&f.host, &f.rx, id), Ok(()));
}

#[test]
fn what_cannot_be_analysed_or_added_is_refused_at_once() {
    let (mut project, clip) = scenes();
    project.media[0].path = app_core::media::MediaPath::absolute("C:\\nowhere\\gone.mp4");
    let offline = Fixture::new((project, clip));
    let refused = offline.start(nobody().0);
    assert!(matches!(refused, Err(IpcError::Unavailable(_))));

    let mut f = Fixture::analysed(scenes());
    let mut request = f.request(false);
    request.ranges.push(request.ranges[0]);
    let refused = f.add(f.open(), request);
    assert!(matches!(refused, Err(IpcError::InvalidEdit(_))));
    let settings = HighlightSettings {
        count: 0,
        ..ten_seconds()
    };
    let refused = f.state.find(&f.open(), &settings);
    assert!(matches!(refused, Err(IpcError::InvalidEdit(_))));
    f.clip = ClipId::new();
    let refused = f.start(nobody().0);
    assert!(matches!(refused, Err(IpcError::InvalidEdit(_))));
}

/// Ten minutes of a real talking head whose sound is off from 2:00 to 3:00 and whose picture is
/// blurred from 5:00 to 6:00.
#[test]
#[ignore = "needs CUTFRAME_TEST_MEDIA and NVENC; takes minutes, run in release by hand"]
fn a_real_ten_minute_talk() {
    let Some(folder) = std::env::var_os("CUTFRAME_TEST_MEDIA").map(PathBuf::from) else {
        eprintln!("CUTFRAME_TEST_MEDIA is not set");
        return;
    };
    // How long each part took.
    tracing_subscriber::fmt().with_ansi(false).try_init().ok();
    let dir = tempfile::tempdir().unwrap();
    let talk = dir.path().join("talk.mp4");
    let ffmpeg = concat!(env!("CARGO_MANIFEST_DIR"), "/../.ffmpeg/bin/ffmpeg.exe");
    let status = std::process::Command::new(ffmpeg)
        .args(["-v", "error", "-stream_loop", "-1", "-i"])
        .arg(folder.join("people/talking-1080p-ccbysa.webm"))
        .args(["-t", "600"])
        .args(["-vf", "gblur=sigma=25:enable='between(t,300,360)'"])
        .args(["-af", "volume=0:enable='between(t,120,180)'"])
        // A key frame every second, as phones make them.
        .args(["-c:v", "h264_nvenc", "-g", "30", "-b:v", "12M"])
        .args(["-c:a", "aac"])
        .arg(&talk)
        .status()
        .unwrap();
    assert!(status.success());

    let f = Fixture::new(project_with(asset_at(&talk), 100));
    let faces = FaceSource {
        cache: None,
        load: Arc::new(crate::face_blur::load_yunet),
    };
    let started = Instant::now();
    f.start(faces).unwrap();
    // Longer than the patience of `wait_finished`.
    f.rx.recv().unwrap();
    let analysed = started.elapsed();
    let kept = lock(&f.state.analysis);
    let footage = Arc::clone(&kept.as_ref().unwrap().footage);
    drop(kept);
    let bad = |from: i64, to: i64| {
        let part = footage.samples_in(&(Time::from_seconds(from)..Time::from_seconds(to)));
        let bad = part.iter().filter(|s| s.rating.is_none()).count();
        format!("{bad}/{}", part.len())
    };
    eprintln!(
        "analysed in {analysed:?}: {} samples, unrated {} blurred, {} elsewhere before, {} after; cuts {:?}",
        footage.samples.len(),
        bad(300, 360),
        bad(0, 300),
        bad(360, 600),
        footage
            .cuts
            .iter()
            .map(|c| c.as_seconds_f64())
            .collect::<Vec<_>>()
    );
    for (length, count) in [(15, 5), (30, 5), (60, 5)] {
        let settings = HighlightSettings {
            max_length: Time::from_seconds(length),
            count,
        };
        let started = Instant::now();
        let list = f.state.find(&f.open(), &settings).unwrap();
        eprintln!("{length} s, chosen in {:?}:", started.elapsed());
        assert!(list.has_sound);
        assert!(list.highlights.len() >= 3);
        for highlight in &list.highlights {
            let at = |t: Time| t.as_seconds_f64();
            let (start, end) = (at(highlight.range.start), at(highlight.range.end));
            eprintln!("  {start:.2}..{end:.2} {:?}", highlight.reasons);
            let inside = |from: f64, to: f64| (end.min(to) - start.max(from)).max(0.0);
            assert!(inside(120.0, 180.0) < 4.0, "silent");
            assert!(inside(300.0, 360.0) <= 0.2 * (end - start) + 4.0, "blurred");
        }
    }
}
