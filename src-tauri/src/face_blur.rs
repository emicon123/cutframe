//! Face blur in the shell (F3.39, ADR-0013, design `face-tracking.md` §5.6): finds the faces of
//! one clip, tracks them and adds one tracked `privacy-blur` per face as one undoable edit.
//!
//! - **One analysis at a time:** [`FaceBlurSlot`] holds the running job (`busy`); quit cancels
//!   it without asking.
//! - **The job** (a dedicated below-normal `face-blur` thread, stage `detectingFaces`) decodes
//!   the clip's used source range on the 15 fps analysis grid ([`engine::media::analysis`]),
//!   runs the detector on every frame not in the cache, writes the cache back (also after a
//!   cancel or an error), links the detections into tracks ([`vision::track_faces`]), keeps the
//!   8 largest, and applies `AddFaceBlurs` once no gesture is open. A project replaced
//!   meanwhile ends `cancelled`. Success emits `face-blur-report`, then `job-finished`.
//! - **Finding only** (task 0775, [`Action::Find`]) runs the same analysis but stores the faces in
//!   the project (`AddFoundFaces`, history `findFaces`) for the user to choose from, instead of
//!   blurring them. Tracks are cut where two faces meet, so none of them changes from one person
//!   to another. It emits `faces-found-report`.
//! - **The cache** is `faces-v1.json` in the asset's preview cache folder: raw detections per
//!   grid index (scores down to [`vision::MIN_REPORTED_SCORE`]), keyed by the content hash.

use std::collections::BTreeMap;
use std::ops::{ControlFlow, Range};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::command::{AddFaceBlurs, AddFoundFaces, CommandError, PRIVACY_BLUR};
use app_core::effects::{EffectRef, EffectSettings, ParamValue};
use app_core::media::MediaKind;
use app_core::tracking::{ANALYSIS_STEP, KeyframeOptions, MAX_FOUND_FACES, RegionTrack};
use app_core::{ClipId, ClipSource, MediaAsset, Project, Time, Vec2};
use engine::media::analysis::{analysis_frames, grid_indices};
use engine::media::cache::{PreviewCache, Product};
use engine::media::picture::RgbImage;
use engine::media::{MediaError, MediaErrorKind};
use serde::{Deserialize, Serialize};
use vision::{Face, TrackerOptions, VisionError};

use crate::ipc::IpcError;
use crate::ipc::events::{FaceBlurReport, FacesFoundReport};
use crate::ipc::types::{FaceBlurMode, JobId, JobKind, JobStage};
use crate::jobs::{
    JobContext, JobManager, JobRequest, JobSlot, OpenTimeline, edit_timeline_when_idle,
};

/// Long side of the analysed pictures of a video (design §5.1).
pub const VIDEO_LONG_SIDE: u32 = 640;
/// Long side of an analysed photo or freeze frame: a single frame, so smaller faces are found.
pub const STILL_LONG_SIDE: u32 = 1280;
/// The longest source range one run analyses (design §5.4).
pub const MAX_ANALYSIS: Time = Time::from_seconds(60 * 60);
/// `privacy-blur` `strength` range (its manifest).
pub const STRENGTH_RANGE: std::ops::RangeInclusive<f32> = 0.005..=0.15;

/// The running face blur, if any (like the transcription slot).
pub type FaceBlurSlot = JobSlot;

/// Face detection as the job sees it; the real one is [`vision::FaceDetector`], tests use fakes.
pub trait Detect: Send {
    fn detect(&mut self, picture: &RgbImage) -> Result<Vec<Face>, VisionError>;
}

impl Detect for vision::FaceDetector {
    fn detect(&mut self, picture: &RgbImage) -> Result<Vec<Face>, VisionError> {
        vision::FaceDetector::detect(self, &picture.data, picture.width, picture.height)
    }
}

/// Makes a detector (once per job).
pub type LoadDetector = dyn Fn() -> Result<Box<dyn Detect>, VisionError> + Send + Sync;

/// The real detector: the embedded YuNet model.
pub fn load_yunet() -> Result<Box<dyn Detect>, VisionError> {
    Ok(Box::new(vision::FaceDetector::new()?))
}

/// What a face blur needs besides the request.
#[derive(Clone)]
pub struct FaceBlurEnv {
    pub slot: Arc<FaceBlurSlot>,
    /// Where detections are cached; `None` runs without a cache.
    pub cache: Option<Arc<PreviewCache>>,
    pub load: Arc<LoadDetector>,
    /// The installed `privacy-blur` package.
    pub effect: EffectRef,
}

impl std::fmt::Debug for FaceBlurEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FaceBlurEnv")
            .field("effect", &self.effect)
            .finish_non_exhaustive()
    }
}

/// A face blur request, checked by [`start`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Request {
    pub clip: ClipId,
    pub action: Action,
}

/// What happens with the faces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    /// Every face is blurred.
    Blur { mode: FaceBlurMode, strength: f32 },
    /// The faces are stored, nothing is blurred.
    Find,
}

/// The settings of a new `privacy-blur`, or `invalidEdit` for a strength out of range.
pub fn blur_settings(mode: FaceBlurMode, strength: f32) -> Result<EffectSettings, IpcError> {
    if !(strength.is_finite() && STRENGTH_RANGE.contains(&strength)) {
        return Err(IpcError::InvalidEdit(
            "strength is outside 0.005..=0.15".into(),
        ));
    }
    Ok(EffectSettings {
        params: [
            (
                "mode".to_owned(),
                ParamValue::Choice(mode.choice().to_owned()),
            ),
            ("strength".to_owned(), ParamValue::Number(strength)),
        ]
        .into_iter()
        .collect(),
        ..EffectSettings::default()
    })
}

/// What one run analyses: the asset, its file, the media-time range, picture size and tracker.
#[derive(Debug, Clone)]
struct Target {
    asset: MediaAsset,
    range: Range<Time>,
    long_side: u32,
    still: bool,
}

/// The checks of `start_face_blur` that need no job; the analysis target.
fn check(project: &Project, request: &Request) -> Result<Target, IpcError> {
    let invalid = |what: &str| IpcError::InvalidEdit(what.into());
    if let Action::Blur { mode, strength } = request.action {
        blur_settings(mode, strength)?;
    }
    let (track, clip) = project
        .clip(request.clip)
        .ok_or_else(|| invalid("unknown clip"))?;
    let asset = clip
        .source
        .media()
        .and_then(|id| project.media_asset(id))
        .filter(|a| clip.visual.is_some() && matches!(a.kind, MediaKind::Video | MediaKind::Image))
        .ok_or_else(|| invalid("not a video or image clip"))?;
    if project.tracks[track].locked {
        return Err(IpcError::TrackLocked("the clip's track is locked".into()));
    }
    if !Path::new(&asset.path.absolute).is_file() {
        return Err(IpcError::Unavailable("the media file is offline".into()));
    }
    let step = ANALYSIS_STEP;
    let still = asset.kind == MediaKind::Image || asset.info.duration.is_none();
    let range = match clip.source {
        _ if still => Time::ZERO..step,
        // The grid point at or before the frozen time.
        ClipSource::Freeze { source_time, .. } => {
            let k = source_time.flicks().div_euclid(step.flicks());
            Time::from_flicks(k * step.flicks())..Time::from_flicks((k + 1) * step.flicks())
        }
        _ => {
            let end = clip.source_end().unwrap_or(clip.source_in());
            // One grid step more at both ends, so interpolation at the clip edges has a neighbour.
            (clip.source_in() - step)..(end + step)
        }
    };
    if range.end - range.start > MAX_ANALYSIS {
        return Err(IpcError::Unavailable(
            "the clip's source range is longer than 60 minutes".into(),
        ));
    }
    let freeze = matches!(clip.source, ClipSource::Freeze { .. });
    Ok(Target {
        asset: asset.clone(),
        range,
        long_side: if still || freeze {
            STILL_LONG_SIDE
        } else {
            VIDEO_LONG_SIDE
        },
        still: still || freeze,
    })
}

/// Starts finding and blurring the faces of `request.clip` in `project` (the snapshot taken by
/// the command). Errors (immediate): `busy`, `invalidEdit`, `trackLocked`, `unavailable`.
pub fn start(
    jobs: &JobManager,
    env: FaceBlurEnv,
    timeline: OpenTimeline,
    request: Request,
) -> Result<JobId, IpcError> {
    let slot = Arc::clone(&env.slot);
    slot.start("a face analysis is running", |token| {
        let target = check(&timeline.project, &request)?;
        let job = JobRequest::new(JobKind::FaceBlur, JobStage::DetectingFaces);
        let clip = request.clip;
        let id = jobs.start_long(job, move |ctx| {
            let result = run(&ctx, &env, &timeline, &request, &target);
            drop(token);
            ctx.finish(result);
        });
        tracing::info!(job = %id.0, clip = %clip.0, "face blur started");
        Ok(id)
    })
}

/// The cached detections of one asset (`faces-v1.json`, design §5.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FacesCache {
    detector: String,
    /// Flicks between grid points.
    grid: i64,
    long_side: u32,
    /// Per analysed grid index: `[cx, cy, w, h, score]` per face (empty: analysed, no face).
    pub(crate) frames: BTreeMap<i64, Vec<[f32; 5]>>,
}

impl FacesCache {
    pub(crate) fn new(long_side: u32) -> Self {
        Self {
            detector: vision::DETECTOR_ID.to_owned(),
            grid: ANALYSIS_STEP.flicks(),
            long_side,
            frames: BTreeMap::new(),
        }
    }

    /// The cache of `hash`, or an empty one when absent, unreadable or made differently.
    pub(crate) fn load(cache: Option<&PreviewCache>, hash: &str, long_side: u32) -> Self {
        let fresh = Self::new(long_side);
        cache
            .and_then(|c| c.get(hash, Product::Faces))
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .filter(|c| {
                c.detector == fresh.detector && c.grid == fresh.grid && c.long_side == long_side
            })
            .unwrap_or(fresh)
    }

    pub(crate) fn save(&self, cache: Option<&PreviewCache>, hash: &str) {
        let Some(cache) = cache else { return };
        let bytes = match serde_json::to_vec(self) {
            Ok(bytes) => bytes,
            Err(err) => return tracing::warn!(%err, "face cache not serialized"),
        };
        if let Err(err) = cache.put(hash, Product::Faces, &bytes) {
            tracing::warn!(%err, "face cache not written");
        }
    }

    pub(crate) fn insert(&mut self, k: i64, found: &[Face]) {
        let list = found
            .iter()
            .map(|f| [f.center.x, f.center.y, f.size.x, f.size.y, f.score])
            .collect();
        self.frames.insert(k, list);
    }

    /// With the frames of `other` added.
    pub(crate) fn merged(mut self, other: Self) -> Self {
        self.frames.extend(other.frames);
        self
    }

    pub(crate) fn faces(&self, k: i64) -> Vec<Face> {
        self.frames
            .get(&k)
            .map(|list| {
                list.iter()
                    .map(|f| Face {
                        center: Vec2 { x: f[0], y: f[1] },
                        size: Vec2 { x: f[2], y: f[3] },
                        score: f[4],
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn media_error(err: MediaError) -> IpcError {
    match err.kind {
        MediaErrorKind::Cancelled => IpcError::Cancelled("face blur cancelled".into()),
        MediaErrorKind::FileNotFound => IpcError::Unavailable(format!("media offline: {err}")),
        MediaErrorKind::AccessDenied => IpcError::Io(err.to_string()),
        _ => IpcError::Unavailable(err.to_string()),
    }
}

/// The job body; emits the report on success. The caller clears the slot and finishes the job.
fn run(
    ctx: &JobContext,
    env: &FaceBlurEnv,
    timeline: &OpenTimeline,
    request: &Request,
    target: &Target,
) -> Result<(), IpcError> {
    let cancelled = || IpcError::Cancelled("face blur cancelled".into());
    let started = Instant::now();
    let asset = &target.asset;
    let hash = asset.fingerprint.hash.as_str();
    let cache = env.cache.as_deref();
    let mut faces = FacesCache::load(cache, hash, target.long_side);
    let indices: Vec<i64> = if target.still {
        vec![
            target
                .range
                .start
                .flicks()
                .div_euclid(ANALYSIS_STEP.flicks()),
        ]
    } else {
        grid_indices(&target.range, ANALYSIS_STEP).collect()
    };
    let total = indices.len();
    let cached = indices
        .iter()
        .filter(|k| faces.frames.contains_key(k))
        .count();
    ctx.set_progress(cached, total);

    let mut detect_time = Duration::ZERO;
    let mut decode = Duration::ZERO;
    if cached < total {
        let mut detector = (env.load)().map_err(|err| IpcError::Internal(err.to_string()))?;
        let mut done = cached;
        let mut failure: Option<VisionError> = None;
        let known: std::collections::HashSet<i64> = faces.frames.keys().copied().collect();
        let path = Path::new(&asset.path.absolute);
        // A still is decoded once at index 0 by the engine: store it under its own index.
        let still_index = indices[0];
        let result = analysis_frames(
            path,
            asset,
            target.range.clone(),
            ANALYSIS_STEP,
            target.long_side,
            &|k| known.contains(&if target.still { still_index } else { k }),
            ctx.cancel_flag(),
            &mut |k, picture| {
                let k = if target.still { still_index } else { k };
                let t = Instant::now();
                match detector.detect(picture) {
                    Ok(found) => {
                        detect_time += t.elapsed();
                        faces.insert(k, &found);
                        done += 1;
                        ctx.set_progress(done, total);
                        ControlFlow::Continue(())
                    }
                    Err(err) => {
                        failure = Some(err);
                        ControlFlow::Break(())
                    }
                }
            },
        );
        // Finished work is kept, whatever happens next.
        faces.save(cache, hash);
        let stats = result.map_err(media_error)?;
        decode = stats.decode_time;
        if let Some(err) = failure {
            return Err(IpcError::Internal(err.to_string()));
        }
    }
    if ctx.is_cancelled() {
        return Err(cancelled());
    }

    let frames: Vec<(Time, Vec<Face>)> = indices
        .iter()
        .filter(|k| faces.frames.contains_key(k))
        .map(|&k| {
            (
                Time::from_flicks(k * ANALYSIS_STEP.flicks()),
                faces.faces(k),
            )
        })
        .collect();
    let find = request.action == Action::Find;
    let options = TrackerOptions {
        split_meetings: find,
        ..if target.still {
            TrackerOptions::still()
        } else {
            TrackerOptions::default()
        }
    };
    let (tracks, meetings) = vision::track_faces_counted(&frames, &options);
    let found = tracks.len();
    let most = if find {
        MAX_FOUND_FACES
    } else {
        vision::MAX_TRACKS
    };
    let (tracks, skipped) = vision::cap_tracks(tracks, most);
    tracing::info!(
        frames = total,
        cached,
        decode_ms = decode.as_millis() as u64,
        detect_ms = detect_time.as_millis() as u64,
        tracks = found,
        elapsed_ms = started.elapsed().as_millis() as u64,
        meetings,
        "faces analysed"
    );
    match request.action {
        Action::Blur { mode, strength } => {
            let settings = blur_settings(mode, strength)?;
            blur_all(ctx, env, timeline, request.clip, settings, tracks, skipped)
        }
        Action::Find => store(
            ctx,
            timeline,
            request.clip,
            asset,
            tracks,
            skipped,
            meetings,
        ),
    }
}

/// Stores the faces in the project once no gesture is open and emits the report.
fn store(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    clip: ClipId,
    asset: &MediaAsset,
    tracks: Vec<RegionTrack>,
    skipped: u32,
    meetings: u32,
) -> Result<(), IpcError> {
    let mut report = FacesFoundReport {
        job_id: ctx.id(),
        clip,
        faces: Vec::new(),
        added: 0,
        skipped,
        meetings,
    };
    if !tracks.is_empty() {
        let stored = edit_timeline_when_idle(ctx, timeline, |doc| {
            let same_media = doc
                .project()
                .clip(clip)
                .is_some_and(|(_, c)| c.source.media() == Some(asset.id));
            if !same_media {
                return Err(CommandError::ClipNotFound(clip));
            }
            let command = AddFoundFaces::new(asset.id, tracks.clone());
            let outcome = command.outcome(doc.project());
            match doc.execute(Box::new(command)) {
                Ok(()) => Ok((outcome, true)),
                // Every face was stored before.
                Err(CommandError::NothingToEdit) => Ok((outcome, false)),
                Err(err) => Err(err),
            }
        })?;
        let Some(outcome) = stored else {
            return Err(IpcError::Cancelled("finding faces cancelled".into()));
        };
        for id in outcome.regions {
            if !report.faces.contains(&id) {
                report.faces.push(id);
            }
        }
        report.added = outcome.added as u32;
        report.skipped += outcome.skipped as u32;
    }
    ctx.host().faces_found_report(report);
    Ok(())
}

/// Blurs every track once no gesture is open and emits the report.
fn blur_all(
    ctx: &JobContext,
    env: &FaceBlurEnv,
    timeline: &OpenTimeline,
    clip: ClipId,
    settings: EffectSettings,
    tracks: Vec<RegionTrack>,
    skipped: u32,
) -> Result<(), IpcError> {
    let mut report = FaceBlurReport {
        job_id: ctx.id(),
        clip,
        effects: Vec::new(),
        skipped,
    };
    if !tracks.is_empty() {
        let added = edit_timeline_when_idle(ctx, timeline, |doc| {
            let rate = doc.project().settings.frame_rate;
            let command = AddFaceBlurs::new(
                clip,
                env.effect.clone(),
                settings.clone(),
                tracks.clone(),
                KeyframeOptions::for_rate(rate),
            );
            let ids = command.instance_ids(doc.project());
            match doc.execute(Box::new(command)) {
                Ok(()) => Ok((ids, true)),
                Err(CommandError::NothingToEdit) => Ok((Vec::new(), false)),
                Err(err) => Err(err),
            }
        })?;
        let Some(ids) = added else {
            return Err(IpcError::Cancelled("face blur cancelled".into()));
        };
        report.effects = ids;
    }
    ctx.host().face_blur_report(report);
    Ok(())
}

/// The installed `privacy-blur` with the parameters `AddFaceBlurs` keyframes, or `unavailable`.
pub fn privacy_blur(catalog: &app_core::effects::EffectCatalog) -> Result<EffectRef, IpcError> {
    use app_core::command::{PRIVACY_BLUR_CENTER, PRIVACY_BLUR_HEIGHT, PRIVACY_BLUR_WIDTH};
    let id: app_core::effects::EffectId = PRIVACY_BLUR
        .parse()
        .map_err(|_| IpcError::Internal("bad package id".into()))?;
    let manifest = catalog
        .get(&id)
        .ok_or_else(|| IpcError::Unavailable("the privacy-blur effect is not installed".into()))?;
    let params = [
        PRIVACY_BLUR_CENTER,
        PRIVACY_BLUR_WIDTH,
        PRIVACY_BLUR_HEIGHT,
        "mode",
        "strength",
    ];
    if params.iter().any(|p| manifest.param(p).is_none()) {
        return Err(IpcError::Unavailable(
            "the installed privacy-blur lacks a parameter face blur needs".into(),
        ));
    }
    Ok(EffectRef {
        id,
        version: manifest.version,
    })
}

#[cfg(test)]
mod tests;
