//! Frames for picture analysis (face detection, design `face-tracking.md` §5.2): a media file's
//! pictures on a fixed media-time grid, upright and small, decoded in software in the calling
//! (job) thread with the reader's own decoder, so analysis never competes with playback for the
//! preview's readers. Colour goes through the filmstrip path (HDR tone-mapped).

use std::ops::{ControlFlow, Range};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use app_core::Time;
use app_core::media::{MediaAsset, MediaKind};
use rsmpeg::avutil::AVFrame;

use super::error::{MediaError, MediaErrorKind};
use super::picture::{RgbImage, fit_long_side, frame_to_rgb};
use super::previews::{stored_size, upright_picture};
use super::reader::VideoReader;

/// A gap between two wanted grid points longer than this is crossed by a seek instead of
/// decoding through it.
const SEEK_GAP: Time = Time::from_seconds(2);
/// First step back when a seek lands after its target; doubled on each of
/// [`SEEK_BACK_OFFS`] retries.
const SEEK_BACK_OFF: Time = Time::from_flicks(app_core::FLICKS_PER_SECOND / 2);
const SEEK_BACK_OFFS: u32 = 4;

/// What [`analysis_frames`] did, for the log line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AnalysisStats {
    /// Pictures handed to `visit`.
    pub visited: u32,
    /// Frames the decoder produced (more than `visited` for sources above the grid rate).
    pub decoded: u32,
    pub seeks: u32,
    /// Time spent decoding and converting (not in `visit`).
    pub decode_time: Duration,
}

/// Grid indices `k` with `k * grid` inside `range` (negative times excluded).
pub fn grid_indices(range: &Range<Time>, grid: Time) -> Range<i64> {
    let g = grid.flicks().max(1);
    let start = range.start.flicks().max(0);
    let first = start.div_euclid(g) + i64::from(start.rem_euclid(g) != 0);
    let end = range.end.flicks().max(0);
    let last = (end - 1).div_euclid(g);
    first..(last + 1).max(first)
}

fn cancelled() -> MediaError {
    MediaError::new(MediaErrorKind::Cancelled, "cancelled")
}

/// Decodes `asset`'s pictures upright with the long side `long_side` and calls
/// `visit(grid_index, picture)` once per grid point `k * grid` inside `range` whose index is not
/// `skip`ped (cached). The picture of a grid point is the frame shown at that time
/// (sample-and-hold, like playback), so sources below the grid rate repeat frames. Seeks once,
/// then decodes forward; seeks again only across a skipped stretch longer than 2 s. Images
/// (and animated stills) give one call at index 0. Stops early when `visit` breaks; fails with
/// `Cancelled` soon after `cancel` is set.
#[allow(clippy::too_many_arguments)]
pub fn analysis_frames(
    path: &Path,
    asset: &MediaAsset,
    range: Range<Time>,
    grid: Time,
    long_side: u32,
    skip: &dyn Fn(i64) -> bool,
    cancel: &AtomicBool,
    visit: &mut dyn FnMut(i64, &RgbImage) -> ControlFlow<()>,
) -> Result<AnalysisStats, MediaError> {
    let mut stats = AnalysisStats::default();
    let video = asset
        .info
        .video
        .as_ref()
        .ok_or_else(|| MediaError::new(MediaErrorKind::UnsupportedFormat, "no video stream"))?;
    if asset.kind == MediaKind::Image || asset.info.duration.is_none() {
        if !skip(0) {
            let started = Instant::now();
            let picture = upright_picture(path, long_side, cancel)?;
            stats.decode_time = started.elapsed();
            stats.decoded = 1;
            stats.visited = 1;
            let _ = visit(0, &picture);
        }
        return Ok(stats);
    }
    if grid <= Time::ZERO {
        return Err(MediaError::new(
            MediaErrorKind::UnsupportedFormat,
            "empty grid",
        ));
    }
    let wanted: Vec<i64> = grid_indices(&range, grid).filter(|&k| !skip(k)).collect();
    if wanted.is_empty() {
        return Ok(stats);
    }
    let (width, height) = video.display_size();
    let upright = fit_long_side(width, height, long_side);
    let (w, h) = stored_size(video, upright);
    let mut reader = VideoReader::open(path, video.stream_index, asset.info.origin, cancel)?;
    // `shown`: the latest frame at or before the current target; `ahead`: the first one after.
    let mut shown: Option<(Option<Time>, AVFrame)> = None;
    let mut ahead: Option<(Option<Time>, AVFrame)> = None;
    let mut eof = false;
    let mut previous: Option<Time> = None;
    for k in wanted {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let target = Time::from_flicks(k * grid.flicks());
        let started = Instant::now();
        let mut seeked = false;
        if previous.is_none_or(|p| target - p > SEEK_GAP) {
            reader.seek(target)?;
            stats.seeks += 1;
            shown = None;
            ahead = None;
            eof = false;
            seeked = true;
        }
        previous = Some(target);
        let mut retried = false;
        let mut back_offs = 0;
        loop {
            if ahead.is_none() && !eof {
                ahead = reader.next_frame()?;
                eof = ahead.is_none();
                stats.decoded += u32::from(!eof);
            }
            match &ahead {
                Some((time, _)) if time.is_none_or(|t| t <= target) => {
                    shown = ahead.take();
                    continue;
                }
                _ => {}
            }
            // The seek landed on a keyframe after the target (containers seek by decode time,
            // so with B-frames a keyframe whose display time follows the target can be chosen):
            // seek further back, 0.5 s, 1 s, 2 s, 4 s before the target.
            let late = shown.is_none()
                && ahead
                    .as_ref()
                    .is_some_and(|(time, _)| time.is_some_and(|t| t > target));
            if seeked && late && target > Time::ZERO && back_offs < SEEK_BACK_OFFS {
                let back = Time::from_flicks(SEEK_BACK_OFF.flicks() << back_offs);
                back_offs += 1;
                reader.seek((target - back).max(Time::ZERO))?;
                stats.seeks += 1;
                ahead = None;
                eof = false;
                continue;
            }
            if shown.is_some() || ahead.is_some() || retried || stats.visited > 0 {
                break;
            }
            // An imprecise index left nothing after the seek: read from the start once.
            reader.rewind()?;
            stats.seeks += 1;
            eof = false;
            retried = true;
        }
        // The stream starts after the target: its first frame is the closest.
        let Some((_, frame)) = shown.as_ref().or(ahead.as_ref()) else {
            break;
        };
        let picture = frame_to_rgb(frame, w, h, video)?.rotated(video.rotation);
        stats.decode_time += started.elapsed();
        stats.visited += 1;
        if visit(k, &picture).is_break() {
            break;
        }
    }
    Ok(stats)
}

/// [`analysis_frames`] backwards (design `region-tracking.md` §5.1): visits every grid point of
/// `range` newest first. The range is cut into chunks of about `chunk` (whole grid steps, at least
/// one) from its end; each chunk is decoded forward with [`analysis_frames`], every picture
/// handed to `convert` (e.g. to grey, so a chunk holds small buffers), then the chunk's results
/// are passed to `visit` newest first. Stops early when `visit` breaks; fails with `Cancelled`
/// soon after `cancel` is set. Images give one call at index 0.
#[allow(clippy::too_many_arguments)]
pub fn analysis_frames_backward<T>(
    path: &Path,
    asset: &MediaAsset,
    range: Range<Time>,
    grid: Time,
    long_side: u32,
    chunk: Time,
    cancel: &AtomicBool,
    convert: &mut dyn FnMut(&RgbImage) -> T,
    visit: &mut dyn FnMut(i64, T) -> ControlFlow<()>,
) -> Result<AnalysisStats, MediaError> {
    let mut total = AnalysisStats::default();
    if grid <= Time::ZERO {
        return Err(MediaError::new(
            MediaErrorKind::UnsupportedFormat,
            "empty grid",
        ));
    }
    let indices = grid_indices(&range, grid);
    let per_chunk = (chunk.flicks() / grid.flicks()).max(1);
    let g = grid.flicks();
    let mut end = indices.end;
    while end > indices.start {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let start = (end - per_chunk).max(indices.start);
        // Exactly the grid points start..end: `grid_indices` of this range.
        let part = Time::from_flicks(start * g)..Time::from_flicks((end - 1) * g + 1);
        let mut pictures: Vec<(i64, T)> = Vec::new();
        let stats = analysis_frames(
            path,
            asset,
            part,
            grid,
            long_side,
            &|_| false,
            cancel,
            &mut |k, picture| {
                pictures.push((k, convert(picture)));
                ControlFlow::Continue(())
            },
        )?;
        total.visited += stats.visited;
        total.decoded += stats.decoded;
        total.seeks += stats.seeks;
        total.decode_time += stats.decode_time;
        let still = asset.kind == MediaKind::Image || asset.info.duration.is_none();
        for (k, picture) in pictures.into_iter().rev() {
            if visit(k, picture).is_break() {
                return Ok(total);
            }
        }
        if still {
            break;
        }
        end = start;
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(seconds: i64) -> Time {
        Time::from_seconds(seconds)
    }

    #[test]
    fn grid_indices_cover_the_range_half_open() {
        let grid = Time::from_flicks(app_core::FLICKS_PER_SECOND / 15);
        assert_eq!(grid_indices(&(s(0)..s(1)), grid), 0..15);
        assert_eq!(grid_indices(&(s(1)..s(2)), grid), 15..30);
        let g = grid.flicks();
        assert_eq!(
            grid_indices(
                &(Time::from_flicks(g + 1)..Time::from_flicks(3 * g + 1)),
                grid
            ),
            2..4
        );
        assert_eq!(grid_indices(&(Time::from_flicks(-g)..s(0)), grid), 0..0);
        assert_eq!(grid_indices(&(Time::from_flicks(-g)..Time(1)), grid), 0..1);
    }
}
