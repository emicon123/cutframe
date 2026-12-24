//! The jobs that measure sound and then change it (design `pro-audio.md` §5): bringing the
//! timeline or single clips to a loudness target, and learning the background noise of clips.
//!
//! - One at a time (`busy`).
//! - The edit is one undo step, made once no gesture is open, in the timeline the job started on.
//!   Clips that were deleted or locked while it measured are left out.
//! - On success `sound-job-report` comes just before `job-finished`.

use std::collections::HashMap;
use std::sync::Arc;

use app_core::command::{
    Batch, Command, HistoryLabel, ReduceNoise, ScaleClipVolumes, SetMasterVolume,
};
use app_core::props::MAX_VOLUME;
use app_core::{ClipId, Project};
use engine::audio::clip::{clip_loudness, clip_noise};
use engine::audio::loudness::{Cancelled, normalize_timeline};

use crate::ipc::IpcError;
use crate::ipc::events::SoundJobReport;
use crate::ipc::types::{JobId, JobKind, JobStage};
use crate::jobs::{
    JobContext, JobManager, JobRequest, JobSlot, OpenTimeline, edit_timeline_when_idle,
};

/// The loudness targets a job takes, LUFS.
const TARGETS: std::ops::RangeInclusive<f32> = -40.0..=-5.0;
/// The amount noise reduction is turned on with.
const DENOISE_AMOUNT: f32 = 0.5;

/// What to do.
#[derive(Debug, Clone, PartialEq)]
pub enum SoundJob {
    /// Bring the whole timeline to a loudness, LUFS, with the master volume.
    NormalizeTimeline { target: f32 },
    /// Bring each clip to a loudness, LUFS, with its volume.
    NormalizeClips { clips: Vec<ClipId>, target: f32 },
    /// Learn the background noise of each clip and turn noise reduction on.
    ReduceNoise { clips: Vec<ClipId> },
}

impl From<Cancelled> for IpcError {
    fn from(_: Cancelled) -> Self {
        Self::Cancelled("sound job cancelled".into())
    }
}

/// Starts `job` on `timeline` (the main one for [`SoundJob::NormalizeTimeline`]). Errors
/// (immediate): `busy`, `invalidEdit` (a target out of range, no clip with sound on an unlocked
/// track).
pub fn start(
    slot: &Arc<JobSlot>,
    jobs: &JobManager,
    timeline: OpenTimeline,
    mut job: SoundJob,
) -> Result<JobId, IpcError> {
    if let SoundJob::NormalizeTimeline { target } | SoundJob::NormalizeClips { target, .. } = &job
        && !TARGETS.contains(target)
    {
        return Err(IpcError::InvalidEdit("loudness target out of range".into()));
    }
    let (kind, stage) = match &mut job {
        SoundJob::NormalizeTimeline { .. } => {
            (JobKind::LoudnessNormalization, JobStage::MeasuringLoudness)
        }
        SoundJob::NormalizeClips { clips, .. } => {
            keep_editable(&timeline.project, clips)?;
            (JobKind::LoudnessNormalization, JobStage::MeasuringLoudness)
        }
        SoundJob::ReduceNoise { clips } => {
            keep_editable(&timeline.project, clips)?;
            (JobKind::NoiseReduction, JobStage::AnalysingNoise)
        }
    };
    slot.start("a sound job is running", |token| {
        Ok(jobs.start(JobRequest::new(kind, stage), move |ctx| {
            let result = run(&ctx, &timeline, &job).map(|report| {
                ctx.host().sound_job_report(report);
            });
            drop(token);
            ctx.finish(result);
        }))
    })
}

/// Whether `clip` has sound that can be edited.
fn editable(project: &Project, clip: ClipId) -> bool {
    project
        .clip(clip)
        .is_some_and(|(track, clip)| clip.audio.is_some() && !project.tracks[track].locked)
}

/// Leaves each editable clip once.
fn keep_editable(project: &Project, clips: &mut Vec<ClipId>) -> Result<(), IpcError> {
    let mut seen = std::collections::HashSet::new();
    clips.retain(|&clip| seen.insert(clip) && editable(project, clip));
    if clips.is_empty() {
        return Err(IpcError::InvalidEdit("no clip with sound to edit".into()));
    }
    Ok(())
}

fn run(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    job: &SoundJob,
) -> Result<SoundJobReport, IpcError> {
    match job {
        SoundJob::NormalizeTimeline { target } => normalize_whole(ctx, timeline, *target),
        SoundJob::NormalizeClips { clips, target } => {
            let levels = measure(ctx, clips, |clip, progress| {
                clip_loudness(&timeline.project, clip, progress, ctx.cancel_flag())
            })?;
            let factors = levels
                .into_iter()
                .map(|(clip, level)| (clip, 10f32.powf((target - level) / 20.0)))
                .collect();
            edit_clips(ctx, timeline, clips.len(), &factors, |factors| {
                Box::new(ScaleClipVolumes::new(factors))
            })
        }
        SoundJob::ReduceNoise { clips } => {
            let profiles = measure(ctx, clips, |clip, progress| {
                clip_noise(&timeline.project, clip, progress, ctx.cancel_flag())
            })?;
            edit_clips(ctx, timeline, clips.len(), &profiles, |profiles| {
                Box::new(ReduceNoise::new(profiles, DENOISE_AMOUNT))
            })
        }
    }
}

fn normalize_whole(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    target: f32,
) -> Result<SoundJobReport, IpcError> {
    let progress = &mut |done, total| ctx.set_progress(done as usize, total as usize);
    let found = normalize_timeline(&timeline.project, target, progress, ctx.cancel_flag())?;
    let mut report = SoundJobReport {
        job_id: ctx.id(),
        changed: 0,
        skipped: 0,
        limited: 0,
        integrated: found.map(|f| f.integrated),
    };
    let Some(found) = found else {
        return Ok(report);
    };
    let changed = edit_timeline_when_idle(ctx, timeline, |doc| {
        let command = SetMasterVolume::new(found.master_volume);
        if !command.changes(doc.project())? {
            return Ok((0, false));
        }
        let commands: Vec<Box<dyn Command>> = vec![Box::new(command)];
        doc.execute(Box::new(Batch::new(
            HistoryLabel::NormalizeLoudness,
            commands,
        )))?;
        Ok((1, true))
    })?;
    report.changed = changed.ok_or(Cancelled)?;
    Ok(report)
}

/// Measures every clip with `one`; the clips it says `None` for are left out. The progress counts
/// every clip as long as the others.
fn measure<T>(
    ctx: &JobContext,
    clips: &[ClipId],
    mut one: impl FnMut(ClipId, &mut dyn FnMut(u64, u64)) -> Result<Option<T>, Cancelled>,
) -> Result<HashMap<ClipId, T>, IpcError> {
    /// Steps of the progress per clip.
    const STEPS: u64 = 1_000;
    let mut found = HashMap::new();
    for (i, &clip) in clips.iter().enumerate() {
        let measured = one(clip, &mut |done, total| {
            let step = i as u64 * STEPS + done * STEPS / total.max(1);
            ctx.set_progress(step as usize, clips.len() * STEPS as usize);
        })?;
        if let Some(measured) = measured {
            found.insert(clip, measured);
        }
    }
    Ok(found)
}

/// Applies `command` to the clips of `values` that are still there and editable. `asked`: the
/// clips the job was started for.
fn edit_clips<T: Clone>(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    asked: usize,
    values: &HashMap<ClipId, T>,
    command: impl Fn(HashMap<ClipId, T>) -> Box<dyn Command>,
) -> Result<SoundJobReport, IpcError> {
    let edited = edit_timeline_when_idle(ctx, timeline, |doc| {
        let mut values = values.clone();
        values.retain(|&clip, _| editable(doc.project(), clip));
        if values.is_empty() {
            return Ok(((0, 0), false));
        }
        let clips: Vec<ClipId> = values.keys().copied().collect();
        doc.execute(command(values))?;
        let limited = clips.iter().filter(|&&c| at_top(doc.project(), c));
        Ok(((clips.len(), limited.count()), true))
    })?;
    let (changed, limited) = edited.ok_or(Cancelled)?;
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    Ok(SoundJobReport {
        job_id: ctx.id(),
        changed: count(changed),
        skipped: count(asked - changed),
        limited: count(limited),
        integrated: None,
    })
}

/// Whether the volume of `clip` is at the top of its range.
fn at_top(project: &Project, clip: ClipId) -> bool {
    let audio = project.clip(clip).and_then(|(_, clip)| clip.audio.as_ref());
    audio.is_some_and(|audio| {
        let volume = &audio.volume;
        if volume.keyframes.is_empty() {
            volume.value >= MAX_VOLUME
        } else {
            volume.keyframes.iter().any(|k| k.value >= MAX_VOLUME)
        }
    })
}

#[cfg(test)]
mod tests;
