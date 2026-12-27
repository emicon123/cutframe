//! Syncing clips by their sound in the shell (design `audio-sync.md` §5): listens to the selected
//! clips, finds where those that move lie in those that stay, and moves them as one undo step
//! (`syncByAudio`).
//!
//! - **The job** (a below-normal thread, one at a time: `busy`) hears every clip alone, with its
//!   speed and trims but without volume, fades and effects, as the beat detection does.
//! - On success `audio-sync-report` comes just before `job-finished`, also when nothing matched.
//! - A clip that was trimmed, retimed or deleted meanwhile ends the job `stale`. Moving one is
//!   fine: the offsets count from the clips that stay.

use std::sync::Arc;

use app_core::command::{CommandError, SyncClips, SyncPlan, SyncTo, sync_plan};
use app_core::{Clip, ClipId, Time};
use engine::audio_sync::{SyncMatch, SyncSound, find_offset};
use engine::speech::Cancelled;

use crate::beats::{only, same_timing};
use crate::ipc::IpcError;
use crate::ipc::events::AudioSyncReport;
use crate::ipc::types::{JobId, JobKind, JobStage};
use crate::jobs::{
    JobContext, JobManager, JobRequest, JobSlot, OpenTimeline, edit_timeline_when_idle,
};

/// The running sync, if any.
pub type SyncSlot = JobSlot;

/// The longest clip compared: a recorder may run through a whole session.
const MAX_CLIP: Time = Time::from_seconds(3 * 60 * 60);

/// Starts syncing `clips`. Errors (immediate): `busy`, `invalidEdit` (unknown clip, nothing to
/// sync, a clip over 3 h).
pub fn start(
    jobs: &JobManager,
    slot: &Arc<SyncSlot>,
    timeline: OpenTimeline,
    clips: &[ClipId],
) -> Result<JobId, IpcError> {
    slot.start("clips are being synced", |token| {
        let invalid = |what: &str| IpcError::InvalidEdit(what.into());
        let plan = sync_plan(&timeline.project, clips).map_err(|err| match err {
            CommandError::NothingToEdit => invalid("no clips to sync by their sound"),
            other => other.into(),
        })?;
        let clip = |&id: &ClipId| timeline.project.clip(id).expect("planned").1.clone();
        let heard: Vec<Clip> = plan.fixed.iter().chain(&plan.moving).map(clip).collect();
        if heard.iter().any(|c| c.duration > MAX_CLIP) {
            return Err(invalid("a clip is longer than 3 hours"));
        }
        let job = JobRequest::new(JobKind::AudioSync, JobStage::ComparingSounds);
        Ok(jobs.start_long(job, move |ctx| {
            let result = run(&ctx, &timeline, &plan, &heard);
            drop(token);
            ctx.finish(result);
        }))
    })
}

/// Listens to one clip after another, counting the progress over all of them.
struct Listener<'a> {
    ctx: &'a JobContext,
    timeline: &'a OpenTimeline,
    done: u64,
    total: u64,
}

impl Listener<'_> {
    fn listen(&mut self, clip: &Clip) -> Result<SyncSound, Cancelled> {
        let (ctx, before, all) = (self.ctx, self.done, self.total);
        let mut heard = 0;
        let sound = SyncSound::listen(
            &only(&self.timeline.project, clip),
            ctx.cancel_flag(),
            &mut |done, _| {
                heard = done;
                ctx.set_progress((before + done) as usize, all as usize);
            },
        )?;
        self.done += heard;
        Ok(sound)
    }
}

/// Where the clips of `plan` that move belong, with their match, and those without one.
#[allow(clippy::type_complexity)]
fn compare(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    plan: &SyncPlan,
    heard: &[Clip],
) -> Result<(Vec<(SyncTo, SyncMatch)>, Vec<ClipId>), Cancelled> {
    let samples = |c: &Clip| {
        let seconds = c.duration.as_seconds_f64();
        (seconds * f64::from(engine::speech::SPEECH_SAMPLE_RATE)) as u64
    };
    let mut listener = Listener {
        ctx,
        timeline,
        done: 0,
        total: heard.iter().map(samples).sum(),
    };
    let (fixed, moving) = heard.split_at(plan.fixed.len());
    let fixed: Vec<(ClipId, SyncSound)> = fixed
        .iter()
        .map(|clip| Ok((clip.id, listener.listen(clip)?)))
        .collect::<Result<_, Cancelled>>()?;
    let (mut found, mut unmatched) = (Vec::new(), Vec::new());
    for clip in moving {
        let sound = listener.listen(clip)?;
        let mut best: Option<(SyncTo, SyncMatch)> = None;
        for (id, other) in &fixed {
            let Some(at) = find_offset(other, &sound, ctx.cancel_flag())? else {
                continue;
            };
            if best.is_none_or(|(_, b)| b.strength < at.strength) {
                let place = SyncTo {
                    clip: clip.id,
                    fixed: *id,
                    offset: at.offset,
                };
                best = Some((place, at));
            }
        }
        match best {
            Some(place) => found.push(place),
            None => unmatched.push(clip.id),
        }
    }
    Ok((found, unmatched))
}

fn run(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    plan: &SyncPlan,
    heard: &[Clip],
) -> Result<(), IpcError> {
    let cancelled = || IpcError::Cancelled("sync by audio cancelled".into());
    let started = std::time::Instant::now();
    let (found, unmatched) =
        compare(ctx, timeline, plan, heard).map_err(|Cancelled| cancelled())?;
    if ctx.is_cancelled() {
        return Err(cancelled());
    }
    let elapsed = started.elapsed();
    tracing::info!(
        ?found,
        unmatched = unmatched.len(),
        ?elapsed,
        "clips compared by sound"
    );
    let mut trimmed = 0;
    if !found.is_empty() {
        let places: Vec<SyncTo> = found.iter().map(|(place, _)| *place).collect();
        let written = edit_timeline_when_idle(ctx, timeline, |doc| {
            let length = |project: &app_core::Project, id| project.clip(id).map(|c| c.1.duration);
            let same = heard.iter().all(|clip| {
                let now = doc.project().clip(clip.id);
                now.is_some_and(|(_, now)| same_timing(now, clip))
            });
            if !same {
                return Ok((None, false));
            }
            match doc.execute(Box::new(SyncClips::new(places.clone()))) {
                Ok(()) => {
                    let cut = |c: &&Clip| length(doc.project(), c.id) != Some(c.duration);
                    Ok((Some(heard.iter().filter(cut).count() as u32), true))
                }
                // All of them were in sync.
                Err(CommandError::NothingToEdit) => Ok((Some(0), false)),
                Err(err) => Err(err),
            }
        })?
        .ok_or_else(cancelled)?;
        trimmed = written.ok_or_else(|| {
            IpcError::Stale("a clip was changed while the sounds were compared".into())
        })?;
    }
    ctx.host().audio_sync_report(AudioSyncReport {
        job_id: ctx.id(),
        synced: found.iter().map(|(place, _)| place.clip).collect(),
        unmatched,
        trimmed,
        drift: found
            .iter()
            .map(|(_, at)| at.drift)
            .max()
            .unwrap_or(Time::ZERO),
    });
    Ok(())
}

#[cfg(test)]
mod tests;
