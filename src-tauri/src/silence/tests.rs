use std::path::PathBuf;
use std::sync::mpsc;

use app_core::command::{HistoryLabel, SetMasterVolume, SetTrackVolume};
use app_core::media::MediaPath;
use app_core::model::ClipSource;
use app_core::{AudioProps, ClipFields, Document, MediaAsset, MediaId, Time};

use super::*;
use crate::jobs::JobHost;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

fn ms(n: i64) -> Time {
    Time(n * app_core::FLICKS_PER_SECOND / 1000)
}

/// Two 1 kHz tones on the audio track, 0..400 ms and 700..1100 ms, and between them a part of the
/// same clip turned down to nothing.
fn talk() -> Project {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/engine/tests/fixtures/media/sine-1k-48k.flac");
    let probed = engine::media::probe(&path).unwrap();
    let id = MediaId::new();
    let mut project = Project::new("Talk");
    project.media.push(MediaAsset {
        id,
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: engine::media::fingerprint(&path).unwrap(),
        info: probed.info,
    });
    let clip = |start: i64, end: i64, volume: f32| {
        Clip::from(ClipFields {
            id: ClipId::new(),
            name: "tone".into(),
            start: ms(start),
            duration: ms(end - start),
            source: ClipSource::media_at(id, Time::ZERO),
            link: None,
            group: None,
            visual: None,
            audio: Some(AudioProps {
                volume: app_core::Animated::constant(volume),
                ..AudioProps::default()
            }),
            color: None,
            markers: Vec::new(),
            animations: app_core::effects::ClipAnimations::default(),
            effects: Vec::new(),
            transition: None,
        })
    };
    project.tracks[1].clips = vec![clip(0, 400, 1.0), clip(400, 700, 0.0), clip(700, 1100, 1.0)];
    project.validate().unwrap();
    project
}

struct Fixture {
    host: Arc<FakeHost>,
    rx: mpsc::Receiver<JobId>,
    jobs: JobManager,
    silence: SilenceState,
    track: TrackId,
}

impl Fixture {
    fn new() -> Self {
        let (host, rx) = FakeHost::new();
        let project = talk();
        let track = project.tracks[1].id;
        *host.document.lock().unwrap() = Document::new(project);
        let jobs = JobManager::with_workers(host.clone(), 1);
        Self {
            host,
            rx,
            jobs,
            silence: SilenceState::default(),
            track,
        }
    }

    fn open(&self) -> OpenTimeline {
        self.host.snapshot().into()
    }

    fn analyse(&self) -> JobId {
        let id = self
            .silence
            .start(&self.jobs, self.open(), self.track)
            .unwrap();
        while wait_finished(&self.rx) != id {}
        id
    }

    fn detect(&self) -> Result<Vec<TimeRange>, IpcError> {
        self.silence.detect(&self.open(), &settings())
    }

    fn execute(&self, command: Box<dyn app_core::command::Command>) {
        self.host.document.lock().unwrap().execute(command).unwrap();
    }
}

fn settings() -> SilenceSettings {
    SilenceSettings {
        threshold_db: -40.0,
        min_silence: ms(200),
        padding: Time::ZERO,
    }
}

#[test]
fn an_analysis_finds_the_pause_and_removing_it_is_one_undo_step() {
    let f = Fixture::new();
    // The level of the track and the master do not matter.
    f.execute(Box::new(SetTrackVolume::new(f.track, 0.01)));
    f.execute(Box::new(SetMasterVolume::new(0.01)));
    let id = f.analyse();
    let events = f.host.events();
    let report = events.iter().position(|e| {
        matches!(e, Recorded::SilenceAnalysis(r) if r.job_id == id
            && r.track == f.track && (-60.0..=-3.0).contains(&r.suggested_threshold_db))
    });
    let finished = events
        .iter()
        .position(|e| matches!(e, Recorded::Finished(j) if j.job_id == id && j.result.is_ok()));
    assert!(report.unwrap() < finished.unwrap());

    let ranges = f.detect().unwrap();
    assert_eq!(ranges.len(), 1, "{ranges:?}");
    let frame = ms(34);
    assert!(ranges[0].start >= ms(400) && ranges[0].start <= ms(400) + frame);
    assert!(ranges[0].end <= ms(700) && ranges[0].end >= ms(700) - frame);

    let mut doc = f.host.document.lock().unwrap();
    let before = doc.history_len();
    let command = f
        .silence
        .removal(doc.project(), &[], ranges.clone(), false)
        .expect("not stale");
    doc.execute(Box::new(command)).unwrap();
    assert_eq!(doc.history_len(), before + 1);
    assert_eq!(doc.undo_label(), Some(HistoryLabel::RemoveSilences));
    let cut = ranges[0].end - ranges[0].start;
    assert_eq!(doc.project().duration(), ms(1100) - cut);
}

#[test]
fn an_edit_of_the_sound_makes_it_stale_and_undo_valid_again() {
    let f = Fixture::new();
    assert!(matches!(f.detect(), Err(IpcError::Stale(_))), "none yet");
    f.analyse();
    let ranges = f.detect().unwrap();
    // Unrelated edits.
    f.execute(Box::new(app_core::command::RenameProject::new("Other")));
    f.execute(Box::new(SetTrackVolume::new(f.track, 0.5)));
    assert_eq!(f.detect().unwrap(), ranges);

    let last = f.host.snapshot().tracks[1].clips[2].id;
    f.execute(Box::new(app_core::command::DeleteClips::new(
        vec![last],
        false,
    )));
    assert!(matches!(f.detect(), Err(IpcError::Stale(_))));
    let removal = f
        .silence
        .removal(&f.host.snapshot(), &[], ranges.clone(), true);
    assert!(removal.is_none());
    f.host.document.lock().unwrap().undo();
    assert_eq!(f.detect().unwrap(), ranges);
    // Inside a compound the same tracks are another timeline.
    let inside = OpenTimeline {
        path: vec![ClipId::new()],
        ..f.open()
    };
    assert!(matches!(
        f.silence.detect(&inside, &settings()),
        Err(IpcError::Stale(_))
    ));
    f.silence.clear(&f.jobs);
    assert!(matches!(f.detect(), Err(IpcError::Stale(_))));
}

#[test]
fn a_cancelled_analysis_keeps_the_last_result() {
    let f = Fixture::new();
    f.analyse();
    let id = f.silence.start(&f.jobs, f.open(), f.track).unwrap();
    f.jobs.cancel(id);
    while wait_finished(&f.rx) != id {}
    let cancelled = f.host.events().iter().any(|e| matches!(
        e,
        Recorded::Finished(j) if j.job_id == id && matches!(j.result, Err(IpcError::Cancelled(_)))
    ));
    let done = f
        .host
        .events()
        .iter()
        .any(|e| matches!(e, Recorded::SilenceAnalysis(r) if r.job_id == id));
    assert_ne!(cancelled, done, "cancelled in time, or finished before");
    assert!(f.detect().is_ok());
}

#[test]
fn starting_and_detecting_check_their_input() {
    let f = Fixture::new();
    let start = |project: Project, track| {
        f.silence
            .start(&f.jobs, Arc::new(project).into(), track)
            .map(|_| ())
    };
    let project = talk();
    let (main, sound) = (project.main_track, project.tracks[1].id);
    assert!(matches!(
        start(project.clone(), main),
        Err(IpcError::InvalidEdit(_))
    ));
    let mut long = project.clone();
    long.tracks[1].clips[2].start = Time::from_seconds(60 * 60);
    assert!(matches!(start(long, sound), Err(IpcError::InvalidEdit(_))));
    let mut muted = project;
    muted.tracks[1].muted = true;
    assert!(matches!(start(muted, sound), Err(IpcError::InvalidEdit(_))));

    f.analyse();
    let loud = SilenceSettings {
        threshold_db: 0.0,
        ..settings()
    };
    assert!(matches!(
        f.silence.detect(&f.open(), &loud),
        Err(IpcError::InvalidEdit(_))
    ));
}
