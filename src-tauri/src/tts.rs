//! Reading titles and captions aloud (design `speech-tools.md` §6.2, F3.12): the voices of the
//! operating system and the job that turns texts into audio clips.
//!
//! - The voices are behind [`SpeechSynthesizer`]: `tts/windows.rs`, `tts/macos.rs`, and a tone
//!   in tests and, with [`FAKE_VOICE_ENV`], in the e2e build.
//! - **The job** (a below-normal thread, one at a time, further ones queue) speaks every distinct
//!   text into a WAV next to the project (`generated_media`), probes it and adds everything with
//!   one `AddSpeech` once no gesture is open. A clip starts where its text is by then; a text
//!   deleted meanwhile is skipped. The same sound twice is one media item.
//! - Success emits `text-to-speech-report`, then `job-finished`. Cancel and failure delete every
//!   file of the run and add nothing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use app_core::command::{AddSpeech, SpeechClip};
use app_core::model::ClipSource;
use app_core::{ClipId, Document, MediaId, Project};
use engine::audio::wav::WavWriter;

use crate::generated_media::{Locations, reserve_path};
use crate::import::{Candidate, FileResult, plan_assets, probe_file};
use crate::ipc::IpcError;
use crate::ipc::events::TextToSpeechReport;
use crate::ipc::types::{JobId, JobKind, JobStage, MediaFileOutcome, VoiceInfo};
use crate::jobs::{JobContext, JobManager, JobRequest, OpenTimeline, edit_timeline_when_idle};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// In the e2e build, set to any value: a tone speaks instead of the installed voices.
pub const FAKE_VOICE_ENV: &str = "CUTFRAME_E2E_FAKE_VOICE";

/// The most clips one run reads.
const MAX_CLIPS: usize = 2_000;
/// The speaking rates offered; 1 is the voice's own.
const RATE_RANGE: std::ops::RangeInclusive<f32> = 0.5..=2.0;
/// Characters of the text in the name of its file and clip.
const NAME_CHARS: usize = 30;

/// Why a text could not be spoken.
#[derive(Debug, thiserror::Error)]
pub enum TtsError {
    #[error("cancelled")]
    Cancelled,
    /// There is no such voice, or no speech synthesis at all.
    #[error("{0}")]
    Unavailable(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Failed(String),
}

impl From<TtsError> for IpcError {
    fn from(err: TtsError) -> Self {
        match err {
            TtsError::Cancelled => cancelled(),
            TtsError::Unavailable(message) => Self::Unavailable(message),
            TtsError::Io(err) => Self::io(&err),
            TtsError::Failed(message) => Self::Internal(message),
        }
    }
}

fn cancelled() -> IpcError {
    IpcError::Cancelled("text to speech cancelled".into())
}

/// Speaks with the voices of one source. Made on, and used by, one thread.
pub trait SpeechSynthesizer {
    fn voices(&self) -> Result<Vec<VoiceInfo>, TtsError>;

    /// Writes `text`, spoken by the voice with the id `voice` at `rate` times its own speed, to
    /// `out` as a PCM WAV.
    fn synthesize(
        &mut self,
        text: &str,
        voice: &str,
        rate: f32,
        out: &Path,
        cancel: &AtomicBool,
    ) -> Result<(), TtsError>;
}

/// Makes a [`SpeechSynthesizer`] for the calling thread.
pub type MakeSynthesizer = dyn Fn() -> Result<Box<dyn SpeechSynthesizer>, TtsError> + Send + Sync;

/// The voices of the operating system (or the fake one of the e2e build).
pub fn installed() -> Result<Box<dyn SpeechSynthesizer>, TtsError> {
    if crate::e2e::ENABLED && std::env::var_os(FAKE_VOICE_ENV).is_some() {
        return Ok(Box::new(FakeVoice));
    }
    #[cfg(windows)]
    return Ok(Box::new(windows::WindowsVoices::new()?));
    #[cfg(target_os = "macos")]
    return Ok(Box::new(macos::Say));
    #[cfg(not(any(windows, target_os = "macos")))]
    return Err(TtsError::Unavailable("no speech synthesis".into()));
}

/// The installed voices; empty also when the system has no speech synthesis (logged). Blocking:
/// call off the main thread.
pub fn voices() -> Vec<VoiceInfo> {
    match installed().and_then(|synthesizer| synthesizer.voices()) {
        Ok(voices) => voices,
        Err(err) => {
            tracing::warn!(%err, "cannot list the voices");
            Vec::new()
        }
    }
}

/// What `start_text_to_speech` reads and how.
#[derive(Debug, Clone)]
pub struct Request {
    pub clips: Vec<ClipId>,
    pub voice: String,
    pub rate: f32,
}

/// One clip to read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    clip: ClipId,
    /// Index into [`Script::texts`].
    text: usize,
}

/// What a run reads: the distinct texts, and the clips with one of them.
#[derive(Debug, Default, PartialEq, Eq)]
struct Script {
    texts: Vec<String>,
    lines: Vec<Line>,
    /// Text clips with nothing to read.
    blank: u32,
}

impl Script {
    /// The texts of `clips` in `project`; clips without a text do not count.
    fn of(project: &Project, clips: &[ClipId]) -> Self {
        let mut script = Self::default();
        let mut known: HashMap<String, usize> = HashMap::new();
        for &id in clips {
            if script.lines.iter().any(|line| line.clip == id) {
                continue;
            }
            let Some((_, clip)) = project.clip(id) else {
                continue;
            };
            let ClipSource::Text { content, .. } = &clip.source else {
                continue;
            };
            let text = speakable(content);
            if text.is_empty() {
                script.blank += 1;
                continue;
            }
            let index = *known.entry(text).or_insert_with_key(|text| {
                script.texts.push(text.clone());
                script.texts.len() - 1
            });
            script.lines.push(Line {
                clip: id,
                text: index,
            });
        }
        script
    }
}

/// `content` without control characters (line breaks stay) and outer white space.
fn speakable(content: &str) -> String {
    let plain: String = content
        .chars()
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .collect();
    plain.trim().to_owned()
}

/// The beginning of `text` on one line, for names.
fn beginning(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = line.chars().take(NAME_CHARS).collect();
    short.trim_end().to_owned()
}

/// Starts reading `request.clips` of `timeline` (as open when the command ran) with one of
/// `voices`; the clips land there. Errors (immediate): `invalidEdit` (no text clip, only blank
/// texts, too many clips, rate out of range), `unavailable` (no such voice).
pub fn start(
    jobs: &JobManager,
    make: Arc<MakeSynthesizer>,
    timeline: OpenTimeline,
    locations: Locations,
    voices: &[VoiceInfo],
    request: Request,
) -> Result<JobId, IpcError> {
    let invalid = |what: &str| Err(IpcError::InvalidEdit(what.into()));
    if request.clips.len() > MAX_CLIPS {
        return invalid("too many clips to read");
    }
    if !RATE_RANGE.contains(&request.rate) {
        return invalid("the rate is outside 0.5..=2");
    }
    let script = Script::of(&timeline.project, &request.clips);
    if script.lines.is_empty() {
        return invalid("no text to read");
    }
    if !voices.iter().any(|voice| voice.id == request.voice) {
        return Err(IpcError::Unavailable("the voice is not installed".into()));
    }
    let subject = match script.texts.as_slice() {
        [only] => Some(beginning(only)),
        _ => None,
    };
    let job = JobRequest::new(JobKind::TextToSpeech, JobStage::SynthesisingSpeech).subject(subject);
    Ok(jobs.start_long(job, move |ctx| {
        let result = run(&ctx, &*make, &timeline, &locations, &script, &request);
        ctx.finish(result);
    }))
}

/// The files of a run. Dropping it deletes the ones not kept.
#[derive(Debug, Default)]
struct Files(Vec<PathBuf>);

impl Files {
    /// Keeps the files `used` says yes to, and deletes the others.
    fn keep(&mut self, used: impl Fn(&Path) -> bool) {
        self.0.retain(|path| !used(path));
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        for path in &self.0 {
            if let Err(err) = std::fs::remove_file(path) {
                tracing::warn!(path = %path.display(), %err, "a speech file stays");
            }
        }
    }
}

/// What the edit did.
struct Added {
    clips: Vec<ClipId>,
    media: Vec<MediaId>,
    /// The new media's files.
    files: Vec<String>,
    overlapping: u32,
}

fn run(
    ctx: &JobContext,
    make: &MakeSynthesizer,
    timeline: &OpenTimeline,
    locations: &Locations,
    script: &Script,
    request: &Request,
) -> Result<(), IpcError> {
    let started = std::time::Instant::now();
    // Dropped (deleting what is not used) before the caller finishes the job.
    let mut files = Files::default();
    let candidates = speak(ctx, make, locations, script, request, &mut files)?;
    tracing::info!(texts = script.texts.len(), elapsed = ?started.elapsed(), "texts spoken");
    let added = edit_timeline_when_idle(ctx, timeline, |doc| {
        let added = add(doc, script, &candidates)?;
        let changed = added.is_some();
        Ok((added, changed))
    })?;
    // The project was replaced, or every text deleted.
    let added = added.flatten().ok_or_else(cancelled)?;
    files.keep(|path| added.files.iter().any(|kept| Path::new(kept) == path));

    let skipped = script.lines.len() - added.clips.len();
    ctx.host().text_to_speech_report(TextToSpeechReport {
        job_id: ctx.id(),
        clips: added.clips,
        skipped: script.blank + u32::try_from(skipped).unwrap_or(u32::MAX),
        overlapping: added.overlapping,
    });
    if !added.media.is_empty() {
        ctx.host().media_added(added.media);
    }
    Ok(())
}

/// Writes one file per text; the result has the index of the text.
fn speak(
    ctx: &JobContext,
    make: &MakeSynthesizer,
    locations: &Locations,
    script: &Script,
    request: &Request,
    files: &mut Files,
) -> Result<Vec<Candidate>, IpcError> {
    let total = script.texts.len();
    ctx.set_progress(0, total);
    let dir = locations.dir();
    let mut synthesizer = make()?;
    let mut candidates = Vec::with_capacity(total);
    for (index, text) in script.texts.iter().enumerate() {
        if ctx.is_cancelled() {
            return Err(cancelled());
        }
        let stem = format!("Speech {}", beginning(text));
        let path = reserve_path(&dir, &stem, "wav").map_err(|err| IpcError::io(&err))?;
        files.0.push(path.clone());
        let (voice, rate) = (&request.voice, request.rate);
        synthesizer.synthesize(text, voice, rate, &path, ctx.cancel_flag())?;
        let (fingerprint, probed) = match probe_file(&path, ctx) {
            FileResult::Probed {
                fingerprint,
                probed,
            } => (fingerprint, *probed),
            FileResult::Failed(err) => return Err(IpcError::Internal(err.to_string())),
            FileResult::Cancelled => return Err(cancelled()),
        };
        candidates.push(Candidate {
            index,
            path: path.to_string_lossy().into_owned(),
            fingerprint,
            probed,
        });
        ctx.set_progress(index + 1, total);
    }
    Ok(candidates)
}

/// Adds the spoken texts that are still there; `None` when none is.
fn add(
    doc: &mut Document,
    script: &Script,
    candidates: &[Candidate],
) -> Result<Option<Added>, app_core::command::CommandError> {
    let project = doc.project();
    let (mut assets, decisions) = plan_assets(&project.media, candidates);
    let media: HashMap<usize, MediaId> = decisions
        .iter()
        .filter_map(|(text, outcome)| match outcome {
            MediaFileOutcome::Added { media } | MediaFileOutcome::AlreadyImported { media } => {
                Some((*text, *media))
            }
            _ => None,
        })
        .collect();
    let clips: Vec<SpeechClip> = script
        .lines
        .iter()
        .filter_map(|line| {
            let (_, clip) = project.clip(line.clip)?;
            Some(SpeechClip {
                media: *media.get(&line.text)?,
                start: clip.start,
                name: beginning(&script.texts[line.text]),
            })
        })
        .collect();
    if clips.is_empty() {
        return Ok(None);
    }
    assets.retain(|asset| clips.iter().any(|clip| clip.media == asset.id));
    let new_media = assets.iter().map(|asset| asset.id).collect();
    let files = assets.iter().map(|a| a.path.absolute.clone()).collect();
    let command = AddSpeech::new(assets, clips);
    let ids = command.clip_ids();
    doc.execute(Box::new(command))?;
    // In time order, so a line sounds over another when it ends after the next one starts.
    let placed: Vec<_> = ids
        .iter()
        .filter_map(|id| doc.project().clip(*id))
        .map(|(_, clip)| (clip.start, clip.end()))
        .collect();
    let overlapping = placed.windows(2).filter(|w| w[0].1 > w[1].0).count();
    Ok(Some(Added {
        clips: ids,
        media: new_media,
        files,
        overlapping: u32::try_from(overlapping).unwrap_or(u32::MAX),
    }))
}

/// Says every word as 0.1 s of a tone, for tests on machines without voices.
struct FakeVoice;

/// The id of the [`FakeVoice`].
const FAKE_VOICE: &str = "fake";

impl SpeechSynthesizer for FakeVoice {
    fn voices(&self) -> Result<Vec<VoiceInfo>, TtsError> {
        Ok(vec![VoiceInfo {
            id: FAKE_VOICE.into(),
            name: "Test voice".into(),
            language: "en-US".into(),
        }])
    }

    fn synthesize(
        &mut self,
        text: &str,
        _voice: &str,
        rate: f32,
        out: &Path,
        cancel: &AtomicBool,
    ) -> Result<(), TtsError> {
        const RATE: u32 = 22_050;
        if cancel.load(Ordering::Relaxed) {
            return Err(TtsError::Cancelled);
        }
        let seconds = 0.1 * text.split_whitespace().count() as f32 / rate;
        let step = std::f32::consts::TAU * 440.0 / RATE as f32;
        let samples: Vec<f32> = (0..(seconds * RATE as f32) as u32)
            .map(|i| 0.25 * (i as f32 * step).sin())
            .collect();
        let mut wav = WavWriter::float_mono(out, RATE)?;
        wav.write(&samples)?;
        wav.finalize()?;
        Ok(())
    }
}

/// The voices in the output of `say -v ?`: one per line, `Name  xx_YY  # sample text`. Names can
/// hold spaces and brackets.
#[cfg(any(target_os = "macos", test))]
fn parse_say_voices(list: &str) -> Vec<VoiceInfo> {
    list.lines()
        .filter_map(|line| {
            let voice = line.split('#').next()?.trim_end();
            let (name, language) = voice.rsplit_once(char::is_whitespace)?;
            let name = name.trim();
            (!name.is_empty()).then(|| VoiceInfo {
                id: name.to_owned(),
                name: name.to_owned(),
                language: language.replace('_', "-"),
            })
        })
        .collect()
}

/// `text` with its brackets apart, because `say` reads `[[...]]` as commands.
#[cfg(any(target_os = "macos", test))]
fn without_say_commands(text: &str) -> String {
    // Twice, for the pairs an odd bracket leaves.
    text.replace("[[", "[ [").replace("[[", "[ [")
}

#[cfg(test)]
mod tests;
