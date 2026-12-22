//! Auto captions in the shell (ADR-0011, design `captions.md` §4.1): the speech models on disk,
//! their resumable download, and the transcription job.
//!
//! - **Models** live in `<app data>/models/whisper/<file>`. A download writes `<file>.part`,
//!   resumes it with an HTTP `Range` request, checks size and SHA-256 when complete and only then
//!   renames it (a mismatch deletes the part file: `modelRejected`).
//! - **One transcription at a time:** [`TranscriptionSlot`] holds the running job (`busy`); quit
//!   cancels it without asking.
//! - **The job** (a dedicated below-normal `transcribe` thread) runs `downloadingModel` (only when
//!   the model is missing), `extractingAudio` (the engine's speech mix of the snapshot taken by the
//!   command), `transcribing` (whisper), segments the words into lines and applies them as one
//!   `AddCaptions` once no gesture is open. A project replaced meanwhile ends `cancelled`.
//!   Success emits `transcription-report`, then `job-finished`.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use app_core::captions::{SegmentOptions, segment};
use app_core::command::{AddCaptions, CAPTION_POSITION_RANGE, CaptionOrigin};
use app_core::{Project, TextStyle, Time};
use sha2::{Digest, Sha256};
use speech::{ModelFile, ModelKind, SpeechError, Transcript};

use crate::ipc::IpcError;
use crate::ipc::events::TranscriptionReport;
use crate::ipc::types::{JobId, JobStage};
use crate::jobs::{JobContext, JobManager, OpenTimeline, ThreadPriority, edit_timeline_when_idle};

/// Where the models live, under the app data folder.
pub const MODELS_DIR: &str = "models/whisper";
/// The longest timeline a transcription takes (ADR-0011 §7).
pub const MAX_TRANSCRIPTION: Time = Time::from_seconds(60 * 60);
/// Characters per caption line the settings may ask for.
pub const MAX_CHARS_RANGE: std::ops::RangeInclusive<u32> = 10..=80;

/// The running transcription, if any (like the export slot).
#[derive(Debug, Default)]
pub struct TranscriptionSlot {
    running: Mutex<Option<JobId>>,
}

impl TranscriptionSlot {
    pub fn running(&self) -> Option<JobId> {
        *self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks the running transcription to stop (quit).
    pub fn cancel(&self, jobs: &JobManager) {
        if let Some(id) = self.running() {
            jobs.cancel(id);
        }
    }

    fn clear(&self, id: JobId) {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if *running == Some(id) {
            *running = None;
        }
    }
}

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
        part_of(&self.dir, kind.file())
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
        download_file(&self.dir, kind.file(), url, cancel, progress)
    }
}

fn part_of(dir: &Path, file: &ModelFile) -> PathBuf {
    dir.join(format!("{}.part", file.file))
}

/// Downloads `file` from `url` into `dir` (resuming `<file>.part`), verifies it and renames it.
fn download_file(
    dir: &Path,
    file: &ModelFile,
    url: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), IpcError> {
    std::fs::create_dir_all(dir).map_err(|err| IpcError::io(&err))?;
    let part = part_of(dir, file);
    tauri::async_runtime::block_on(fetch(url, &part, file.bytes, cancel, progress))?;
    verify(&part, file)?;
    std::fs::rename(&part, dir.join(file.file)).map_err(|err| IpcError::io(&err))
}

/// The TLS crypto provider reqwest uses (the updater installs the same one).
fn crypto_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        // Another thread may have installed it meanwhile: either way one is installed.
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}

fn network(err: impl std::fmt::Display) -> IpcError {
    IpcError::Network(err.to_string())
}

/// Appends the rest of `url` to `part` (`Range: bytes=<len>-`; a `200` starts over), checking
/// `cancel` per chunk.
async fn fetch(
    url: &str,
    part: &Path,
    total: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), IpcError> {
    let mut have = std::fs::metadata(part).map_or(0, |m| m.len());
    if have > total {
        std::fs::remove_file(part).map_err(|err| IpcError::io(&err))?;
        have = 0;
    }
    if have == total {
        return Ok(());
    }
    crypto_provider();
    let client = reqwest::Client::builder()
        .user_agent(concat!("Cutframe/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(network)?;
    let mut request = client.get(url);
    if have > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let mut response = request.send().await.map_err(network)?;
    let status = response.status();
    let append = match status.as_u16() {
        206 => true,
        200 => false,
        _ => return Err(network(format!("HTTP {status}"))),
    };
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(part)
        .map_err(|err| IpcError::io(&err))?;
    if !append {
        have = 0;
    }
    progress(have, total);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(IpcError::Cancelled("download cancelled".into()));
        }
        let Some(chunk) = response.chunk().await.map_err(network)? else {
            break;
        };
        out.write_all(&chunk).map_err(|err| IpcError::io(&err))?;
        have += chunk.len() as u64;
        progress(have.min(total), total);
        if have > total {
            break;
        }
    }
    out.flush().map_err(|err| IpcError::io(&err))?;
    Ok(())
}

/// Size and SHA-256 of a complete part file; a mismatch deletes it (`modelRejected`). A short
/// file is a broken connection (`network`, resumable).
fn verify(part: &Path, file: &ModelFile) -> Result<(), IpcError> {
    let size = std::fs::metadata(part)
        .map_err(|err| IpcError::io(&err))?
        .len();
    if size < file.bytes {
        return Err(network(format!(
            "the download stopped at {size} of {} bytes",
            file.bytes
        )));
    }
    let mut hasher = Sha256::new();
    let mut reader = std::fs::File::open(part).map_err(|err| IpcError::io(&err))?;
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buffer).map_err(|err| IpcError::io(&err))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    drop(reader);
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if size != file.bytes || hex != file.sha256 {
        let _ = std::fs::remove_file(part);
        return Err(IpcError::ModelRejected(format!(
            "{}: {size} bytes, SHA-256 {hex}",
            file.file
        )));
    }
    Ok(())
}

/// Speech-to-text as the job sees it; the real one is [`speech::Transcriber`], tests use fakes.
pub trait Recogniser: Send {
    fn transcribe(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Transcript, SpeechError>;
}

impl Recogniser for speech::Transcriber {
    fn transcribe(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Transcript, SpeechError> {
        speech::Transcriber::transcribe(self, samples, language, cancel, progress)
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
    // Held while the job is registered, so the job cannot clear the slot before it is set.
    let mut running = slot.running.lock().unwrap_or_else(PoisonError::into_inner);
    if running.is_some() {
        return Err(IpcError::Busy("a transcription is running".into()));
    }
    check(&env, &timeline.project, &request)?;
    let stage = if env.models.state(request.model).downloaded {
        JobStage::ExtractingAudio
    } else {
        JobStage::DownloadingModel
    };
    let model = request.model;
    let id = jobs.start_dedicated(
        stage,
        "transcribe",
        ThreadPriority::BelowNormal,
        move |ctx| {
            let id = ctx.id();
            let result = run(&ctx, &env, &timeline, &request);
            env.slot.clear(id);
            ctx.finish(result);
        },
    );
    *running = Some(id);
    drop(running);
    tracing::info!(job = %id.0, ?model, "transcription started");
    Ok(id)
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
    let transcript = recogniser
        .transcribe(
            &samples,
            request.language.as_deref(),
            ctx.cancel_flag(),
            &mut |p| ctx.set_progress((p.clamp(0.0, 1.0) * 1000.0) as usize, 1000),
        )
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

/// Bytes in KiB for the job's `usize` progress counters.
fn kib(bytes: u64) -> usize {
    usize::try_from(bytes / 1024).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests;
