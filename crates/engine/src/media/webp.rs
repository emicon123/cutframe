//! Animated WebP (ADR-0012): FFmpeg 7.1's `webp_pipe` skips the `ANIM`/`ANMF` chunks, so
//! animations are decoded with `image-webp` instead. Still WebP files stay on the FFmpeg path.
//!
//! `image-webp` composites each frame itself (disposal, alpha blending, background colour) and
//! returns the frame's duration in milliseconds. A file without alpha returns RGB; every frame is
//! expanded to packed RGBA8 here, the same layout the convert pass reads for images.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use app_core::media::{ColorInfo, MediaInfo, MediaKind, Rotation, VideoStreamInfo};
use app_core::{FLICKS_PER_SECOND, MediaId, Rational, Time};
use image_webp::WebPDecoder;

use super::error::{MediaError, MediaErrorKind};
use super::frame::{CpuFrame, DecodedVideoFrame, FrameData, PlaneBuf, PlaneLayout, SampleDepth};
use super::picture::RgbImage;
use super::probe::Probed;
use crate::render::frames::{FrameId, FrameRef};

/// The spec allows a zero frame duration; browsers clamp it.
pub(crate) const MIN_FRAME_MS: u64 = 10;
/// Most frames of one animation.
const MAX_FRAMES: u32 = 1024;
/// Largest side of the animation canvas.
const MAX_SIDE: u32 = 4096;
/// Most decoded RGBA of one animation.
const MAX_BYTES: u64 = 128 << 20;
/// Longest one loop.
const MAX_LOOP: Time = Time(600 * FLICKS_PER_SECOND);

/// One decoded frame of an animated WebP.
#[derive(Debug, Clone)]
pub(crate) struct WebpFrame {
    pub start: Time,
    pub frame: FrameRef,
}

/// A decoded animated WebP: every frame with its media time.
#[derive(Debug)]
pub(crate) struct Animation {
    pub size: (u32, u32),
    pub frames: Vec<WebpFrame>,
}

fn damaged(detail: impl Into<String>) -> MediaError {
    MediaError::new(MediaErrorKind::Damaged, detail)
}

/// Whether `path` begins with a RIFF/WebP header: only such files may be decoded here.
fn is_webp(path: &Path) -> bool {
    let mut head = [0u8; 12];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && &head[0..4] == b"RIFF"
        && &head[8..12] == b"WEBP"
}

fn open(path: &Path) -> Result<WebPDecoder<BufReader<File>>, MediaError> {
    let file = File::open(path)
        .map_err(|err| MediaError::new(MediaErrorKind::FileNotFound, err.to_string()))?;
    WebPDecoder::new(BufReader::new(file)).map_err(|err| damaged(format!("webp: {err}")))
}

const fn ms_to_flicks(ms: u64) -> Time {
    Time((ms as i64) * FLICKS_PER_SECOND / 1000)
}

/// Only a `WebP` with an animation canvas is decodable here; anything else (not a WebP, a still
/// WebP, a WebP `image-webp` rejects) falls through to FFmpeg by answering `Ok(None)`.
pub(crate) fn probe_animation(
    path: &Path,
    cancel: &AtomicBool,
) -> Result<Option<Probed>, MediaError> {
    if !is_webp(path) {
        return Ok(None);
    }
    let decoder = open(path)?;
    if !decoder.is_animated() {
        return Ok(None);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(MediaError::new(MediaErrorKind::Cancelled, "cancelled"));
    }
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(damaged("animated WebP has no canvas"));
    }
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(damaged("animated WebP too large"));
    }
    let frames = decoder.num_frames();
    if frames == 0 || frames > MAX_FRAMES {
        return Err(damaged("animated WebP has no frames or too many"));
    }
    let ms = if decoder.loop_duration() == 0 {
        u64::from(frames) * MIN_FRAME_MS
    } else {
        decoder.loop_duration()
    };
    let duration = ms_to_flicks(ms);
    if duration <= Time::ZERO || duration > MAX_LOOP {
        return Err(damaged("animated WebP is too long"));
    }
    let rate = Rational::new(i64::from(frames) * 1000, ms as i64).ok();
    Ok(Some(Probed {
        kind: MediaKind::Video,
        info: MediaInfo {
            container: "webp".to_owned(),
            origin: Time::ZERO,
            duration: Some(duration),
            video: Some(VideoStreamInfo {
                stream_index: 0,
                codec: "webp".to_owned(),
                width,
                height,
                sample_aspect: Rational::ONE,
                rotation: Rotation::None,
                frame_rate: rate,
                pixel_format: "rgba".to_owned(),
                bit_depth: 8,
                color: ColorInfo::default(),
                hdr: None,
            }),
            audio: Vec::new(),
            animated: true,
        },
    }))
}

/// Reads one frame into `rgba` (packed RGBA8, `width * height * 4` bytes) and answers its
/// duration in milliseconds. `scratch` is the decoder's output buffer: RGB when the animation has
/// no alpha.
fn read_frame(
    decoder: &mut WebPDecoder<BufReader<File>>,
    rgba: &mut [u8],
    scratch: &mut Vec<u8>,
) -> Result<u64, MediaError> {
    let size = decoder
        .output_buffer_size()
        .ok_or_else(|| damaged("animated WebP frame is too large"))?;
    scratch.resize(size, 0);
    let ms = decoder
        .read_frame(scratch)
        .map_err(|err| damaged(format!("webp frame: {err}")))?;
    if decoder.has_alpha() {
        rgba.copy_from_slice(scratch);
    } else {
        let (pixels, _) = rgba.as_chunks_mut::<4>();
        let (rgb, _) = scratch.as_chunks::<3>();
        for (out, rgb) in pixels.iter_mut().zip(rgb) {
            *out = [rgb[0], rgb[1], rgb[2], 255];
        }
    }
    Ok(u64::from(ms))
}

/// Decodes a whole animation into frames. Fails with [`MediaErrorKind::Cancelled`] after
/// `cancel` is set, and with `Damaged` beyond the budgets of the module.
pub(crate) fn decode_animation(
    path: &Path,
    media: MediaId,
    source: u64,
    cancel: &AtomicBool,
) -> Result<Animation, MediaError> {
    let mut decoder = open(path)?;
    if !decoder.is_animated() {
        return Err(damaged("the WebP is not animated"));
    }
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(damaged("animated WebP too large"));
    }
    let count = decoder.num_frames();
    if count == 0 || count > MAX_FRAMES {
        return Err(damaged("animated WebP has no frames or too many"));
    }
    let pixels = u64::from(width) * u64::from(height) * 4;
    if pixels.saturating_mul(u64::from(count)) > MAX_BYTES {
        return Err(damaged("animated WebP too large"));
    }
    let mut scratch = Vec::new();
    let mut frames = Vec::with_capacity(count as usize);
    let mut start = Time::ZERO;
    for _ in 0..count {
        if cancel.load(Ordering::Relaxed) {
            return Err(MediaError::new(MediaErrorKind::Cancelled, "cancelled"));
        }
        let mut rgba = vec![0u8; pixels as usize];
        let ms = read_frame(&mut decoder, &mut rgba, &mut scratch)?;
        let duration = ms_to_flicks(ms.max(MIN_FRAME_MS));
        if start + duration > MAX_LOOP {
            return Err(damaged("animated WebP is too long"));
        }
        let cpu = CpuFrame {
            layout: PlaneLayout::Packed,
            depth: SampleDepth::U8,
            visible: (width, height),
            planes: [
                Some(PlaneBuf {
                    stride: width as usize * 4,
                    bytes: rgba,
                }),
                None,
                None,
            ],
        };
        let decoded = Arc::new(DecodedVideoFrame {
            pts: start,
            data: FrameData::Cpu(cpu),
        });
        let id = FrameId {
            media,
            source,
            pts: Some(start),
        };
        frames.push(WebpFrame {
            start,
            frame: FrameRef::new(id, decoded),
        });
        start = start + duration;
    }
    Ok(Animation {
        size: (width, height),
        frames,
    })
}

/// The frame shown at `t` (sample and hold; the last frame after the end of the loop).
pub(crate) fn frame_at(anim: &Animation, t: Time) -> &WebpFrame {
    let started = anim.frames.partition_point(|frame| frame.start <= t);
    anim.frames
        .get(started.saturating_sub(1))
        .unwrap_or(&anim.frames[0])
}

/// One full-size RGB picture of the animation at `t`, alpha dropped (posters and filmstrips).
pub(crate) fn still_rgb(path: &Path, t: Time, cancel: &AtomicBool) -> Result<RgbImage, MediaError> {
    let mut decoder = open(path)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(damaged("WebP has no canvas"));
    }
    let mut scratch = Vec::new();
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    if !decoder.is_animated() {
        // A still WebP has no animation to sample.
        let size = decoder
            .output_buffer_size()
            .ok_or_else(|| damaged("webp image is too large"))?;
        scratch.resize(size, 0);
        decoder
            .read_image(&mut scratch)
            .map_err(|err| damaged(format!("webp: {err}")))?;
        if decoder.has_alpha() {
            rgba = scratch;
        } else {
            let (pixels, _) = rgba.as_chunks_mut::<4>();
            let (rgb, _) = scratch.as_chunks::<3>();
            for (out, rgb) in pixels.iter_mut().zip(rgb) {
                *out = [rgb[0], rgb[1], rgb[2], 255];
            }
        }
        return RgbImage::from_rgba(width, height, &rgba)
            .ok_or_else(|| damaged("webp image size mismatch"));
    }
    let count = decoder.num_frames();
    if count == 0 || count > MAX_FRAMES {
        return Err(damaged("animated WebP has no frames or too many"));
    }
    let mut start = Time::ZERO;
    for index in 0..count {
        if cancel.load(Ordering::Relaxed) {
            return Err(MediaError::new(MediaErrorKind::Cancelled, "cancelled"));
        }
        let ms = read_frame(&mut decoder, &mut rgba, &mut scratch)?;
        let duration = ms_to_flicks(ms.max(MIN_FRAME_MS));
        if t < start + duration || index + 1 == count {
            return RgbImage::from_rgba(width, height, &rgba)
                .ok_or_else(|| damaged("webp image size mismatch"));
        }
        start = start + duration;
    }
    Err(damaged("animated WebP has no frame"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/media")
            .join(name)
    }

    #[test]
    fn decodes_every_frame_at_its_media_time() {
        let path = fixture("animated.webp");
        let cancel = AtomicBool::new(false);
        let animation =
            decode_animation(&path, MediaId::new(), 7, &cancel).expect("decode animation");
        // 3 frames at 5 fps.
        assert_eq!(animation.size, (32, 32));
        assert_eq!(animation.frames.len(), 3);
        let starts: Vec<Time> = animation.frames.iter().map(|f| f.start).collect();
        assert_eq!(
            starts,
            vec![
                Time::ZERO,
                Time(FLICKS_PER_SECOND / 5),
                Time(FLICKS_PER_SECOND * 2 / 5)
            ]
        );
        // The frames are different pictures, in the order the decoder produced them.
        let bytes = |index: usize| {
            animation.frames[index]
                .frame
                .cpu()
                .expect("a CPU frame")
                .planes[0]
                .as_ref()
                .expect("plane 0")
                .bytes
                .clone()
        };
        assert_ne!(bytes(0), bytes(1));
        assert_ne!(bytes(1), bytes(2));
        assert_eq!(bytes(0).len(), 32 * 32 * 4);
    }

    #[test]
    fn samples_and_holds_frames() {
        let path = fixture("animated.webp");
        let cancel = AtomicBool::new(false);
        let animation =
            decode_animation(&path, MediaId::new(), 7, &cancel).expect("decode animation");
        let fifth = FLICKS_PER_SECOND / 5;
        assert_eq!(frame_at(&animation, Time::ZERO).start, Time::ZERO);
        assert_eq!(frame_at(&animation, Time(fifth - 1)).start, Time::ZERO);
        assert_eq!(frame_at(&animation, Time(fifth)).start, Time(fifth));
        // After the end of the loop the last frame stays.
        assert_eq!(
            frame_at(&animation, Time(fifth * 10)).start,
            Time(fifth * 2)
        );
    }

    #[test]
    fn a_still_webp_is_left_to_ffmpeg() {
        let cancel = AtomicBool::new(false);
        assert!(
            probe_animation(&fixture("image.webp"), &cancel)
                .expect("probe")
                .is_none()
        );
        // Not a WebP at all.
        assert!(
            probe_animation(&fixture("image.png"), &cancel)
                .expect("probe")
                .is_none()
        );
    }

    #[test]
    fn still_rgb_drops_alpha() {
        let path = fixture("animated.webp");
        let cancel = AtomicBool::new(false);
        let image = still_rgb(&path, Time::ZERO, &cancel).expect("picture");
        assert_eq!((image.width, image.height), (32, 32));
        assert_eq!(image.data.len(), 32 * 32 * 3);
    }

    #[test]
    fn a_cancelled_decode_stops() {
        let path = fixture("animated.webp");
        let cancel = AtomicBool::new(true);
        let err = decode_animation(&path, MediaId::new(), 7, &cancel).expect_err("cancelled");
        assert_eq!(err.kind, MediaErrorKind::Cancelled);
    }
}
