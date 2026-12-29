//! What taking an object out of a video needs from its file (F4.03, design `object-removal.md` §5): the
//! frames as they are stored ([`stored_frames`]), and the *patch*, a small video with the new pixels
//! ([`PatchWriter`]).
//!
//! A patch keeps the video's Y'CbCr matrix, range and stored orientation, so the render graph converts
//! it exactly like the video itself, and its timestamps, so that every frame finds its own patch. It is
//! FFV1 (lossless, every frame a keyframe) in a QuickTime file. 8 bit sources give 8 bit 4:2:0, deeper
//! ones 10 bit 4:2:0, RGB ones planar RGB.

use std::collections::VecDeque;
use std::ops::{ControlFlow, Range};
use std::path::Path;
use std::ptr;
use std::sync::atomic::AtomicBool;

use app_core::media::{MediaAsset, VideoStreamInfo};
use app_core::{Rational, Time};
use rsmpeg::avcodec::{AVCodec, AVCodecContext};
use rsmpeg::avutil::AVFrame;
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

use super::analysis::{AnalysisStats, shown_frames};
use super::error::{MediaError, MediaErrorKind};
use super::frame::{decodes_to_rgb, has_alpha};
use super::proxy::{FrameScaler, color_tags};
use crate::export::mux::{Muxer, StreamError};

/// How the samples of a patch, and of the frames it is made from, are stored: three planes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchFormat {
    Yuv420p8,
    Yuv420p10,
    Rgb8,
    Rgb10,
}

impl PatchFormat {
    /// The format for `video`; `None` for video with transparency, which cannot be patched.
    pub fn of(video: &VideoStreamInfo) -> Option<Self> {
        let deep = video.bit_depth > 8;
        if has_alpha(&video.pixel_format) {
            return None;
        }
        Some(match (decodes_to_rgb(&video.pixel_format), deep) {
            (false, false) => Self::Yuv420p8,
            (false, true) => Self::Yuv420p10,
            (true, false) => Self::Rgb8,
            (true, true) => Self::Rgb10,
        })
    }

    pub fn rgb(self) -> bool {
        matches!(self, Self::Rgb8 | Self::Rgb10)
    }

    /// The largest sample value.
    pub fn max(self) -> u16 {
        if self.deep() { 1023 } else { 255 }
    }

    /// Picture pixels per sample of plane `n` along both axes.
    pub fn step(self, n: usize) -> usize {
        if n == 0 || self.rgb() { 1 } else { 2 }
    }

    fn deep(self) -> bool {
        matches!(self, Self::Yuv420p10 | Self::Rgb10)
    }

    fn pixel_format(self) -> ffi::AVPixelFormat {
        match self {
            Self::Yuv420p8 => ffi::AV_PIX_FMT_YUV420P,
            Self::Yuv420p10 => ffi::AV_PIX_FMT_YUV420P10LE,
            Self::Rgb8 => ffi::AV_PIX_FMT_GBRP,
            Self::Rgb10 => ffi::AV_PIX_FMT_GBRP10LE,
        }
    }

    /// Samples per row and rows of plane `n` of a `width x height` picture.
    pub fn plane_size(self, n: usize, (width, height): (usize, usize)) -> (usize, usize) {
        let step = self.step(n);
        (width.div_ceil(step), height.div_ceil(step))
    }
}

/// One frame of [`stored_frames`].
#[derive(Debug)]
pub struct StoredFrame<'a> {
    /// The media time from which the frame is shown, and that of the next frame.
    pub time: Time,
    pub until: Time,
    /// Of the stream's timestamps, for [`PatchWriter::create`].
    pub time_base: (i32, i32),
    pub size: (usize, usize),
    /// Rows without gaps, `PatchFormat::plane_size` each.
    pub planes: &'a [Vec<u16>; 3],
}

fn damaged(what: impl Into<String>) -> MediaError {
    MediaError::new(MediaErrorKind::Damaged, what)
}

fn alloc(format: PatchFormat, (width, height): (usize, usize)) -> Result<AVFrame, MediaError> {
    let side = |v: usize| i32::try_from(v).map_err(|_| damaged("the picture is too large"));
    let mut frame = AVFrame::new();
    frame.set_format(format.pixel_format());
    frame.set_width(side(width)?);
    frame.set_height(side(height)?);
    frame
        .alloc_buffer()
        .map_err(|err| damaged(err.to_string()))?;
    Ok(frame)
}

/// Every frame `asset`'s video shows inside `range`, once and in order, in full size and stored
/// orientation. The first one's `time` may lie before the range. Stops early when `visit` breaks; fails
/// with `Cancelled` soon after `cancel` is set.
pub fn stored_frames(
    path: &Path,
    asset: &MediaAsset,
    range: Range<Time>,
    cancel: &AtomicBool,
    visit: &mut dyn FnMut(StoredFrame<'_>) -> ControlFlow<()>,
) -> Result<AnalysisStats, MediaError> {
    let unsupported = || MediaError::new(MediaErrorKind::UnsupportedFormat, "cannot be patched");
    let video = asset.info.video.as_ref().ok_or_else(unsupported)?;
    let format = PatchFormat::of(video).ok_or_else(unsupported)?;
    let size = (video.width as usize, video.height as usize);
    let mut scaler: Option<(FrameScaler, AVFrame)> = None;
    let mut planes: [Vec<u16>; 3] = Default::default();
    shown_frames(path, asset, range, cancel, &mut |shown| {
        let frame = shown.frame;
        let same = frame.format == format.pixel_format()
            && (frame.width as usize, frame.height as usize) == size;
        if same {
            read_planes(frame, format, size, &mut planes)?;
        } else {
            let (scaler, picture) = match &mut scaler {
                Some(made) if made.0.fits(frame) => made,
                slot => {
                    let to = (video.width, video.height);
                    let scaler = FrameScaler::new(frame, to, format.pixel_format())?;
                    slot.insert((scaler, alloc(format, size)?))
                }
            };
            scaler.scale(frame, picture)?;
            read_planes(picture, format, size, &mut planes)?;
        }
        Ok(visit(StoredFrame {
            time: shown.time,
            until: shown.until,
            time_base: (shown.time_base.num, shown.time_base.den),
            size,
            planes: &planes,
        }))
    })
}

fn read_planes(
    frame: &AVFrame,
    format: PatchFormat,
    size: (usize, usize),
    planes: &mut [Vec<u16>; 3],
) -> Result<(), MediaError> {
    let wide = if format.deep() { 2 } else { 1 };
    for (n, plane) in planes.iter_mut().enumerate() {
        let (width, height) = format.plane_size(n, size);
        plane.clear();
        plane.reserve_exact(width * height);
        let (data, stride) = (frame.data[n], frame.linesize[n] as isize);
        if data.is_null() || stride.unsigned_abs() < width * wide {
            return Err(damaged("a decoded frame without its planes"));
        }
        for y in 0..height {
            // SAFETY: plane `n` of a decoded or allocated frame of this format and size holds `height`
            // rows of at least `width` samples, `stride` bytes apart (checked for the row length).
            let row = unsafe {
                std::slice::from_raw_parts(data.offset(y as isize * stride), width * wide)
            };
            if wide == 2 {
                let samples = row.as_chunks::<2>().0.iter();
                plane.extend(samples.map(|b| u16::from_le_bytes(*b)));
            } else {
                plane.extend(row.iter().map(|b| u16::from(*b)));
            }
        }
    }
    Ok(())
}

/// Writes a patch file. Without [`Self::finish`] the file is not usable; the caller deletes it.
pub struct PatchWriter {
    encoder: AVCodecContext,
    muxer: Muxer,
    format: PatchFormat,
    tile: (usize, usize),
    time_base: Rational,
    last: Option<i64>,
    /// Duration in ticks of the frames whose packets have not come out yet.
    durations: VecDeque<i64>,
}

impl std::fmt::Debug for PatchWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PatchWriter")
            .field("format", &self.format)
            .field("tile", &self.tile)
            .finish_non_exhaustive()
    }
}

fn encoder_error(err: impl std::fmt::Display) -> StreamError {
    StreamError::Encoder(format!("ffv1: {err}"))
}

impl PatchWriter {
    /// Creates `path` (an existing file is replaced) for tiles of `tile` pixels of `video`, with
    /// timestamps in `time_base` ([`StoredFrame::time_base`]).
    pub fn create(
        path: &Path,
        video: &VideoStreamInfo,
        tile: (usize, usize),
        time_base: (i32, i32),
    ) -> Result<Self, StreamError> {
        let format =
            PatchFormat::of(video).ok_or_else(|| encoder_error("no patches for this format"))?;
        let codec = AVCodec::find_encoder_by_name(c"ffv1")
            .ok_or_else(|| encoder_error("not in this FFmpeg"))?;
        let side = |v: usize| i32::try_from(v).map_err(encoder_error);
        let color = color_tags(video);
        let base = ffi::AVRational {
            num: time_base.0,
            den: time_base.1,
        };
        let mut encoder = AVCodecContext::new(&codec);
        encoder.set_width(side(tile.0)?);
        encoder.set_height(side(tile.1)?);
        encoder.set_pix_fmt(format.pixel_format());
        encoder.set_time_base(base);
        encoder.set_gop_size(1);
        encoder.set_flags(encoder.flags | ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32);
        // SAFETY: a plain field of a codec context that is not open yet. Version 3 has slices, which
        // decode on several threads.
        unsafe { (*encoder.as_mut_ptr()).level = 3 };
        color.apply_to_context(&mut encoder);
        encoder.open(None).map_err(encoder_error)?;
        let muxer = Muxer::create_mov(path, &encoder, color, base)?;
        Ok(Self {
            encoder,
            muxer,
            format,
            tile,
            time_base: Rational::new(i64::from(time_base.0), i64::from(time_base.1))
                .map_err(encoder_error)?,
            last: None,
            durations: VecDeque::new(),
        })
    }

    /// Adds a frame shown from `time` (since the first one) for `duration`. Planes like those of
    /// [`StoredFrame`], of the tile's size.
    pub fn write(
        &mut self,
        time: Time,
        duration: Time,
        planes: &[Vec<u16>; 3],
    ) -> Result<(), StreamError> {
        let mut frame = alloc(self.format, self.tile).map_err(encoder_error)?;
        let wide = if self.format.deep() { 2 } else { 1 };
        for (n, plane) in planes.iter().enumerate() {
            let (width, height) = self.format.plane_size(n, self.tile);
            if plane.len() != width * height {
                return Err(StreamError::Internal("a patch of another size".into()));
            }
            let (data, stride) = (frame.data[n], frame.linesize[n] as usize);
            for (y, row) in plane.chunks_exact(width).enumerate() {
                let mut bytes = Vec::with_capacity(width * wide);
                if wide == 2 {
                    bytes.extend(row.iter().flat_map(|v| v.to_le_bytes()));
                } else {
                    bytes.extend(row.iter().map(|v| *v as u8));
                }
                // SAFETY: the frame was just allocated with this format and size, so row `y` of plane
                // `n` starts at `y * stride` and holds at least `width` samples; nothing else uses it.
                unsafe {
                    ptr::copy_nonoverlapping(bytes.as_ptr(), data.add(y * stride), bytes.len());
                }
            }
        }
        let ticks = time.to_ticks(self.time_base);
        let ticks = self.last.map_or(ticks, |last| ticks.max(last + 1));
        self.last = Some(ticks);
        frame.set_pts(ticks);
        self.durations
            .push_back(duration.to_ticks(self.time_base).max(1));
        self.encoder
            .send_frame(Some(&frame))
            .map_err(encoder_error)?;
        self.drain()
    }

    fn drain(&mut self) -> Result<(), StreamError> {
        loop {
            match self.encoder.receive_packet() {
                Ok(packet) => {
                    let pts = packet.pts;
                    let duration = self.durations.pop_front().unwrap_or(1);
                    self.muxer.write_video_at(packet, pts, duration)?;
                }
                Err(RsmpegError::EncoderDrainError | RsmpegError::EncoderFlushedError) => {
                    return Ok(());
                }
                Err(err) => return Err(encoder_error(err)),
            }
        }
    }

    /// Completes the file.
    pub fn finish(mut self) -> Result<(), StreamError> {
        self.encoder.send_frame(None).map_err(encoder_error)?;
        self.drain()?;
        self.muxer.finish()?;
        Ok(())
    }
}
