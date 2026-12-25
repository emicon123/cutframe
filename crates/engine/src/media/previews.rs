//! Poster, filmstrip and waveform generators for the media panel (design §4, §5).
//!
//! All decode in software in the calling (job worker) thread, open their own FFmpeg contexts and
//! stop soon after `cancel` is set. Pictures come out upright: rotation (display matrix, EXIF,
//! HEIF `irot`) and pixel aspect are applied, HDR sources are tone-mapped.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use app_core::Time;
use app_core::media::{
    FILMSTRIP_FRAME_HEIGHT, FilmstripLayout, MediaAsset, MediaKind, POSTER_LONG_SIDE,
    VideoStreamInfo,
};

use super::cache::FaceCrop;
use super::error::{MediaError, MediaErrorKind};
use super::picture::{RgbImage, encode_jpeg, fit_long_side, frame_to_rgb};
use super::reader::VideoReader;
use super::still::decode_tile_grid;
use super::waveform::{Waveform, waveform};

fn no_product(what: &str) -> MediaError {
    MediaError::new(MediaErrorKind::UnsupportedFormat, what)
}

fn video_of(asset: &MediaAsset) -> Result<&VideoStreamInfo, MediaError> {
    asset
        .info
        .video
        .as_ref()
        .ok_or_else(|| no_product("no video stream"))
}

/// Size before rotation that becomes `upright` after `video`'s rotation.
pub(super) fn stored_size(video: &VideoStreamInfo, upright: (u32, u32)) -> (u32, u32) {
    if video.rotation.swaps_axes() {
        (upright.1, upright.0)
    } else {
        upright
    }
}

/// Media time of the poster frame: `min(1 s, duration / 2)`; 0 for images.
pub fn poster_time(asset: &MediaAsset) -> Time {
    match asset.info.duration {
        Some(duration) if asset.kind == MediaKind::Video => {
            Time::from_seconds(1).min(Time::from_flicks(duration.flicks() / 2))
        }
        _ => Time::ZERO,
    }
}

/// The upright poster picture of a video or image: long side [`POSTER_LONG_SIDE`].
pub fn poster_image(
    path: &Path,
    asset: &MediaAsset,
    cancel: &AtomicBool,
) -> Result<RgbImage, MediaError> {
    if !asset.has_poster() {
        return Err(no_product("audio has no poster"));
    }
    let video = video_of(asset)?;
    let (width, height) = video.display_size();
    let upright = fit_long_side(width, height, POSTER_LONG_SIDE);
    let (w, h) = stored_size(video, upright);
    if asset.kind == MediaKind::Image
        && let Some(grid) = decode_tile_grid(path, cancel)?
    {
        return Ok(grid.resized(w, h)?.rotated(video.rotation));
    }
    let t = poster_time(asset);
    // An animated WebP is decoded by `image-webp`, not FFmpeg (ADR-0012).
    if asset.info.webp_animation() {
        return Ok(super::webp::still_rgb(path, t, cancel)?
            .resized(w, h)?
            .rotated(video.rotation));
    }
    let mut reader = VideoReader::open(path, video.stream_index, asset.info.origin, cancel)?;
    let (frame, _) = if t > Time::ZERO {
        reader.seek_frame_at(t, None)?
    } else {
        reader.frame_at(t, None)?
    };
    Ok(frame_to_rgb(&frame, w, h, video)?.rotated(video.rotation))
}

/// The picture of an image file (or the first frame of a video), upright, its long side at
/// most `max_long_side` (never upscaled). Export covers (task 0650) use it.
pub fn upright_picture(
    path: &Path,
    max_long_side: u32,
    cancel: &AtomicBool,
) -> Result<RgbImage, MediaError> {
    let probed = super::probe::probe_cancellable(path, cancel)?;
    let video = probed
        .info
        .video
        .as_ref()
        .ok_or_else(|| no_product("no picture"))?;
    let (width, height) = video.display_size();
    let upright = if width.max(height) <= max_long_side {
        (width.max(1), height.max(1))
    } else {
        fit_long_side(width, height, max_long_side)
    };
    let (w, h) = stored_size(video, upright);
    if let Some(grid) = decode_tile_grid(path, cancel)? {
        return Ok(grid.resized(w, h)?.rotated(video.rotation));
    }
    if probed.info.webp_animation() {
        return Ok(super::webp::still_rgb(path, Time::ZERO, cancel)?
            .resized(w, h)?
            .rotated(video.rotation));
    }
    let mut reader = VideoReader::open(path, video.stream_index, probed.info.origin, cancel)?;
    let (frame, _) = reader.frame_at(Time::ZERO, None)?;
    Ok(frame_to_rgb(&frame, w, h, video)?.rotated(video.rotation))
}

/// The poster as JPEG.
pub fn poster(path: &Path, asset: &MediaAsset, cancel: &AtomicBool) -> Result<Vec<u8>, MediaError> {
    encode_jpeg(&poster_image(path, asset, cancel)?)
}

/// Side of a [`face_image`], pixels.
pub const FACE_SIZE: u32 = 96;

/// A face as a square [`FACE_SIZE`] picture: its box with some room around it, cut from the
/// upright frame shown at its time (task 0775).
pub fn face_image(
    path: &Path,
    asset: &MediaAsset,
    face: FaceCrop,
    cancel: &AtomicBool,
) -> Result<RgbImage, MediaError> {
    /// The picture's side in units of the face box's longer side.
    const ROOM: f32 = 1.5;
    let (width, height) = video_of(asset)?.display_size();
    let unit = |v: u16| f32::from(v) / 10_000.0;
    let long = width.max(height).max(1);
    let side = (unit(face.width) * width as f32).max(unit(face.height) * height as f32) * ROOM;
    // Large enough that the cut-out needs no enlarging, as far as the source has the pixels.
    let wanted = (FACE_SIZE as f32 * long as f32 / side.max(1.0)).ceil() as u32;
    let long_side = wanted.clamp(320, 1920).min(long);
    let time = Time::from_flicks(face.time.max(0));
    let step = app_core::tracking::ANALYSIS_STEP;
    // The analysis grid point the face was found on.
    let k = (time.flicks() + step.flicks() / 2).div_euclid(step.flicks());
    let range = Time::from_flicks(k * step.flicks())..Time::from_flicks((k + 1) * step.flicks());
    let mut picture = None;
    super::analysis::analysis_frames(
        path,
        asset,
        range,
        step,
        long_side,
        &|_| false,
        cancel,
        &mut |_, frame| {
            picture = Some(frame.clone());
            std::ops::ControlFlow::Break(())
        },
    )?;
    let picture = picture.ok_or_else(|| no_product("no frame at the face"))?;
    let (w, h) = (picture.width as f32, picture.height as f32);
    let side = (side * w / width.max(1) as f32).clamp(1.0, w.min(h));
    let corner =
        |centre: f32, length: f32| (centre * length - side / 2.0).clamp(0.0, length - side);
    let cut = picture.cropped(
        corner(unit(face.x), w) as u32,
        corner(unit(face.y), h) as u32,
        (side as u32).max(1),
        (side as u32).max(1),
    );
    cut.cover(FACE_SIZE, FACE_SIZE)
}

/// [`face_image`] as JPEG.
pub fn face(
    path: &Path,
    asset: &MediaAsset,
    face: FaceCrop,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, MediaError> {
    encode_jpeg(&face_image(path, asset, face, cancel)?)
}

/// The smallest `w x h` with the aspect of `source` that covers `target`.
fn cover_size(source: (u32, u32), target: (u32, u32)) -> (u32, u32) {
    let (sw, sh) = (u64::from(source.0.max(1)), u64::from(source.1.max(1)));
    let (tw, th) = (u64::from(target.0), u64::from(target.1));
    if sw * th >= tw * sh {
        ((sw * th).div_ceil(sh).max(tw) as u32, th as u32)
    } else {
        (tw as u32, (sh * tw).div_ceil(sw).max(th) as u32)
    }
}

/// Tile `tile` of a video's filmstrip: its frames side by side, each `frame_width x 96`, upright
/// and centre-cropped to the frame shape.
pub fn filmstrip_tile_image(
    path: &Path,
    asset: &MediaAsset,
    tile: u32,
    cancel: &AtomicBool,
) -> Result<RgbImage, MediaError> {
    let layout = FilmstripLayout::of(asset).ok_or_else(|| no_product("not a video"))?;
    let frames = layout
        .tile_frames(tile)
        .ok_or_else(|| no_product("tile out of range"))?;
    let video = video_of(asset)?;
    let frame_size = (layout.frame_width, FILMSTRIP_FRAME_HEIGHT);
    let upright = cover_size(video.display_size(), frame_size);
    let (w, h) = stored_size(video, upright);
    let mut canvas = RgbImage::filled(
        layout.frame_width * frames.len() as u32,
        frame_size.1,
        [0; 3],
    );
    let mut reader = if asset.info.webp_animation() {
        None
    } else {
        Some(VideoReader::open(
            path,
            video.stream_index,
            asset.info.origin,
            cancel,
        )?)
    };
    // Long-GOP sources (screen recordings) decode forward instead of seeking for every frame.
    let mut forward = false;
    for (slot, frame_index) in frames.enumerate() {
        let t = layout.frame_time(frame_index);
        let picture = if asset.info.webp_animation() {
            super::webp::still_rgb(path, t, cancel)?.resized(w, h)?
        } else {
            let reader = reader.as_mut().expect("a reader for non-WebP media");
            let (frame, decoded_forward) = if forward {
                reader.frame_at(t, None)?
            } else {
                reader.seek_frame_at(t, Some(Time::from_flicks(layout.interval.flicks() / 2)))?
            };
            forward |= decoded_forward;
            frame_to_rgb(&frame, w, h, video)?.rotated(video.rotation)
        };
        let picture = picture.cropped(
            (picture.width - frame_size.0) / 2,
            (picture.height - frame_size.1) / 2,
            frame_size.0,
            frame_size.1,
        );
        canvas.blit(&picture, i64::from(layout.frame_width) * slot as i64, 0);
    }
    Ok(canvas)
}

/// The filmstrip tile as JPEG.
pub fn filmstrip_tile(
    path: &Path,
    asset: &MediaAsset,
    tile: u32,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, MediaError> {
    encode_jpeg(&filmstrip_tile_image(path, asset, tile, cancel)?)
}

/// The waveform of a video with audio or an audio file.
pub fn asset_waveform(
    path: &Path,
    asset: &MediaAsset,
    cancel: &AtomicBool,
) -> Result<Waveform, MediaError> {
    if !asset.has_waveform() {
        return Err(no_product("no audio"));
    }
    waveform(path, &asset.info, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_size_keeps_the_aspect() {
        assert_eq!(cover_size((1920, 1080), (171, 96)), (171, 97));
        assert_eq!(cover_size((1080, 1920), (54, 96)), (54, 96));
        assert_eq!(cover_size((64, 64), (96, 96)), (96, 96));
        assert_eq!(cover_size((3840, 1080), (171, 96)), (342, 96));
    }

    #[test]
    fn poster_time_is_one_second_or_half_the_duration() {
        let mut asset = app_core::media::samples::video(1);
        assert_eq!(poster_time(&asset), Time::from_seconds(1));
        asset.info.duration = Some(Time::from_seconds(1));
        assert_eq!(
            poster_time(&asset),
            Time::from_flicks(Time::from_seconds(1).flicks() / 2)
        );
        assert_eq!(poster_time(&app_core::media::samples::image(2)), Time::ZERO);
    }
}
