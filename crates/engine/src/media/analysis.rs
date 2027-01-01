//! Frames for picture analysis (face detection, design `face-tracking.md` §5.2): a media file's
//! pictures on a fixed media-time grid, upright and small, decoded in software in the calling
//! (job) thread with the reader's own decoder, so analysis never competes with playback for the
//! preview's readers. Colour goes through the filmstrip path (HDR tone-mapped).

use std::ops::{ControlFlow, Range};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use app_core::Time;
use app_core::media::{MediaAsset, MediaKind, VideoStreamInfo};
use rsmpeg::avutil::AVFrame;
use rsmpeg::ffi;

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

/// Reads the frames shown at rising times of one video: seeks once, then decodes forward, and seeks again
/// only over a gap longer than [`SEEK_GAP`].
struct Cursor<'a> {
    reader: VideoReader<'a>,
    /// The latest frame at or before the last target.
    shown: Option<(Option<Time>, AVFrame)>,
    /// The first one after it.
    ahead: Option<(Option<Time>, AVFrame)>,
    eof: bool,
    previous: Option<Time>,
}

impl<'a> Cursor<'a> {
    fn open(
        path: &Path,
        asset: &MediaAsset,
        video: &VideoStreamInfo,
        cancel: &'a AtomicBool,
    ) -> Result<Self, MediaError> {
        Ok(Self {
            reader: VideoReader::open(path, video.stream_index, asset.info.origin, cancel)?,
            shown: None,
            ahead: None,
            eof: false,
            previous: None,
        })
    }

    fn seek(&mut self, to: Time, stats: &mut AnalysisStats) -> Result<(), MediaError> {
        self.reader.seek(to)?;
        stats.seeks += 1;
        self.ahead = None;
        self.eof = false;
        Ok(())
    }

    /// The frame shown at `target` (not before the last one asked for) and its time. After a seek
    /// the first frame at most `early` before `target` is taken. `None` when nothing can be read.
    fn frame_at(
        &mut self,
        target: Time,
        early: Time,
        stats: &mut AnalysisStats,
    ) -> Result<Option<&(Option<Time>, AVFrame)>, MediaError> {
        let seeked = self.previous.is_none_or(|p| target - p > SEEK_GAP);
        if seeked {
            self.seek(target, stats)?;
            self.shown = None;
        }
        self.previous = Some(target);
        let mut retried = false;
        let mut back_offs = 0;
        loop {
            let shown_at = self.shown.as_ref().and_then(|(time, _)| *time);
            if seeked && early > Time::ZERO && shown_at.is_some_and(|t| target - t <= early) {
                break;
            }
            if self.ahead.is_none() && !self.eof {
                self.ahead = self.reader.next_frame()?;
                self.eof = self.ahead.is_none();
                stats.decoded += u32::from(!self.eof);
            }
            match &self.ahead {
                Some((time, _)) if time.is_none_or(|t| t <= target) => {
                    self.shown = self.ahead.take();
                    continue;
                }
                _ => {}
            }
            // The seek landed on a keyframe after the target (containers seek by decode time,
            // so with B-frames a keyframe whose display time follows the target can be chosen):
            // seek further back, 0.5 s, 1 s, 2 s, 4 s before the target.
            let late = self.shown.is_none()
                && self
                    .ahead
                    .as_ref()
                    .is_some_and(|(time, _)| time.is_some_and(|t| t > target));
            if seeked && late && target > Time::ZERO && back_offs < SEEK_BACK_OFFS {
                let back = Time::from_flicks(SEEK_BACK_OFF.flicks() << back_offs);
                back_offs += 1;
                self.seek((target - back).max(Time::ZERO), stats)?;
                continue;
            }
            if self.shown.is_some() || self.ahead.is_some() || retried || stats.visited > 0 {
                break;
            }
            // An imprecise index left nothing after the seek: read from the start once.
            self.reader.rewind()?;
            stats.seeks += 1;
            self.eof = false;
            retried = true;
        }
        // The stream starts after the target: its first frame is the closest.
        Ok(self.shown.as_ref().or(self.ahead.as_ref()))
    }
}

/// The pictures of `asset` at the media times `times` (rising), upright with the long side `long_side`
/// (design `mcp-server.md` §6.6). `visit(index, time, picture)` gets the time from which the picture is shown.
/// After a seek the first frame at most `early` before the time is taken, which keeps a look over a long
/// file fast; zero gives the exact frames. Images (and animated stills) give one call, for index 0. Stops early when
/// `visit` breaks; fails with `Cancelled` soon after `cancel` is set.
pub fn frames_at(
    path: &Path,
    asset: &MediaAsset,
    times: &[Time],
    early: Time,
    long_side: u32,
    cancel: &AtomicBool,
    visit: &mut dyn FnMut(usize, Time, &RgbImage) -> ControlFlow<()>,
) -> Result<AnalysisStats, MediaError> {
    let mut stats = AnalysisStats::default();
    if times.is_empty() {
        return Ok(stats);
    }
    if asset.kind != MediaKind::Video || asset.info.duration.is_none() {
        let picture = upright_picture(path, long_side, cancel)?;
        stats.visited = 1;
        let _ = visit(0, Time::ZERO, &picture);
        return Ok(stats);
    }
    let video = checked_video(asset)?;
    let (width, height) = video.display_size();
    let (w, h) = stored_size(video, fit_long_side(width, height, long_side));
    let mut cursor = Cursor::open(path, asset, video, cancel)?;
    for (index, &target) in times.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let started = Instant::now();
        let Some((time, frame)) = cursor.frame_at(target, early, &mut stats)? else {
            break;
        };
        let time = time.unwrap_or(target).max(Time::ZERO);
        let picture = frame_to_rgb(frame, w, h, video)?.rotated(video.rotation);
        stats.decode_time += started.elapsed();
        stats.visited += 1;
        if visit(index, time, &picture).is_break() {
            break;
        }
    }
    Ok(stats)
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
    let mut cursor = Cursor::open(path, asset, video, cancel)?;
    for k in wanted {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let target = Time::from_flicks(k * grid.flicks());
        let started = Instant::now();
        let Some((_, frame)) = cursor.frame_at(target, Time::ZERO, &mut stats)? else {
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

/// Quick, rough samples of what `asset` shows (design `content-search.md` §4.1): one picture near each
/// `k * interval` for `k` in `points`, upright and squeezed into `size` whatever its shape. The keyframe
/// up to half an interval before a point is taken as it is, so files with frequent keyframes (phones)
/// are hardly decoded. `visit(k, time, picture)` gets the time from which the picture is shown. An
/// image has the one point 0. Stops early when `visit` breaks; fails with `Cancelled` soon after
/// `cancel` is set.
pub fn sampled_frames(
    path: &Path,
    asset: &MediaAsset,
    points: Range<u32>,
    interval: Time,
    size: (u32, u32),
    cancel: &AtomicBool,
    visit: &mut dyn FnMut(u32, Time, &RgbImage) -> ControlFlow<()>,
) -> Result<(), MediaError> {
    if points.is_empty() {
        return Ok(());
    }
    if asset.kind != MediaKind::Video || asset.info.duration.is_none() {
        let picture = upright_picture(path, size.0.max(size.1) * 2, cancel)?;
        let _ = visit(0, Time::ZERO, &picture.resized(size.0, size.1)?);
        return Ok(());
    }
    let video = checked_video(asset)?;
    let (w, h) = stored_size(video, size);
    let approx = Time::from_flicks(interval.flicks() / 2);
    let mut reader = VideoReader::open(path, video.stream_index, asset.info.origin, cancel)?;
    // With few keyframes decoding on is quicker than seeking for every point.
    let mut forward = false;
    for k in points {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let point = Time::from_flicks(interval.flicks() * i64::from(k));
        let (frame, decoded_forward) = if forward {
            reader.frame_at(point, None)?
        } else {
            reader.seek_frame_at(point, Some(approx))?
        };
        forward |= decoded_forward;
        let time = super::probe::ts_to_time(frame.best_effort_timestamp, reader.time_base())
            .map_or(point, |t| (t - asset.info.origin).max(Time::ZERO));
        let picture = frame_to_rgb(&frame, w, h, video)?.rotated(video.rotation);
        if visit(k, time, &picture).is_break() {
            break;
        }
    }
    Ok(())
}

/// One frame of [`source_frames`].
#[derive(Debug)]
pub struct SourceFrame<'a> {
    /// The media time from which the frame is shown.
    pub time: Time,
    /// The time of the next frame.
    pub until: Time,
    pub picture: &'a RgbImage,
}

/// Every frame `asset`'s video shows inside `range`, each once, in order, upright with the long side
/// `long_side` (design `motion-analysis.md` §5.1). Unlike [`analysis_frames`] nothing is repeated
/// or left out, and the times are those of the source, so variable frame rates come out right. The
/// first frame's `time` is `range.start` and the last one's `until` is `range.end`. A frame without a
/// timestamp follows the one before by the nominal frame duration. Stops early when `visit` breaks;
/// fails with `Cancelled` soon after `cancel` is set.
pub fn source_frames(
    path: &Path,
    asset: &MediaAsset,
    range: Range<Time>,
    long_side: u32,
    cancel: &AtomicBool,
    visit: &mut dyn FnMut(SourceFrame<'_>) -> ControlFlow<()>,
) -> Result<AnalysisStats, MediaError> {
    let video = checked_video(asset)?;
    let (width, height) = video.display_size();
    let (w, h) = stored_size(video, fit_long_side(width, height, long_side));
    let started = Instant::now();
    let mut waiting = Duration::ZERO;
    let mut first = true;
    let mut stats = shown_frames(path, asset, range.clone(), cancel, &mut |shown| {
        let picture = frame_to_rgb(shown.frame, w, h, video)?.rotated(video.rotation);
        // The first visited frame stands for everything from the start of the range on.
        let time = if first { range.start } else { shown.time };
        first = false;
        let visiting = Instant::now();
        let flow = visit(SourceFrame {
            time,
            until: shown.until,
            picture: &picture,
        });
        waiting += visiting.elapsed();
        Ok(flow)
    })?;
    stats.decode_time = started.elapsed().saturating_sub(waiting);
    Ok(stats)
}

fn checked_video(asset: &MediaAsset) -> Result<&VideoStreamInfo, MediaError> {
    let video = asset.info.video.as_ref();
    video
        .filter(|_| asset.kind == MediaKind::Video && asset.info.duration.is_some())
        .ok_or_else(|| MediaError::new(MediaErrorKind::UnsupportedFormat, "not a video"))
}

/// One frame of [`shown_frames`].
pub(super) struct ShownFrame<'a> {
    /// The frame's own media time; the first one's may lie before the range.
    pub time: Time,
    /// The time of the next frame, at most the end of the range.
    pub until: Time,
    pub frame: &'a AVFrame,
    /// Of the stream's timestamps.
    pub time_base: ffi::AVRational,
}

/// The decoded frames behind [`source_frames`].
pub(super) fn shown_frames(
    path: &Path,
    asset: &MediaAsset,
    range: Range<Time>,
    cancel: &AtomicBool,
    visit: &mut dyn FnMut(ShownFrame<'_>) -> Result<ControlFlow<()>, MediaError>,
) -> Result<AnalysisStats, MediaError> {
    let mut stats = AnalysisStats::default();
    let video = checked_video(asset)?;
    if range.start >= range.end {
        return Ok(stats);
    }
    let nominal = video
        .frame_rate
        .map(|rate| {
            i64::from(rate.den()) * app_core::FLICKS_PER_SECOND / i64::from(rate.num().max(1))
        })
        .filter(|&d| d > 0)
        .unwrap_or(app_core::FLICKS_PER_SECOND / 30);
    let mut reader = VideoReader::open(path, video.stream_index, asset.info.origin, cancel)?;
    let time_base = reader.time_base();

    // Like `analysis_frames`: a seek can land after its target, so go further back until it does not.
    let mut first = None;
    for attempt in 0..=SEEK_BACK_OFFS {
        let back = match attempt {
            0 => Time::ZERO,
            n => Time::from_flicks(SEEK_BACK_OFF.flicks() << (n - 1)),
        };
        reader.seek((range.start - back).max(Time::ZERO))?;
        stats.seeks += 1;
        first = reader.next_frame()?;
        let late = first
            .as_ref()
            .is_none_or(|(time, _)| time.is_some_and(|t| t > range.start));
        if !late || range.start <= back {
            break;
        }
    }
    if first.is_none() {
        // An imprecise index left nothing after the seek.
        reader.rewind()?;
        stats.seeks += 1;
        first = reader.next_frame()?;
    }
    let mut shown: Option<(Time, AVFrame)> = None;
    let mut next = first;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let ahead = match next.take() {
            Some((time, frame)) => {
                stats.decoded += 1;
                let after = |t: Time| t + Time::from_flicks(nominal);
                let time = time
                    .or_else(|| shown.as_ref().map(|(t, _)| after(*t)))
                    .unwrap_or(range.start);
                // Never back in time: the frame before is then not shown at all.
                let time = shown.as_ref().map_or(time, |(t, _)| time.max(*t));
                Some((time, frame))
            }
            None => None,
        };
        let until = ahead
            .as_ref()
            .map_or(range.end, |(t, _)| (*t).min(range.end));
        if let Some((time, frame)) = &shown
            && until > (*time).max(range.start)
        {
            stats.visited += 1;
            let shown = ShownFrame {
                time: *time,
                until,
                frame,
                time_base,
            };
            if visit(shown)?.is_break() {
                break;
            }
        }
        match ahead {
            Some((time, _)) if time >= range.end && shown.is_some() => break,
            None => break,
            Some(ahead) => shown = Some(ahead),
        }
        next = reader.next_frame()?;
    }
    Ok(stats)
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
