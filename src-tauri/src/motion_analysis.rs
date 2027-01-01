//! Edits that need a look at a clip's whole video (design `motion-analysis.md` §5 to §8): splitting
//! it at scene cuts (F3.41), stabilising it (F3.34) and reframing it for another canvas (F3.40).
//!
//! - **One run of each kind at a time:** [`MotionSlots`] holds the running jobs (`busy`); quit cancels
//!   them without asking.
//! - **The jobs** run on a below-normal thread each, decode every frame of the clip's source range once
//!   at long side [`LONG_SIDE`] ([`engine::media::analysis::source_frames`]) and store the result as
//!   one undoable edit once no gesture is open. A project replaced meanwhile ends `cancelled`.
//! - **A clip edited meanwhile:** cuts and a reframe belong to what the clip showed, so a trimmed,
//!   retimed or deleted clip is `stale`; moving it is fine. The measured motion belongs to the media:
//!   it is applied to the clip as it is now.
//! - Reports come just before `job-finished`, also when nothing changed.

use std::collections::HashSet;
use std::ops::{ControlFlow, Range};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use app_core::command::{
    AutoReframe, CommandError, RemoveStabilization, StabilizeClip, split_at_scene_cuts,
};
use app_core::media::MediaKind;
use app_core::motion::{MAX_MOTION_SAMPLES, MotionPath, MotionStep, StabilizeLevel};
use app_core::tracking::reframe::{SubjectScene, reframe};
use app_core::tracking::{ANALYSIS_STEP, RegionTrack, TrackedRegionId};
use app_core::{Clip, ClipId, ClipSource, Document, MediaAsset, Project, Time};
use engine::media::analysis::{SourceFrame, grid_indices, source_frames};
use engine::media::cache::PreviewCache;
use engine::media::{MediaError, MediaErrorKind};
use vision::{Face, GreyImage, MotionEstimator, SceneDetector, TrackerOptions};

use crate::face_blur::{Detect, FacesCache, LoadDetector, VIDEO_LONG_SIDE};
use crate::ipc::IpcError;
use crate::ipc::events::{AutoReframeReport, SceneDetectionReport, StabilizationReport};
use crate::ipc::types::{JobId, JobKind, JobStage};
use crate::jobs::{
    JobContext, JobManager, JobOutput, JobRequest, JobSlot, OpenTimeline, SceneCuts,
    edit_timeline_when_idle,
};

/// Long side of the analysed pictures: that of the face analysis, whose cache a reframe shares.
const LONG_SIDE: u32 = VIDEO_LONG_SIDE;
/// The longest source range one run looks at.
const MAX_RANGE: Time = Time::from_seconds(60 * 60);
/// Motion is measured this far beyond what the clip shows, so that small trims need no new analysis.
const SPARE: Time = Time::from_seconds(1);

/// The running analyses, at most one of each kind.
#[derive(Debug, Default)]
pub struct MotionSlots {
    pub scenes: Arc<JobSlot>,
    pub stabilization: Arc<JobSlot>,
    pub reframe: Arc<JobSlot>,
}

impl MotionSlots {
    /// Asks the running jobs to stop (quit).
    pub fn cancel(&self, jobs: &JobManager) {
        for slot in [&self.scenes, &self.stabilization, &self.reframe] {
            slot.cancel(jobs);
        }
    }
}

/// The video a clip shows, when the job started.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub clip: Clip,
    pub asset: MediaAsset,
    /// Media time the clip shows, inside the media.
    pub used: Range<Time>,
}

impl Target {
    /// `clip` in `project`, if it shows a video that can be analysed and can be edited.
    fn of(project: &Project, clip: ClipId) -> Result<Self, IpcError> {
        let target = Self::video(project, clip)?;
        if project
            .clip(clip)
            .is_some_and(|(track, _)| project.tracks[track].locked)
        {
            return Err(IpcError::TrackLocked("the clip's track is locked".into()));
        }
        Ok(target)
    }

    /// `clip` in `project`, if it shows a video that can be analysed. Errors: `invalidEdit` (unknown clip,
    /// not a video media clip), `unavailable` (offline, over 60 minutes of source).
    pub fn video(project: &Project, clip: ClipId) -> Result<Self, IpcError> {
        let invalid = |what: &str| IpcError::InvalidEdit(what.into());
        let (_, clip) = project.clip(clip).ok_or_else(|| invalid("unknown clip"))?;
        let looping = matches!(
            clip.source,
            ClipSource::Media {
                loop_len: Some(_),
                ..
            }
        );
        let (asset, end) = clip
            .source
            .media()
            .and_then(|id| project.media_asset(id))
            .filter(|a| {
                !looping
                    && clip.visual.is_some()
                    && a.kind == MediaKind::Video
                    && a.info.video.is_some()
            })
            .zip(clip.source_end())
            .ok_or_else(|| invalid("not a video media clip"))?;
        if !Path::new(&asset.path.absolute).is_file() {
            return Err(IpcError::Unavailable("the media file is offline".into()));
        }
        let used = within(asset, clip.source_in()..end);
        if used.end - used.start > MAX_RANGE {
            return Err(too_long());
        }
        Ok(Self {
            clip: clip.clone(),
            asset: asset.clone(),
            used,
        })
    }

    /// Whether the clip still shows the same pictures; moving it does not matter.
    fn unchanged(&self, project: &Project) -> bool {
        project
            .clip(self.clip.id)
            .is_some_and(|(_, c)| c.source == self.clip.source && c.duration == self.clip.duration)
    }

    /// Hands every frame of `range` to `visit`; `progress` gets the media time done.
    fn look(
        &self,
        ctx: &JobContext,
        range: &Range<Time>,
        progress: &mut dyn FnMut(Time),
        visit: &mut dyn FnMut(&SourceFrame<'_>) -> ControlFlow<()>,
    ) -> Result<(), IpcError> {
        look(ctx, &self.asset, range, progress, visit)
    }
}

/// Hands every frame `asset` shows in `range` to `visit`; `progress` gets the media time done.
fn look(
    ctx: &JobContext,
    asset: &MediaAsset,
    range: &Range<Time>,
    progress: &mut dyn FnMut(Time),
    visit: &mut dyn FnMut(&SourceFrame<'_>) -> ControlFlow<()>,
) -> Result<(), IpcError> {
    let started = Instant::now();
    let stats = source_frames(
        Path::new(&asset.path.absolute),
        asset,
        range.clone(),
        LONG_SIDE,
        ctx.cancel_flag(),
        &mut |frame| {
            let flow = visit(&frame);
            progress(frame.until - range.start);
            flow
        },
    )
    .map_err(media_error)?;
    tracing::info!(
        frames = stats.visited,
        decode_ms = stats.decode_time.as_millis() as u64,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "video analysed"
    );
    if ctx.is_cancelled() {
        return Err(cancelled());
    }
    Ok(())
}

/// `range` without what lies outside the media.
fn within(asset: &MediaAsset, range: Range<Time>) -> Range<Time> {
    let end = asset.info.duration.map_or(range.end, |d| range.end.min(d));
    range.start.max(Time::ZERO)..end
}

fn cancelled() -> IpcError {
    IpcError::Cancelled("the analysis was cancelled".into())
}

fn stale() -> IpcError {
    IpcError::Stale("the clip changed during the analysis".into())
}

fn too_long() -> IpcError {
    IpcError::Unavailable("the clip's source range is too long to analyse".into())
}

pub(crate) fn media_error(err: MediaError) -> IpcError {
    match err.kind {
        MediaErrorKind::Cancelled => cancelled(),
        MediaErrorKind::FileNotFound => IpcError::Unavailable(format!("media offline: {err}")),
        MediaErrorKind::AccessDenied => IpcError::Io(err.to_string()),
        _ => IpcError::Unavailable(err.to_string()),
    }
}

/// Job progress is counted in milliseconds of media.
pub(crate) fn milliseconds(time: Time) -> usize {
    usize::try_from(time.flicks() / (app_core::FLICKS_PER_SECOND / 1000)).unwrap_or(0)
}

/// Runs `edit` once no gesture is open. `edit` returns `None` when the clip is not what was analysed.
pub(crate) fn store<T>(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    mut edit: impl FnMut(&mut Document) -> Result<Option<(T, bool)>, CommandError>,
) -> Result<T, IpcError> {
    edit_timeline_when_idle(ctx, timeline, |doc| {
        Ok(match edit(doc)? {
            Some((value, changed)) => (Some(value), changed),
            None => (None, false),
        })
    })?
    .ok_or_else(cancelled)?
    .ok_or_else(stale)
}

/// Starts splitting `clip` at the scene cuts of its video. Errors (immediate): `busy`,
/// `invalidEdit`, `trackLocked`, `unavailable`.
pub fn start_scene_detection(
    jobs: &JobManager,
    slots: &MotionSlots,
    timeline: OpenTimeline,
    clip: ClipId,
) -> Result<JobId, IpcError> {
    slots.scenes.start("scenes are being detected", |token| {
        let target = Target::of(&timeline.project, clip)?;
        let job = JobRequest::new(JobKind::SceneDetection, JobStage::DetectingScenes);
        Ok(jobs.start_long(job, move |ctx| {
            let result = detect_scenes(&ctx, &timeline, &target);
            drop(token);
            ctx.finish(result);
        }))
    })
}

/// Starts looking for the scene cuts of `asset` in `range` (media time) without editing anything; the
/// job's output has them, and `clip`, the one the range is of. Errors (immediate): `busy`, `invalidEdit` (not a video, an empty range),
/// `unavailable` (offline, over 60 minutes).
pub fn start_scene_listing(
    jobs: &JobManager,
    slots: &MotionSlots,
    asset: &MediaAsset,
    range: Range<Time>,
    clip: Option<ClipId>,
) -> Result<JobId, IpcError> {
    slots.scenes.start("scenes are being detected", |token| {
        if asset.kind != MediaKind::Video || asset.info.video.is_none() {
            return Err(IpcError::InvalidEdit("not a video".into()));
        }
        if !Path::new(&asset.path.absolute).is_file() {
            return Err(IpcError::Unavailable("the media file is offline".into()));
        }
        let range = within(asset, range);
        if range.start >= range.end {
            return Err(IpcError::InvalidEdit("the range is empty".into()));
        }
        if range.end - range.start > MAX_RANGE {
            return Err(too_long());
        }
        let asset = asset.clone();
        let job = JobRequest::new(JobKind::SceneDetection, JobStage::DetectingScenes);
        Ok(jobs.start_long(job, move |ctx| {
            let result = scene_cuts(&ctx, &asset, &range).map(|cuts| {
                ctx.set_output(JobOutput::Scenes(SceneCuts {
                    media: asset.id,
                    clip,
                    range,
                    cuts,
                    split: None,
                }));
            });
            drop(token);
            ctx.finish(result);
        }))
    })
}

/// The media times of the first frames of new scenes in `range`.
fn scene_cuts(
    ctx: &JobContext,
    asset: &MediaAsset,
    range: &Range<Time>,
) -> Result<Vec<Time>, IpcError> {
    let total = milliseconds(range.end - range.start);
    let mut scenes = SceneDetector::new();
    look(
        ctx,
        asset,
        range,
        &mut |done| ctx.set_progress(milliseconds(done), total),
        &mut |frame| {
            let picture = frame.picture;
            scenes.push(frame.time, &picture.data, picture.width, picture.height);
            ControlFlow::Continue(())
        },
    )?;
    Ok(scenes.finish())
}

fn detect_scenes(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    target: &Target,
) -> Result<(), IpcError> {
    let found = scene_cuts(ctx, &target.asset, &target.used)?;
    let clip = target.clip.id;
    let cuts = store(ctx, timeline, |doc| {
        if !target.unchanged(doc.project()) {
            return Ok(None);
        }
        match split_at_scene_cuts(doc.project(), clip, &found) {
            Ok((command, cuts)) => {
                doc.execute(Box::new(command))?;
                Ok(Some((cuts, true)))
            }
            Err(CommandError::NothingToEdit) => Ok(Some((0, false))),
            Err(err) => Err(err),
        }
    })?;
    ctx.set_output(JobOutput::Scenes(SceneCuts {
        media: target.asset.id,
        clip: Some(clip),
        range: target.used.clone(),
        cuts: found,
        split: Some(cuts),
    }));
    ctx.host().scene_detection_report(SceneDetectionReport {
        job_id: ctx.id(),
        clip,
        cuts,
    });
    Ok(())
}

/// Starts measuring the camera motion of `clip` and stabilising it. Errors (immediate): `busy`,
/// `invalidEdit`, `trackLocked`, `unavailable`.
pub fn start_stabilization(
    jobs: &JobManager,
    slots: &MotionSlots,
    timeline: OpenTimeline,
    clip: ClipId,
    level: StabilizeLevel,
) -> Result<JobId, IpcError> {
    slots
        .stabilization
        .start("a clip is being stabilised", |token| {
            let target = Target::of(&timeline.project, clip)?;
            let range = with_spare(&target);
            if expected_frames(&target.asset, &range) > MAX_MOTION_SAMPLES as f64 {
                return Err(too_long());
            }
            let job = JobRequest::new(JobKind::Stabilization, JobStage::AnalyzingMotion);
            Ok(jobs.start_long(job, move |ctx| {
                let result = stabilize(&ctx, &timeline, &target, &range, level);
                drop(token);
                ctx.finish(result);
            }))
        })
}

fn with_spare(target: &Target) -> Range<Time> {
    let Range { start, end } = target.used;
    within(&target.asset, start - SPARE..end + SPARE)
}

fn expected_frames(asset: &MediaAsset, range: &Range<Time>) -> f64 {
    let rate = asset.info.video.as_ref().and_then(|v| v.frame_rate);
    let rate = rate.map_or(30.0, |r| f64::from(r.num()) / f64::from(r.den()));
    (range.end - range.start).flicks() as f64 / app_core::FLICKS_PER_SECOND as f64 * rate
}

/// The camera's motion over `range` of the target's media.
fn measure(ctx: &JobContext, target: &Target, range: &Range<Time>) -> Result<MotionPath, IpcError> {
    let total = milliseconds(range.end - range.start);
    let mut scenes = SceneDetector::new();
    let mut motion = MotionEstimator::new();
    let mut steps: Vec<(Time, MotionStep)> = Vec::new();
    let mut unsure = 0;
    target.look(
        ctx,
        range,
        &mut |done| ctx.set_progress(milliseconds(done), total),
        &mut |frame| {
            let (data, w, h) = (
                &frame.picture.data,
                frame.picture.width,
                frame.picture.height,
            );
            scenes.push(frame.time, data, w, h);
            let step = GreyImage::from_rgb(data, w, h)
                .ok()
                .and_then(|grey| motion.push(&grey));
            unsure += usize::from(step.is_none());
            steps.push((frame.time, step.unwrap_or_default()));
            if steps.len() > MAX_MOTION_SAMPLES {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        },
    )?;
    // A step into another scene is not the camera's.
    let cuts: HashSet<Time> = scenes.finish().into_iter().collect();
    for (time, step) in &mut steps {
        if cuts.contains(time) {
            *step = MotionStep::default();
        }
    }
    tracing::info!(
        frames = steps.len(),
        unsure,
        cuts = cuts.len(),
        "camera motion measured"
    );
    MotionPath::new(target.asset.id, range.end, &steps).ok_or_else(too_long)
}

fn stabilize(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    target: &Target,
    range: &Range<Time>,
    level: StabilizeLevel,
) -> Result<(), IpcError> {
    let clip = target.clip.id;
    let path = measure(ctx, target, range)?;
    let zoom = store(ctx, timeline, |doc| {
        let same_media = doc
            .project()
            .clip(clip)
            .is_some_and(|(_, c)| c.source.media() == Some(target.asset.id));
        if !same_media {
            return Ok(None);
        }
        let changed = match doc.execute(Box::new(StabilizeClip::new(
            clip,
            level,
            Some(path.clone()),
        ))) {
            Ok(()) => true,
            Err(CommandError::NothingToEdit) => false,
            Err(err) => return Err(err),
        };
        let zoom = doc
            .project()
            .clip(clip)
            .and_then(|(_, c)| c.visual.as_ref()?.stabilize)
            .map_or(1.0, |s| s.zoom);
        Ok(Some((zoom, changed)))
    })?;
    ctx.host().stabilization_report(StabilizationReport {
        job_id: ctx.id(),
        clip,
        zoom,
    });
    Ok(())
}

/// Changes the level of a clip whose motion is stored, or turns its stabilisation off. No job.
pub fn set_stabilization(
    doc: &mut Document,
    clip: ClipId,
    level: Option<StabilizeLevel>,
) -> Result<(), CommandError> {
    match level {
        Some(level) => doc.execute(Box::new(StabilizeClip::new(clip, level, None))),
        None => doc.execute(Box::new(RemoveStabilization::new(clip))),
    }
}

/// How an auto reframe finds and remembers faces; tests use fakes.
#[derive(Clone)]
pub struct FaceSource {
    /// Where detections are cached; `None` runs without a cache.
    pub cache: Option<Arc<PreviewCache>>,
    pub load: Arc<LoadDetector>,
}

/// Starts reframing `clips` for the project's canvas around their faces, or, for a single clip, around
/// the tracked object `region`. Errors (immediate): `busy`, `invalidEdit`, `trackLocked`,
/// `unavailable`.
pub fn start_auto_reframe(
    jobs: &JobManager,
    slots: &MotionSlots,
    faces: FaceSource,
    timeline: OpenTimeline,
    clips: &[ClipId],
    region: Option<TrackedRegionId>,
) -> Result<JobId, IpcError> {
    slots.reframe.start("clips are being reframed", |token| {
        let project = &timeline.project;
        let mut seen = HashSet::new();
        let targets = clips
            .iter()
            .filter(|id| seen.insert(**id))
            .map(|&id| Target::of(project, id))
            .collect::<Result<Vec<_>, _>>()?;
        if targets.is_empty() {
            return Err(IpcError::InvalidEdit("no clips to reframe".into()));
        }
        let length = |t: &Target| (t.used.end - t.used.start).flicks();
        if targets.iter().map(length).sum::<i64>() > MAX_RANGE.flicks() {
            return Err(too_long());
        }
        let subject = match (region, targets.as_slice()) {
            (None, _) => None,
            (Some(region), [target]) => {
                let found = project
                    .regions_of_clip(&target.clip)
                    .find(|r| r.id == region)
                    .ok_or_else(|| IpcError::InvalidEdit("not an object of the clip".into()))?;
                Some(found.track.clone())
            }
            _ => {
                return Err(IpcError::InvalidEdit(
                    "an object belongs to one clip".into(),
                ));
            }
        };
        let job = JobRequest::new(JobKind::AutoReframe, JobStage::FindingSubject);
        Ok(jobs.start_long(job, move |ctx| {
            let result = auto_reframe(&ctx, &faces, &timeline, &targets, subject.as_ref());
            drop(token);
            ctx.finish(result);
        }))
    })
}

fn auto_reframe(
    ctx: &JobContext,
    faces: &FaceSource,
    timeline: &OpenTimeline,
    targets: &[Target],
    subject: Option<&RegionTrack>,
) -> Result<(), IpcError> {
    let length = |t: &Target| t.used.end - t.used.start;
    let total = milliseconds(targets.iter().fold(Time::ZERO, |sum, t| sum + length(t)));
    let mut before = Time::ZERO;
    let mut scenes: Vec<Vec<SubjectScene>> = Vec::with_capacity(targets.len());
    for target in targets {
        scenes.push(match subject {
            Some(track) => vec![SubjectScene {
                range: target.used.clone(),
                subject: Some(track.clone()),
            }],
            None => find_subjects(ctx, faces, target, &mut |done| {
                ctx.set_progress(milliseconds(before + done), total);
            })?,
        });
        before = before + length(target);
    }
    let report = store(ctx, timeline, |doc| {
        let project = doc.project();
        let mut report = AutoReframeReport {
            job_id: ctx.id(),
            reframed: Vec::new(),
            without_subject: Vec::new(),
            unchanged: Vec::new(),
        };
        let mut edits = Vec::new();
        for (target, scenes) in targets.iter().zip(&scenes) {
            let id = target.clip.id;
            if !target.unchanged(project) {
                return Ok(None);
            }
            let (_, clip) = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
            match reframe(project, clip, scenes).map_err(|_| CommandError::InvalidValue)? {
                None => report.unchanged.push(id),
                Some(edit) => {
                    report.reframed.push(id);
                    if scenes.iter().all(|s| s.subject.is_none()) {
                        report.without_subject.push(id);
                    }
                    edits.push((id, edit));
                }
            }
        }
        if edits.is_empty() {
            return Ok(Some((report, false)));
        }
        match doc.execute(Box::new(AutoReframe::new(edits))) {
            Ok(()) => Ok(Some((report, true))),
            // The clips are framed like this already.
            Err(CommandError::NothingToEdit) => Ok(Some((report, false))),
            Err(err) => Err(err),
        }
    })?;
    ctx.host().auto_reframe_report(report);
    Ok(())
}

/// The scenes of the target's video, each with the face that is largest for longest.
pub(crate) fn find_subjects(
    ctx: &JobContext,
    source: &FaceSource,
    target: &Target,
    progress: &mut dyn FnMut(Time),
) -> Result<Vec<SubjectScene>, IpcError> {
    let step = ANALYSIS_STEP.flicks();
    let hash = target.asset.fingerprint.hash.as_str();
    let cache = source.cache.as_deref();
    let mut faces = FacesCache::load(cache, hash, LONG_SIDE);
    let mut new = FacesCache::new(LONG_SIDE);
    let mut detector: Option<Box<dyn Detect>> = None;
    let mut failure = None;
    let mut scenes = SceneDetector::new();
    let looked = target.look(ctx, &target.used, progress, &mut |frame| {
        let picture = frame.picture;
        scenes.push(frame.time, &picture.data, picture.width, picture.height);
        // The points of the face analysis grid at which this frame is shown.
        let missing: Vec<i64> = grid_indices(&(frame.time..frame.until), ANALYSIS_STEP)
            .filter(|k| !faces.frames.contains_key(k))
            .collect();
        if missing.is_empty() {
            return ControlFlow::Continue(());
        }
        let found = match &mut detector {
            Some(detector) => detector.detect(picture),
            none => (source.load)().and_then(|loaded| none.insert(loaded).detect(picture)),
        };
        match found {
            Ok(found) => {
                for k in missing {
                    new.insert(k, &found);
                }
                ControlFlow::Continue(())
            }
            Err(err) => {
                failure = Some(err);
                ControlFlow::Break(())
            }
        }
    });
    if !new.frames.is_empty() {
        // Finished work is kept, whatever happens next; a face blur may have saved more meanwhile.
        faces = FacesCache::load(cache, hash, LONG_SIDE)
            .merged(faces)
            .merged(new);
        faces.save(cache, hash);
    }
    looked?;
    if let Some(err) = failure {
        return Err(IpcError::Internal(err.to_string()));
    }

    let mut starts = vec![target.used.start];
    starts.extend(scenes.finish());
    let ends = starts.iter().skip(1).copied().chain([target.used.end]);
    Ok(starts
        .iter()
        .zip(ends)
        .map(|(&start, end)| {
            let seen: Vec<(Time, Vec<Face>)> = grid_indices(&(start..end), ANALYSIS_STEP)
                .filter(|k| faces.frames.contains_key(k))
                .map(|k| (Time::from_flicks(k * step), faces.faces(k)))
                .collect();
            SubjectScene {
                range: start..end,
                subject: main_subject(vision::track_faces(&seen, &TrackerOptions::default())),
            }
        })
        .collect())
}

/// The face that takes most of the picture, summed over time.
fn main_subject(tracks: Vec<RegionTrack>) -> Option<RegionTrack> {
    let area = |t: &RegionTrack| t.samples.iter().map(|s| s.size.x * s.size.y).sum::<f32>();
    tracks
        .into_iter()
        .max_by(|a, b| area(a).total_cmp(&area(b)))
}

#[cfg(test)]
mod tests;
