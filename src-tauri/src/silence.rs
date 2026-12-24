//! Finding and cutting the pauses of a track in the shell (design `speech-tools.md` §6.1).
//!
//! - **The job** (a below-normal thread, one at a time: `busy`) mixes only the speech of a track,
//!   without the track and master volumes, into a loudness envelope and keeps it here. On success
//!   `silence-analysis-report` comes just before `job-finished`.
//! - **Detecting** is instant and runs on every slider step; **removing** is one
//!   `RemoveTimeRanges`.
//! - An analysis is **stale** when the tracks it would cut are no longer the ones it heard, not
//!   when the revision grew: unrelated edits keep it, and undoing an edit makes it valid again.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use app_core::command::{CutKind, RemoveTimeRanges, cut_scope};
use app_core::silence::{detect_silences, speech_clips, suggest_threshold};
use app_core::time::merge_ranges;
use app_core::{Clip, ClipId, Project, SilenceSettings, TimeRange, TrackId};
use engine::speech::{Cancelled, speech_envelope};

use crate::captions::MAX_TRANSCRIPTION;
use crate::ipc::IpcError;
use crate::ipc::events::SilenceAnalysisReport;
use crate::ipc::types::{JobId, JobKind, JobStage};
use crate::jobs::{JobContext, JobManager, JobRequest, JobSlot, OpenTimeline};

/// What the last analysis heard.
#[derive(Debug)]
struct SilenceAnalysis {
    /// The timeline as it was heard.
    timeline: OpenTimeline,
    track: TrackId,
    envelope: Vec<f32>,
    /// The sorted, merged spans of the speech clips.
    covered: Vec<TimeRange>,
}

impl SilenceAnalysis {
    /// Whether `project`, open at `path`, still sounds as it was heard.
    fn matches(&self, project: &Project, path: &[ClipId]) -> bool {
        let heard = &self.timeline.project;
        project.id == heard.id
            && path == self.timeline.path
            && project.settings.frame_rate == heard.settings.frame_rate
            && scope(project, self.track)
                .is_some_and(|now| scope(heard, self.track).is_some_and(|then| now == then))
    }
}

/// The tracks a cut along `track` can touch (its scope together with the main track) as far as
/// they decide what is heard: whether they sound at all, and their clips.
fn scope(project: &Project, track: TrackId) -> Option<Vec<(TrackId, bool, &[Clip])>> {
    let ids = cut_scope(project, &[track, project.main_track]).ok()?;
    ids.into_iter()
        .map(|id| {
            let track = project.track(id)?;
            Some((id, !track.muted && track.volume > 0.0, &track.clips[..]))
        })
        .collect()
}

/// The running analysis and the result of the last one.
#[derive(Debug, Default)]
pub struct SilenceState {
    slot: Arc<JobSlot>,
    analysis: Arc<Mutex<Option<SilenceAnalysis>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cancelled() -> IpcError {
    IpcError::Cancelled("silence analysis cancelled".into())
}

/// The answer when no analysis matches the open timeline.
pub fn stale() -> IpcError {
    IpcError::Stale("no silence analysis of the open timeline".into())
}

impl SilenceState {
    /// Starts analysing the speech of `track` in `timeline`. Errors (immediate): `busy`,
    /// `invalidEdit` (nothing to hear on the track, a timeline over 60 minutes).
    pub fn start(
        &self,
        jobs: &JobManager,
        timeline: OpenTimeline,
        track: TrackId,
    ) -> Result<JobId, IpcError> {
        self.slot.start("a silence analysis is running", |token| {
            let project = &timeline.project;
            let speech = speech_clips(project, track);
            if speech.is_empty() {
                return Err(IpcError::InvalidEdit("nothing to hear on the track".into()));
            }
            if project.duration() > MAX_TRANSCRIPTION {
                return Err(IpcError::InvalidEdit(
                    "the timeline is longer than 60 minutes".into(),
                ));
            }
            let analysis = Arc::clone(&self.analysis);
            let job = JobRequest::new(JobKind::SilenceAnalysis, JobStage::AnalysingSpeech);
            Ok(jobs.start_long(job, move |ctx| {
                let result = run(&ctx, timeline, track, &speech, &analysis);
                drop(token);
                ctx.finish(result);
            }))
        })
    }

    /// The pauses of the analysed track. Errors: `stale`, `invalidEdit` (settings out of range).
    pub fn detect(
        &self,
        open: &OpenTimeline,
        settings: &SilenceSettings,
    ) -> Result<Vec<TimeRange>, IpcError> {
        if !settings.is_valid() {
            return Err(IpcError::InvalidEdit(
                "silence settings out of range".into(),
            ));
        }
        let analysis = lock(&self.analysis);
        let analysis = analysis
            .as_ref()
            .filter(|a| a.matches(&open.project, &open.path))
            .ok_or_else(stale)?;
        Ok(detect_silences(
            &analysis.envelope,
            &analysis.covered,
            settings,
            open.project.settings.frame_rate,
        ))
    }

    /// The command that cuts `ranges` out of the analysed track, if `project`, open at `path`, is
    /// still the one analysed.
    pub fn removal(
        &self,
        project: &Project,
        path: &[ClipId],
        ranges: Vec<TimeRange>,
        cut_main: bool,
    ) -> Option<RemoveTimeRanges> {
        let track = lock(&self.analysis)
            .as_ref()
            .filter(|a| a.matches(project, path))?
            .track;
        let mut tracks = vec![track];
        if cut_main && track != project.main_track {
            tracks.push(project.main_track);
        }
        let kind = CutKind::Silences;
        Some(RemoveTimeRanges::new(ranges, tracks, Vec::new(), kind))
    }

    /// Asks a running analysis to stop (quit).
    pub fn cancel(&self, jobs: &JobManager) {
        self.slot.cancel(jobs);
    }

    /// Another project was opened: its predecessor's analysis is of no use.
    pub fn clear(&self, jobs: &JobManager) {
        // First, so a job about to store its result sees it (`run` looks under the lock).
        self.cancel(jobs);
        *lock(&self.analysis) = None;
    }
}

/// `project` with nothing but the clips `speech`, at the volume of the clips alone: the level of
/// a track must not move the threshold.
fn only_speech(project: &Project, speech: &HashSet<ClipId>) -> Project {
    let mut project = project.clone();
    project.master_volume = 1.0;
    for track in &mut project.tracks {
        track.volume = 1.0;
        track.clips.retain(|c| speech.contains(&c.id));
    }
    project
}

fn run(
    ctx: &JobContext,
    timeline: OpenTimeline,
    track: TrackId,
    speech: &[ClipId],
    analysis: &Mutex<Option<SilenceAnalysis>>,
) -> Result<(), IpcError> {
    let started = std::time::Instant::now();
    let heard = only_speech(&timeline.project, &speech.iter().copied().collect());
    let covered = merge_ranges(
        heard
            .clips()
            .map(|c| TimeRange::new(c.start, c.end()))
            .collect(),
    );
    let envelope = speech_envelope(&heard, ctx.cancel_flag(), &mut |done, total| {
        ctx.set_progress(done as usize, total as usize);
    })
    .map_err(|Cancelled| cancelled())?;
    let suggested_threshold_db = suggest_threshold(&envelope, &covered);
    tracing::info!(
        windows = envelope.len(),
        suggested_threshold_db,
        elapsed = ?started.elapsed(),
        "speech analysed"
    );
    {
        let mut kept = lock(analysis);
        if ctx.is_cancelled() {
            return Err(cancelled());
        }
        *kept = Some(SilenceAnalysis {
            timeline,
            track,
            envelope,
            covered,
        });
    }
    ctx.host().silence_analysis_report(SilenceAnalysisReport {
        job_id: ctx.id(),
        track,
        suggested_threshold_db,
    });
    Ok(())
}

#[cfg(test)]
mod tests;
