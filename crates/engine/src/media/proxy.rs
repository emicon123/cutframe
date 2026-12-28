//! Preview proxies (design `docs/design/performance.md` §4.2): which media get one, and making it.
//!
//! A proxy is an H.264, 8-bit 4:2:0 copy of a video of at most 1920 pixels on its long side, with
//! a keyframe every [`PROXY_GOP`] frames, no B-frames and no audio. It keeps the source's Y'CbCr
//! matrix, range and transfer, its stored orientation and pixel aspect, and the timestamp of every
//! frame, so the preview draws it with the *original's* stream info and only reads other pixels.
//! It is made with the export's encoder candidates and muxer and kept in the
//! [`DerivedStore`](super::derived::DerivedStore). Only the preview reads it
//! (`ReaderPool::for_preview`).

use std::collections::VecDeque;
use std::ffi::{CString, c_int};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use app_core::media::{MediaInfo, MediaKind, VideoStreamInfo};
use app_core::{FrameRate, MediaAsset, Time};
use rsmpeg::avcodec::AVPacket;
use rsmpeg::avutil::AVFrame;
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

use super::derived::{DerivedFile, PartialFile, StoreError};
use super::error::{MediaError, MediaErrorKind};
use super::frame::{decodes_to_rgb, has_alpha, sws_colorimetry, sws_source_format};
use super::input::error_string;
use super::probe::ts_to_time;
use super::reader::VideoReader;
use super::readers::software_decode_threads;
use crate::color::ColorRange;
use crate::export::encoders::{
    BFrames, ComGuard, EncoderCandidate, EncoderSettings, OpenEncoder, OptionSet, open_encoder,
};
use crate::export::mux::{CHROMA_LOCATION, ColorTags, Muxer, StreamError};
use crate::export::nv12::{YuvLayout, alloc_video_frame};
use crate::export::plan::VideoCodec;

/// Longest side of a proxy in pixels.
pub const PROXY_LONG_SIDE: u32 = 1920;
/// Frames from keyframe to keyframe: a seek decodes at most this many.
pub const PROXY_GOP: u32 = 10;

/// How long an encoder may keep saying "try again" without a packet.
const ENCODER_STALL: Duration = Duration::from_secs(10);

/// Whether a media can have a proxy, and whether it gets one without asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Eligibility {
    /// Not a video, or one whose frames are RGB or carry alpha.
    No,
    /// On request.
    Allowed,
    /// Slow to decode or seek: made automatically.
    Heavy,
}

/// Whether a media described by `info` can have a proxy. Pure.
pub fn eligibility(info: &MediaInfo) -> Eligibility {
    let (Some(video), Some(_), false) = (&info.video, info.duration, info.animated) else {
        return Eligibility::No;
    };
    if video.width == 0
        || video.height == 0
        || decodes_to_rgb(&video.pixel_format)
        || has_alpha(&video.pixel_format)
    {
        return Eligibility::No;
    }
    let pixels = u64::from(video.width) * u64::from(video.height);
    let slow_codec = matches!(video.codec.as_str(), "hevc" | "av1" | "vp9");
    if pixels > 1920 * 1088 || (slow_codec && frames_per_second(video) > 60.0) {
        Eligibility::Heavy
    } else {
        Eligibility::Allowed
    }
}

/// The size of a proxy file, for the free-space check and the limits: the bitrate times the
/// duration. 0 when `info` has no video or duration. Pure.
pub fn estimated_bytes(info: &MediaInfo) -> u64 {
    let (Some(video), Some(duration)) = (&info.video, info.duration) else {
        return 0;
    };
    let bytes = f64::from(video_kbps(video)) * 125.0 * duration.as_seconds_f64();
    bytes.ceil().max(0.0) as u64
}

/// 30 when unknown.
fn frames_per_second(video: &VideoStreamInfo) -> f64 {
    video.frame_rate.map_or(30.0, |rate| rate.as_f64())
}

/// The stored size of the proxy: the source's, scaled down to [`PROXY_LONG_SIDE`], even.
fn proxy_size(video: &VideoStreamInfo) -> (u32, u32) {
    let long = u64::from(video.width.max(video.height)).max(1);
    let to = long.min(u64::from(PROXY_LONG_SIDE));
    let side = |value: u32| {
        let even = (u64::from(value) * to + long) / (2 * long) * 2;
        u32::try_from(even).unwrap_or(PROXY_LONG_SIDE).max(2)
    };
    (side(video.width), side(video.height))
}

/// 16 Mb/s for 1080p30, scaled by the pixels and by the frame rate to the power 0.75, within
/// 4 to 60 Mb/s.
fn video_kbps(video: &VideoStreamInfo) -> u32 {
    let (width, height) = proxy_size(video);
    let pixels = f64::from(width) * f64::from(height) / (1920.0 * 1080.0);
    let rate = (frames_per_second(video) / 30.0).powf(0.75);
    (16_000.0 * pixels * rate).round().clamp(4_000.0, 60_000.0) as u32
}

/// The frame rate the encoder plans its bitrate with: the common rate nearest to the source's
/// average (which may be any fraction for variable frame rates). The file's timing does not
/// depend on it.
fn encoder_rate(video: &VideoStreamInfo) -> FrameRate {
    let fps = frames_per_second(video);
    let distance = |rate: u32| (f64::from(rate) / fps.max(0.1)).ln().abs();
    [10, 15, 24, 25, 30, 48, 50, 60, 90, 100, 120, 240]
        .into_iter()
        .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
        .and_then(|rate| FrameRate::new(rate, 1).ok())
        .unwrap_or(FrameRate::FPS_30)
}

/// The source's colour tags. Values that not every encoder can write are left out; nothing reads
/// them back (the preview uses the original's stream info), they only keep the file playable
/// with the right colours in other programs.
pub(super) fn color_tags(video: &VideoStreamInfo) -> ColorTags {
    /// An FFmpeg value by its name; 2 (`UNSPECIFIED` in all three tables) if there is none.
    fn named(
        name: Option<&str>,
        lookup: unsafe extern "C" fn(*const std::ffi::c_char) -> c_int,
    ) -> c_int {
        let Some(name) = name.and_then(|name| CString::new(name).ok()) else {
            return 2;
        };
        // SAFETY: a NUL-terminated name; the function only compares it with static strings.
        let value = unsafe { lookup(name.as_ptr()) };
        if value <= 0 { 2 } else { value }
    }
    let color = &video.color;
    let transfer = match named(color.transfer.as_deref(), ffi::av_color_transfer_from_name)
        as ffi::AVColorTransferCharacteristic
    {
        // The same curve under another number.
        ffi::AVCOL_TRC_SMPTE170M => ffi::AVCOL_TRC_BT709,
        known @ (ffi::AVCOL_TRC_BT709
        | ffi::AVCOL_TRC_BT2020_10
        | ffi::AVCOL_TRC_BT2020_12
        | ffi::AVCOL_TRC_SMPTE2084
        | ffi::AVCOL_TRC_ARIB_STD_B67) => known,
        _ => ffi::AVCOL_TRC_UNSPECIFIED,
    };
    let primaries = match named(
        color.primaries.as_deref(),
        ffi::av_color_primaries_from_name,
    ) as ffi::AVColorPrimaries
    {
        known @ (ffi::AVCOL_PRI_BT709
        | ffi::AVCOL_PRI_BT470BG
        | ffi::AVCOL_PRI_SMPTE170M
        | ffi::AVCOL_PRI_BT2020) => known,
        _ => ffi::AVCOL_PRI_UNSPECIFIED,
    };
    let matrix =
        match named(color.matrix.as_deref(), ffi::av_color_space_from_name) as ffi::AVColorSpace {
            known @ (ffi::AVCOL_SPC_BT709
            | ffi::AVCOL_SPC_BT470BG
            | ffi::AVCOL_SPC_SMPTE170M
            | ffi::AVCOL_SPC_BT2020_NCL) => known,
            _ => ffi::AVCOL_SPC_UNSPECIFIED,
        };
    let range = match ColorRange::from_tag(color.range.as_deref(), &video.pixel_format, false) {
        ColorRange::Full => ffi::AVCOL_RANGE_JPEG,
        ColorRange::Limited => ffi::AVCOL_RANGE_MPEG,
    };
    ColorTags {
        primaries,
        transfer,
        matrix,
        range,
        chroma_location: CHROMA_LOCATION,
    }
}

/// The job that makes a proxy, as [`make_proxy`] sees it.
pub trait ProxyObserver {
    /// Set when the job is cancelled; it also interrupts blocking reads.
    fn cancel_flag(&self) -> &AtomicBool;
    /// The share of the media done, `0.0..=1.0`. Called after every frame; it can go back to 0
    /// when an encoder fails and the next one starts over.
    fn progress(&self, done: f32);
    /// Called before every frame: may block while background work is on hold. Return early when
    /// [`Self::cancel_flag`] is set.
    fn checkpoint(&self) {}
}

/// Why no proxy was made. `String`s are English detail for the log.
#[derive(Debug, thiserror::Error)]
pub enum ProxyError {
    #[error("this media cannot have a proxy")]
    NotEligible,
    #[error("cancelled")]
    Cancelled,
    /// The original cannot be read or decoded.
    #[error("the original: {0}")]
    Media(MediaError),
    /// No candidate encoder made the whole file (or there is none).
    #[error("no encoder: {0}")]
    Encoder(String),
    /// Disk full or another error of the store.
    #[error(transparent)]
    Store(StoreError),
}

impl From<MediaError> for ProxyError {
    fn from(err: MediaError) -> Self {
        match err.kind {
            MediaErrorKind::Cancelled => Self::Cancelled,
            _ => Self::Media(err),
        }
    }
}

impl From<StreamError> for ProxyError {
    fn from(err: StreamError) -> Self {
        match err {
            StreamError::DiskFull(_) => Self::Store(StoreError::DiskFull),
            StreamError::Encoder(detail) => Self::Encoder(detail),
            StreamError::WriteFailed(detail) | StreamError::Internal(detail) => {
                Self::Store(StoreError::Io(std::io::Error::other(detail)))
            }
        }
    }
}

/// Makes the proxy of `asset` in `out` (from `DerivedStore::begin` with the asset's fingerprint
/// hash) and commits it. `encoders` are the session's H.264 candidates, best first
/// (`ProbeReport::candidates`); one that fails is replaced by the next, from the start.
///
/// Blocks for as long as it takes: run it on a below-normal job thread. Call
/// `DerivedStore::make_room` with [`estimated_bytes`] first.
pub fn make_proxy(
    asset: &MediaAsset,
    encoders: &[EncoderCandidate],
    out: PartialFile,
    obs: &dyn ProxyObserver,
) -> Result<DerivedFile, ProxyError> {
    let video = match (&asset.info.video, eligibility(&asset.info)) {
        (Some(video), Eligibility::Allowed | Eligibility::Heavy)
            if asset.kind == MediaKind::Video =>
        {
            video
        }
        _ => return Err(ProxyError::NotEligible),
    };
    // Media Foundation encoders need COM on this thread.
    let _com = ComGuard::multithreaded();
    let mut failure = ProxyError::Encoder("no H.264 encoder is available".into());
    for candidate in encoders.iter().filter(|c| c.codec == VideoCodec::H264) {
        // The fast option set: no multipass, look-ahead or slow presets for a preview copy.
        let candidate = EncoderCandidate {
            options: OptionSet::Safe,
            ..*candidate
        };
        let started = Instant::now();
        match Attempt::run(asset, video, candidate, out.path(), obs) {
            Ok(done) => {
                tracing::info!(
                    media = %asset.id, encoder = ?candidate.kind, frames = done.frames,
                    size = ?done.size, elapsed = ?started.elapsed(), "proxy made"
                );
                return out
                    .commit(done.start, done.size, done.frames)
                    .map_err(ProxyError::Store);
            }
            Err(ProxyError::Encoder(detail)) => {
                tracing::warn!(
                    media = %asset.id, encoder = ?candidate.kind, detail,
                    "proxy encoder failed; trying the next one"
                );
                failure = ProxyError::Encoder(format!("{:?}: {detail}", candidate.kind));
            }
            Err(err) => return Err(err),
        }
    }
    Err(failure)
}

struct Done {
    start: Time,
    size: (u32, u32),
    frames: u32,
}

/// One pass over the source with one encoder.
struct Attempt {
    encoder: OpenEncoder,
    muxer: Muxer,
    /// Timestamp and duration (source ticks, from the first frame) of the frames whose packets
    /// have not come out yet. Without B-frames packet `n` is frame `n`.
    pending: VecDeque<(i64, i64)>,
    packets: i64,
}

impl Attempt {
    fn run(
        asset: &MediaAsset,
        video: &VideoStreamInfo,
        candidate: EncoderCandidate,
        path: &Path,
        obs: &dyn ProxyObserver,
    ) -> Result<Done, ProxyError> {
        let size = proxy_size(video);
        let color = color_tags(video);
        let settings = EncoderSettings {
            width: size.0,
            height: size.1,
            frame_rate: encoder_rate(video),
            video_kbps: video_kbps(video),
            gop: PROXY_GOP,
            b_frames: BFrames::None,
            color,
        };
        let encoder =
            open_encoder(candidate, &settings).map_err(|e| ProxyError::Encoder(e.to_string()))?;
        let layout = YuvLayout::from_pixel_format(encoder.pixel_format)
            .ok_or_else(|| ProxyError::Encoder("unexpected input format".into()))?;
        let mut picture =
            alloc_video_frame(size, layout).map_err(|e| ProxyError::Encoder(e.to_string()))?;
        color.apply_to_frame(&mut picture);

        let mut source = VideoReader::open_with(
            Path::new(&asset.path.absolute),
            video.stream_index,
            asset.info.origin,
            obs.cancel_flag(),
            |stream| super::decode::open_decoder_with_threads(stream, software_decode_threads()),
        )?;
        source.start_at_keyframe();
        let time_base = source.time_base();
        let muxer = Muxer::create_video_only(path, &encoder.context, color, time_base)?;
        let mut this = Self {
            encoder,
            muxer,
            pending: VecDeque::new(),
            packets: 0,
        };

        let duration = asset.info.duration.unwrap_or(Time::ZERO).as_seconds_f64();
        let mut scaler: Option<FrameScaler> = None;
        // First and last timestamp in ticks of the source.
        let mut first: Option<i64> = None;
        let mut last = 0i64;
        let mut frames = 0u32;
        loop {
            obs.checkpoint();
            if obs.cancel_flag().load(Ordering::Relaxed) {
                return Err(ProxyError::Cancelled);
            }
            let Some((_, frame)) = source.next_frame()? else {
                break;
            };
            // As the readers do: a frame without a (later) timestamp follows the previous one.
            let ts = match (frame.best_effort_timestamp, first) {
                (ffi::AV_NOPTS_VALUE, None) => 0,
                (ffi::AV_NOPTS_VALUE, Some(_)) => last + 1,
                (ts, None) => ts,
                (ts, Some(_)) => ts.max(last + 1),
            };
            let start = *first.get_or_insert(ts);
            last = ts;
            let scaler = match &mut scaler {
                Some(scaler) if scaler.fits(&frame) => scaler,
                slot => slot.insert(FrameScaler::new(&frame, size, layout.pixel_format())?),
            };
            // An encoder may still hold the previous picture.
            picture
                .make_writable()
                .map_err(|e| ProxyError::Encoder(e.to_string()))?;
            scaler.scale(&frame, &mut picture)?;
            picture.set_pts(i64::from(frames));
            this.pending.push_back((ts - start, frame.duration.max(1)));
            this.encode(Some(&picture))?;
            frames += 1;
            if duration > 0.0 {
                let done = ts_to_time(ts, time_base).unwrap_or(Time::ZERO) - asset.info.origin;
                obs.progress((done.as_seconds_f64() / duration).clamp(0.0, 1.0) as f32);
            }
        }
        let Some(first) = first else {
            return Err(ProxyError::Media(MediaError::new(
                MediaErrorKind::Damaged,
                "the video stream has no frames",
            )));
        };
        this.encode(None)?;
        if !this.pending.is_empty() {
            return Err(ProxyError::Encoder(format!(
                "{} frames came back without a packet",
                this.pending.len()
            )));
        }
        this.muxer.finish()?;
        let start = ts_to_time(first, time_base).unwrap_or(asset.info.origin) - asset.info.origin;
        Ok(Done {
            start,
            size,
            frames,
        })
    }

    /// Sends `picture` (`None`: the flush, which waits for every packet) and muxes the packets
    /// that are ready.
    fn encode(&mut self, picture: Option<&AVFrame>) -> Result<(), ProxyError> {
        let failed = |what: &str, err: RsmpegError| ProxyError::Encoder(format!("{what}: {err}"));
        let mut deadline = Instant::now() + ENCODER_STALL;
        loop {
            match self.encoder.context.send_frame(picture) {
                Ok(()) => break,
                Err(RsmpegError::SendFrameAgainError) if Instant::now() < deadline => {
                    if !self.drain()?.0 {
                        std::thread::sleep(Duration::from_micros(500));
                    }
                }
                Err(err) => return Err(failed("send_frame", err)),
            }
        }
        loop {
            let (any, flushed) = self.drain()?;
            if flushed || picture.is_some() {
                return Ok(());
            }
            if any {
                deadline = Instant::now() + ENCODER_STALL;
            } else if Instant::now() > deadline {
                return Err(ProxyError::Encoder("the encoder did not finish".into()));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Muxes the packets that are ready: whether there was one, and whether the encoder is
    /// flushed.
    fn drain(&mut self) -> Result<(bool, bool), ProxyError> {
        let mut any = false;
        loop {
            match self.encoder.context.receive_packet() {
                Ok(packet) => self.write(packet)?,
                Err(RsmpegError::EncoderDrainError) => return Ok((any, false)),
                Err(RsmpegError::EncoderFlushedError) => return Ok((any, true)),
                Err(err) => return Err(ProxyError::Encoder(format!("receive_packet: {err}"))),
            }
            any = true;
        }
    }

    fn write(&mut self, packet: AVPacket) -> Result<(), ProxyError> {
        let in_order = packet.pts == self.packets;
        let Some((pts, duration)) = self.pending.pop_front().filter(|_| in_order) else {
            return Err(ProxyError::Encoder(format!(
                "packet {} came back for frame {}",
                self.packets, packet.pts
            )));
        };
        self.packets += 1;
        Ok(self.muxer.write_video_at(packet, pts, duration)?)
    }
}

/// swscale threads: scaling 4K is as much work as decoding it.
fn scale_threads() -> c_int {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    (cores / 4).clamp(1, 4) as c_int
}

/// swscale from one source format and size to a proxy's (or a patch's, [`super::patch`]): the same matrix and range on both
/// sides, an area filter, ordered dither from more than 8 bits (swscale's default), slices on
/// several threads.
pub(super) struct FrameScaler {
    ctx: ptr::NonNull<ffi::SwsContext>,
    source: SourceKey,
}

type SourceKey = (
    ffi::AVPixelFormat,
    c_int,
    c_int,
    ffi::AVColorSpace,
    ffi::AVColorRange,
);

fn source_key(frame: &AVFrame) -> SourceKey {
    (
        frame.format,
        frame.width,
        frame.height,
        frame.colorspace,
        frame.color_range,
    )
}

impl Drop for FrameScaler {
    fn drop(&mut self) {
        // SAFETY: allocated by `sws_alloc_context`, freed once.
        unsafe { ffi::sws_freeContext(self.ctx.as_ptr()) }
    }
}

impl FrameScaler {
    pub(super) fn new(
        frame: &AVFrame,
        (width, height): (u32, u32),
        format: ffi::AVPixelFormat,
    ) -> Result<Self, MediaError> {
        let failed = |what: &str, code: c_int| {
            MediaError::new(
                MediaErrorKind::UnsupportedCodec,
                format!("proxy scaler, {what}: {}", error_string(code)),
            )
        };
        // SAFETY: plain allocation; checked for NULL.
        let ctx = ptr::NonNull::new(unsafe { ffi::sws_alloc_context() })
            .ok_or_else(|| MediaError::new(MediaErrorKind::Damaged, "out of memory"))?;
        let scaler = Self {
            ctx,
            source: source_key(frame),
        };
        let options = [
            (c"srcw", i64::from(frame.width)),
            (c"srch", i64::from(frame.height)),
            (c"src_format", i64::from(sws_source_format(frame.format))),
            (c"dstw", i64::from(width)),
            (c"dsth", i64::from(height)),
            (c"dst_format", i64::from(format)),
            (c"sws_flags", i64::from(ffi::SWS_AREA)),
            (c"threads", i64::from(scale_threads())),
        ];
        for (name, value) in options {
            // SAFETY: a context that is not initialised yet (an `AVClass`-based struct) and a
            // NUL-terminated option name.
            let ret = unsafe { ffi::av_opt_set_int(ctx.as_ptr().cast(), name.as_ptr(), value, 0) };
            if ret < 0 {
                return Err(failed(&name.to_string_lossy(), ret));
            }
        }
        // SAFETY: a context with all sizes and formats set; no filters.
        let ret = unsafe { ffi::sws_init_context(ctx.as_ptr(), ptr::null_mut(), ptr::null_mut()) };
        if ret < 0 {
            return Err(failed("init", ret));
        }
        let (matrix, full) = sws_colorimetry(frame);
        // SAFETY: an initialised context; the coefficient tables are static.
        unsafe {
            let table = ffi::sws_getCoefficients(matrix);
            ffi::sws_setColorspaceDetails(
                ctx.as_ptr(),
                table,
                c_int::from(full),
                table,
                c_int::from(full),
                0,
                1 << 16,
                1 << 16,
            );
        }
        Ok(scaler)
    }

    pub(super) fn fits(&self, frame: &AVFrame) -> bool {
        self.source == source_key(frame)
    }

    pub(super) fn scale(
        &mut self,
        frame: &AVFrame,
        picture: &mut AVFrame,
    ) -> Result<(), MediaError> {
        // SAFETY: both frames are allocated, of the sizes and formats the context was made for;
        // `picture` is writable.
        let ret = unsafe {
            ffi::sws_scale_frame(self.ctx.as_ptr(), picture.as_mut_ptr(), frame.as_ptr())
        };
        if ret < 0 {
            return Err(MediaError::new(
                MediaErrorKind::Damaged,
                format!("proxy scaler: {}", error_string(ret)),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use app_core::Rational;
    use app_core::media::{ColorInfo, Rotation};

    use super::*;

    fn info(codec: &str, size: (u32, u32), fps: u32, pixel_format: &str) -> MediaInfo {
        MediaInfo {
            container: "mov".into(),
            origin: Time::ZERO,
            duration: Some(Time::from_seconds(10)),
            video: Some(VideoStreamInfo {
                stream_index: 0,
                codec: codec.into(),
                width: size.0,
                height: size.1,
                sample_aspect: Rational::ONE,
                rotation: Rotation::None,
                frame_rate: Rational::new(i64::from(fps), 1).ok(),
                pixel_format: pixel_format.into(),
                bit_depth: 8,
                color: ColorInfo::default(),
                hdr: None,
            }),
            audio: Vec::new(),
            animated: false,
        }
    }

    const UHD: (u32, u32) = (3840, 2160);
    const FHD: (u32, u32) = (1920, 1080);

    #[test]
    fn who_gets_a_proxy() {
        use Eligibility::{Allowed, Heavy, No};
        for (codec, size, fps, format, expected) in [
            ("hevc", UHD, 30, "yuv420p10le", Heavy),
            ("h264", UHD, 30, "yuv420p", Heavy),
            ("h264", (1080, 3840), 30, "yuv420p", Heavy),
            ("h264", FHD, 30, "yuv420p", Allowed),
            ("h264", (1920, 1088), 30, "yuv420p", Allowed),
            ("h264", (1920, 1090), 30, "yuv420p", Heavy),
            ("hevc", FHD, 60, "yuv420p", Allowed),
            ("hevc", FHD, 120, "yuv420p", Heavy),
            ("vp9", FHD, 120, "yuv420p", Heavy),
            ("av1", FHD, 120, "yuv420p10le", Heavy),
            ("h264", FHD, 240, "yuv420p", Allowed),
            ("prores", UHD, 30, "yuv422p10le", Heavy),
            ("prores", UHD, 30, "yuva444p12le", No),
            ("vp9", UHD, 30, "yuva420p", No),
            ("qtrle", UHD, 30, "argb", No),
            ("ffv1", UHD, 30, "gbrp", No),
        ] {
            let got = eligibility(&info(codec, size, fps, format));
            assert_eq!(got, expected, "{codec} {size:?} {fps} {format}");
        }
        let animated = MediaInfo {
            animated: true,
            ..info("webp", UHD, 30, "yuv420p")
        };
        assert_eq!(eligibility(&animated), No);
        let image = MediaInfo {
            duration: None,
            ..info("mjpeg", UHD, 30, "yuvj420p")
        };
        assert_eq!(eligibility(&image), No);
        let audio = MediaInfo {
            video: None,
            ..info("aac", UHD, 30, "")
        };
        assert_eq!(eligibility(&audio), No);
    }

    #[test]
    fn sizes_and_bitrates() {
        let video = |size, fps| info("hevc", size, fps, "yuv420p").video.unwrap();
        for (source, proxy) in [
            (UHD, FHD),
            ((2160, 3840), (1080, 1920)),
            ((4032, 3024), (1920, 1440)),
            ((4096, 1716), (1920, 804)),
            (FHD, FHD),
            ((1279, 719), (1280, 720)),
            ((64, 64), (64, 64)),
            ((8000, 2), (1920, 2)),
        ] {
            assert_eq!(proxy_size(&video(source, 30)), proxy, "{source:?}");
        }
        assert_eq!(video_kbps(&video(UHD, 30)), 16_000);
        assert_eq!(video_kbps(&video(UHD, 60)), 26_909);
        assert_eq!(video_kbps(&video(FHD, 240)), 60_000, "at most");
        assert_eq!(video_kbps(&video((64, 64), 30)), 4_000, "at least");
        assert_eq!(
            estimated_bytes(&info("hevc", UHD, 30, "yuv420p")),
            20_000_000,
            "2 MB per second"
        );
        assert_eq!(encoder_rate(&video(UHD, 30)), FrameRate::FPS_30);
        assert_eq!(encoder_rate(&video(UHD, 29)), FrameRate::FPS_30);
        assert_eq!(encoder_rate(&video(UHD, 1000)).num(), 240);
    }

    #[test]
    fn colour_tags_follow_the_source() {
        let mut video = info("hevc", UHD, 30, "yuv420p10le").video.unwrap();
        let untagged = color_tags(&video);
        assert_eq!(untagged.transfer, ffi::AVCOL_TRC_UNSPECIFIED);
        assert_eq!(untagged.range, ffi::AVCOL_RANGE_MPEG);
        let tag = |s: &str| Some(s.to_owned());
        video.color = ColorInfo {
            primaries: tag("bt2020"),
            transfer: tag("arib-std-b67"),
            matrix: tag("bt2020nc"),
            range: tag("pc"),
        };
        let hlg = color_tags(&video);
        assert_eq!(hlg.primaries, ffi::AVCOL_PRI_BT2020);
        assert_eq!(hlg.transfer, ffi::AVCOL_TRC_ARIB_STD_B67);
        assert_eq!(hlg.matrix, ffi::AVCOL_SPC_BT2020_NCL);
        assert_eq!(hlg.range, ffi::AVCOL_RANGE_JPEG);
        video.color.transfer = tag("smpte170m");
        assert_eq!(color_tags(&video).transfer, ffi::AVCOL_TRC_BT709);
    }
}
