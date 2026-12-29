//! Auto captions in the shell (ADR-0011, design `captions.md` §4.1): the speech models on disk,
//! their resumable download, and the transcription job.
//!
//! - **Models** live in `<app data>/models/whisper/<file>`, downloaded by [`crate::model_files`].
//! - **One transcription at a time:** [`TranscriptionSlot`] holds the running job (`busy`); quit
//!   cancels it without asking.
//! - **The job** (a dedicated below-normal `transcribe` thread) runs `downloadingModel` (only when
//!   the model is missing), `extractingAudio` (the engine's speech mix of the snapshot taken by the
//!   command), `transcribing` (whisper), segments the words into lines and applies them as one
//!   `AddCaptions` once no gesture is open. A project replaced meanwhile ends `cancelled`.
//!   Success emits `transcription-report`, then `job-finished`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use app_core::captions::{SegmentOptions, segment};
use app_core::command::{AddCaptions, CAPTION_POSITION_RANGE, CaptionOrigin};
use app_core::{Project, TextStyle, Time};
use speech::{ModelKind, SpeechError, Transcript};

use crate::ipc::IpcError;
use crate::ipc::events::TranscriptionReport;
use crate::ipc::types::{JobId, JobKind, JobStage};
use crate::jobs::{
    JobContext, JobManager, JobRequest, JobSlot, OpenTimeline, edit_timeline_when_idle,
};
use crate::model_files::{RemoteFile, download_file, kib, part_of};

/// Where the models live, under the app data folder.
pub const MODELS_DIR: &str = "models/whisper";
/// The longest timeline a transcription takes (ADR-0011 §7).
pub const MAX_TRANSCRIPTION: Time = Time::from_seconds(60 * 60);
/// Characters per caption line the settings may ask for.
pub const MAX_CHARS_RANGE: std::ops::RangeInclusive<u32> = 10..=80;

/// The running transcription, if any (like the export slot).
pub type TranscriptionSlot = JobSlot;

/// The model files in one folder.
#[derive(Debug, Clone)]
pub struct ModelStore {
    dir: PathBuf,
}

/// A model on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelState {
    /// The verified file is there.
    pub downloaded: bool,
    /// Bytes of an interrupted download.
    pub partial: Option<u64>,
}

impl ModelStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn path(&self, kind: ModelKind) -> PathBuf {
        self.dir.join(kind.file().file)
    }

    fn part_path(&self, kind: ModelKind) -> PathBuf {
        part_of(&self.dir, &remote(kind))
    }

    /// Whether `kind` is downloaded (a file of the right size; the hash was checked when it was
    /// renamed into place) and how much of an interrupted download is there.
    pub fn state(&self, kind: ModelKind) -> ModelState {
        let size = |path: PathBuf| std::fs::metadata(path).ok().map(|m| m.len());
        ModelState {
            downloaded: size(self.path(kind)) == Some(kind.file().bytes),
            partial: size(self.part_path(kind)).filter(|&n| n > 0),
        }
    }

    /// Deletes the model and its part file; missing files are fine.
    pub fn delete(&self, kind: ModelKind) -> std::io::Result<()> {
        for path in [self.path(kind), self.part_path(kind)] {
            match std::fs::remove_file(path) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
        }
        Ok(())
    }

    /// Downloads `kind` from `url` (resuming its part file) and verifies it, unless it is
    /// already there. `progress(done, total)` in bytes.
    pub fn download(
        &self,
        kind: ModelKind,
        url: &str,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), IpcError> {
        if self.state(kind).downloaded {
            return Ok(());
        }
        download_file(&self.dir, &remote(kind), url, cancel, progress)
    }
}

/// `kind`'s file as something to download.
fn remote(kind: ModelKind) -> RemoteFile {
    let file = kind.file();
    RemoteFile {
        file: file.file,
        url: file.url,
        bytes: file.bytes,
        sha256: file.sha256,
    }
}

/// Speech-to-text as the job sees it; the real one is [`speech::Transcriber`], tests use fakes.
pub trait Recogniser: Send {
    fn transcribe(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
        initial_prompt: Option<&str>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Transcript, SpeechError>;
}

impl Recogniser for speech::Transcriber {
    fn transcribe(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
        initial_prompt: Option<&str>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Transcript, SpeechError> {
        speech::Transcriber::transcribe(self, samples, language, initial_prompt, cancel, progress)
    }
}

/// What whisper is told was said before, so it spells filler words the way
/// `app_core::fillers` finds them (design `speech-tools.md` §4.5). `None` without a known
/// language: the prompt would decide the detection.
fn filler_prompt(language: Option<&str>) -> Option<&'static str> {
    match language? {
        "pl" => Some("Yyy, no więc, eee, tak, hmm, yyy, znaczy, mmm."),
        "en" => Some("Um, so, uh, yeah, hmm, er, like, umm."),
        _ => None,
    }
}

/// Loads a model into a [`Recogniser`].
pub type LoadModel =
    dyn Fn(&Path, ModelKind) -> Result<Box<dyn Recogniser>, SpeechError> + Send + Sync;

/// The real loader: whisper.cpp.
pub fn load_whisper(path: &Path, kind: ModelKind) -> Result<Box<dyn Recogniser>, SpeechError> {
    Ok(Box::new(speech::Transcriber::load(path, kind)?))
}

/// What a transcription needs besides the request.
#[derive(Clone)]
pub struct TranscriptionEnv {
    pub slot: Arc<TranscriptionSlot>,
    pub models: ModelStore,
    pub load: Arc<LoadModel>,
    /// The model URL; [`ModelFile::url`] outside tests.
    pub url: Option<String>,
    /// Whether this CPU can run whisper; [`speech::cpu_supported`] outside tests.
    pub cpu_supported: bool,
}

impl std::fmt::Debug for TranscriptionEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranscriptionEnv")
            .field("models", &self.models)
            .finish_non_exhaustive()
    }
}

/// A transcription request, checked by [`start`].
#[derive(Debug, Clone)]
pub struct Request {
    pub model: ModelKind,
    pub language: Option<String>,
    pub style: TextStyle,
    pub position_y: f32,
    pub max_chars: u32,
    pub allow_download: bool,
    pub keep_fillers: bool,
}

/// The checks of `start_transcription` that need no job: settings, CPU, the timeline, the model.
fn check(env: &TranscriptionEnv, project: &Project, request: &Request) -> Result<(), IpcError> {
    let invalid = |what: &str| Err(IpcError::InvalidEdit(what.into()));
    if !env.cpu_supported {
        return Err(IpcError::Unavailable("this CPU lacks AVX2 or FMA".into()));
    }
    if !MAX_CHARS_RANGE.contains(&request.max_chars) {
        return invalid("maxChars is outside 10..=80");
    }
    if !(request.position_y.is_finite() && CAPTION_POSITION_RANGE.contains(&request.position_y)) {
        return invalid("positionY is outside -0.5..=0.5");
    }
    if let Err(field) = request.style.check() {
        return Err(IpcError::InvalidEdit(format!(
            "style field {field} out of range"
        )));
    }
    if let Some(code) = &request.language
        && !speech::language_known(code)
    {
        return Err(IpcError::InvalidEdit(format!("unknown language {code:?}")));
    }
    let audible = project
        .tracks
        .iter()
        .filter(|t| !t.muted)
        .flat_map(|t| &t.clips)
        .any(|c| c.audio.is_some());
    if !audible {
        return invalid("nothing audible on the timeline");
    }
    if project.duration() > MAX_TRANSCRIPTION {
        return invalid("the timeline is longer than 60 minutes");
    }
    if !request.allow_download && !env.models.state(request.model).downloaded {
        return Err(IpcError::Unavailable(
            "the speech model is not downloaded".into(),
        ));
    }
    Ok(())
}

/// Starts transcribing `timeline` (as open when the command ran); the captions land there. Errors (immediate): `busy`,
/// `unavailable` (CPU, model missing without `allow_download`), `invalidEdit`.
pub fn start(
    jobs: &JobManager,
    env: TranscriptionEnv,
    timeline: OpenTimeline,
    request: Request,
) -> Result<JobId, IpcError> {
    let slot = Arc::clone(&env.slot);
    slot.start("a transcription is running", |token| {
        check(&env, &timeline.project, &request)?;
        let stage = if env.models.state(request.model).downloaded {
            JobStage::ExtractingAudio
        } else {
            JobStage::DownloadingModel
        };
        let model = request.model;
        let job = JobRequest::new(JobKind::Transcription, stage);
        let id = jobs.start_long(job, move |ctx| {
            let result = run(&ctx, &env, &timeline, &request);
            drop(token);
            ctx.finish(result);
        });
        tracing::info!(job = %id.0, ?model, "transcription started");
        Ok(id)
    })
}

fn speech_error(err: SpeechError) -> IpcError {
    match err {
        SpeechError::Cancelled => IpcError::Cancelled("transcription cancelled".into()),
        other => IpcError::Internal(other.to_string()),
    }
}

/// The job body; emits the report on success. The caller clears the slot and finishes the job.
fn run(
    ctx: &JobContext,
    env: &TranscriptionEnv,
    timeline: &OpenTimeline,
    request: &Request,
) -> Result<(), IpcError> {
    let project = &timeline.project;
    let cancelled = || IpcError::Cancelled("transcription cancelled".into());
    let file = request.model.file();
    if !env.models.state(request.model).downloaded {
        ctx.set_stage(JobStage::DownloadingModel);
        let url = env.url.as_deref().unwrap_or(file.url);
        env.models
            .download(request.model, url, ctx.cancel_flag(), &mut |done, total| {
                ctx.set_progress(kib(done), kib(total));
            })?;
        tracing::info!(file = file.file, "speech model downloaded");
    }

    ctx.set_stage(JobStage::ExtractingAudio);
    let started = std::time::Instant::now();
    let samples =
        engine::speech::mix_speech_audio(project, ctx.cancel_flag(), &mut |done, total| {
            ctx.set_progress(done as usize, total as usize);
        })
        .map_err(|_| cancelled())?;
    tracing::info!(samples = samples.len(), elapsed = ?started.elapsed(), "speech audio mixed");

    ctx.set_stage(JobStage::Transcribing);
    ctx.set_progress(0, 1000);
    let started = std::time::Instant::now();
    let mut recogniser =
        (env.load)(&env.models.path(request.model), request.model).map_err(speech_error)?;
    let language = request.language.as_deref();
    let prompt = filler_prompt(language).filter(|_| request.keep_fillers);
    let transcript = recogniser
        .transcribe(&samples, language, prompt, ctx.cancel_flag(), &mut |p| {
            ctx.set_progress((p.clamp(0.0, 1.0) * 1000.0) as usize, 1000)
        })
        .map_err(speech_error)?;
    tracing::info!(
        words = transcript.words.len(),
        language = %transcript.language,
        elapsed = ?started.elapsed(),
        "transcribed"
    );
    if ctx.is_cancelled() {
        return Err(cancelled());
    }

    let options = SegmentOptions {
        max_chars: request.max_chars as usize,
        ..SegmentOptions::default()
    };
    let lines = segment(&transcript.words, &options);
    let mut report = TranscriptionReport {
        job_id: ctx.id(),
        track: None,
        captions: 0,
        language: transcript.language,
    };
    if !lines.is_empty() {
        let added = edit_timeline_when_idle(ctx, timeline, |doc| {
            let command = AddCaptions::new(
                lines.clone(),
                request.style.clone(),
                request.position_y,
                CaptionOrigin::Transcription,
            );
            let track = command.track_id();
            doc.execute(Box::new(command))?;
            let count = doc.project().track(track).map_or(0, |t| t.clips.len());
            Ok(((track, count), true))
        })?;
        let Some((track, count)) = added else {
            return Err(cancelled());
        };
        report.track = Some(track);
        report.captions = u32::try_from(count).unwrap_or(u32::MAX);
    }
    ctx.host().transcription_report(report);
    Ok(())
}

#[cfg(test)]
mod tests;
