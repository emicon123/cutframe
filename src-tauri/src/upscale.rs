//! Making a clip's video twice as large (F4.05, ADR-0019, design `video-upscaling.md` §5.2).
//!
//! - **One run at a time** ([`JobSlot`], `busy`); quit cancels it without asking.
//! - **The job** (its own below-normal thread, stage `upscaling`) waits while something plays, is edited or
//!   exported. It works on a GPU device of its own ([`Setup`]) and needs a hardware GPU.
//! - The finished file goes into the generated-media folder and becomes project media, and the clip shows
//!   it, as one undoable edit (`upscale`). On cancel or failure the file is deleted and the project is
//!   untouched.
//! - If the clip shows other media meanwhile, or the file was relinked to another one, the job ends `stale`.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_core::command::ApplyUpscale;
use app_core::media::{MediaKind, MediaPath, VideoStreamInfo};
use app_core::{ClipId, ClipSource, MediaAsset, MediaId, Project, Time, Upscale, UpscaleId};
use engine::export::output::free_space;
use engine::export::plan::VideoCodec;
use engine::media::upscaled::{UpscaleOffer, UpscaledError, make_upscaled, offer};
use engine::media::{MediaError, MediaErrorKind};
use engine::render::GpuContext;
use engine::upscale::UpscaleModel;

use crate::derived::Observer;
use crate::export::EncoderProbe;
use crate::generated_media::{Locations, reserve_path};
use crate::import::{FileResult, probe_file};
use crate::ipc::IpcError;
use crate::ipc::types::{JobId, JobKind, JobStage};
use crate::jobs::{
    JobContext, JobManager, JobRequest, JobSlot, OpenTimeline, edit_timeline_when_idle,
};

/// The longest source range one run works on.
const MAX_RANGE: Time = Time::from_seconds(5 * 60);
/// Worked on beyond what the clip shows, so that small trims need no new run.
const SPARE: Time = Time::from_seconds(1);
/// Left free on the volume.
const SPARE_BYTES: u64 = 1_000_000_000;

/// Makes the e2e build use the real model and need a hardware GPU.
const REAL_MODEL_ENV: &str = "CUTFRAME_E2E_REAL_UPSCALE";

/// The running upscale, if any.
pub type UpscaleSlot = JobSlot;

/// The job's own GPU device, and the model.
type Tools = (Arc<GpuContext>, UpscaleModel);

/// What the job needs from the computer; tests and the e2e build have their own.
#[derive(Clone)]
pub struct Setup {
    /// `unavailable` without a hardware GPU.
    open: fn() -> Result<Tools, IpcError>,
    /// Free bytes on the volume of a folder, if known.
    free_space: fn(&Path) -> Option<u64>,
}

impl Setup {
    /// The e2e build has a tiny model that also runs without a hardware GPU, unless [`REAL_MODEL_ENV`]
    /// is set (manual checks).
    pub fn system() -> Self {
        let open = if crate::e2e::ENABLED && std::env::var_os(REAL_MODEL_ENV).is_none() {
            open_synthetic
        } else {
            open_hardware
        };
        Self { open, free_space }
    }
}

fn gpu_error(err: impl std::fmt::Display) -> IpcError {
    IpcError::Unavailable(format!("the GPU: {err}"))
}

fn open_hardware() -> Result<Tools, IpcError> {
    let gpu = GpuContext::new().map_err(gpu_error)?;
    if gpu.info().software {
        return Err(IpcError::Unavailable("no hardware GPU".into()));
    }
    let model = UpscaleModel::embedded().map_err(|err| IpcError::Internal(err.to_string()))?;
    Ok((Arc::new(gpu), model))
}

fn open_synthetic() -> Result<Tools, IpcError> {
    let gpu = GpuContext::new().map_err(gpu_error)?;
    Ok((Arc::new(gpu), UpscaleModel::synthetic(16, 1, 1)))
}

fn invalid(what: &str) -> IpcError {
    IpcError::InvalidEdit(what.into())
}

fn unavailable(what: &str) -> IpcError {
    IpcError::Unavailable(what.into())
}

fn cancelled() -> IpcError {
    IpcError::Cancelled("upscaling cancelled".into())
}

#[derive(Debug, Clone)]
struct Target {
    clip: ClipId,
    asset: MediaAsset,
    video: VideoStreamInfo,
    offer: UpscaleOffer,
    /// Media time worked on.
    range: Range<Time>,
}

impl Target {
    fn of(project: &Project, id: ClipId) -> Result<Self, IpcError> {
        let (track, clip) = project.clip(id).ok_or_else(|| invalid("unknown clip"))?;
        let (ClipSource::Media { media, .. } | ClipSource::Freeze { media, .. }) = clip.source
        else {
            return Err(invalid("not a video media clip"));
        };
        let asset = project
            .media_asset(media)
            .filter(|a| clip.visual.is_some() && a.kind == MediaKind::Video)
            .ok_or_else(|| invalid("not a video media clip"))?;
        if project.tracks[track].locked {
            return Err(IpcError::TrackLocked("the clip's track is locked".into()));
        }
        let refused = || unavailable("this video cannot be made larger");
        let offer = offer(&asset.info).ok_or_else(refused)?;
        let video = asset.info.video.clone().ok_or_else(refused)?;
        if !Path::new(&asset.path.absolute).is_file() {
            return Err(unavailable("the media file is offline"));
        }
        let length = asset.info.duration.unwrap_or(Time::ZERO);
        let used = clip.source_in()..clip.source_end().unwrap_or(clip.source_in());
        if used.end - used.start > MAX_RANGE {
            return Err(unavailable("the clip's source range is too long"));
        }
        let range = (used.start - SPARE).max(Time::ZERO)..(used.end + SPARE).min(length);
        if range.start >= range.end {
            return Err(refused());
        }
        Ok(Self {
            clip: id,
            asset: asset.clone(),
            video,
            offer,
            range,
        })
    }

    /// What the volume must have free: the file at the encoder's peak rate, and some to spare.
    fn needed_bytes(&self) -> u64 {
        let minutes = (self.range.end - self.range.start).as_seconds_f64() / 60.0;
        (self.offer.bytes_per_minute as f64 * minutes * 1.5) as u64 + SPARE_BYTES
    }
}

/// Deletes the file unless it was kept.
struct Partial(Option<PathBuf>);

impl Drop for Partial {
    fn drop(&mut self) {
        if let Some(path) = self.0.take()
            && let Err(err) = std::fs::remove_file(&path)
        {
            tracing::warn!(path = %path.display(), %err, "cannot delete an unfinished video");
        }
    }
}

/// Starts making what `clip` shows larger. Errors (immediate): `busy`, `invalidEdit`, `trackLocked`,
/// `unavailable`, `diskFull`.
pub fn start(
    jobs: &JobManager,
    slot: Arc<UpscaleSlot>,
    probe: Arc<EncoderProbe>,
    setup: Setup,
    timeline: OpenTimeline,
    locations: Locations,
    clip: ClipId,
) -> Result<JobId, IpcError> {
    slot.start("a video is being made larger", |token| {
        let target = Target::of(&timeline.project, clip)?;
        let folder = locations.patches_dir();
        let needed = target.needed_bytes();
        if (setup.free_space)(&folder).is_some_and(|free| free < needed) {
            return Err(IpcError::DiskFull(format!("the file needs {needed} bytes")));
        }
        // The job waits for the result.
        probe.report_or_start(jobs);
        let job = JobRequest::new(JobKind::Upscale, JobStage::Upscaling)
            .subject(Some(target.asset.file_name().to_owned()));
        Ok(jobs.start_long(job, move |ctx| {
            let result = run(&ctx, &probe, &setup, &timeline, &folder, &target);
            drop(token);
            ctx.finish(result);
        }))
    })
}

fn media_error(err: MediaError) -> IpcError {
    match err.kind {
        MediaErrorKind::Cancelled => cancelled(),
        MediaErrorKind::AccessDenied => IpcError::Io(err.to_string()),
        _ => IpcError::Unavailable(err.to_string()),
    }
}

fn upscaled_error(err: UpscaledError) -> IpcError {
    let message = err.to_string();
    match err {
        UpscaledError::Cancelled => cancelled(),
        UpscaledError::Media(err) => media_error(err),
        UpscaledError::NotEligible | UpscaledError::Encoder(_) => IpcError::Unavailable(message),
        UpscaledError::DiskFull => IpcError::DiskFull(message),
        UpscaledError::Io(_) => IpcError::Io(message),
        UpscaledError::Upscale(_) => IpcError::Internal(message),
    }
}

fn run(
    ctx: &JobContext,
    probe: &EncoderProbe,
    setup: &Setup,
    timeline: &OpenTimeline,
    folder: &Path,
    target: &Target,
) -> Result<(), IpcError> {
    let encoders = probe
        .wait(|| ctx.is_cancelled())
        .ok_or_else(cancelled)?
        .candidates(VideoCodec::H264, None);
    let (gpu, model) = (setup.open)()?;

    let asset = &target.asset;
    let stem = Path::new(&asset.path.absolute)
        .file_stem()
        .map_or_else(|| "video".into(), |s| s.to_string_lossy().into_owned());
    let path = reserve_path(folder, &format!("{stem} upscaled"), "mp4")
        .map_err(|err| IpcError::Io(err.to_string()))?;
    let mut partial = Partial(Some(path.clone()));
    let range = target.range.clone();
    let observer = Observer(ctx);
    let made = make_upscaled(&gpu, &model, asset, range, &encoders, &path, &observer)
        .map_err(upscaled_error)?;
    let enhanced = match probe_file(&path, ctx) {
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
    let upscale = Upscale {
        id: UpscaleId::new(),
        media: asset.id,
        source_hash: asset.fingerprint.hash.clone(),
        enhanced: enhanced.id,
        start: made.start,
        // The last frame stays up to the end of the media, however long its sound is.
        end: made.end.max(target.range.end),
        picture: (target.video.width, target.video.height),
        output: made.size,
    };
    edit_timeline_when_idle(ctx, timeline, |doc| {
        let project = doc.project();
        let same = project
            .clip(target.clip)
            .is_some_and(|(_, c)| c.source.media() == Some(asset.id))
            && project
                .media_asset(asset.id)
                .is_some_and(|m| m.fingerprint.hash == upscale.source_hash);
        if !same {
            return Ok((false, false));
        }
        let command = ApplyUpscale::new(target.clip, upscale.clone(), enhanced.clone());
        doc.execute(Box::new(command))?;
        Ok((true, true))
    })?
    .ok_or_else(cancelled)?
    .then_some(())
    .ok_or_else(|| IpcError::Stale("the clip changed while its video was made larger".into()))?;
    partial.0 = None;
    Ok(())
}

#[cfg(test)]
mod tests;
