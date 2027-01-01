//! The `measureLoudness` job (design `audio-polish.md` §5.2.3): the whole timeline through the
//! master stage at the project rate, measured with the EBU R128 meter; no encoding.
//!
//! - One at a time: starting another cancels the running one ([`LoudnessSlot`]).
//! - Progress (`measuringLoudness`) is samples done / samples.
//! - On success `loudness-report` comes just before `job-finished` `Ok`; an empty timeline
//!   reports a measurement with every value `None`.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};

use app_core::Project;
use engine::audio::loudness::{Cancelled, measure_timeline};

use crate::ipc::IpcError;
use crate::ipc::events::LoudnessReport;
use crate::ipc::types::{JobId, JobKind, JobStage, LoudnessMeasurement};
use crate::jobs::{JobContext, JobManager, JobOutput, JobRequest};

/// The running measurement, cancelled when another one starts.
#[derive(Debug, Default)]
pub struct LoudnessSlot(Mutex<Option<JobId>>);

impl LoudnessSlot {
    /// Starts measuring `project` (at `revision`), cancelling a measurement still running.
    pub fn start(&self, jobs: &JobManager, project: Arc<Project>, revision: u64) -> JobId {
        let id = start(jobs, project, revision);
        let previous = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(id);
        if let Some(previous) = previous {
            jobs.cancel(previous);
        }
        id
    }
}

/// Starts the job. Returns at once.
fn start(jobs: &JobManager, project: Arc<Project>, revision: u64) -> JobId {
    jobs.start(
        JobRequest::new(JobKind::Loudness, JobStage::MeasuringLoudness),
        move |ctx| {
            let result = measure(&ctx, &project, ctx.cancel_flag(), revision);
            finish(ctx, result);
        },
    )
}

fn measure(
    ctx: &JobContext,
    project: &Project,
    cancel: &AtomicBool,
    revision: u64,
) -> Result<LoudnessMeasurement, Cancelled> {
    let measured = measure_timeline(
        project,
        project.settings.sample_rate,
        &mut |done, total| {
            ctx.set_progress(
                usize::try_from(done).unwrap_or(usize::MAX),
                usize::try_from(total).unwrap_or(usize::MAX),
            );
        },
        cancel,
    )?;
    Ok(LoudnessMeasurement::new(
        measured,
        project.master_volume,
        revision,
    ))
}

fn finish(ctx: JobContext, result: Result<LoudnessMeasurement, Cancelled>) {
    match result {
        Ok(measurement) => {
            ctx.set_output(JobOutput::Loudness(measurement));
            ctx.host().loudness_report(LoudnessReport {
                job_id: ctx.id(),
                measurement,
            });
            ctx.finish(Ok(()));
        }
        Err(Cancelled) => ctx.finish(Err(IpcError::Cancelled("loudness cancelled".into()))),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use app_core::Project;

    use super::*;
    use crate::jobs::JobManager;
    use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

    #[test]
    fn an_empty_timeline_reports_nothing_measurable_then_finishes() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host.clone(), 1);
        let slot = LoudnessSlot::default();
        let id = slot.start(&jobs, Arc::new(Project::new("empty")), 7);
        assert_eq!(wait_finished(&rx), id);
        let events = host.events();
        let report = events
            .iter()
            .find_map(|event| match event {
                Recorded::Loudness(report) => Some(*report),
                _ => None,
            })
            .expect("a loudness report");
        assert_eq!(report.job_id, id);
        assert_eq!(
            jobs.output(id),
            Some(JobOutput::Loudness(report.measurement))
        );
        assert_eq!(report.measurement.revision, 7);
        assert_eq!(report.measurement.target, -14.0);
        assert_eq!(report.measurement.integrated, None);
        assert_eq!(report.measurement.suggested_master_volume, None);
        let report_at = events
            .iter()
            .position(|e| matches!(e, Recorded::Loudness(_)))
            .unwrap();
        let finished_at = events
            .iter()
            .position(|e| matches!(e, Recorded::Finished(f) if f.job_id == id))
            .unwrap();
        assert!(report_at < finished_at);
    }
}
