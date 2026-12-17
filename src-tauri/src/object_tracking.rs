//! Object tracking in the shell (task 0766, ADR-0013 amendment 2026-12-16, design
//! `region-tracking.md` §4.2, §5): follows a box the user drew on one frame of a video clip
//! through the clip's used source range, both ways, and stores the result as one undoable
//! `AddTrackedRegion` (history `trackObject`).
//!
//! - **One run at a time:** [`TrackingSlot`] holds the running job (`busy`); quit cancels it
//!   without asking.
//! - **The job** (a dedicated below-normal `object-tracking` thread, stage `trackingObject`)
//!   decodes the range on the tracking grid (one source frame, or every n-th so a timeline second
//!   has about 30 steps) at long side [`LONG_SIDE`] through [`engine::media::analysis`]: forward
//!   from the start frame with `analysis_frames`, backward with `analysis_frames_backward`. Each
//!   direction runs its own [`vision::RegionTracker`] and stops when it is lost. The runs are
//!   merged by [`vision::finish_region_track`] and stored once no gesture is open. A project
//!   replaced meanwhile ends `cancelled`. Success (also "nothing stored") emits
//!   `object-tracking-report`, then `job-finished`. No cache: the result depends on the box.

use std::ops::{ControlFlow, Range};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use app_core::command::{AddTrackedRegion, CommandError};
use app_core::media::MediaKind;
use app_core::tracking::{RegionTrack, TrackedRegion, TrackedRegionId, TrackedRegionKind};
use app_core::{ClipId, ClipSource, FLICKS_PER_SECOND, MediaAsset, Project, Time, Vec2};
use engine::media::analysis::{analysis_frames, analysis_frames_backward, grid_indices};
use engine::media::picture::RgbImage;
use engine::media::{MediaError, MediaErrorKind};
use vision::{GreyImage, Region, RegionTracker, RegionTrackerOptions, StartError, Step};

use crate::ipc::IpcError;
use crate::ipc::events::ObjectTrackingReport;
use crate::ipc::types::{JobId, JobStage, TrackingFailure};
use crate::jobs::{JobContext, JobManager, ThreadPriority, edit_when_idle};

/// Long side of the tracked pictures (design §5.1).
pub const LONG_SIDE: u32 = 960;
/// The longest source range one run tracks.
pub const MAX_RANGE: Time = Time::from_seconds(60 * 60);
/// Smallest box side, as a fraction of the picture.
pub const MIN_BOX_SIDE: f32 = 0.02;
/// Length of one backward decoding chunk (design §5.1).
const BACKWARD_CHUNK: Time = Time::from_seconds(2);
/// Grid steps per timeline second the grid aims at.
const STEPS_PER_SECOND: i64 = 30;
/// Fewer frames found than this besides the start frame is `lostAtStart` (design §5.3).
const MIN_FOUND: usize = 3;

/// The running tracking job, if any.
#[derive(Debug, Default)]
pub struct TrackingSlot {
    running: Mutex<Option<JobId>>,
}

impl TrackingSlot {
    pub fn running(&self) -> Option<JobId> {
        *self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks the running tracking job to stop (quit).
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

/// A tracking request, checked by [`start`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Request {
    pub clip: ClipId,
    /// Timeline time of the frame the box was drawn on.
    pub at: Time,
    /// The box in the clip's upright source picture (0..1).
    pub center: Vec2,
    pub size: Vec2,
}

/// What one run tracks.
#[derive(Debug, Clone)]
struct Target {
    asset: MediaAsset,
    /// Media-time range decoded, on the grid.
    range: Range<Time>,
    grid: Time,
    /// Grid index of the start frame.
    start: i64,
    options: RegionTrackerOptions,
}

/// The tracking grid of `asset` played at `percent` (design §5.1): `n x d`, `d` the exact
/// source frame duration (1/30 s when unknown or not a whole number of flicks), `n` the most
/// source frames one 1/30 s of timeline covers, at least 1.
fn grid(asset: &MediaAsset, percent: u16) -> Time {
    let fallback = FLICKS_PER_SECOND / STEPS_PER_SECOND;
    let d = asset
        .info
        .video
        .as_ref()
        .and_then(|v| v.frame_rate)
        .and_then(|rate| {
            let (num, den) = (i64::from(rate.num()), i64::from(rate.den()));
            (num > 0 && (FLICKS_PER_SECOND * den) % num == 0).then(|| FLICKS_PER_SECOND * den / num)
        })
        .filter(|d| *d > 0)
        .unwrap_or(fallback);
    // Source flicks one grid step of the timeline covers: 1/30 s x percent / 100.
    let per_step = FLICKS_PER_SECOND * i64::from(percent) / (STEPS_PER_SECOND * 100);
    let n = (per_step / d).max(1);
    Time::from_flicks(n * d)
}

/// The checks of `start_object_tracking` that need no job; the tracking target.
fn check(project: &Project, request: &Request) -> Result<Target, IpcError> {
    let invalid = |what: &str| IpcError::InvalidEdit(what.into());
    let Request { center, size, .. } = *request;
    let values = [center.x, center.y, size.x, size.y];
    if !values.iter().all(|v| v.is_finite()) {
        return Err(invalid("the box is not finite"));
    }
    let inside = |c: f32, s: f32| {
        (MIN_BOX_SIDE..=1.0).contains(&s) && c - s / 2.0 >= -1e-4 && c + s / 2.0 <= 1.0 + 1e-4
    };
    if !(inside(center.x, size.x) && inside(center.y, size.y)) {
        return Err(invalid(
            "the box is outside the picture or smaller than 2 % per side",
        ));
    }
    let (track, clip) = project
        .clip(request.clip)
        .ok_or_else(|| invalid("unknown clip"))?;
    let ClipSource::Media {
        media,
        speed,
        loop_len: None,
        ..
    } = clip.source
    else {
        return Err(invalid("not a video media clip"));
    };
    let asset = project
        .media_asset(media)
        .filter(|a| clip.visual.is_some() && a.kind == MediaKind::Video && a.info.video.is_some())
        .ok_or_else(|| invalid("not a video media clip"))?;
    let frame = project.settings.frame_rate.frame_duration();
    let sample = clip
        .frame_sample_time(request.at, frame)
        .ok_or_else(|| invalid("`at` is outside the clip"))?;
    if project.tracks[track].locked {
        return Err(IpcError::TrackLocked("the clip's track is locked".into()));
    }
    if !Path::new(&asset.path.absolute).is_file() {
        return Err(IpcError::Unavailable("the media file is offline".into()));
    }
    let grid = grid(asset, speed.percent());
    let g = grid.flicks();
    let end = clip.source_end().unwrap_or(clip.source_in());
    // One grid step more at both ends (as faces), on the grid.
    let first = (clip.source_in().flicks() - g).max(0).div_euclid(g);
    let last = (end.flicks() + g).div_euclid(g);
    let range = Time::from_flicks(first * g)..Time::from_flicks(last * g);
    if range.end - range.start > MAX_RANGE {
        return Err(IpcError::Unavailable(
            "the clip's source range is longer than 60 minutes".into(),
        ));
    }
    let start = sample.flicks().div_euclid(g).clamp(first, last - 1);
    // Bridge about half a timeline second of misses, never fewer than 3 steps.
    let options = RegionTrackerOptions {
        max_misses: 15,
        // 2 % of the short side of a 960 x 540 picture is 10.8 pixels.
        min_side_px: 10,
        ..RegionTrackerOptions::default()
    };
    Ok(Target {
        asset: asset.clone(),
        range,
        grid,
        start,
        options,
    })
}

/// Starts tracking `request` in `project` (the snapshot taken by the command). Errors
/// (immediate): `busy`, `invalidEdit`, `trackLocked`, `unavailable`.
pub fn start(
    jobs: &JobManager,
    slot: Arc<TrackingSlot>,
    project: Arc<Project>,
    request: Request,
) -> Result<JobId, IpcError> {
    // Held while the job is registered, so the job cannot clear the slot before it is set.
    let mut running = slot.running.lock().unwrap_or_else(PoisonError::into_inner);
    if running.is_some() {
        return Err(IpcError::Busy("an object is being tracked".into()));
    }
    let target = check(&project, &request)?;
    let job_slot = Arc::clone(&slot);
    let id = jobs.start_dedicated(
        JobStage::TrackingObject,
        "object-tracking",
        ThreadPriority::BelowNormal,
        move |ctx| {
            let id = ctx.id();
            let result = run(&ctx, &project, &request, &target);
            job_slot.clear(id);
            ctx.finish(result);
        },
    );
    *running = Some(id);
    drop(running);
    tracing::info!(job = %id.0, clip = %request.clip.0, "object tracking started");
    Ok(id)
}

fn media_error(err: MediaError) -> IpcError {
    match err.kind {
        MediaErrorKind::Cancelled => IpcError::Cancelled("object tracking cancelled".into()),
        MediaErrorKind::FileNotFound => IpcError::Unavailable(format!("media offline: {err}")),
        MediaErrorKind::AccessDenied => IpcError::Io(err.to_string()),
        _ => IpcError::Unavailable(err.to_string()),
    }
}

fn grey(picture: &RgbImage) -> Option<GreyImage> {
    GreyImage::from_rgb(&picture.data, picture.width, picture.height).ok()
}

/// One direction of a run: found boxes, whether it was lost before its end, frames visited.
#[derive(Debug, Default)]
struct Run {
    found: Vec<(Time, Region)>,
    lost: bool,
    misses: usize,
}

impl Run {
    /// Feeds frame `k` to `tracker`; `Break` when the direction is over.
    fn step(
        &mut self,
        tracker: &mut RegionTracker,
        k: i64,
        grid: Time,
        frame: Option<&GreyImage>,
    ) -> ControlFlow<()> {
        let step = frame.map_or(Step::Lost, |f| tracker.step(f));
        match step {
            Step::Found { region, .. } => {
                self.found
                    .push((Time::from_flicks(k * grid.flicks()), region));
                ControlFlow::Continue(())
            }
            Step::Missed => {
                self.misses += 1;
                ControlFlow::Continue(())
            }
            Step::Lost => {
                self.lost = true;
                ControlFlow::Break(())
            }
        }
    }
}

/// How a run ended before anything is stored.
enum Outcome {
    Track { track: RegionTrack, partial: bool },
    Failed(TrackingFailure),
}

/// The job body; emits the report on success. The caller clears the slot and finishes the job.
fn run(
    ctx: &JobContext,
    project: &Project,
    request: &Request,
    target: &Target,
) -> Result<(), IpcError> {
    let cancelled = || IpcError::Cancelled("object tracking cancelled".into());
    let started = Instant::now();
    let asset = &target.asset;
    let path = Path::new(&asset.path.absolute);
    let grid = target.grid;
    let total = grid_indices(&target.range, grid).count();
    let forward_total = grid_indices(
        &(Time::from_flicks(target.start * grid.flicks())..target.range.end),
        grid,
    )
    .count();
    let backward_total = total.saturating_sub(forward_total);
    let mut done = 0usize;
    ctx.set_progress(0, total);
    let region = Region {
        center: request.center,
        size: request.size,
    };
    let start_time = Time::from_flicks(target.start * grid.flicks());
    let mut track_time = Duration::ZERO;

    // Forward: the start frame first, then on.
    let mut trackers: Option<(RegionTracker, RegionTracker)> = None;
    let mut start_error: Option<StartError> = None;
    let mut forward = Run::default();
    let stats = analysis_frames(
        path,
        asset,
        start_time..target.range.end,
        grid,
        LONG_SIDE,
        &|_| false,
        ctx.cancel_flag(),
        &mut |k, picture| {
            done += 1;
            ctx.set_progress(done, total);
            let t = Instant::now();
            let frame = grey(picture);
            let flow = match &mut trackers {
                None => match frame
                    .as_ref()
                    .map(|f| RegionTracker::new(f, region, target.options))
                {
                    Some(Ok(tracker)) => {
                        trackers = Some((tracker.clone(), tracker));
                        ControlFlow::Continue(())
                    }
                    Some(Err(err)) => {
                        start_error = Some(err);
                        ControlFlow::Break(())
                    }
                    None => {
                        start_error = Some(StartError::TooSmall);
                        ControlFlow::Break(())
                    }
                },
                Some((tracker, _)) => forward.step(tracker, k, grid, frame.as_ref()),
            };
            track_time += t.elapsed();
            flow
        },
    )
    .map_err(media_error)?;
    let mut decode_time = stats.decode_time;
    if ctx.is_cancelled() {
        return Err(cancelled());
    }
    if let Some(err) = start_error {
        tracing::info!(%err, "object tracking could not start");
        return report(
            ctx,
            project,
            request,
            Outcome::Failed(TrackingFailure::NoDetail),
        );
    }
    let Some((_, mut backward_tracker)) = trackers else {
        return Err(IpcError::Unavailable(
            "no frame at the start of tracking".into(),
        ));
    };
    done = forward_total;
    ctx.set_progress(done, total);

    // Backward: newest first, from the frame before the start.
    let mut backward = Run::default();
    if target.range.start < start_time {
        let stats = analysis_frames_backward(
            path,
            asset,
            target.range.start..start_time,
            grid,
            LONG_SIDE,
            BACKWARD_CHUNK,
            ctx.cancel_flag(),
            &mut |picture| grey(picture),
            &mut |k, frame| {
                done += 1;
                ctx.set_progress(done, total);
                let t = Instant::now();
                let flow = backward.step(&mut backward_tracker, k, grid, frame.as_ref());
                track_time += t.elapsed();
                flow
            },
        )
        .map_err(media_error)?;
        decode_time += stats.decode_time;
    }
    if ctx.is_cancelled() {
        return Err(cancelled());
    }
    ctx.set_progress(forward_total + backward_total, total);

    let found = forward.found.len() + backward.found.len();
    let partial = forward.lost || backward.lost;
    tracing::info!(
        frames = total,
        found,
        misses = forward.misses + backward.misses,
        decode_ms = decode_time.as_millis() as u64,
        track_ms = track_time.as_millis() as u64,
        elapsed_ms = started.elapsed().as_millis() as u64,
        partial,
        "object tracked"
    );
    let outcome = if found < MIN_FOUND && total > MIN_FOUND + 1 {
        Outcome::Failed(TrackingFailure::LostAtStart)
    } else {
        Outcome::Track {
            track: vision::finish_region_track(
                (start_time, region),
                &backward.found,
                &forward.found,
                grid,
            ),
            partial,
        }
    };
    report(ctx, project, request, outcome)
}

/// Stores the track (if any) once no gesture is open and emits the report.
fn report(
    ctx: &JobContext,
    project: &Project,
    request: &Request,
    outcome: Outcome,
) -> Result<(), IpcError> {
    let mut report = ObjectTrackingReport {
        job_id: ctx.id(),
        clip: request.clip,
        region: None,
        covered_start: None,
        covered_end: None,
        partial: false,
        failure: None,
    };
    match outcome {
        Outcome::Failed(failure) => report.failure = Some(failure),
        Outcome::Track { track, partial } => {
            let media = project
                .clip(request.clip)
                .and_then(|(_, c)| c.source.media())
                .ok_or_else(|| IpcError::InvalidEdit("the clip was deleted".into()))?;
            let region = TrackedRegion {
                id: TrackedRegionId::new(),
                media,
                kind: TrackedRegionKind::Object,
                number: 1,
                name: None,
                track,
            };
            let stored = edit_when_idle(ctx, |doc| {
                if doc.project().id != project.id {
                    return Ok((None, false));
                }
                let same_media = doc
                    .project()
                    .clip(request.clip)
                    .is_some_and(|(_, c)| c.source.media() == Some(media));
                if !same_media {
                    return Err(CommandError::ClipNotFound(request.clip));
                }
                let command = AddTrackedRegion::new(region.clone());
                let id = command.id();
                doc.execute(Box::new(command))?;
                let covered = doc
                    .project()
                    .clip(request.clip)
                    .and_then(|(_, clip)| covered(clip, region.track.span()));
                Ok((Some((id, covered)), true))
            })?;
            let Some(Some((id, covered))) = stored else {
                return Err(IpcError::Cancelled("object tracking cancelled".into()));
            };
            report.region = Some(id);
            report.partial = partial;
            if let Some((start, end)) = covered {
                report.covered_start = Some(start);
                report.covered_end = Some(end);
            }
        }
    }
    ctx.host().object_tracking_report(report);
    Ok(())
}

/// The timeline span of `clip` whose media time is inside `span` (first and last sample),
/// clamped to the clip; `None` when they do not meet.
fn covered(clip: &app_core::Clip, (first, last): (Time, Time)) -> Option<(Time, Time)> {
    let ClipSource::Media {
        source_in,
        speed,
        reverse,
        ..
    } = clip.source
    else {
        return None;
    };
    let source_end = clip.source_end()?;
    // Timeline offset where the media offset `k` (from the clip's playing start) begins.
    let offset = |s: Time| {
        let k = if reverse {
            source_end - Time::from_flicks(1) - s
        } else {
            s - source_in
        };
        clip.start + speed.timeline_ceil(k)
    };
    let (a, b) = (offset(first), offset(last));
    let (a, b) = (a.min(b), a.max(b));
    let (a, b) = (a.max(clip.start), b.min(clip.end()));
    (a < b).then_some((a, b))
}

#[cfg(test)]
mod tests;
