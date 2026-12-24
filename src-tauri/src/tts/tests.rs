use std::sync::{Mutex, mpsc};
use std::time::Duration;

use app_core::command::HistoryLabel;
use app_core::{Clip, Time, Track, TrackKind};

use super::*;
use crate::jobs::JobHost;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

/// The fake voice; it waits for the gate before every text.
struct Gated(mpsc::Receiver<()>);

impl SpeechSynthesizer for Gated {
    fn voices(&self) -> Result<Vec<VoiceInfo>, TtsError> {
        FakeVoice.voices()
    }

    fn synthesize(
        &mut self,
        text: &str,
        voice: &str,
        rate: f32,
        out: &Path,
        cancel: &AtomicBool,
    ) -> Result<(), TtsError> {
        self.0.recv_timeout(Duration::from_secs(30)).ok();
        FakeVoice.synthesize(text, voice, rate, out, cancel)
    }
}

struct Fixture {
    host: Arc<FakeHost>,
    rx: mpsc::Receiver<JobId>,
    jobs: JobManager,
    music: tempfile::TempDir,
}

impl Fixture {
    /// A project with a title per `(start in ms, text)`, and the titles' ids.
    fn new(texts: &[(i64, &str)]) -> (Self, Vec<ClipId>) {
        let (host, rx) = FakeHost::new();
        let mut project = Project::new("Titles");
        let mut ids = Vec::new();
        for (at, text) in texts {
            let clip = Clip::text("title", ms(*at), ms(1000), *text);
            ids.push(clip.id);
            let mut track = Track::new(TrackKind::Text, "Text");
            track.clips.push(clip);
            project.tracks.insert(0, track);
        }
        project.validate().unwrap();
        *host.document.lock().unwrap() = Document::new(project);
        let jobs = JobManager::with_workers(host.clone(), 1);
        let music = tempfile::tempdir().unwrap();
        (
            Self {
                host,
                rx,
                jobs,
                music,
            },
            ids,
        )
    }

    fn start_with(&self, make: Arc<MakeSynthesizer>, request: Request) -> Result<JobId, IpcError> {
        let locations = Locations {
            project_file: None,
            music: Some(self.music.path().to_owned()),
            fallback: self.music.path().join("fallback"),
        };
        let open = self.host.snapshot().into();
        let voices = FakeVoice.voices().unwrap();
        start(&self.jobs, make, open, locations, &voices, request)
    }

    /// Runs to the end and returns the report, if there was one.
    fn read(&self, clips: Vec<ClipId>) -> Option<TextToSpeechReport> {
        let id = self
            .start_with(Arc::new(|| Ok(Box::new(FakeVoice))), request(clips))
            .unwrap();
        self.wait(id)
    }

    fn wait(&self, id: JobId) -> Option<TextToSpeechReport> {
        while wait_finished(&self.rx) != id {}
        self.host
            .events()
            .into_iter()
            .find_map(|event| match event {
                Recorded::TextToSpeech(report) if report.job_id == id => Some(report),
                _ => None,
            })
    }

    fn result(&self, id: JobId) -> Result<(), IpcError> {
        let events = self.host.events();
        let found = events.into_iter().find_map(|event| match event {
            Recorded::Finished(finished) if finished.job_id == id => Some(finished.result),
            _ => None,
        });
        found.expect("finished")
    }

    fn files(&self) -> Vec<String> {
        let Ok(dir) = std::fs::read_dir(self.music.path().join("Cutframe")) else {
            return Vec::new();
        };
        let mut names: Vec<_> = dir
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

fn request(clips: Vec<ClipId>) -> Request {
    Request {
        clips,
        voice: FAKE_VOICE.into(),
        rate: 1.0,
    }
}

fn ms(n: i64) -> Time {
    Time(n * app_core::FLICKS_PER_SECOND / 1000)
}

#[test]
fn texts_become_clips_at_their_starts_in_one_undo_step() {
    let (f, ids) = Fixture::new(&[
        (0, "one two three four five"),
        (300, "  Zażółć \"gęślą\"\njaźń? "),
        (2000, "one two three four five"),
        (3000, " \n "),
    ]);
    let before = f.host.snapshot();
    let steps = f.host.document.lock().unwrap().history_len();
    let report = f.read(ids).expect("a report");
    assert_eq!(report.clips.len(), 3);
    assert_eq!((report.skipped, report.overlapping), (1, 1));

    let mut doc = f.host.document.lock().unwrap();
    assert_eq!(doc.history_len(), steps + 1);
    assert_eq!(doc.undo_label(), Some(HistoryLabel::TextToSpeech));
    let project = doc.project();
    assert_eq!(project.media.len(), 2, "equal texts share their media");
    let lanes: Vec<_> = project
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio && !t.clips.is_empty())
        .map(|t| {
            let clips = t.clips.iter().map(|c| (c.start, c.name.as_str()));
            (t.name.as_str(), clips.collect::<Vec<_>>())
        })
        .collect();
    let five = "one two three four five";
    assert_eq!(
        lanes,
        [
            ("Speech 1", vec![(ms(0), five), (ms(2000), five)]),
            ("Speech 2", vec![(ms(300), "Zażółć \"gęślą\" jaźń?")]),
        ]
    );
    let spoken = project.clip(report.clips[0]).unwrap().1;
    assert!((spoken.duration - ms(500)) < ms(5) && (ms(500) - spoken.duration) < ms(5));
    assert_eq!(f.host.added.lock().unwrap().concat().len(), 2);
    assert_eq!(
        f.files(),
        [
            "Speech Zażółć _gęślą_ jaźń_.wav",
            "Speech one two three four five.wav"
        ]
    );
    assert!(doc.undo());
    assert_eq!(doc.project(), &*before);
}

#[test]
fn the_same_sound_as_before_uses_the_media_there() {
    let (f, ids) = Fixture::new(&[(0, "one two")]);
    f.read(ids.clone()).unwrap();
    let report = f.read(ids).unwrap();
    let project = f.host.snapshot();
    assert_eq!(project.media.len(), 1);
    assert_eq!(f.files(), ["Speech one two.wav"], "the copy is gone");
    let (track, _) = project.clip(report.clips[0]).unwrap();
    assert_eq!(project.tracks[track].name, "Speech 2");
}

#[test]
fn moved_texts_are_followed_deleted_ones_skipped_and_a_cancel_leaves_nothing() {
    let (f, ids) = Fixture::new(&[(0, "one"), (1000, "one two")]);
    let gated = || {
        let (open, gate) = mpsc::channel();
        let gate = Mutex::new(Some(gate));
        let make: Arc<MakeSynthesizer> = Arc::new(move || {
            let gate = gate.lock().unwrap().take().expect("made once");
            Ok(Box::new(Gated(gate)))
        });
        (open, make)
    };

    let (open, make) = gated();
    let id = f.start_with(make, request(ids.clone())).unwrap();
    open.send(()).unwrap();
    f.jobs.cancel(id);
    drop(open);
    assert_eq!(f.wait(id), None);
    assert!(matches!(f.result(id), Err(IpcError::Cancelled(_))));
    assert_eq!(f.files(), [""; 0]);
    assert!(f.host.snapshot().media.is_empty());

    let (open, make) = gated();
    let id = f.start_with(make, request(ids.clone())).unwrap();
    {
        // The user deletes the first title and moves the second.
        let mut doc = f.host.document.lock().unwrap();
        let mut project = doc.project().clone();
        let (track, _) = project.clip(ids[1]).unwrap();
        project.tracks[track].clips[0].start = ms(5000);
        let (track, _) = project.clip(ids[0]).unwrap();
        project.tracks.remove(track);
        *doc = Document::new(project);
    }
    drop(open);
    let report = f.wait(id).unwrap();
    assert_eq!((report.clips.len(), report.skipped), (1, 1));
    assert_eq!(f.files(), ["Speech one two.wav"], "nor its file");
    let project = f.host.snapshot();
    assert_eq!(project.media.len(), 1);
    assert_eq!(project.clip(report.clips[0]).unwrap().1.start, ms(5000));
}

#[test]
fn a_run_checks_its_request() {
    let (f, ids) = Fixture::new(&[(0, "one"), (1000, "  ")]);
    let fake: Arc<MakeSynthesizer> = Arc::new(|| Ok(Box::new(FakeVoice)));
    let start = |request: Request| f.start_with(Arc::clone(&fake), request);
    let invalid = [
        request(Vec::new()),
        request(vec![ids[1]]),
        request(vec![ClipId::new()]),
        request(vec![ids[0]; MAX_CLIPS + 1]),
        Request {
            rate: 2.5,
            ..request(ids.clone())
        },
        Request {
            rate: f32::NAN,
            ..request(ids.clone())
        },
    ];
    for request in invalid {
        assert!(matches!(start(request), Err(IpcError::InvalidEdit(_))));
    }
    let unknown = Request {
        voice: "nobody".into(),
        ..request(ids)
    };
    assert!(matches!(start(unknown), Err(IpcError::Unavailable(_))));
}

#[test]
fn the_voice_list_of_say_is_read() {
    let list = "Albert              en_US    # Hello! My name is Albert.\n\
                Eddy (German (Germany)) de_DE    # Hallo! Ich hei\u{df}e Eddy.\n\
                Zosia               pl_PL    # Cze\u{15b}\u{107}! #1\n\n";
    let voices: Vec<_> = parse_say_voices(list)
        .into_iter()
        .map(|v| (v.id, v.language))
        .collect();
    let expected = [
        ("Albert", "en-US"),
        ("Eddy (German (Germany))", "de-DE"),
        ("Zosia", "pl-PL"),
    ];
    assert_eq!(
        voices,
        expected.map(|(id, language)| (id.to_owned(), language.to_owned()))
    );
    assert_eq!(without_say_commands("[[[[x]] [a]"), "[ [ [ [x]] [a]");
    assert_eq!(without_say_commands("[[[x"), "[ [ [x");
}

/// Speaks with every installed voice. The files are probed and decoded like any import.
#[cfg(windows)]
#[test]
#[ignore = "needs installed voices: cargo test -p cutframe --lib -- --ignored real_voices --nocapture"]
fn real_voices_speak_plain_text() {
    let dir = tempfile::tempdir().unwrap();
    let go = AtomicBool::new(false);
    let mut synthesizer = installed().unwrap();
    let voices = synthesizer.voices().unwrap();
    assert!(!voices.is_empty());
    let mut length = |voice: &VoiceInfo, text: &str, rate: f32| {
        let out = dir.path().join("spoken.wav");
        synthesizer
            .synthesize(text, &voice.id, rate, &out, &go)
            .unwrap();
        let probed = engine::media::probe(&out).unwrap();
        assert_eq!(probed.kind, app_core::media::MediaKind::Audio);
        let audio = &probed.info.audio[0];
        let seconds = probed.info.duration.unwrap().as_seconds_f64();
        println!(
            "{} ({}): {text:?} x{rate}: {seconds:.2} s, {} Hz, {} ch",
            voice.name, voice.language, audio.sample_rate, audio.channels
        );
        seconds
    };
    for voice in &voices {
        let polish = "Zażółć <b>&\"gęślą\"</b>";
        let normal = length(voice, polish, 1.0);
        assert!((0.5..20.0).contains(&normal));
        assert!(length(voice, polish, 2.0) < 0.8 * normal, "the rate counts");
    }
    let nobody = synthesizer.synthesize("x", "nobody", 1.0, &dir.path().join("x.wav"), &go);
    assert!(matches!(nobody, Err(TtsError::Unavailable(_))));
}
