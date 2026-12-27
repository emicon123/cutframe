//! Beat detection in the shell (design `beats.md` §6): finds the beats of a clip's sound and
//! writes them as beat markers on the clip, as one undo step (`detectBeats`).
//!
//! - **The job** (a below-normal thread, one at a time: `busy`) mixes the clip alone, with its
//!   speed and trims but without volume, fades, effects or anything of its track, so what the user
//!   did to the sound does not change the beats.
//! - On success `beat-detection-report` comes just before `job-finished`. Without a steady beat
//!   nothing is written and the report says 0.
//! - A clip that was trimmed, retimed or deleted meanwhile ends the job `stale`: the beats would
//!   be in the wrong places. Moving it is fine.

use std::sync::Arc;

use app_core::beats::detect_beats;
use app_core::command::SetBeatMarkers;
use app_core::{Animated, AudioProps, Clip, ClipId, Project, Time, Track, TrackKind};
use engine::beats::onset_strength;
use engine::speech::Cancelled;

use crate::captions::MAX_TRANSCRIPTION;
use crate::ipc::IpcError;
use crate::ipc::events::BeatDetectionReport;
use crate::ipc::types::{JobId, JobKind, JobStage};
use crate::jobs::{
    JobContext, JobManager, JobRequest, JobSlot, OpenTimeline, edit_timeline_when_idle,
};

/// The running beat detection, if any.
pub type BeatSlot = JobSlot;

/// Starts looking for the beats of `clip`. Errors (immediate): `busy`, `invalidEdit` (unknown
/// clip, no sound, over 60 minutes), `trackLocked`.
pub fn start(
    jobs: &JobManager,
    slot: &Arc<BeatSlot>,
    timeline: OpenTimeline,
    clip: ClipId,
) -> Result<JobId, IpcError> {
    slot.start("a beat detection is running", |token| {
        let invalid = |what: &str| IpcError::InvalidEdit(what.into());
        let project = &timeline.project;
        let (track, music) = project.clip(clip).ok_or_else(|| invalid("unknown clip"))?;
        if music.audio.is_none() {
            return Err(invalid("the clip has no sound"));
        }
        if music.duration > MAX_TRANSCRIPTION {
            return Err(invalid("the clip is longer than 60 minutes"));
        }
        if project.tracks[track].locked {
            return Err(IpcError::TrackLocked("the clip's track is locked".into()));
        }
        let heard = only(project, music);
        let music = music.clone();
        let job = JobRequest::new(JobKind::BeatDetection, JobStage::DetectingBeats);
        Ok(jobs.start_long(job, move |ctx| {
            let result = run(&ctx, &timeline, &music, &heard);
            drop(token);
            ctx.finish(result);
        }))
    })
}

/// `project` with nothing but `clip` at 0, its sound untouched but for its speed and channels.
pub(crate) fn only(project: &Project, clip: &Clip) -> Project {
    let mut clip = clip.clone();
    clip.start = Time::ZERO;
    clip.audio = clip.audio.as_ref().map(|audio| AudioProps {
        volume: Animated::constant(1.0),
        preserve_pitch: audio.preserve_pitch,
        channels: audio.channels,
        ..AudioProps::default()
    });
    (clip.link, clip.group, clip.transition) = (None, None, None);
    let mut project = project.clone();
    project.master_volume = 1.0;
    let main = project.main_track;
    project.tracks.retain(|track| track.id == main);
    for track in &mut project.tracks {
        track.clips.clear();
    }
    let mut track = Track::new(TrackKind::Audio, "");
    track.clips.push(clip);
    project.tracks.push(track);
    project
}

/// Whether `now` sounds at the same times as `heard`, wherever it is on the timeline.
pub(crate) fn same_timing(now: &Clip, heard: &Clip) -> bool {
    now.duration == heard.duration && now.source == heard.source
}

/// The tempo of `beats`: the median distance, in beats per minute.
fn tempo(beats: &[Time]) -> Option<f32> {
    let mut steps: Vec<Time> = beats.windows(2).map(|pair| pair[1] - pair[0]).collect();
    steps.sort_unstable();
    let middle = steps.get(steps.len() / 2)?.as_seconds_f64();
    (middle > 0.0).then(|| (60.0 / middle) as f32)
}

fn run(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    music: &Clip,
    heard: &Project,
) -> Result<(), IpcError> {
    let cancelled = || IpcError::Cancelled("beat detection cancelled".into());
    let started = std::time::Instant::now();
    let onsets = onset_strength(heard, ctx.cancel_flag(), &mut |done, total| {
        ctx.set_progress(done as usize, total as usize);
    })
    .map_err(|Cancelled| cancelled())?;
    let mut beats = detect_beats(&onsets);
    beats.retain(|&beat| beat <= music.duration);
    let bpm = tempo(&beats);
    tracing::info!(beats = beats.len(), bpm, elapsed = ?started.elapsed(), "beats detected");
    if ctx.is_cancelled() {
        return Err(cancelled());
    }
    if !beats.is_empty() {
        let written = edit_timeline_when_idle(ctx, timeline, |doc| {
            let same = doc
                .project()
                .clip(music.id)
                .is_some_and(|(_, now)| same_timing(now, music));
            if same {
                doc.execute(Box::new(SetBeatMarkers::new(music.id, &beats)))?;
            }
            Ok((same, same))
        })?
        .ok_or_else(cancelled)?;
        if !written {
            return Err(IpcError::Stale(
                "the clip was changed during the beat detection".into(),
            ));
        }
    }
    ctx.host().beat_detection_report(BeatDetectionReport {
        job_id: ctx.id(),
        clip: music.id,
        beats: beats.len() as u32,
        bpm,
    });
    Ok(())
}

#[cfg(test)]
mod tests;
