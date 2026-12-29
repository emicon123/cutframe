//! The export loop (export.md §4.2–§4.4, §5.2–§5.4): one project snapshot rendered frame by
//! frame through the [`OfflineRenderer`] (exact source frames, the `Rgba16Float` canvas kept on
//! the GPU), converted to NV12 and read back through the staging ring ([`Nv12Pass`]), encoded,
//! and muxed with the AAC track into `<stem>.cutframe-partial.mp4`, which is renamed over the
//! target at the end.
//!
//! - **Pipeline** (export.md §4.2): three threads per encoder attempt, so a frame costs about
//!   the slowest stage rather than the sum. The export thread renders, reads back and copies
//!   each frame into one of six pooled encoder frames; the `export-encoder` thread opens the
//!   video encoder, the AAC encoder and the muxer, encodes and muxes each frame, hands the
//!   frame back, and after frame `k` muxes the audio packets up to `(k + 1) x F`; the
//!   `export-audio` thread mixes and encodes the audio ahead into a bounded channel. The muxer
//!   gets the same packets in the same order as when everything ran on one thread.
//!   `std::thread::scope` joins both workers on every exit path; a worker that stops early is
//!   seen by the other side as a closed channel, and its outcome decides the attempt.
//! - **Range** (task 0650): file frame `k` is timeline frame `plan.first_frame + k` (`pts = k`);
//!   audio is mixed from `plan.start()`. The media check stays timeline-wide.
//! - **Cover** (task 0650): rendered or decoded once in `Preparing` ([`super::cover`]), before
//!   the first encoder candidate; every attempt muxes the same bytes. Its home-screen copy is
//!   returned in [`ExportSummary::home_cover`].
//! - **Stages.** `Preparing` (media check, stale partial file, renderer, encoder, AAC, muxer),
//!   `Encoding` (progress: frames encoded), `Finalizing` (drain the ring, flush both encoders,
//!   trailer with the faststart rewrite, rename).
//! - **Encoder fallback** (§4.4): an encoder that fails to open, or fails before the first video
//!   packet was muxed, is closed with the muxer, the partial file is deleted, and the export
//!   starts again from frame 0 with the next candidate. After the first packet an encoder error
//!   is [`ExportErrorKind::EncoderFailed`]. An explicitly chosen encoder never falls back.
//! - **Cancel** is checked before every frame (and while throttled or waiting for the encoder
//!   thread); the workers stop and are joined, and the partial file is deleted.
//! - **Throttle** (§4.7): while the preview transport plays, frames start at most every 50 ms
//!   (20 frames/s), so the preview keeps the shared queue.
//! - **Disk floor**: free space on the output volume is checked before the first frame and every
//!   2 s; below [`DISK_FLOOR`] the export fails with `DiskFull`, as on `ENOSPC`.
//! - **Files** (§5.2): every failure, the cancel and every fallback restart delete the partial
//!   file; a finished file whose rename fails is kept under the partial name (`kept_path`).
//! - **Sleep** (§4.7): `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)` on the export
//!   thread for the duration of [`run_export`].
//!
//! **Audio only** (task 0400, [`run_audio_export`]): the same stages, files, cancel, disk floor and
//! sleep prevention without video: the timeline mixed block by block into WAV, MP3 or M4A
//! (progress: encoder blocks done). The still-frame export is in [`super::still`].
//!
//! Threading: [`run_export`] and [`run_audio_export`] run on the dedicated below-normal `export`
//! thread (the caller sets the priority); they own their renderer, readers, NV12 targets and
//! encoders on the shared device and touch nothing the preview uses but the device and queue
//! (ADR-0004 §6). The video export's `export-encoder` and `export-audio` workers take on the
//! export thread's priority (below normal in the app); the video encoder is opened, driven and dropped on
//! `export-encoder` (with its own COM apartment for Media Foundation), and the AAC encoder,
//! opened there for the muxer, moves to `export-audio`. The GPU is touched only by the export
//! thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::media::MediaId;
use app_core::{Project, Time};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use rsmpeg::avcodec::{AVCodecContext, AVPacket};
use rsmpeg::avutil::AVFrame;
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

use super::audio::{AudioCodec, AudioEncoder, AudioFeed};
use super::cover::{Cover, CoverSource, make_cover};
use super::encoders::{
    BFrames, ComGuard, EncoderCandidate, EncoderError, EncoderKind, EncoderSettings, OpenEncoder,
    OptionSet, open_encoder,
};
use super::mux::{AudioContainer, MuxOptions, Muxer, StreamError, tag_frame};
use super::nv12::{Nv12Error, Nv12Frame, Nv12Pass, YuvLayout, alloc_video_frame};
use super::output::{free_space, partial_path};
use super::plan::{AudioFormat, AudioPlan, ExportPlan};
use crate::media::readers::ReaderOptions;
use crate::render::{
    GpuContext, OfflineOptions, OfflineRenderer, OutputFormat, RenderError, RenderedFrame,
};

/// Below this much free space on the output volume the export fails with `DiskFull`.
pub const DISK_FLOOR: u64 = 64 * 1024 * 1024;

/// How often the free space is checked during an export.
const DISK_CHECK_INTERVAL: Duration = Duration::from_secs(2);

/// While the preview plays, a frame starts at most this often (20 frames/s).
const PLAYBACK_FRAME_INTERVAL: Duration = Duration::from_millis(50);

/// How long the final rename is retried (scanners briefly lock new files).
const RENAME_RETRY: Duration = Duration::from_secs(2);

/// How long an encoder may keep answering "try again" before it counts as failed.
const ENCODER_STALL: Duration = Duration::from_secs(10);

/// The stage the observer is told about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportStage {
    Preparing,
    Encoding,
    Finalizing,
}

/// What the loop reports to and asks from its caller. `src-tauri` implements it over the job
/// context; tests use a fake.
pub trait ExportObserver: Send + Sync {
    fn cancelled(&self) -> bool;
    fn stage(&self, stage: ExportStage);
    /// Frames of the whole export; progress is `frame_done` calls / this.
    fn set_total(&self, frames: u32);
    /// One more frame was handed to the encoder (never counted twice across a fallback restart).
    fn frame_done(&self);
    /// The preview transport is playing (export throttles, §4.7).
    fn playback_active(&self) -> bool;
    /// Called before every frame of a [`OutputKind::PreviewSegment`]: a background job waits here
    /// while something more important runs.
    fn checkpoint(&self) {}
}

/// What the loop writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputKind {
    /// The user's file.
    #[default]
    Delivery,
    /// A segment of the preview's render cache (design `performance.md` §4.4), planned by
    /// `plan::plan_segment`: the same picture, but no audio, cover or faststart; frame `k` has
    /// `pts = k` in units of a frame. Written straight to [`ExportRequest::output`], which the
    /// caller owns as an uncommitted file of the store. The machine may sleep.
    PreviewSegment,
}

/// One export, everything decided before it starts.
#[derive(Debug, Clone)]
pub struct ExportRequest {
    pub output_kind: OutputKind,
    /// The snapshot taken at start. A different export frame rate is applied by the loop.
    pub project: Arc<Project>,
    pub plan: ExportPlan,
    /// The encoders to try, in order (already filtered by the session's probe).
    pub candidates: Vec<EncoderCandidate>,
    /// The user picked the encoder: no fallback, and a failure is `EncoderFailed`.
    pub explicit_encoder: bool,
    /// The final path, validated (`output::validate_output_path`).
    pub output: PathBuf,
    /// Replace an existing file at `output`.
    pub overwrite: bool,
    /// The cover embedded in the MP4; `None`: no cover.
    pub cover: Option<CoverSource>,
    /// The fonts titles are drawn with: the preview's library, so export matches it.
    pub fonts: crate::text::FontLibraryHandle,
    /// The effect packages clip animations resolve against.
    pub catalog: Arc<app_core::effects::EffectCatalog>,
    /// The project's parsed LUTs: the preview's store, so export matches it.
    pub luts: crate::render::LutStore,
    /// The mattes of cutouts: the preview's store. The export fails when one is missing.
    pub mattes: crate::media::mattes::MatteStore,
}

/// An audio-only export, everything decided before it starts.
#[derive(Debug, Clone)]
pub struct AudioExportRequest {
    /// The snapshot taken at start.
    pub project: Arc<Project>,
    pub plan: AudioPlan,
    /// The final path, validated (`output::validate_output_path`).
    pub output: PathBuf,
    /// Replace an existing file at `output`.
    pub overwrite: bool,
}

/// A finished export.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportSummary {
    pub path: PathBuf,
    pub bytes: u64,
    /// The video encoder that wrote the file (after any fallback); `None` for audio and stills.
    pub encoder: Option<EncoderKind>,
    pub options: Option<OptionSet>,
    /// Video frames written: 0 for audio, 1 for a still.
    pub frames: u32,
    pub elapsed: Duration,
    /// The cover's home-screen JPEG (long side `POSTER_LONG_SIDE`) of a video export with a
    /// cover; `None` otherwise.
    pub home_cover: Option<Vec<u8>>,
    /// The loudness of the audio handed to the encoder (audio-polish.md §5.2.3); `None` for
    /// stills and GIFs.
    pub loudness: Option<crate::audio::LoudnessMeasurement>,
}

/// The error taxonomy of export.md §5.3; the keys the UI words its message from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportErrorKind {
    MediaOffline,
    DecodeFailed,
    NoEncoder,
    EncoderFailed,
    DiskFull,
    WriteFailed,
    Gpu,
    /// The cover image could not be read or decoded (task 0650).
    CoverFailed,
    /// The matte of a cutout is not there: not made yet, or deleted during the export (task 0930).
    CutoutMissing,
    Internal,
}

/// Why an export failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{kind:?}: {detail}")]
pub struct ExportFailure {
    pub kind: ExportErrorKind,
    /// The media of `MediaOffline` and `DecodeFailed`.
    pub media: Option<MediaId>,
    /// A finished file kept under its partial name because the final rename failed.
    pub kept_path: Option<PathBuf>,
    /// English, for the log only.
    pub detail: String,
}

impl ExportFailure {
    pub(super) fn new(kind: ExportErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            media: None,
            kept_path: None,
            detail: detail.into(),
        }
    }

    pub(super) fn media(kind: ExportErrorKind, media: MediaId, detail: impl Into<String>) -> Self {
        Self {
            media: Some(media),
            ..Self::new(kind, detail)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExportError {
    #[error("the export was cancelled")]
    Cancelled,
    #[error(transparent)]
    Failed(ExportFailure),
}

impl From<ExportFailure> for ExportError {
    fn from(failure: ExportFailure) -> Self {
        Self::Failed(failure)
    }
}

/// An opened video encoder as the loop drives it. [`OpenEncoder`] is the real one; tests wrap
/// it to inject failures (export.md §11 "Fallback").
pub trait VideoEncoder {
    fn candidate(&self) -> EncoderCandidate;
    /// The opened codec context (the muxer copies its parameters).
    fn context(&self) -> &AVCodecContext;
    /// The pixel format frames are handed over in.
    fn pixel_format(&self) -> ffi::AVPixelFormat;
    fn send_frame(&mut self, frame: Option<&AVFrame>) -> Result<(), RsmpegError>;
    fn receive_packet(&mut self) -> Result<AVPacket, RsmpegError>;
}

impl VideoEncoder for OpenEncoder {
    fn candidate(&self) -> EncoderCandidate {
        self.candidate
    }

    fn context(&self) -> &AVCodecContext {
        &self.context
    }

    fn pixel_format(&self) -> ffi::AVPixelFormat {
        self.pixel_format
    }

    fn send_frame(&mut self, frame: Option<&AVFrame>) -> Result<(), RsmpegError> {
        self.context.send_frame(frame)
    }

    fn receive_packet(&mut self) -> Result<AVPacket, RsmpegError> {
        self.context.receive_packet()
    }
}

/// Opens a video encoder; [`open_encoder`] outside tests. Called on the export's encoder thread,
/// which then drives and drops the encoder (`Sync`, so the thread can borrow it).
pub type OpenVideo = dyn Fn(EncoderCandidate, &EncoderSettings) -> Result<Box<dyn VideoEncoder>, EncoderError>
    + Sync;

/// Free space on the volume of a folder; [`free_space`] outside tests.
pub type FreeSpace = dyn Fn(&Path) -> Option<u64>;

/// Test seams of [`run_export_with`]. The default is the real export.
#[derive(Default, Clone, Copy)]
pub struct ExportHooks<'a> {
    pub open_video: Option<&'a OpenVideo>,
    pub free_space: Option<&'a FreeSpace>,
    /// Fail writes with `ENOSPC` after this many bytes (faststart is off then, `MuxOptions`).
    pub write_limit: Option<u64>,
}

impl std::fmt::Debug for ExportHooks<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportHooks")
            .field("open_video", &self.open_video.is_some())
            .field("free_space", &self.free_space.is_some())
            .field("write_limit", &self.write_limit)
            .finish()
    }
}

/// Runs the export of `req` on the calling thread (export.md §4.2). Blocks until it is done,
/// failed or cancelled.
pub fn run_export(
    gpu: Arc<GpuContext>,
    req: ExportRequest,
    obs: &dyn ExportObserver,
) -> Result<ExportSummary, ExportError> {
    run_export_with(gpu, req, obs, ExportHooks::default())
}

/// [`run_export`] with test seams.
pub fn run_export_with(
    gpu: Arc<GpuContext>,
    req: ExportRequest,
    obs: &dyn ExportObserver,
    hooks: ExportHooks<'_>,
) -> Result<ExportSummary, ExportError> {
    let started = Instant::now();
    let segment = req.output_kind == OutputKind::PreviewSegment;
    let _awake = (!segment).then(KeepAwake::new);
    // COM for anything the renderer may need it for; the encoder thread has its own.
    let _com = ComGuard::multithreaded();
    obs.stage(ExportStage::Preparing);

    let project = with_frame_rate(&req.project, &req.plan);
    check_media(&project, req.plan.start(), req.plan.duration())?;
    let partial = if segment {
        req.output.clone()
    } else {
        partial_path(&req.output)
    };
    remove_partial(&partial)?;
    let disk = DiskCheck::for_output(&req.output, hooks.free_space.unwrap_or(&free_space));
    disk.check()?;

    let mut options = OfflineOptions::default();
    if segment {
        // Heavy sections are where more than four videos show at once: a layer without a reader
        // of its own seeks for every frame. As many as the preview has at most.
        options.max_readers = ReaderOptions::default().max_readers;
    }
    let mut renderer = OfflineRenderer::new(Arc::clone(&gpu), options);
    renderer.set_fonts(req.fonts.clone());
    renderer.set_catalog(Arc::clone(&req.catalog));
    renderer.set_luts(req.luts.clone());
    renderer.set_mattes(req.mattes.clone());
    let mut stats = Stats::default();
    let cover = match &req.cover {
        Some(source) => {
            let t = Instant::now();
            let cover = make_cover(&mut renderer, &project, &req.plan, source)?;
            stats.cover = t.elapsed();
            Some(cover)
        }
        None => None,
    };
    let mut job = Job {
        gpu,
        project,
        plan: req.plan,
        kind: req.output_kind,
        partial: partial.clone(),
        obs,
        disk,
        mux: MuxOptions {
            faststart: hooks.write_limit.is_none(),
            write_limit: hooks.write_limit,
        },
        counted: 0,
        stats,
        cover,
    };
    let open: &OpenVideo = hooks.open_video.unwrap_or(&open_real);
    let mut settings = EncoderSettings::for_plan(&req.plan);
    if segment {
        settings.b_frames = BFrames::None;
    }
    let mut last_failure = String::from("no encoder candidate");
    for &candidate in &req.candidates {
        if obs.cancelled() {
            return Err(ExportError::Cancelled);
        }
        match job.attempt(&mut renderer, open, candidate, &settings) {
            Ok(written) => {
                let bytes = if segment {
                    std::fs::metadata(&written).map_or(0, |meta| meta.len())
                } else {
                    finish_file(&req.output, req.overwrite, &written)?
                };
                let summary = ExportSummary {
                    path: req.output.clone(),
                    bytes,
                    encoder: Some(candidate.kind),
                    options: Some(candidate.options),
                    frames: job.plan.frames,
                    elapsed: started.elapsed(),
                    home_cover: job.cover.take().map(|cover| cover.home_jpeg),
                    loudness: job.stats.loudness.take(),
                };
                job.stats.log(&summary);
                return Ok(summary);
            }
            Err(Attempt::Fallback(detail)) => {
                remove_partial(&partial)?;
                if req.explicit_encoder {
                    return Err(ExportFailure::new(
                        ExportErrorKind::EncoderFailed,
                        format!("{:?} failed: {detail}", candidate.kind),
                    )
                    .into());
                }
                tracing::warn!(
                    ?candidate,
                    %detail,
                    "export encoder failed before the first packet; trying the next one"
                );
                last_failure = format!("{:?}: {detail}", candidate.kind);
            }
            Err(Attempt::Stop(err)) => {
                if let Err(cleanup) = remove_partial(&partial) {
                    tracing::warn!(%cleanup, "cannot delete the partial export file");
                }
                return Err(err);
            }
        }
    }
    let kind = if req.explicit_encoder {
        ExportErrorKind::EncoderFailed
    } else {
        ExportErrorKind::NoEncoder
    };
    Err(ExportFailure::new(kind, last_failure).into())
}

fn open_real(
    candidate: EncoderCandidate,
    settings: &EncoderSettings,
) -> Result<Box<dyn VideoEncoder>, EncoderError> {
    open_encoder(candidate, settings).map(|e| Box::new(e) as Box<dyn VideoEncoder>)
}

/// The snapshot with the export frame rate (export.md §4.1): a clone only when it differs.
fn with_frame_rate(project: &Arc<Project>, plan: &ExportPlan) -> Arc<Project> {
    if project.settings.frame_rate == plan.frame_rate {
        return Arc::clone(project);
    }
    let mut copy = Project::clone(project);
    copy.settings.frame_rate = plan.frame_rate;
    Arc::new(copy)
}

/// Runs the audio-only export of `req` on the calling thread (task 0400): `Preparing` (media
/// check, stale partial file, disk floor, encoder, muxer), `Encoding` (progress: encoder blocks,
/// [`ExportObserver::set_total`] is the block count), `Finalizing` (flush, trailer with the
/// faststart rewrite for M4A, rename). Blocks until it is done, failed or cancelled.
pub fn run_audio_export(
    req: AudioExportRequest,
    obs: &dyn ExportObserver,
) -> Result<ExportSummary, ExportError> {
    let started = Instant::now();
    let _awake = KeepAwake::new();
    obs.stage(ExportStage::Preparing);
    check_media(&req.project, req.plan.start(), req.plan.duration())?;
    let partial = partial_path(&req.output);
    remove_partial(&partial)?;
    let disk = DiskCheck::for_output(&req.output, &free_space);
    disk.check()?;
    let loudness = match encode_audio_file(&req, &partial, obs, &disk) {
        Ok(loudness) => loudness,
        Err(err) => {
            if let Err(cleanup) = remove_partial(&partial) {
                tracing::warn!(%cleanup, "cannot delete the partial export file");
            }
            return Err(err);
        }
    };
    let bytes = finish_file(&req.output, req.overwrite, &partial)?;
    let summary = ExportSummary {
        path: req.output.clone(),
        bytes,
        encoder: None,
        options: None,
        frames: 0,
        elapsed: started.elapsed(),
        home_cover: None,
        loudness: Some(loudness),
    };
    tracing::info!(
        format = ?req.plan.format,
        samples = req.plan.samples,
        elapsed_ms = summary.elapsed.as_millis(),
        bytes,
        "audio export finished"
    );
    Ok(summary)
}

/// Encodes the timeline (or the range) of `req` into `partial`; returns its loudness.
fn encode_audio_file(
    req: &AudioExportRequest,
    partial: &Path,
    obs: &dyn ExportObserver,
    disk: &DiskCheck<'_>,
) -> Result<crate::audio::LoudnessMeasurement, ExportError> {
    let plan = req.plan;
    let bit_rate = i64::from(plan.kbps) * 1000;
    let (codec, container) = match plan.format {
        AudioFormat::Wav => (AudioCodec::PcmS16, AudioContainer::Wav),
        AudioFormat::Mp3 => (AudioCodec::Mp3 { bit_rate }, AudioContainer::Mp3),
        AudioFormat::Aac => (AudioCodec::Aac { bit_rate }, AudioContainer::M4a),
    };
    let mut audio = AudioEncoder::with_codec(
        Arc::clone(&req.project),
        plan.sample_rate,
        plan.start(),
        plan.samples,
        codec,
    )
    .map_err(stream_failure)?;
    let mut muxer =
        Muxer::create_audio(partial, container, audio.context()).map_err(stream_failure)?;

    obs.stage(ExportStage::Encoding);
    let blocks = plan.samples.div_ceil(audio.block_samples() as u64);
    obs.set_total(u32::try_from(blocks).unwrap_or(u32::MAX));
    let mut next_disk_check = Instant::now() + DISK_CHECK_INTERVAL;
    loop {
        if obs.cancelled() {
            return Err(ExportError::Cancelled);
        }
        let more = audio
            .encode_next(&mut |packet| muxer.write_audio(packet))
            .map_err(stream_failure)?;
        if !more {
            break;
        }
        obs.frame_done();
        if Instant::now() >= next_disk_check {
            disk.check()?;
            next_disk_check = Instant::now() + DISK_CHECK_INTERVAL;
        }
    }
    obs.stage(ExportStage::Finalizing);
    if obs.cancelled() {
        return Err(ExportError::Cancelled);
    }
    muxer.finish().map_err(stream_failure)?;
    Ok(audio.loudness())
}

/// Every media file the exported range shows or plays ([`Project::media_in`]) must be there (a file
/// deleted after the dialog checked).
fn check_media(project: &Project, start: Time, duration: Time) -> Result<(), ExportFailure> {
    for media in project.media_in(start, start + duration) {
        let Some(asset) = project.media.iter().find(|a| a.id == media) else {
            return Err(ExportFailure::new(
                ExportErrorKind::Internal,
                format!("clip media {media} is not in the project"),
            ));
        };
        if !Path::new(&asset.path.absolute).is_file() {
            return Err(ExportFailure::media(
                ExportErrorKind::MediaOffline,
                media,
                format!("{} is missing", asset.path.absolute),
            ));
        }
    }
    Ok(())
}

/// Deletes the partial file if it exists.
pub(super) fn remove_partial(partial: &Path) -> Result<(), ExportFailure> {
    match std::fs::remove_file(partial) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(ExportFailure::new(
            ExportErrorKind::WriteFailed,
            format!("cannot delete {}: {err}", partial.display()),
        )),
    }
}

/// Moves the finished partial file `written` to `output` (export.md §5.2) and returns its size
/// in bytes. Without `overwrite`, a target that appeared meanwhile is not replaced: the finished
/// file is kept under the partial name (`WriteFailed` with `kept_path`), as when the rename
/// fails for 2 s.
pub(super) fn finish_file(
    output: &Path,
    overwrite: bool,
    written: &Path,
) -> Result<u64, ExportFailure> {
    let kept = |detail: String| ExportFailure {
        kept_path: Some(written.to_path_buf()),
        ..ExportFailure::new(ExportErrorKind::WriteFailed, detail)
    };
    if !overwrite && output.exists() {
        return Err(kept(format!(
            "{} appeared during the export and may not be replaced",
            output.display()
        )));
    }
    let deadline = Instant::now() + RENAME_RETRY;
    loop {
        match std::fs::rename(written, output) {
            Ok(()) => break,
            Err(err) if Instant::now() < deadline => {
                tracing::debug!(%err, "rename of the finished export failed; retrying");
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(err) => {
                return Err(kept(format!(
                    "cannot rename {} to {}: {err}",
                    written.display(),
                    output.display()
                )));
            }
        }
    }
    Ok(std::fs::metadata(output).map_or(0, |m| m.len()))
}

/// The free-space floor.
pub(super) struct DiskCheck<'a> {
    folder: PathBuf,
    query: &'a FreeSpace,
}

impl<'a> DiskCheck<'a> {
    /// The floor on the volume that holds `output`.
    pub(super) fn for_output(output: &Path, query: &'a FreeSpace) -> Self {
        Self {
            folder: output.parent().map(Path::to_path_buf).unwrap_or_default(),
            query,
        }
    }

    pub(super) fn check(&self) -> Result<(), ExportFailure> {
        match (self.query)(&self.folder) {
            Some(free) if free < DISK_FLOOR => Err(ExportFailure::new(
                ExportErrorKind::DiskFull,
                format!("{free} bytes free on the output volume"),
            )),
            _ => Ok(()),
        }
    }
}

/// How one encoder attempt ended, other than with a finished file.
enum Attempt {
    /// The encoder failed before the first video packet was muxed: try the next one.
    Fallback(String),
    Stop(ExportError),
}

impl From<ExportFailure> for Attempt {
    fn from(failure: ExportFailure) -> Self {
        Self::Stop(failure.into())
    }
}

impl From<ExportError> for Attempt {
    fn from(err: ExportError) -> Self {
        Self::Stop(err)
    }
}

/// A video-encoding step failed: in the encoder, or writing its packets.
enum VideoFault {
    Encoder(String),
    Stream(StreamError),
}

pub(super) fn stream_failure(err: StreamError) -> ExportFailure {
    let kind = match &err {
        StreamError::DiskFull(_) => ExportErrorKind::DiskFull,
        StreamError::WriteFailed(_) => ExportErrorKind::WriteFailed,
        StreamError::Encoder(_) => ExportErrorKind::EncoderFailed,
        StreamError::Internal(_) => ExportErrorKind::Internal,
    };
    ExportFailure::new(kind, err.to_string())
}

pub(super) fn render_failure(err: RenderError) -> ExportFailure {
    match err {
        RenderError::MediaOffline(media) => {
            ExportFailure::media(ExportErrorKind::MediaOffline, media, err.to_string())
        }
        RenderError::Decode(media) => {
            ExportFailure::media(ExportErrorKind::DecodeFailed, media, err.to_string())
        }
        RenderError::MatteMissing(_) => {
            ExportFailure::new(ExportErrorKind::CutoutMissing, err.to_string())
        }
        RenderError::Gpu => ExportFailure::new(ExportErrorKind::Gpu, err.to_string()),
    }
}

fn nv12_failure(err: Nv12Error) -> ExportFailure {
    let kind = match err {
        Nv12Error::Poll(_) | Nv12Error::Map(_) | Nv12Error::Range(_) => ExportErrorKind::Gpu,
        Nv12Error::RingFull | Nv12Error::Frame(_) => ExportErrorKind::Internal,
    };
    ExportFailure::new(kind, err.to_string())
}

/// Time spent per step, for the timing log line (export.md §10). The stages run on three
/// threads at once, so the figures do not add up to the elapsed time: the slowest stage sets the
/// pace, and the `*_wait` figures say who waited for whom.
#[derive(Debug, Default)]
struct Stats {
    /// Render thread: rendering the canvas.
    render: Duration,
    /// Render thread: waiting for the GPU to finish an NV12 readback.
    readback: Duration,
    /// Render thread: copying the read-back planes into an encoder frame.
    copy: Duration,
    /// Render thread: waiting for a free encoder frame (the encoder is behind).
    encoder_wait: Duration,
    /// Encoder thread: encoding video and muxing its packets.
    encode: Duration,
    /// Encoder thread: waiting for the next frame (the render side is behind).
    frame_wait: Duration,
    /// Encoder thread: waiting for audio packets (the audio thread is behind), and muxing them.
    audio_wait: Duration,
    /// Audio thread: mixing and encoding audio.
    audio: Duration,
    throttled: Duration,
    /// Rendering or decoding and encoding the cover, once per export.
    cover: Duration,
    restarts: u32,
    /// The loudness of the attempt's audio, when its audio thread finished.
    loudness: Option<crate::audio::LoudnessMeasurement>,
}

impl Stats {
    /// Adds the figures of the encoder and audio threads of one attempt.
    fn merge(&mut self, other: &Stats) {
        self.render += other.render;
        self.readback += other.readback;
        self.copy += other.copy;
        self.encoder_wait += other.encoder_wait;
        self.encode += other.encode;
        self.frame_wait += other.frame_wait;
        self.audio_wait += other.audio_wait;
        self.audio += other.audio;
        self.throttled += other.throttled;
        self.cover += other.cover;
        self.restarts += other.restarts;
        if other.loudness.is_some() {
            self.loudness = other.loudness;
        }
    }

    fn log(&self, summary: &ExportSummary) {
        let frames = f64::from(summary.frames.max(1));
        let ms = |d: Duration| format!("{:.2}", d.as_secs_f64() * 1000.0 / frames);
        let seconds = summary.elapsed.as_secs_f64();
        tracing::info!(
            frames = summary.frames,
            elapsed_s = format!("{seconds:.2}"),
            fps = format!("{:.1}", f64::from(summary.frames) / seconds.max(1e-6)),
            encoder = ?summary.encoder,
            options = ?summary.options,
            restarts = self.restarts,
            render_ms = ms(self.render),
            readback_wait_ms = ms(self.readback),
            copy_ms = ms(self.copy),
            encoder_wait_ms = ms(self.encoder_wait),
            encode_mux_ms = ms(self.encode),
            frame_wait_ms = ms(self.frame_wait),
            audio_wait_ms = ms(self.audio_wait),
            audio_ms = ms(self.audio),
            throttled_ms = ms(self.throttled),
            cover_ms = self.cover.as_millis(),
            bytes = summary.bytes,
            "export finished"
        );
    }
}

/// Encoder frames shared by the render and the encoder thread (one being filled, one being
/// encoded, the rest queued): the queue rides out short render stalls such as a seek at a cut.
/// 75 MB of NV12 at 4K; 3 frames measured about 2 % slower than 6 (export.md §10.3).
const FRAME_POOL: usize = 6;

/// Audio chunks the audio thread may run ahead of the muxer: about two per 1024-sample block,
/// so about 0.3 s at 48 kHz.
const AUDIO_AHEAD: usize = 32;

/// How often the render thread, waiting for a free encoder frame, checks for cancel.
const CANCEL_POLL: Duration = Duration::from_millis(20);

/// What the render thread sends the encoder thread.
enum Work {
    /// An encoder frame holding file frame `pts`.
    Frame(AVFrame),
    /// Every frame was sent: flush, write the rest of the audio and the trailer.
    Finish,
}

/// The state shared by the attempts of one export.
struct Job<'a> {
    gpu: Arc<GpuContext>,
    project: Arc<Project>,
    plan: ExportPlan,
    kind: OutputKind,
    partial: PathBuf,
    obs: &'a dyn ExportObserver,
    disk: DiskCheck<'a>,
    mux: MuxOptions,
    /// Frames reported through `frame_done` (a restart does not count them again).
    counted: u32,
    stats: Stats,
    cover: Option<Cover>,
}

impl Job<'_> {
    /// Encodes the whole export with `candidate` into the partial file. Returns the finished
    /// partial file.
    ///
    /// Three threads (export.md §4.2): this one renders, reads back and copies each frame into
    /// one of [`FRAME_POOL`] encoder frames; the `export-encoder` thread opens the encoder,
    /// the AAC encoder and the muxer, encodes and muxes video, and after frame `k` muxes the
    /// audio up to its end; the `export-audio` thread mixes and encodes the audio ahead
    /// ([`AudioEncoder::run_ahead`]). Every thread is joined before this returns, so the partial
    /// file is closed when the caller deletes or renames it.
    fn attempt(
        &mut self,
        renderer: &mut OfflineRenderer,
        open: &OpenVideo,
        candidate: EncoderCandidate,
        settings: &EncoderSettings,
    ) -> Result<PathBuf, Attempt> {
        self.obs.stage(ExportStage::Preparing);
        let Job {
            gpu,
            project,
            plan,
            kind,
            partial,
            obs,
            disk,
            mux,
            counted,
            stats,
            cover,
        } = self;
        let encoder = EncoderSide {
            obs: *obs,
            project: Arc::clone(project),
            plan: *plan,
            kind: *kind,
            partial,
            mux: *mux,
            cover: cover.as_ref().map(|cover| cover.jpeg.as_slice()),
            counted,
            stats: Stats::default(),
            priority: thread_priority(),
        };
        let mut render = RenderSide {
            gpu,
            project,
            plan: *plan,
            kind: *kind,
            obs: *obs,
            disk,
            stats,
        };
        std::thread::scope(|s| {
            let (work_tx, work_rx) = crossbeam_channel::bounded(FRAME_POOL);
            let (free_tx, free_rx) = crossbeam_channel::bounded(FRAME_POOL);
            let spawned = std::thread::Builder::new()
                .name("export-encoder".into())
                .spawn_scoped(s, move || {
                    encoder.run(s, open, candidate, settings, &work_rx, &free_tx)
                });
            let thread = match spawned {
                Ok(thread) => thread,
                Err(err) => {
                    return Err(ExportFailure::new(
                        ExportErrorKind::Internal,
                        format!("cannot start the export encoder thread: {err}"),
                    )
                    .into());
                }
            };
            let rendered = render.run(renderer, &work_tx, &free_rx);
            if rendered.is_ok() {
                // A gone encoder thread has its outcome ready.
                let _ = work_tx.send(Work::Finish);
            }
            // Without these the encoder thread stops at its next frame (cancel, failure).
            drop(work_tx);
            drop(free_rx);
            let (outcome, encoder_stats) = thread.join().unwrap_or_else(|_| {
                let failure = ExportFailure::new(
                    ExportErrorKind::Internal,
                    "the export encoder thread panicked",
                );
                (Err(failure.into()), Stats::default())
            });
            render.stats.merge(&encoder_stats);
            match rendered {
                Ok(()) | Err(Halt::EncoderStopped) => outcome,
                Err(Halt::Stop(attempt)) => Err(attempt),
            }
        })
    }
}

/// Why the render thread stopped early.
enum Halt {
    /// The encoder thread is gone: its outcome says why.
    EncoderStopped,
    Stop(Attempt),
}

impl From<ExportFailure> for Halt {
    fn from(failure: ExportFailure) -> Self {
        Self::Stop(failure.into())
    }
}

impl From<ExportError> for Halt {
    fn from(err: ExportError) -> Self {
        Self::Stop(err.into())
    }
}

/// The render thread's part of an attempt (the calling thread).
struct RenderSide<'a, 'j> {
    gpu: &'a Arc<GpuContext>,
    project: &'a Arc<Project>,
    plan: ExportPlan,
    kind: OutputKind,
    obs: &'j dyn ExportObserver,
    disk: &'a DiskCheck<'j>,
    stats: &'a mut Stats,
}

impl RenderSide<'_, '_> {
    /// Renders every frame, reads it back and hands it to the encoder thread through `work`,
    /// in an encoder frame from `free`.
    fn run(
        &mut self,
        renderer: &mut OfflineRenderer,
        work: &Sender<Work>,
        free: &Receiver<AVFrame>,
    ) -> Result<(), Halt> {
        let plan = self.plan;
        let size = (plan.width, plan.height);
        // The encoder thread sends its frames once the encoder and the muxer are open.
        let mut spare = Some(self.free_frame(free)?);

        self.obs.stage(ExportStage::Encoding);
        self.obs.set_total(plan.frames);
        let mut pass = Nv12Pass::new(Arc::clone(self.gpu), size);
        let mut previous_start: Option<Instant> = None;
        let mut next_disk_check = Instant::now() + DISK_CHECK_INTERVAL;
        for n in 0..plan.frames {
            if self.kind == OutputKind::PreviewSegment {
                self.obs.checkpoint();
            }
            if self.obs.cancelled() {
                return Err(ExportError::Cancelled.into());
            }
            self.throttle(previous_start)?;
            previous_start = Some(Instant::now());

            let t = Instant::now();
            let canvas = match renderer.render_frame(
                self.project,
                i64::from(plan.first_frame) + i64::from(n),
                size,
                OutputFormat::GpuCanvas,
            ) {
                Ok(RenderedFrame::Gpu(view)) => view,
                Ok(RenderedFrame::Rgba8(_)) => {
                    return Err(ExportFailure::new(
                        ExportErrorKind::Internal,
                        "the renderer returned CPU pixels",
                    )
                    .into());
                }
                Err(err) => return Err(render_failure(err).into()),
            };
            self.stats.render += t.elapsed();
            if pass.is_full() {
                let t = Instant::now();
                let frame = pass.next_ready(true).map_err(nv12_failure)?;
                self.stats.readback += t.elapsed();
                if let Some(frame) = frame {
                    self.hand_over(frame, work, free, &mut spare)?;
                }
            }
            pass.submit(canvas, u64::from(n)).map_err(nv12_failure)?;
            while let Some(frame) = pass.next_ready(false).map_err(nv12_failure)? {
                self.hand_over(frame, work, free, &mut spare)?;
            }
            if Instant::now() >= next_disk_check {
                self.disk.check()?;
                next_disk_check = Instant::now() + DISK_CHECK_INTERVAL;
            }
        }

        self.obs.stage(ExportStage::Finalizing);
        loop {
            let t = Instant::now();
            let frame = pass.next_ready(true).map_err(nv12_failure)?;
            self.stats.readback += t.elapsed();
            let Some(frame) = frame else { break };
            self.hand_over(frame, work, free, &mut spare)?;
        }
        Ok(())
    }

    /// While the preview plays, waits until [`PLAYBACK_FRAME_INTERVAL`] passed since the
    /// previous frame started.
    fn throttle(&mut self, previous_start: Option<Instant>) -> Result<(), ExportError> {
        let Some(previous) = previous_start else {
            return Ok(());
        };
        let t = Instant::now();
        while self.obs.playback_active() {
            let since = previous.elapsed();
            if since >= PLAYBACK_FRAME_INTERVAL {
                break;
            }
            if self.obs.cancelled() {
                return Err(ExportError::Cancelled);
            }
            std::thread::sleep((PLAYBACK_FRAME_INTERVAL - since).min(Duration::from_millis(10)));
        }
        self.stats.throttled += t.elapsed();
        Ok(())
    }

    /// The next encoder frame the encoder thread is done with; checks for cancel while it waits.
    fn free_frame(&mut self, free: &Receiver<AVFrame>) -> Result<AVFrame, Halt> {
        let t = Instant::now();
        let frame = loop {
            match free.recv_timeout(CANCEL_POLL) {
                Ok(frame) => break frame,
                Err(RecvTimeoutError::Timeout) if self.obs.cancelled() => {
                    return Err(ExportError::Cancelled.into());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(Halt::EncoderStopped),
            }
        };
        self.stats.encoder_wait += t.elapsed();
        Ok(frame)
    }

    /// Copies a read-back frame into a free encoder frame and sends it to the encoder thread.
    fn hand_over(
        &mut self,
        frame: Nv12Frame<'_>,
        work: &Sender<Work>,
        free: &Receiver<AVFrame>,
        spare: &mut Option<AVFrame>,
    ) -> Result<(), Halt> {
        let mut picture = match spare.take() {
            Some(picture) => picture,
            None => self.free_frame(free)?,
        };
        let k = frame.index();
        let t = Instant::now();
        frame.copy_to_avframe(&mut picture).map_err(nv12_failure)?;
        drop(frame);
        self.stats.copy += t.elapsed();
        picture.set_pts(k as i64);
        work.send(Work::Frame(picture))
            .map_err(|_| Halt::EncoderStopped)
    }
}

/// The `export-encoder` thread's part of an attempt.
struct EncoderSide<'a> {
    obs: &'a dyn ExportObserver,
    project: Arc<Project>,
    plan: ExportPlan,
    kind: OutputKind,
    partial: &'a Path,
    mux: MuxOptions,
    cover: Option<&'a [u8]>,
    /// [`Job::counted`].
    counted: &'a mut u32,
    stats: Stats,
    /// The export thread's priority, which the workers take on.
    priority: i32,
}

impl EncoderSide<'_> {
    /// Runs the encoder thread: [`Self::encode`], then joins the audio thread.
    fn run<'scope>(
        mut self,
        s: &'scope std::thread::Scope<'scope, '_>,
        open: &OpenVideo,
        candidate: EncoderCandidate,
        settings: &EncoderSettings,
        work: &Receiver<Work>,
        free: &Sender<AVFrame>,
    ) -> (Result<PathBuf, Attempt>, Stats) {
        set_thread_priority(self.priority);
        // Media Foundation encoders need COM on the thread that opens and drives them.
        let _com = ComGuard::multithreaded();
        let mut audio_thread = None;
        let mut outcome = self.encode(s, open, candidate, settings, work, free, &mut audio_thread);
        // `encode` dropped the audio receiver: a running audio thread stops at its next packet.
        if let Some(thread) = audio_thread {
            match thread.join() {
                Ok((busy, loudness)) => {
                    self.stats.audio += busy;
                    self.stats.loudness = Some(loudness);
                }
                Err(_) if outcome.is_ok() => {
                    outcome = Err(ExportFailure::new(
                        ExportErrorKind::Internal,
                        "the export audio thread panicked",
                    )
                    .into());
                }
                Err(_) => tracing::warn!("the export audio thread panicked"),
            }
        }
        (outcome, self.stats)
    }

    /// Opens the encoders and the muxer, then encodes the frames of `work` until
    /// [`Work::Finish`], and finishes the file. The encoder and the muxer are dropped (the
    /// partial file closed) when this returns.
    #[expect(clippy::too_many_arguments, reason = "the thread's inputs, used once")]
    fn encode<'scope>(
        &mut self,
        s: &'scope std::thread::Scope<'scope, '_>,
        open: &OpenVideo,
        candidate: EncoderCandidate,
        settings: &EncoderSettings,
        work: &Receiver<Work>,
        free: &Sender<AVFrame>,
        audio_thread: &mut Option<AudioThread<'scope>>,
    ) -> Result<PathBuf, Attempt> {
        let mut video =
            open(candidate, settings).map_err(|err| Attempt::Fallback(err.to_string()))?;
        let plan = self.plan;
        let layout = YuvLayout::from_pixel_format(video.pixel_format()).ok_or_else(|| {
            Attempt::Fallback(format!(
                "pixel format {} is not nv12 or yuv420p",
                video.pixel_format()
            ))
        })?;
        let (mut muxer, mut feed) = match self.kind {
            OutputKind::Delivery => {
                let (muxer, feed, thread) = self.with_audio(s, &*video)?;
                *audio_thread = Some(thread);
                (muxer, Some(feed))
            }
            OutputKind::PreviewSegment => {
                let rate = plan.frame_rate;
                let muxer = Muxer::create_video_only(
                    self.partial,
                    video.context(),
                    settings.color,
                    ffi::AVRational {
                        num: i32::try_from(rate.den()).unwrap_or(1),
                        den: i32::try_from(rate.num()).unwrap_or(30),
                    },
                )
                .map_err(stream_failure)?;
                (muxer, None)
            }
        };
        for _ in 0..FRAME_POOL {
            let mut picture =
                alloc_video_frame((plan.width, plan.height), layout).map_err(nv12_failure)?;
            tag_frame(&mut picture);
            free.send(picture).map_err(|_| render_stopped())?;
        }

        let rate = self.project.settings.frame_rate;
        loop {
            let t = Instant::now();
            let next = work.recv();
            self.stats.frame_wait += t.elapsed();
            let picture = match next {
                Ok(Work::Frame(picture)) => picture,
                Ok(Work::Finish) => break,
                Err(_) => return Err(render_stopped()),
            };
            let k = u64::try_from(picture.pts).unwrap_or(0);
            let t = Instant::now();
            encode_step(
                &mut *video,
                &mut muxer,
                self.kind,
                Some(&picture),
                &mut self.stats,
            )?;
            self.stats.encode += t.elapsed();
            // A gone render thread shows at the next `recv`.
            let _ = free.send(picture);

            if let Some(feed) = &mut feed {
                let t = Instant::now();
                let until = Time::from_frames(k as i64 + 1, rate);
                feed.write_until(until, &mut |packet| muxer.write_audio(packet))
                    .map_err(stream_failure)?;
                self.stats.audio_wait += t.elapsed();
            }
            if k >= u64::from(*self.counted) {
                *self.counted += 1;
                self.obs.frame_done();
            }
        }

        let t = Instant::now();
        encode_step(&mut *video, &mut muxer, self.kind, None, &mut self.stats)?;
        self.stats.encode += t.elapsed();
        if let Some(feed) = &mut feed {
            let t = Instant::now();
            feed.write_rest(&mut |packet| muxer.write_audio(packet))
                .map_err(stream_failure)?;
            self.stats.audio_wait += t.elapsed();
        }
        if self.obs.cancelled() {
            return Err(ExportError::Cancelled.into());
        }
        Ok(muxer.finish().map_err(stream_failure)?)
    }

    /// The muxer of a delivery and its audio: opens the AAC encoder and starts the thread that
    /// mixes and encodes ahead.
    fn with_audio<'scope>(
        &self,
        s: &'scope std::thread::Scope<'scope, '_>,
        video: &dyn VideoEncoder,
    ) -> Result<(Muxer, AudioFeed, AudioThread<'scope>), Attempt> {
        let plan = self.plan;
        let audio = AudioEncoder::new(
            Arc::clone(&self.project),
            plan.sample_rate,
            plan.start(),
            plan.samples,
        )
        .map_err(stream_failure)?;
        let muxer = Muxer::create_with(
            self.partial,
            video.context(),
            audio.context(),
            self.mux,
            self.cover,
        )
        .map_err(stream_failure)?;
        let (audio_tx, audio_rx) = crossbeam_channel::bounded(AUDIO_AHEAD);
        let feed = AudioFeed::new(audio_rx, plan.sample_rate, audio.total_samples());
        let priority = self.priority;
        let thread = std::thread::Builder::new()
            .name("export-audio".into())
            .spawn_scoped(s, move || {
                set_thread_priority(priority);
                audio.run_ahead(&audio_tx)
            })
            .map_err(|err| {
                ExportFailure::new(
                    ExportErrorKind::Internal,
                    format!("cannot start the export audio thread: {err}"),
                )
            })?;
        Ok((muxer, feed, thread))
    }
}

/// The `export-audio` thread: its busy time and the loudness it measured.
type AudioThread<'scope> =
    std::thread::ScopedJoinHandle<'scope, (Duration, crate::audio::LoudnessMeasurement)>;

/// The encoder thread's outcome when the render thread stopped without [`Work::Finish`]
/// (cancel or a render failure, whose error is the one reported).
fn render_stopped() -> Attempt {
    ExportFailure::new(
        ExportErrorKind::Internal,
        "the export render thread stopped",
    )
    .into()
}

/// Sends `frame` (or the flush) and muxes every packet the encoder returns. An encoder failure
/// before the first video packet is a fallback; after it, `EncoderFailed`.
fn encode_step(
    video: &mut dyn VideoEncoder,
    muxer: &mut Muxer,
    kind: OutputKind,
    frame: Option<&AVFrame>,
    stats: &mut Stats,
) -> Result<(), Attempt> {
    match encode_video(video, muxer, kind, frame) {
        Ok(()) => Ok(()),
        Err(VideoFault::Stream(err)) => Err(stream_failure(err).into()),
        Err(VideoFault::Encoder(detail)) if muxer.video_packets() == 0 => {
            stats.restarts += 1;
            Err(Attempt::Fallback(detail))
        }
        Err(VideoFault::Encoder(detail)) => Err(ExportFailure::new(
            ExportErrorKind::EncoderFailed,
            format!("{:?}: {detail}", video.candidate().kind),
        )
        .into()),
    }
}

/// Sends `frame` (`None` flushes and drains to the end), writing every packet to `muxer`.
fn encode_video(
    video: &mut dyn VideoEncoder,
    muxer: &mut Muxer,
    kind: OutputKind,
    frame: Option<&AVFrame>,
) -> Result<(), VideoFault> {
    let deadline = Instant::now() + ENCODER_STALL;
    loop {
        match video.send_frame(frame) {
            Ok(()) => break,
            Err(RsmpegError::SendFrameAgainError) if Instant::now() < deadline => {
                if !drain(video, muxer, kind)? {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            Err(err) => return Err(VideoFault::Encoder(format!("send_frame: {err}"))),
        }
    }
    if frame.is_some() {
        drain(video, muxer, kind)?;
        return Ok(());
    }
    // Flush: receive until the encoder says it is done.
    loop {
        match video.receive_packet() {
            Ok(packet) => write_packet(muxer, kind, packet).map_err(VideoFault::Stream)?,
            Err(RsmpegError::EncoderFlushedError) => return Ok(()),
            Err(RsmpegError::EncoderDrainError) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(err) => return Err(VideoFault::Encoder(format!("flush: {err}"))),
        }
    }
}

/// Muxes a video packet. Without B-frames packet `n` of a segment is frame `n`, whatever
/// timestamps the encoder gave it.
fn write_packet(muxer: &mut Muxer, kind: OutputKind, packet: AVPacket) -> Result<(), StreamError> {
    match kind {
        OutputKind::Delivery => muxer.write_video(packet),
        OutputKind::PreviewSegment => {
            let n = i64::try_from(muxer.video_packets()).unwrap_or(i64::MAX);
            muxer.write_video_at(packet, n, 1)
        }
    }
}

/// Muxes every packet that is ready. `true` if there was at least one.
fn drain(
    video: &mut dyn VideoEncoder,
    muxer: &mut Muxer,
    kind: OutputKind,
) -> Result<bool, VideoFault> {
    let mut any = false;
    loop {
        match video.receive_packet() {
            Ok(packet) => {
                write_packet(muxer, kind, packet).map_err(VideoFault::Stream)?;
                any = true;
            }
            Err(RsmpegError::EncoderDrainError | RsmpegError::EncoderFlushedError) => {
                return Ok(any);
            }
            Err(err) => return Err(VideoFault::Encoder(format!("receive_packet: {err}"))),
        }
    }
}

/// The calling thread's scheduling priority (`GetThreadPriority`; 0, normal, elsewhere).
fn thread_priority() -> i32 {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
        // SAFETY: `GetCurrentThread` is a pseudo handle that is always valid for the calling
        // thread and needs no closing.
        unsafe { GetThreadPriority(GetCurrentThread()) }
    }
    #[cfg(not(windows))]
    0
}

/// Gives the calling thread `priority` from [`thread_priority`]; logs a failure.
fn set_thread_priority(priority: i32) {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY,
        };
        // SAFETY: as in `thread_priority`.
        let result = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY(priority)) };
        if let Err(err) = result {
            tracing::debug!(%err, priority, "cannot set the export worker's priority");
        }
    }
    #[cfg(not(windows))]
    let _ = priority;
}

/// Keeps the machine from sleeping while it lives (`SetThreadExecutionState`, export.md §4.7).
/// Thread-bound: dropped on the thread that created it (not `Send`).
pub(super) struct KeepAwake {
    _not_send: std::marker::PhantomData<*const ()>,
}

impl KeepAwake {
    pub(super) fn new() -> Self {
        #[cfg(windows)]
        {
            use windows::Win32::System::Power::{
                ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
            };
            // SAFETY: plain flag call on the current thread; cleared in `drop`.
            if unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) }.0 == 0 {
                tracing::debug!("SetThreadExecutionState failed; the machine may sleep");
            }
        }
        Self {
            _not_send: std::marker::PhantomData,
        }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use windows::Win32::System::Power::{ES_CONTINUOUS, SetThreadExecutionState};
            // SAFETY: clears this thread's requirement set in `new`.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        }
    }
}
