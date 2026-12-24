//! Transcription with a real model (ADR-0011 §9, design `captions.md` §9). Ignored: the models
//! are downloaded at run time and never committed.
//!
//! ```text
//! set CUTFRAME_WHISPER_MODEL=C:\models\ggml-small-q8_0.bin
//! cargo test -p speech --release --test transcribe -- --ignored --nocapture
//! ```
//!
//! - `CUTFRAME_WHISPER_MODEL`: the model file (`ggml-small-q8_0.bin` or
//!   `ggml-large-v3-turbo-q5_0.bin`; the kind follows the file name).
//! - `CUTFRAME_SPEECH_CLIP` (optional): the audio to transcribe instead of the fixture
//!   `tests/fixtures/pl-speech.opus` (see `tests/fixtures/README.md`).

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use app_core::media::MediaPath;
use app_core::model::{ClipId, ClipSource};
use app_core::{AudioProps, Clip, ClipFields, MediaAsset, MediaId, Project, Time};
use engine::media::{fingerprint, probe};
use engine::speech::{SPEECH_SAMPLE_RATE, mix_speech_audio};
use speech::{ModelKind, Transcriber, cpu_supported};

/// The expected words of the fixture, in order (`tests/fixtures/README.md`).
const EXPECTED: &str = "Zażółć gęślą jaźń. Dzisiaj pokażę wam, jak szybko zmontować film.";

fn model() -> Option<(PathBuf, ModelKind)> {
    let path = PathBuf::from(std::env::var_os("CUTFRAME_WHISPER_MODEL")?);
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    let kind = if name.contains("small") {
        ModelKind::Fast
    } else {
        ModelKind::Accurate
    };
    Some((path, kind))
}

fn clip_path() -> PathBuf {
    std::env::var_os("CUTFRAME_SPEECH_CLIP").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pl-speech.opus"),
        PathBuf::from,
    )
}

/// The clip's sound, `repeat` times in a row, as the speech mix of a timeline.
fn samples(path: &Path, repeat: i64) -> Vec<f32> {
    let probed = probe(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    let length = probed.info.duration.expect("a duration");
    let asset = MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: fingerprint(path).expect("fingerprint"),
        info: probed.info,
    };
    let mut project = Project::new("speech");
    let id = asset.id;
    project.media.push(asset);
    project.tracks[1].clips = (0..repeat)
        .map(|i| {
            Clip::from(ClipFields {
                id: ClipId::new(),
                name: "speech".into(),
                start: Time(length.flicks() * i),
                duration: length,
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
            })
        })
        .collect();
    mix_speech_audio(&project, &AtomicBool::new(false), &mut |_, _| {}).expect("not cancelled")
}

fn normalise(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect()
        })
        .filter(|w: &String| !w.is_empty())
        .collect()
}

#[test]
#[ignore = "needs CUTFRAME_WHISPER_MODEL and the recorded fixture"]
fn transcribe_polish() {
    assert!(cpu_supported(), "this CPU lacks AVX2/FMA");
    let (path, kind) = model().expect("set CUTFRAME_WHISPER_MODEL");
    let audio = samples(&clip_path(), 1);
    let mut transcriber = Transcriber::load(&path, kind).expect("model loads");
    let started = Instant::now();
    let transcript = transcriber
        .transcribe(
            &audio,
            Some("pl"),
            None,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .expect("transcribes");
    let elapsed = started.elapsed();
    let heard: Vec<String> = transcript
        .words
        .iter()
        .flat_map(|w| normalise(&w.text))
        .collect();
    let expected = normalise(EXPECTED);
    let found = expected.iter().filter(|w| heard.contains(w)).count();
    eprintln!(
        "{kind:?}: {:.1} s of audio in {elapsed:?}; heard {heard:?}",
        audio.len() as f64 / f64::from(SPEECH_SAMPLE_RATE)
    );
    assert_eq!(transcript.language, "pl");
    assert!(
        found * 10 >= expected.len() * 8,
        "{found} of {} words",
        expected.len()
    );
    let length = Time(audio.len() as i64 * app_core::FLICKS_PER_SECOND / 16_000);
    for pair in transcript.words.windows(2) {
        assert!(pair[0].start <= pair[1].start && pair[0].end <= pair[1].start);
    }
    for word in &transcript.words {
        assert!(word.start <= word.end && word.end <= length + Time::from_seconds(1));
    }
}

/// The real-time factor on a 5-minute clip (ADR-0011 §9): the fixture repeated, or
/// `CUTFRAME_SPEECH_CLIP` as it is.
#[test]
#[ignore = "timing; needs CUTFRAME_WHISPER_MODEL"]
fn timing() {
    let (path, kind) = model().expect("set CUTFRAME_WHISPER_MODEL");
    let repeat = if std::env::var_os("CUTFRAME_SPEECH_CLIP").is_some() {
        1
    } else {
        30
    };
    let audio = samples(&clip_path(), repeat);
    let seconds = audio.len() as f64 / f64::from(SPEECH_SAMPLE_RATE);
    let loaded = Instant::now();
    let mut transcriber = Transcriber::load(&path, kind).expect("model loads");
    let load = loaded.elapsed();
    let started = Instant::now();
    let transcript = transcriber
        .transcribe(
            &audio,
            Some("pl"),
            None,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .expect("transcribes");
    let elapsed = started.elapsed().as_secs_f64();
    eprintln!(
        "{kind:?}: load {load:?}, {seconds:.0} s of audio in {elapsed:.1} s (RTF {:.2}), {} words",
        elapsed / seconds,
        transcript.words.len()
    );
}

/// The build works end to end on this machine without speech: the model loads, a second of
/// silence goes through whisper, and cancel stops it.
#[test]
#[ignore = "needs CUTFRAME_WHISPER_MODEL"]
fn silence_and_cancel() {
    let (path, kind) = model().expect("set CUTFRAME_WHISPER_MODEL");
    let mut transcriber = Transcriber::load(&path, kind).expect("model loads");
    let silence = vec![0.0f32; 16_000 * 5];
    let started = Instant::now();
    let mut last = 0.0;
    let transcript = transcriber
        .transcribe(&silence, None, None, &AtomicBool::new(false), &mut |p| {
            last = p
        })
        .expect("transcribes");
    eprintln!(
        "{kind:?}: 5 s of silence in {:?}, language {}, words {:?}",
        started.elapsed(),
        transcript.language,
        transcript.words
    );
    assert_eq!(last, 1.0);
    let cancelled = transcriber.transcribe(
        &silence,
        Some("pl"),
        None,
        &AtomicBool::new(true),
        &mut |_| {},
    );
    assert_eq!(cancelled, Err(speech::SpeechError::Cancelled));
}
