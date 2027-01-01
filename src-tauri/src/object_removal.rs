//! Taking a tracked object out of a clip's video (F4.03, ADR-0016, design `object-removal.md` §5).
//!
//! - **One run at a time** ([`JobSlot`], `busy`); quit cancels it without asking.
//! - **The job** (its own below-normal thread, stage `removingObject`) decodes the clip's source range
//!   three times: how the camera moved ([`Planner`]), the background without the object ([`Stages`]), the
//!   new pixels ([`Remover::fill`]). They go into a patch file in the generated-media folder.
//! - The finished patch becomes project media and the clip shows it, as one undoable edit
//!   (`removeObject`). On cancel or failure the file is deleted and the project is untouched.
//! - The video, its content and the tracked object are what the patch was made from: if the clip's media
//!   changed meanwhile the job ends `stale`. Trims are fine, the patch covers [`SPARE`] more.

use std::ops::{ControlFlow, Range};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use app_core::command::RemoveObject;
use app_core::media::{MediaKind, MediaPath, Rotation, VideoStreamInfo};
use app_core::tracking::{RegionTrack, TrackedRegion, TrackedRegionId};
use app_core::{
    ClipId, ClipSource, MediaAsset, MediaId, ObjectRemoval, ObjectRemovalId, Project, TilePath,
    TileStep, Time,
};
use engine::export::mux::StreamError;
use engine::media::patch::{PatchFormat, PatchWriter, StoredFrame, stored_frames};
use engine::media::{MediaError, MediaErrorKind};
use vision::GreyImage;
use vision::inpaint::{Picture, Plane, Planner, Rect, Remover, Stages, TileRect, batches};

use crate::generated_media::{Locations, reserve_path};
use crate::import::{FileResult, probe_file};
use crate::ipc::IpcError;
use crate::ipc::events::ObjectRemovalReport;
use crate::ipc::types::{JobId, JobKind, JobStage};
use crate::jobs::{
    JobContext, JobManager, JobOutput, JobRequest, JobSlot, OpenTimeline, edit_timeline_when_idle,
};

/// The longest source range one run works on.
const MAX_RANGE: Time = Time::from_seconds(10 * 60);
/// Worked on beyond what the clip shows, so that small trims need no new run.
const SPARE: Time = Time::from_seconds(1);
/// The object is taken out this long before and after it was tracked: it may still be half in view.
const HOLD: Time = Time::from_flicks(app_core::FLICKS_PER_SECOND / 2);
/// Long side of the pictures on which the camera's motion is found, at most.
const PLAN_SIDE: usize = 640;
/// The tile moves in steps of this many pixels, so that it does not move for every frame.
const TILE_GRID: usize = 16;
/// Weight of the three passes in the progress, of 100.
const PASSES: [usize; 3] = [40, 25, 35];

/// The running removal, if any.
pub type RemovalSlot = JobSlot;

/// What `start` takes out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Request {
    pub clip: ClipId,
    pub region: TrackedRegionId,
    /// How much larger than the tracked box the replaced area is on every side, as a fraction of the
    /// box, 0..=1.
    pub margin: f32,
}

#[derive(Debug, Clone)]
struct Target {
    request: Request,
    asset: MediaAsset,
    video: VideoStreamInfo,
    format: PatchFormat,
    region: TrackedRegion,
    /// Media time looked at, and the part of it that gets new pixels.
    range: Range<Time>,
    written: Range<Time>,
    shape: Shape,
}

fn invalid(what: &str) -> IpcError {
    IpcError::InvalidEdit(what.into())
}

fn cancelled() -> IpcError {
    IpcError::Cancelled("object removal cancelled".into())
}

impl Target {
    fn of(project: &Project, request: Request) -> Result<Self, IpcError> {
        if !(0.0..=1.0).contains(&request.margin) {
            return Err(invalid("the margin is outside 0..=1"));
        }
        let (track, clip) = project
            .clip(request.clip)
            .ok_or_else(|| invalid("unknown clip"))?;
        let ClipSource::Media {
            media,
            loop_len: None,
            ..
        } = clip.source
        else {
            return Err(invalid("not a video media clip"));
        };
        let asset = project
            .media_asset(media)
            .filter(|a| clip.visual.is_some() && a.kind == MediaKind::Video && !a.info.animated)
            .ok_or_else(|| invalid("not a video media clip"))?;
        let video = asset
            .info
            .video
            .clone()
            .ok_or_else(|| invalid("not a video media clip"))?;
        let region = project
            .regions_of_clip(clip)
            .find(|r| r.id == request.region)
            .ok_or_else(|| invalid("not an object of the clip"))?;
        if project.tracks[track].locked {
            return Err(IpcError::TrackLocked("the clip's track is locked".into()));
        }
        let unavailable = |what: &str| IpcError::Unavailable(what.into());
        let format = PatchFormat::of(&video)
            .ok_or_else(|| unavailable("a video with transparency cannot be changed"))?;
        if !Path::new(&asset.path.absolute).is_file() {
            return Err(unavailable("the media file is offline"));
        }
        let length = asset.info.duration.unwrap_or(Time::ZERO);
        let used = clip.source_in()..clip.source_end().unwrap_or(clip.source_in());
        let range = (used.start - SPARE).max(Time::ZERO)..(used.end + SPARE).min(length);
        if range.end - range.start > MAX_RANGE {
            return Err(unavailable("the clip's source range is too long"));
        }
        let (first, last) = region.track.span();
        let written = range.start.max(first - HOLD)..range.end.min(last + HOLD);
        if written.start >= written.end {
            return Err(invalid("the object is not in the clip"));
        }
        let shape = Shape::new(&video, &region.track, request.margin)
            .ok_or_else(|| unavailable("the picture is too small"))?;
        Ok(Self {
            request,
            asset: asset.clone(),
            format,
            region: region.clone(),
            range,
            written,
            shape,
            video,
        })
    }

    fn frames(
        &self,
        ctx: &JobContext,
        range: Range<Time>,
        visit: &mut dyn FnMut(StoredFrame<'_>) -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        let mut failure = None;
        let path = Path::new(&self.asset.path.absolute);
        stored_frames(
            path,
            &self.asset,
            range,
            ctx.cancel_flag(),
            &mut |frame| match visit(frame) {
                Ok(()) => ControlFlow::Continue(()),
                Err(err) => {
                    failure = Some(err);
                    ControlFlow::Break(())
                }
            },
        )
        .map_err(media_error)?;
        match failure {
            Some(err) => Err(err),
            None if ctx.is_cancelled() => Err(cancelled()),
            None => Ok(()),
        }
    }

    fn picture<'a>(&self, frame: &'a StoredFrame<'_>) -> Picture<'a> {
        let plane = |n: usize| {
            let (width, height) = self.format.plane_size(n, frame.size);
            Plane {
                width,
                height,
                step: self.format.step(n),
                data: &frame.planes[n],
            }
        };
        Picture {
            width: frame.size.0,
            height: frame.size.1,
            max: self.format.max(),
            rgb: self.format.rgb(),
            planes: [plane(0), plane(1), plane(2)],
        }
    }
}

/// Where the object is in the stored picture, and the tile that is written.
#[derive(Debug, Clone, PartialEq)]
struct Shape {
    size: (usize, usize),
    rotation: Rotation,
    track: RegionTrack,
    /// The box is enlarged by this factor, and by as many pixels per side.
    scale: f32,
    extra: f32,
    /// Pixels over which the new picture fades into the real one.
    soft: f32,
    tile: (usize, usize),
}

impl Shape {
    fn new(video: &VideoStreamInfo, track: &RegionTrack, margin: f32) -> Option<Self> {
        let size = (video.width as usize, video.height as usize);
        let mut shape = Self {
            size,
            rotation: video.rotation,
            track: track.clone(),
            scale: 1.0 + 2.0 * margin,
            extra: (size.0.max(size.1) as f32 / 640.0).max(1.0),
            soft: 0.0,
            tile: (0, 0),
        };
        let most = track.samples.iter().fold((0.0f32, 0.0f32), |most, s| {
            let b = shape.object(s.time);
            (most.0.max(b[2] - b[0]), most.1.max(b[3] - b[1]))
        });
        shape.soft = (0.06 * most.0.min(most.1)).clamp(4.0, 32.0);
        // Real picture around the object, to meet its light; more than the drawn edge needs.
        let ring = (2.0 * shape.soft).max(12.0);
        let side = |object: f32, whole: usize| {
            let needed = (object + 2.0 * ring).ceil() as usize + TILE_GRID;
            needed.next_multiple_of(TILE_GRID).min(whole & !1)
        };
        shape.tile = (side(most.0, size.0), side(most.1, size.1));
        (shape.tile.0 >= 16 && shape.tile.1 >= 16).then_some(shape)
    }

    /// The replaced area at media time `t` in stored pixels: left, top, right, bottom.
    fn object(&self, t: Time) -> [f32; 4] {
        let (center, size) = self.track.value_at(t);
        // The box is that of the upright picture (`source_uv` in `convert.wgsl`).
        let (cx, cy, sx, sy) = match self.rotation {
            Rotation::None => (center.x, center.y, size.x, size.y),
            Rotation::Cw90 => (center.y, 1.0 - center.x, size.y, size.x),
            Rotation::Cw180 => (1.0 - center.x, 1.0 - center.y, size.x, size.y),
            Rotation::Cw270 => (1.0 - center.y, center.x, size.y, size.x),
        };
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let half = |s: f32, whole: f32| s * whole * self.scale / 2.0 + self.extra;
        let (hx, hy) = (half(sx, w), half(sy, h));
        [cx * w - hx, cy * h - hy, cx * w + hx, cy * h + hy]
    }

    fn tile(&self, object: [f32; 4]) -> TileRect {
        let place = |from: f32, to: f32, tile: usize, whole: usize| {
            let start = ((from + to) / 2.0 - tile as f32 / 2.0).max(0.0) as usize;
            (start / TILE_GRID * TILE_GRID).min((whole & !1) - tile)
        };
        TileRect {
            x: place(object[0], object[2], self.tile.0, self.size.0),
            y: place(object[1], object[3], self.tile.1, self.size.1),
            width: self.tile.0,
            height: self.tile.1,
        }
    }

    /// Stored pixels to the coordinates of the planner.
    fn rect(&self, [x0, y0, x1, y1]: [f32; 4]) -> Rect {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let x = |v: f32| f64::from(v) / w - 0.5;
        let y = |v: f32| (f64::from(v) - h / 2.0) / w;
        Rect {
            x0: x(x0),
            y0: y(y0),
            x1: x(x1),
            y1: y(y1),
        }
    }
}

/// `plane` made smaller by a whole factor, 8 bit.
fn small_grey(plane: &Plane<'_>, max: u16) -> Option<GreyImage> {
    let factor = plane.width.max(plane.height).div_ceil(PLAN_SIDE).max(1);
    let (width, height) = (plane.width / factor, plane.height / factor);
    let mut sums = vec![0u32; width * height];
    for y in 0..height * factor {
        let row = &plane.data[y * plane.width..][..width * factor];
        let sums = &mut sums[y / factor * width..][..width];
        for (sum, values) in sums.iter_mut().zip(row.chunks_exact(factor)) {
            *sum += values.iter().map(|v| u32::from(*v)).sum::<u32>();
        }
    }
    let whole = u32::from(max) * (factor * factor) as u32;
    let data = sums.iter().map(|s| (s * 255 / whole) as u8).collect();
    GreyImage::new(
        u32::try_from(width).ok()?,
        u32::try_from(height).ok()?,
        data,
    )
    .ok()
}

/// Deletes the file unless it was kept.
struct Partial(Option<PathBuf>);

impl Drop for Partial {
    fn drop(&mut self) {
        if let Some(path) = self.0.take()
            && let Err(err) = std::fs::remove_file(&path)
        {
            tracing::warn!(path = %path.display(), %err, "cannot delete an unfinished patch");
        }
    }
}

/// Starts taking `request.region` out of `request.clip`. Errors (immediate): `busy`, `invalidEdit`,
/// `trackLocked`, `unavailable`.
pub fn start(
    jobs: &JobManager,
    slot: Arc<RemovalSlot>,
    timeline: OpenTimeline,
    locations: Locations,
    request: Request,
) -> Result<JobId, IpcError> {
    slot.start("an object is being removed", |token| {
        let target = Target::of(&timeline.project, request)?;
        let job = JobRequest::new(JobKind::ObjectRemoval, JobStage::RemovingObject)
            .subject(Some(target.asset.file_name().to_owned()));
        Ok(jobs.start_long(job, move |ctx| {
            let result = run(&ctx, &timeline, &locations, &target);
            drop(token);
            ctx.finish(result);
        }))
    })
}

fn media_error(err: MediaError) -> IpcError {
    match err.kind {
        MediaErrorKind::Cancelled => cancelled(),
        MediaErrorKind::FileNotFound => IpcError::Unavailable(format!("media offline: {err}")),
        MediaErrorKind::AccessDenied => IpcError::Io(err.to_string()),
        _ => IpcError::Unavailable(err.to_string()),
    }
}

fn write_error(err: StreamError) -> IpcError {
    match err {
        StreamError::DiskFull(_) | StreamError::WriteFailed(_) => IpcError::Io(err.to_string()),
        StreamError::Encoder(_) | StreamError::Internal(_) => IpcError::Internal(err.to_string()),
    }
}

fn run(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    locations: &Locations,
    target: &Target,
) -> Result<(), IpcError> {
    let stem = Path::new(&target.asset.path.absolute)
        .file_stem()
        .map_or_else(|| "video".into(), |s| s.to_string_lossy().into_owned());
    let path = reserve_path(&locations.patches_dir(), &format!("{stem} patch"), "mov")
        .map_err(|err| IpcError::Io(err.to_string()))?;
    let mut partial = Partial(Some(path.clone()));
    let made = make(ctx, target, &path)?;
    let patch = match probe_file(&path, ctx) {
        FileResult::Probed {
            fingerprint,
            probed,
        } => MediaAsset {
            id: MediaId::new(),
            kind: probed.kind,
            path: MediaPath::absolute(path.to_string_lossy()),
            fingerprint,
            info: probed.info,
        },
        FileResult::Cancelled => return Err(cancelled()),
        FileResult::Failed(err) => return Err(media_error(err)),
    };
    let removal = ObjectRemoval {
        id: ObjectRemovalId::new(),
        media: target.asset.id,
        source_hash: target.asset.fingerprint.hash.clone(),
        region: target.region.id,
        name: target.region.name.clone(),
        number: target.region.number,
        patch: patch.id,
        start: made.start,
        end: made.end,
        picture: (target.video.width, target.video.height),
        tile: (target.shape.tile.0 as u32, target.shape.tile.1 as u32),
        path: Arc::new(TilePath(made.path)),
    };
    let clip = target.request.clip;
    edit_timeline_when_idle(ctx, timeline, |doc| {
        let project = doc.project();
        let same = project
            .clip(clip)
            .is_some_and(|(_, c)| c.source.media() == Some(target.asset.id))
            && project
                .media_asset(target.asset.id)
                .is_some_and(|m| m.fingerprint.hash == removal.source_hash);
        if !same {
            return Ok((false, false));
        }
        let command = RemoveObject::new(clip, removal.clone(), patch.clone());
        doc.execute(Box::new(command))?;
        Ok((true, true))
    })?
    .ok_or_else(cancelled)?
    .then_some(())
    .ok_or_else(|| IpcError::Stale("the clip changed while the object was removed".into()))?;
    partial.0 = None;
    ctx.set_output(JobOutput::Removed {
        removal: removal.id,
        made_up: made.made_up,
    });
    ctx.host().object_removal_report(ObjectRemovalReport {
        job_id: ctx.id(),
        clip,
        removal: removal.id,
        made_up: made.made_up,
    });
    Ok(())
}

struct Made {
    start: Time,
    end: Time,
    path: Vec<TileStep>,
    made_up: f32,
}

/// Counts frames over the three passes. A run of scenes has its own second and third pass.
struct Steps<'a> {
    ctx: &'a JobContext,
    frames: usize,
}

impl Steps<'_> {
    /// `done` of the frames went through `pass`.
    fn at(&self, pass: usize, done: usize) {
        let before: usize = PASSES[..pass].iter().sum();
        let total = 100 * self.frames.max(1);
        let done = before * self.frames + PASSES[pass] * done.min(self.frames);
        self.ctx.set_progress(done.min(total - 1), total);
    }
}

/// Looks at the video and writes the patch file at `path`.
fn make(ctx: &JobContext, target: &Target, path: &Path) -> Result<Made, IpcError> {
    let Target { shape, range, .. } = target;
    let started = Instant::now();
    // The frames as every pass finds them.
    let mut frames: Vec<Range<Time>> = Vec::new();
    let mut time_base = (1, 1);
    let mut planner = Planner::default();
    let length = (range.end - range.start).as_seconds_f64();
    ctx.set_progress(0, 100);
    target.frames(ctx, range.clone(), &mut |frame| {
        let picture = target.picture(&frame);
        let grey = small_grey(&picture.planes[0], picture.max)
            .ok_or_else(|| IpcError::Unavailable("the picture is too small".into()))?;
        let object = shape.object(frame.time);
        let tile = shape.tile(object);
        let corners = [tile.x, tile.y, tile.x + tile.width, tile.y + tile.height];
        let tile = shape.rect(corners.map(|v| v as f32));
        planner.push(frames.len(), grey, shape.rect(object), tile);
        frames.push(frame.time..frame.until);
        time_base = frame.time_base;
        let done = (frame.until - range.start).as_seconds_f64() / length;
        let percent = (done * PASSES[0] as f64) as usize;
        ctx.set_progress(percent.min(PASSES[0]), 100);
        Ok(())
    })?;
    if frames.is_empty() {
        return Err(IpcError::Unavailable("the video has no frames".into()));
    }
    let planned = started.elapsed();
    let steps = Steps {
        ctx,
        frames: frames.len(),
    };
    let index = |time: Time| {
        frames
            .partition_point(|f| f.start <= time)
            .saturating_sub(1)
    };
    let stop = || ctx.is_cancelled();

    let tile = target.shape.tile;
    let mut writer =
        PatchWriter::create(path, &target.video, tile, time_base).map_err(write_error)?;
    let mut made: Option<Made> = None;
    let mut parts = 0.0f32;
    let mut written = 0usize;
    for scenes in batches(planner.finish(), shape.size.0) {
        let mut stages = Stages::new(scenes);
        let (first, last) = stages.span();
        target.frames(ctx, frames[first].start..frames[last].end, &mut |frame| {
            let n = index(frame.time);
            if stages.wants(n) {
                let picture = target.picture(&frame);
                stages.push(n, &picture, &stop).map_err(|_| cancelled())?;
            }
            steps.at(1, n);
            Ok(())
        })?;
        let remover: Remover = stages.finish(&stop).map_err(|_| cancelled())?;
        let Some((first, last)) = remover.span() else {
            continue;
        };
        let part =
            frames[first].start.max(target.written.start)..frames[last].end.min(target.written.end);
        if part.start >= part.end {
            continue;
        }
        let share = (last - first + 1) as f32;
        target.frames(ctx, part, &mut |frame| {
            let n = index(frame.time);
            let picture = target.picture(&frame);
            let object = shape.object(frame.time);
            let place = shape.tile(object);
            let tile = remover.fill(n, &picture, place, object, shape.soft);
            let made = made.get_or_insert_with(|| Made {
                start: frame.time,
                end: frame.time,
                path: Vec::new(),
                made_up: 0.0,
            });
            let time = frame.time - made.start;
            writer
                .write(time, frame.until - frame.time, &tile.planes)
                .map_err(write_error)?;
            made.end = frame.until;
            let (x, y) = (place.x as u32, place.y as u32);
            if made.path.last().is_none_or(|s| (s.x, s.y) != (x, y)) {
                made.path.push(TileStep { time, x, y });
            }
            written += 1;
            steps.at(2, n + 1);
            Ok(())
        })?;
        if let Some(made) = &mut made {
            made.made_up += remover.made_up() * share;
            parts += share;
        }
    }
    writer.finish().map_err(write_error)?;
    let mut made = made.ok_or_else(|| IpcError::Unavailable("the object is in no frame".into()))?;
    made.made_up /= parts.max(1.0);
    tracing::info!(
        frames = frames.len(),
        written,
        ?tile,
        made_up = made.made_up,
        plan_ms = planned.as_millis() as u64,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "object removed"
    );
    Ok(made)
}

#[cfg(test)]
mod tests;
