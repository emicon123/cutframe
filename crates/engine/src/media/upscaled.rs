//! The file with the larger picture of a video (F4.05, design `video-upscaling.md` §4.3): which videos can
//! have one, how large it gets, and making it from a stretch of the video.
//!
//! The file keeps the video's Y'CbCr matrix, range and stored orientation and the timestamp of every
//! frame, so the render graph converts it exactly like the video itself.

use std::ops::{ControlFlow, Range};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use app_core::media::{MediaInfo, MediaKind, Rotation, VideoStreamInfo};
use app_core::{MediaAsset, Rational, Time};
use rsmpeg::avutil::AVFrame;
use rsmpeg::ffi;

use super::analysis::{ShownFrame, shown_frames};
use super::error::{MediaError, MediaErrorKind};
use super::frame::{CpuFrameConverter, decodes_to_rgb, has_alpha};
use super::proxy::{ProxyObserver, color_tags, encoder_rate, frames_per_second};
use super::short_gop::ShortGopWriter;
use crate::color::{ColorRange, YuvMatrix};
use crate::export::encoders::{BFrames, ComGuard, EncoderCandidate, EncoderSettings, OptionSet};
use crate::export::mux::{ColorTags, StreamError};
use crate::export::nv12::Nv12Pass;
use crate::export::plan::VideoCodec;
use crate::render::convert::{ConvertPass, SourceTextures};
use crate::render::{AlphaMode, ConvertParams, GpuContext, TransferPath};
use crate::upscale::{SCALE, UpscaleError, UpscaleModel, Upscaler};

/// Longest side of a video that can be made larger, in stored pixels.
pub const MAX_SOURCE_SIDE: u32 = 1920;
/// Frames from keyframe to keyframe: a seek decodes at most this many.
const GOP: u32 = 10;

/// What making a video larger gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpscaleOffer {
    /// Stored size of the result.
    pub size: (u32, u32),
    /// Of the file, per minute of video.
    pub bytes_per_minute: u64,
}

/// What `info` can be made into; `None` for media that cannot be made larger: no video, animated pictures,
/// transparency, RGB, HDR, more than 8 bits, or more than [`MAX_SOURCE_SIDE`] pixels. Pure.
pub fn offer(info: &MediaInfo) -> Option<UpscaleOffer> {
    let video = info.video.as_ref()?;
    let fits = info.duration.is_some_and(|d| d > Time::ZERO)
        && !info.animated
        && video.hdr.is_none()
        && video.bit_depth <= 8
        && video.width > 0
        && video.height > 0
        && video.width.max(video.height) <= MAX_SOURCE_SIDE
        && !decodes_to_rgb(&video.pixel_format)
        && !has_alpha(&video.pixel_format);
    fits.then(|| UpscaleOffer {
        size: (video.width * SCALE, video.height * SCALE),
        bytes_per_minute: u64::from(video_kbps(video)) * 125 * 60,
    })
}

/// 40 Mb/s for 1080p30, times the pixels and the frame rate to the power 0.75, within 10 to 150 Mb/s.
fn video_kbps(video: &VideoStreamInfo) -> u32 {
    let pixels = f64::from(video.width * SCALE) * f64::from(video.height * SCALE);
    let rate = (frames_per_second(video) / 30.0).powf(0.75);
    let kbps = 40_000.0 * pixels / (1920.0 * 1080.0) * rate;
    kbps.round().clamp(10_000.0, 150_000.0) as u32
}

/// Why there is no file. `String`s are English detail for the log.
#[derive(Debug, thiserror::Error)]
pub enum UpscaledError {
    #[error("this media cannot be made larger")]
    NotEligible,
    #[error("cancelled")]
    Cancelled,
    /// The video cannot be read or decoded.
    #[error("the original: {0}")]
    Media(MediaError),
    /// No candidate encoder made the whole file (or there is none).
    #[error("no encoder: {0}")]
    Encoder(String),
    #[error(transparent)]
    Upscale(UpscaleError),
    #[error("the volume is full")]
    DiskFull,
    #[error("writing the file: {0}")]
    Io(String),
}

impl From<MediaError> for UpscaledError {
    fn from(err: MediaError) -> Self {
        match err.kind {
            MediaErrorKind::Cancelled => Self::Cancelled,
            _ => Self::Media(err),
        }
    }
}

impl From<UpscaleError> for UpscaledError {
    fn from(err: UpscaleError) -> Self {
        match err {
            UpscaleError::Cancelled => Self::Cancelled,
            err => Self::Upscale(err),
        }
    }
}

impl From<StreamError> for UpscaledError {
    fn from(err: StreamError) -> Self {
        match err {
            StreamError::DiskFull(_) => Self::DiskFull,
            StreamError::Encoder(detail) => Self::Encoder(detail),
            StreamError::WriteFailed(detail) | StreamError::Internal(detail) => Self::Io(detail),
        }
    }
}

/// A finished file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Upscaled {
    /// The stretch of the video it holds, in media time. The file's time 0 is `start`.
    pub start: Time,
    pub end: Time,
    pub size: (u32, u32),
    pub frames: u32,
}

/// Writes every frame `asset` shows inside `range` twice as large to `path` (an existing file is
/// replaced). After an error the caller deletes what is there.
///
/// `gpu` is the job's own ([`Upscaler::new`]). `encoders` are the session's H.264 candidates, best first;
/// one that fails is replaced by the next, from the start. Blocks for as long as it takes, many times the
/// length of the video: run it on a below-normal job thread.
pub fn make_upscaled(
    gpu: &Arc<GpuContext>,
    model: &UpscaleModel,
    asset: &MediaAsset,
    range: Range<Time>,
    encoders: &[EncoderCandidate],
    path: &Path,
    obs: &dyn ProxyObserver,
) -> Result<Upscaled, UpscaledError> {
    let video = match &asset.info.video {
        Some(video) if asset.kind == MediaKind::Video && offer(&asset.info).is_some() => video,
        _ => return Err(UpscaledError::NotEligible),
    };
    // Media Foundation encoders need COM on this thread.
    let _com = ComGuard::multithreaded();
    let mut picture = Enlarger::new(gpu, model, video)?;
    let mut failure = UpscaledError::Encoder("no H.264 encoder is available".into());
    for candidate in encoders.iter().filter(|c| c.codec == VideoCodec::H264) {
        let candidate = EncoderCandidate {
            options: OptionSet::Safe,
            ..*candidate
        };
        let started = Instant::now();
        picture.upscaler.restart();
        match copy(
            &mut picture,
            asset,
            video,
            range.clone(),
            candidate,
            path,
            obs,
        ) {
            Ok(done) => {
                tracing::info!(
                    media = %asset.id, encoder = ?candidate.kind, frames = done.frames, size = ?done.size,
                    elapsed = ?started.elapsed(), longest = ?picture.upscaler.longest_submission(),
                    "video made larger"
                );
                return Ok(done);
            }
            Err(UpscaledError::Encoder(detail)) => {
                tracing::warn!(
                    media = %asset.id, encoder = ?candidate.kind, detail,
                    "the encoder failed; trying the next one"
                );
                failure = UpscaledError::Encoder(format!("{:?}: {detail}", candidate.kind));
            }
            Err(err) => return Err(err),
        }
    }
    Err(failure)
}

/// The file being written.
struct Output {
    writer: ShortGopWriter,
    picture: AVFrame,
    time_base: Rational,
    /// Media time of the first frame, and the end of the last one.
    start: Time,
    end: Time,
    /// The last timestamp.
    last: Option<i64>,
}

/// One pass over the range with one encoder.
fn copy(
    enlarger: &mut Enlarger,
    asset: &MediaAsset,
    video: &VideoStreamInfo,
    range: Range<Time>,
    candidate: EncoderCandidate,
    path: &Path,
    obs: &dyn ProxyObserver,
) -> Result<Upscaled, UpscaledError> {
    let size = enlarger.size;
    let settings = EncoderSettings {
        width: size.0,
        height: size.1,
        frame_rate: encoder_rate(video),
        video_kbps: video_kbps(video),
        gop: GOP,
        b_frames: BFrames::None,
        color: tags(video),
    };
    let length = (range.end - range.start).as_seconds_f64().max(1e-3);
    let mut output: Option<Output> = None;
    let mut failure = None;
    let mut write = |shown: &ShownFrame<'_>| -> Result<(), UpscaledError> {
        obs.checkpoint();
        if obs.cancel_flag().load(Ordering::Relaxed) {
            return Err(UpscaledError::Cancelled);
        }
        let output = match &mut output {
            Some(output) => output,
            slot => {
                let writer = ShortGopWriter::create(path, candidate, settings, shown.time_base)?;
                slot.insert(Output {
                    picture: writer.picture()?,
                    writer,
                    time_base: Rational::new(
                        i64::from(shown.time_base.num),
                        i64::from(shown.time_base.den),
                    )
                    .map_err(|err| UpscaledError::Io(err.to_string()))?,
                    start: shown.time.max(Time::ZERO),
                    end: shown.until,
                    last: None,
                })
            }
        };
        enlarger.draw(shown.frame, obs, &mut output.picture)?;
        let ticks = (shown.time - output.start)
            .to_ticks(output.time_base)
            .max(0);
        let ticks = output.last.map_or(ticks, |last| ticks.max(last + 1));
        let duration = (shown.until - shown.time).to_ticks(output.time_base).max(1);
        output.last = Some(ticks);
        output.end = shown.until;
        output.writer.write(&mut output.picture, ticks, duration)?;
        let done = (shown.until - range.start).as_seconds_f64() / length;
        obs.progress(done.clamp(0.0, 1.0) as f32);
        Ok(())
    };
    let from = Path::new(&asset.path.absolute);
    shown_frames(
        from,
        asset,
        range.clone(),
        obs.cancel_flag(),
        &mut |shown| {
            Ok(match write(&shown) {
                Ok(()) => ControlFlow::Continue(()),
                Err(err) => {
                    failure = Some(err);
                    ControlFlow::Break(())
                }
            })
        },
    )?;
    if let Some(err) = failure {
        return Err(err);
    }
    let output = output.ok_or_else(|| {
        MediaError::new(
            MediaErrorKind::Damaged,
            "no frames in this part of the video",
        )
    })?;
    Ok(Upscaled {
        start: output.start,
        end: output.end,
        size,
        frames: output.writer.finish()?,
    })
}

/// The video's colour tags, with the matrix its frames are read with when it has none: the usual guess goes
/// by the height, and that is twice the video's.
fn tags(video: &VideoStreamInfo) -> ColorTags {
    let mut tags = color_tags(video);
    if tags.matrix == ffi::AVCOL_SPC_UNSPECIFIED {
        tags.matrix = match matrix(video) {
            YuvMatrix::Bt601 => ffi::AVCOL_SPC_SMPTE170M,
            YuvMatrix::Bt709 => ffi::AVCOL_SPC_BT709,
            YuvMatrix::Bt2020Ncl => ffi::AVCOL_SPC_BT2020_NCL,
        };
    }
    tags
}

fn matrix(video: &VideoStreamInfo) -> YuvMatrix {
    YuvMatrix::from_tag(video.color.matrix.as_deref(), video.height)
}

/// From a decoded frame to an encoder's.
struct Enlarger {
    gpu: Arc<GpuContext>,
    frames: CpuFrameConverter,
    textures: Option<SourceTextures>,
    convert: ConvertPass,
    params: ConvertParams,
    upscaler: Upscaler,
    planes: Nv12Pass,
    size: (u32, u32),
}

impl Enlarger {
    fn new(
        gpu: &Arc<GpuContext>,
        model: &UpscaleModel,
        video: &VideoStreamInfo,
    ) -> Result<Self, UpscaleError> {
        let from = (video.width, video.height);
        let size = (from.0 * SCALE, from.1 * SCALE);
        let range = ColorRange::from_tag(video.color.range.as_deref(), &video.pixel_format, false);
        Ok(Self {
            // First: it takes over the device's errors.
            upscaler: Upscaler::new(gpu.clone(), model, from)?,
            frames: CpuFrameConverter::new(),
            textures: None,
            convert: ConvertPass::new(&gpu.device),
            // As stored, in the video's own primaries: the render graph does the rest.
            params: ConvertParams {
                matrix: Some(matrix(video)),
                range,
                transfer: TransferPath::Sdr,
                rotation: Rotation::None,
                alpha: AlphaMode::Opaque,
                display_size: from,
            },
            planes: Nv12Pass::with_colors(gpu.clone(), size, matrix(video), range),
            size,
            gpu: gpu.clone(),
        })
    }

    fn draw(
        &mut self,
        frame: &AVFrame,
        obs: &dyn ProxyObserver,
        picture: &mut AVFrame,
    ) -> Result<(), UpscaledError> {
        let failed = |err: String| UpscaledError::Upscale(UpscaleError::Gpu(err));
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        let frame = self.frames.convert(frame)?;
        let source = SourceTextures::upload(device, queue, &frame, self.textures.take())
            .map_err(|err| failed(err.to_string()))?;
        let mut encoder = device.create_command_encoder(&Default::default());
        let size = self.params.display_size;
        let target = self.upscaler.input();
        self.convert
            .encode(device, &mut encoder, &source, &self.params, target, size);
        queue.submit([encoder.finish()]);
        self.textures = Some(source);
        self.upscaler.run(obs.cancel_flag())?;
        self.planes
            .submit(self.upscaler.output(), 0)
            .map_err(|err| failed(err.to_string()))?;
        self.planes
            .next_ready(true)
            .and_then(|planes| planes.map_or(Ok(()), |p| p.copy_to_avframe(picture)))
            .map_err(|err| failed(err.to_string()))
    }
}

#[cfg(test)]
mod tests;
