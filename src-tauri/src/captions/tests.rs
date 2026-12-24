use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use app_core::captions::TimedWord;
use app_core::media::MediaPath;
use app_core::model::ClipSource;
use app_core::{AudioProps, Clip, ClipFields, ClipId, Document, MediaAsset, MediaId, TrackKind};

use super::*;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cutframe-captions-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A one-shot HTTP server: answers the first request with `respond(range start)` and sends the
/// `Range` start it saw (if any) to the returned channel. Returns the URL.
fn serve(
    respond: impl FnOnce(Option<u64>) -> (u16, Vec<u8>) + Send + 'static,
) -> (String, mpsc::Receiver<Option<u64>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/model.bin", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut range = None;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                range = value.trim_end_matches('-').parse().ok();
            }
        }
        let _ = tx.send(range);
        let (status, body) = respond(range);
        let reason = match status {
            200 => "OK",
            206 => "Partial Content",
            _ => "Error",
        };
        let head = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        // The client may hang up early (cancel): ignore write errors.
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&body);
    });
    (url, rx)
}

fn payload() -> Vec<u8> {
    (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect()
}

fn model_file(bytes: &[u8], sha: String) -> &'static ModelFile {
    Box::leak(Box::new(ModelFile {
        kind: ModelKind::Fast,
        file: "test-model.bin",
        url: "unused",
        bytes: bytes.len() as u64,
        sha256: Box::leak(sha.into_boxed_str()),
    }))
}

#[test]
fn a_download_resumes_with_a_range_request_and_is_verified() {
    let dir = temp_dir("resume");
    let data = payload();
    let file = model_file(&data, sha256_hex(&data));
    std::fs::write(part_of(&dir, file), &data[..40_000]).unwrap();
    let body = data.clone();
    let (url, seen) = serve(move |range| (206, body[range.unwrap() as usize..].to_vec()));
    let mut last = (0, 0);
    download_file(&dir, file, &url, &AtomicBool::new(false), &mut |d, t| {
        last = (d, t);
    })
    .unwrap();
    assert_eq!(seen.recv().unwrap(), Some(40_000));
    assert_eq!(last, (100_000, 100_000));
    assert_eq!(std::fs::read(dir.join(file.file)).unwrap(), data);
    assert!(!part_of(&dir, file).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_full_response_starts_over() {
    let dir = temp_dir("restart");
    let data = payload();
    let file = model_file(&data, sha256_hex(&data));
    std::fs::write(part_of(&dir, file), b"stale bytes").unwrap();
    let body = data.clone();
    let (url, _) = serve(move |_| (200, body));
    download_file(&dir, file, &url, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
    assert_eq!(std::fs::read(dir.join(file.file)).unwrap(), data);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_hash_mismatch_deletes_the_part_file() {
    let dir = temp_dir("mismatch");
    let data = payload();
    let file = model_file(&data, "0".repeat(64));
    let body = data.clone();
    let (url, _) = serve(move |_| (200, body));
    let err = download_file(&dir, file, &url, &AtomicBool::new(false), &mut |_, _| {});
    assert!(matches!(err, Err(IpcError::ModelRejected(_))), "{err:?}");
    assert!(!part_of(&dir, file).exists());
    assert!(!dir.join(file.file).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn server_errors_and_short_downloads_are_network_errors_and_keep_the_part() {
    let dir = temp_dir("network");
    let data = payload();
    let file = model_file(&data, sha256_hex(&data));
    let (url, _) = serve(|_| (500, Vec::new()));
    let err = download_file(&dir, file, &url, &AtomicBool::new(false), &mut |_, _| {});
    assert!(matches!(err, Err(IpcError::Network(_))), "{err:?}");
    let head = data[..1000].to_vec();
    let (url, _) = serve(move |_| (200, head));
    let err = download_file(&dir, file, &url, &AtomicBool::new(false), &mut |_, _| {});
    assert!(matches!(err, Err(IpcError::Network(_))), "{err:?}");
    assert_eq!(std::fs::metadata(part_of(&dir, file)).unwrap().len(), 1000);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cancelled_download_stops() {
    let dir = temp_dir("cancel");
    let data = payload();
    let file = model_file(&data, sha256_hex(&data));
    let body = data.clone();
    let (url, _) = serve(move |_| (200, body));
    let err = download_file(&dir, file, &url, &AtomicBool::new(true), &mut |_, _| {});
    assert!(matches!(err, Err(IpcError::Cancelled(_))), "{err:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- The job -------------------------------------------------------------------------------------

/// A recogniser that says `words`, after `gate` lets it (if any).
struct Fake {
    words: Vec<TimedWord>,
    gate: Option<mpsc::Receiver<()>>,
    /// Told what prompt it got.
    prompts: Option<mpsc::Sender<Option<String>>>,
}

impl Recogniser for Fake {
    fn transcribe(
        &mut self,
        samples: &[f32],
        _language: Option<&str>,
        initial_prompt: Option<&str>,
        _cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Transcript, SpeechError> {
        assert!(!samples.is_empty());
        if let Some(prompts) = &self.prompts {
            prompts.send(initial_prompt.map(str::to_owned)).unwrap();
        }
        if let Some(gate) = &self.gate {
            gate.recv_timeout(Duration::from_secs(30)).ok();
        }
        progress(1.0);
        Ok(Transcript {
            language: "pl".into(),
            words: self.words.clone(),
        })
    }
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/engine/tests/fixtures/media")
        .join(name)
}

/// A project with the 1 kHz fixture (0.5 s) on its audio track.
fn audible() -> Project {
    let path = fixture("sine-1k-48k.flac");
    let probed = engine::media::probe(&path).unwrap();
    let asset = MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: engine::media::fingerprint(&path).unwrap(),
        info: probed.info,
    };
    let mut project = Project::new("Captions");
    let id = asset.id;
    project.media.push(asset);
    project.tracks[1].clips = vec![Clip::from(ClipFields {
        id: ClipId::new(),
        name: "tone".into(),
        start: Time::ZERO,
        duration: Time(app_core::FLICKS_PER_SECOND / 2),
        source: ClipSource::media_at(id, Time::ZERO),
        link: None,
        group: None,
        visual: None,
        audio: Some(AudioProps::default()),
        color: None,
        markers: Vec::new(),
        animations: app_core::effects::ClipAnimations::default(),
        effects: Vec::new(),
        transition: None,
    })];
    project.validate().unwrap();
    project
}

fn word(text: &str, ms: i64) -> TimedWord {
    TimedWord {
        text: text.into(),
        start: Time(ms * 705_600),
        end: Time((ms + 100) * 705_600),
    }
}

/// An environment whose `fast` model "exists" (a file of the right size) and whose loader
/// returns `fake`.
fn env(name: &str, fake: Fake) -> TranscriptionEnv {
    let store = ModelStore::new(temp_dir(name));
    let model = std::fs::File::create(store.path(ModelKind::Fast)).unwrap();
    model.set_len(ModelKind::Fast.file().bytes).unwrap();
    let fake = Mutex::new(Some(fake));
    TranscriptionEnv {
        slot: Arc::default(),
        models: store,
        load: Arc::new(move |_, _| {
            let fake = fake.lock().unwrap().take().expect("loaded once");
            Ok(Box::new(fake) as Box<dyn Recogniser>)
        }),
        url: None,
        cpu_supported: true,
    }
}

fn request() -> Request {
    Request {
        model: ModelKind::Fast,
        language: Some("pl".into()),
        style: TextStyle::default(),
        position_y: 0.3,
        max_chars: 32,
        allow_download: false,
        keep_fillers: false,
    }
}

fn silent_fake() -> Fake {
    Fake {
        words: vec![],
        gate: None,
        prompts: None,
    }
}

#[test]
fn a_transcription_adds_one_caption_track_as_one_undo_step() {
    let (host, rx) = FakeHost::new();
    let project = audible();
    *host.document.lock().unwrap() = Document::new(project.clone());
    let jobs = JobManager::with_workers(host.clone(), 1);
    let fake = Fake {
        words: vec![word("Zażółć", 0), word("gęślą.", 100), word("Jaźń", 300)],
        gate: None,
        prompts: None,
    };
    let env = env("job", fake);
    let slot = Arc::clone(&env.slot);
    let id = start(&jobs, env, Arc::new(project).into(), request()).unwrap();
    while wait_finished(&rx) != id {}
    assert_eq!(slot.running(), None, "the slot is cleared");
    let doc = host.document.lock().unwrap();
    assert_eq!(doc.history_len(), 1);
    assert_eq!(
        doc.undo_label(),
        Some(app_core::command::HistoryLabel::AddCaptions)
    );
    let track = &doc.project().tracks[0];
    assert_eq!(track.kind, TrackKind::Caption);
    let texts: Vec<String> = track
        .clips
        .iter()
        .map(|c| match &c.source {
            ClipSource::Text { content, .. } => content.clone(),
            _ => panic!("a caption"),
        })
        .collect();
    assert_eq!(texts, ["Zażółć gęślą.", "Jaźń"]);
    let events = host.events();
    let report = events.iter().position(|e| {
        matches!(e, Recorded::Transcription(r) if r.job_id == id && r.captions == 2
            && r.track == Some(track.id) && r.language == "pl")
    });
    let finished = events
        .iter()
        .position(|e| matches!(e, Recorded::Finished(f) if f.job_id == id && f.result.is_ok()));
    assert!(
        report.unwrap() < finished.unwrap(),
        "report before job-finished"
    );
}

#[test]
fn a_second_transcription_is_busy_and_nothing_heard_adds_nothing() {
    let (host, rx) = FakeHost::new();
    let project = Arc::new(audible());
    let jobs = JobManager::with_workers(host.clone(), 1);
    let (open, gate) = mpsc::channel();
    let env = env(
        "busy",
        Fake {
            words: vec![],
            gate: Some(gate),
            prompts: None,
        },
    );
    let id = start(&jobs, env.clone(), Arc::clone(&project).into(), request()).unwrap();
    assert_eq!(env.slot.running(), Some(id));
    assert!(matches!(
        start(&jobs, env, project.into(), request()),
        Err(IpcError::Busy(_))
    ));
    open.send(()).unwrap();
    while wait_finished(&rx) != id {}
    assert!(host.events().iter().any(|e| matches!(
        e,
        Recorded::Transcription(r) if r.job_id == id && r.track.is_none() && r.captions == 0
    )));
    assert_eq!(host.document.lock().unwrap().history_len(), 0);
}

#[test]
fn keeping_fillers_prompts_in_polish_and_english_only() {
    let prompt = |language: Option<&str>, keep_fillers: bool| {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host, 1);
        let (prompts, got) = mpsc::channel();
        let fake = Fake {
            prompts: Some(prompts),
            ..silent_fake()
        };
        let request = Request {
            language: language.map(str::to_owned),
            keep_fillers,
            ..request()
        };
        let project = Arc::new(audible()).into();
        let id = start(&jobs, env("prompt", fake), project, request).unwrap();
        while wait_finished(&rx) != id {}
        got.recv().unwrap()
    };
    assert!(prompt(Some("pl"), true).unwrap().contains("yyy"));
    assert!(prompt(Some("en"), true).unwrap().contains("umm"));
    assert_eq!(prompt(Some("de"), true), None);
    assert_eq!(prompt(None, true), None, "it would decide the detection");
    assert_eq!(prompt(Some("pl"), false), None);
}

#[test]
fn a_replaced_project_ends_cancelled_and_adds_nothing() {
    let (host, rx) = FakeHost::new();
    let project = audible();
    *host.document.lock().unwrap() = Document::new(project.clone());
    let jobs = JobManager::with_workers(host.clone(), 1);
    let (open, gate) = mpsc::channel();
    let fake = Fake {
        words: vec![word("Hej", 0)],
        gate: Some(gate),
        prompts: None,
    };
    let id = start(
        &jobs,
        env("replaced", fake),
        Arc::new(project).into(),
        request(),
    )
    .unwrap();
    *host.document.lock().unwrap() = Document::new(Project::new("Other"));
    open.send(()).unwrap();
    while wait_finished(&rx) != id {}
    assert!(host.events().iter().any(|e| matches!(
        e,
        Recorded::Finished(f) if f.job_id == id && matches!(f.result, Err(IpcError::Cancelled(_)))
    )));
    assert_eq!(host.document.lock().unwrap().history_len(), 0);
}

#[test]
fn start_checks_settings_cpu_timeline_and_model() {
    let (host, _rx) = FakeHost::new();
    let jobs = JobManager::with_workers(host, 1);
    let audible = Arc::new(audible());
    let check = |env: TranscriptionEnv, project: &Arc<Project>, request: Request| {
        start(&jobs, env, Arc::clone(project).into(), request)
    };
    let silent = Arc::new(Project::new("Silent"));
    assert!(matches!(
        check(env("silent", silent_fake()), &silent, request()),
        Err(IpcError::InvalidEdit(_))
    ));
    let mut muted = (*audible).clone();
    muted.tracks[1].muted = true;
    assert!(matches!(
        check(env("muted", silent_fake()), &Arc::new(muted), request()),
        Err(IpcError::InvalidEdit(_))
    ));
    for bad in [
        Request {
            language: Some("xx".into()),
            ..request()
        },
        Request {
            max_chars: 9,
            ..request()
        },
        Request {
            position_y: 0.7,
            ..request()
        },
    ] {
        assert!(matches!(
            check(env("bad", silent_fake()), &audible, bad),
            Err(IpcError::InvalidEdit(_))
        ));
    }
    let no_cpu = TranscriptionEnv {
        cpu_supported: false,
        ..env("cpu", silent_fake())
    };
    assert!(matches!(
        check(no_cpu, &audible, request()),
        Err(IpcError::Unavailable(_))
    ));
    let missing = Request {
        model: ModelKind::Accurate,
        ..request()
    };
    assert!(matches!(
        check(env("missing", silent_fake()), &audible, missing),
        Err(IpcError::Unavailable(_))
    ));
}

#[test]
fn the_model_store_reports_and_deletes() {
    let store = ModelStore::new(temp_dir("store"));
    assert_eq!(
        store.state(ModelKind::Fast),
        ModelState {
            downloaded: false,
            partial: None
        }
    );
    std::fs::write(store.part_path(ModelKind::Fast), [1u8; 10]).unwrap();
    assert_eq!(store.state(ModelKind::Fast).partial, Some(10));
    store.delete(ModelKind::Fast).unwrap();
    assert_eq!(store.state(ModelKind::Fast).partial, None);
    store.delete(ModelKind::Accurate).unwrap();
}

/// [`audible`] with a picture clip, so the two can be combined; and their ids.
fn combinable() -> (Project, Vec<ClipId>) {
    let mut project = audible();
    let half = project.tracks[1].clips[0].duration;
    let black = app_core::Rgba8::BLACK;
    let picture = Clip::color("picture", Time::ZERO, half, black);
    project.tracks[0].clips.push(picture);
    let ids = project.clips().map(|c| c.id).collect();
    (project, ids)
}

#[test]
fn captions_land_in_the_compound_they_were_started_in() {
    let (host, rx) = FakeHost::new();
    let (project, clips) = combinable();
    *host.document.lock().unwrap() = Document::new(project);
    // Started inside, the user is back on the main timeline by the end.
    let timeline = host.inside_compound(clips);
    let path = timeline.path.clone();
    let jobs = JobManager::with_workers(host.clone(), 1);
    let fake = Fake {
        words: vec![word("Hej", 0)],
        gate: None,
        prompts: None,
    };
    let id = start(&jobs, env("compound", fake), timeline, request()).unwrap();
    while wait_finished(&rx) != id {}
    let doc = host.document.lock().unwrap();
    let captions = |tracks: &[app_core::Track]| {
        let mut kinds = tracks.iter().map(|t| t.kind);
        kinds.any(|kind| kind == TrackKind::Caption)
    };
    assert!(doc.open_path().is_empty(), "the user stays where they are");
    assert!(!captions(&doc.root().tracks), "not on the main timeline");
    assert!(captions(&doc.root().nested_timeline(&path).unwrap().tracks));
    assert_eq!(doc.history_len(), 2, "combine, then one entry");
    assert!(
        host.events().iter().any(
            |e| matches!(e, Recorded::Transcription(r) if r.captions == 1 && r.track.is_some())
        )
    );
}

#[test]
fn a_job_whose_compound_is_gone_ends_cancelled_and_changes_nothing() {
    let (host, rx) = FakeHost::new();
    let (project, clips) = combinable();
    *host.document.lock().unwrap() = Document::new(project);
    let timeline = host.inside_compound(clips);
    let jobs = JobManager::with_workers(host.clone(), 1);
    let (open, gate) = mpsc::channel();
    let fake = Fake {
        words: vec![word("Hej", 0)],
        gate: Some(gate),
        prompts: None,
    };
    let id = start(&jobs, env("gone", fake), timeline, request()).unwrap();
    assert!(host.document.lock().unwrap().undo(), "uncombined meanwhile");
    let before = host.document.lock().unwrap().snapshot();
    open.send(()).unwrap();
    while wait_finished(&rx) != id {}
    assert!(host.events().iter().any(|e| matches!(
        e,
        Recorded::Finished(f) if f.job_id == id && matches!(f.result, Err(IpcError::Cancelled(_)))
    )));
    assert_eq!(host.document.lock().unwrap().snapshot(), before);
}
