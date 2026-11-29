//! Export in the shell (export.md §5, §6): the session's encoder probe ([`probe`]), the checks
//! of `check_export`, and the export job that `start_export` starts.
//!
//! - **`check_export`** ([`check`]): the plan for the dialog's settings against the current
//!   snapshot, and every issue at once (path rules, folder, target exists or locked, output is a
//!   source, offline media, no encoder, low disk space). File-system queries only: it runs on a
//!   blocking worker, never on the main thread, and never touches the `Document`.
//! - **`start_export`** ([`prepare`] then [`start`]): the same check; `busy` while an export
//!   runs, `fileExists` unless `overwrite`, `invalidEdit` for bad settings or a blocking issue.
//!   Then one dedicated below-normal `export` thread runs the job: it waits for the session's
//!   probe if needed (`exportPreparing`), picks the candidates and runs
//!   [`engine::export::run::run_export`] on the snapshot taken by the command.
//! - **End** (export.md §5.1): success emits `export-report` `Done` then `job-finished` `Ok`; a
//!   failure `export-report` `Failed` then `job-finished` `Err` (`io` for `diskFull` and
//!   `writeFailed`, `internal` otherwise); a cancel only `job-finished` `cancelled`.
//! - **One at a time:** [`ExportSlot`] holds the running export's job id (`busy`, the quit
//!   guard's `exporting`).
//! - **Targets** (task 0400): an audio-only export runs like a video export (dedicated thread,
//!   the slot, `busy`) but needs no GPU and no encoder probe
//!   ([`engine::export::run::run_audio_export`]). A still frame is a short job on the pool
//!   ([`engine::export::still::run_still_export`]) that does not take the slot: it may run while
//!   a video or audio export runs (one more frame on the shared device), and the quit guard does
//!   not wait for it. Every target ends with the same `export-report` and `job-finished`.
//! - **Exported files** ([`files`]): a finished export registers its file before its report;
//!   `reveal_exported_file` and `open_exported_file` accept only those.

pub mod files;
pub mod probe;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use app_core::{MediaId, Project};
use engine::export::encoders::ProbeReport;
pub use engine::export::output::free_space;
use engine::export::output::{
    TargetState, VIDEO_EXTENSION, folder_exists, is_same_file_path, target_state,
    validate_output_path,
};
use engine::export::plan::{
    AUDIO_KBPS, AudioFormat, AudioPlan, ExportPlan, PlanError, StillFormat, StillPlan,
    VideoExportSettings, output_size, plan_audio_export, plan_still_export, plan_video_export,
    video_kbps,
};
use engine::export::run::{
    AudioExportRequest, ExportError, ExportFailure, ExportObserver, ExportRequest, ExportStage,
    ExportSummary, run_audio_export, run_export,
};
use engine::export::still::{StillExportRequest, run_still_export};
use engine::render::GpuContext;
use engine::transport::TransportShared;

pub use self::files::ExportedFiles;
pub use self::probe::EncoderProbe;
use crate::ipc::IpcError;
use crate::ipc::events::ExportReport;
use crate::ipc::types::{
    ExportCheck, ExportIssue, ExportOutcome, ExportSettings, ExportTarget, JobId, JobStage,
    MediaStatus,
};
use crate::jobs::{JobContext, JobManager, Priority, ThreadPriority};
use crate::media_status::StatusKey;

/// Free space on the volume of a folder; [`free_space`] outside tests.
pub type FreeSpace = dyn Fn(&Path) -> Option<u64> + Send + Sync;

/// The running export, if any.
#[derive(Debug, Default)]
pub struct ExportSlot {
    running: Mutex<Option<JobId>>,
}

impl ExportSlot {
    /// The job id of the running export.
    pub fn running(&self) -> Option<JobId> {
        *self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks the running export to stop (quit).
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

/// The plan of one export target.
#[derive(Debug, Clone, Copy)]
enum TargetPlan {
    Video {
        plan: ExportPlan,
        settings: VideoExportSettings,
    },
    Audio(AudioPlan),
    Still(StillPlan),
}

/// What [`check`] found, with what `start_export` needs to start.
#[derive(Debug, Clone)]
pub struct Checked {
    pub check: ExportCheck,
    /// The plan, if the timeline is not empty.
    plan: Option<TargetPlan>,
    /// The validated output path, if it passed the path rules.
    path: Option<PathBuf>,
}

/// Largest still time accepted over IPC (ADR-0003 §3).
const MAX_IPC_TIME: i64 = 1 << 53;

/// The plan and issues of `settings` for `project` (export.md §6 `check_export`). `report` is
/// the session's probe result (`None` while it runs: then no `codecUnavailable` and no encoder;
/// audio and stills never need it). Errors: `invalidEdit` for a frame rate or bitrate outside
/// the allowed values, or a still time outside ±2^53 flicks.
pub fn check(
    project: &Project,
    settings: &ExportSettings,
    report: Option<&ProbeReport>,
    free_space: &FreeSpace,
) -> Result<Checked, IpcError> {
    match settings.target {
        ExportTarget::Video { settings: video } => {
            check_video(project, settings, video.into(), report, free_space)
        }
        ExportTarget::Audio { format } => check_audio(project, settings, format.into(), free_space),
        ExportTarget::Still { format, time } => {
            if !(-MAX_IPC_TIME..=MAX_IPC_TIME).contains(&time.flicks()) {
                return Err(IpcError::InvalidEdit(format!(
                    "time {} is outside ±2^53 flicks",
                    time.flicks()
                )));
            }
            check_still(project, settings, format.into(), time, free_space)
        }
    }
}

fn check_video(
    project: &Project,
    settings: &ExportSettings,
    video: VideoExportSettings,
    report: Option<&ProbeReport>,
    free_space: &FreeSpace,
) -> Result<Checked, IpcError> {
    let mut issues = Vec::new();
    let plan = match plan_video_export(project, &video) {
        Ok(plan) => Some(plan),
        Err(PlanError::EmptyTimeline) => {
            issues.push(ExportIssue::EmptyTimeline);
            None
        }
        Err(err) => return Err(IpcError::InvalidEdit(err.to_string())),
    };
    let (path, free_bytes) = check_target(
        project,
        &settings.path,
        VIDEO_EXTENSIONS,
        &mut issues,
        free_space,
    );
    issues.extend(
        offline_media(project, None)
            .into_iter()
            .map(|media| ExportIssue::MediaOffline { media }),
    );

    let encoder = report.and_then(|report| {
        let first = report
            .candidates(video.codec, video.encoder)
            .first()
            .map(|c| c.kind);
        if first.is_none() {
            issues.push(ExportIssue::CodecUnavailable);
        }
        first
    });
    low_disk_space(plan.map(|p| p.estimated_bytes), free_bytes, &mut issues);

    let canvas = &project.settings;
    let (width, height) = plan.map_or_else(
        || output_size(canvas.width, canvas.height, video.resolution),
        |p| (p.width, p.height),
    );
    let frame_rate = plan.map_or(canvas.frame_rate, |p| p.frame_rate);
    let check = ExportCheck {
        width,
        height,
        frame_rate,
        duration: plan.map_or(app_core::Time::ZERO, |p| p.duration()),
        frames: plan.map_or(0, |p| p.frames),
        video_kbps: plan.map_or_else(
            || video_kbps(width, height, frame_rate, video.quality, video.codec),
            |p| p.video_kbps,
        ),
        audio_kbps: AUDIO_KBPS,
        sample_rate: canvas.sample_rate,
        estimated_bytes: plan.map_or(0, |p| p.estimated_bytes).to_string(),
        free_bytes: free_bytes.map(|b| b.to_string()),
        encoder: encoder.map(Into::into),
        still_time: None,
        can_start: !issues.iter().any(|i| i.is_blocking()),
        issues,
    };
    Ok(Checked {
        check,
        plan: plan.map(|plan| TargetPlan::Video {
            plan,
            settings: video,
        }),
        path,
    })
}

fn check_audio(
    project: &Project,
    settings: &ExportSettings,
    format: AudioFormat,
    free_space: &FreeSpace,
) -> Result<Checked, IpcError> {
    let mut issues = Vec::new();
    let plan = match plan_audio_export(project, format) {
        Ok(plan) => Some(plan),
        Err(PlanError::EmptyTimeline) => {
            issues.push(ExportIssue::EmptyTimeline);
            None
        }
        Err(err) => return Err(IpcError::InvalidEdit(err.to_string())),
    };
    let (path, free_bytes) = check_target(
        project,
        &settings.path,
        &[format.extension()],
        &mut issues,
        free_space,
    );
    issues.extend(
        offline_media(project, None)
            .into_iter()
            .map(|media| ExportIssue::MediaOffline { media }),
    );
    low_disk_space(plan.map(|p| p.estimated_bytes), free_bytes, &mut issues);
    let canvas = &project.settings;
    let check = ExportCheck {
        width: 0,
        height: 0,
        frame_rate: canvas.frame_rate,
        duration: plan.map_or(app_core::Time::ZERO, |p| p.duration()),
        frames: 0,
        video_kbps: 0,
        audio_kbps: format.kbps(canvas.sample_rate),
        sample_rate: canvas.sample_rate,
        estimated_bytes: plan.map_or(0, |p| p.estimated_bytes).to_string(),
        free_bytes: free_bytes.map(|b| b.to_string()),
        encoder: None,
        still_time: None,
        can_start: !issues.iter().any(|i| i.is_blocking()),
        issues,
    };
    Ok(Checked {
        check,
        plan: plan.map(TargetPlan::Audio),
        path,
    })
}

fn check_still(
    project: &Project,
    settings: &ExportSettings,
    format: StillFormat,
    time: app_core::Time,
    free_space: &FreeSpace,
) -> Result<Checked, IpcError> {
    let mut issues = Vec::new();
    let plan = match plan_still_export(project, format, time) {
        Ok(plan) => Some(plan),
        Err(PlanError::EmptyTimeline) => {
            issues.push(ExportIssue::EmptyTimeline);
            None
        }
        Err(err) => return Err(IpcError::InvalidEdit(err.to_string())),
    };
    let (path, free_bytes) = check_target(
        project,
        &settings.path,
        &[format.extension()],
        &mut issues,
        free_space,
    );
    if let Some(plan) = plan {
        issues.extend(
            offline_media(project, Some(plan.time))
                .into_iter()
                .map(|media| ExportIssue::MediaOffline { media }),
        );
    }
    low_disk_space(plan.map(|p| p.estimated_bytes), free_bytes, &mut issues);
    let canvas = &project.settings;
    let check = ExportCheck {
        width: canvas.width,
        height: canvas.height,
        frame_rate: canvas.frame_rate,
        duration: app_core::Time::ZERO,
        frames: 1,
        video_kbps: 0,
        audio_kbps: 0,
        sample_rate: canvas.sample_rate,
        estimated_bytes: plan.map_or(0, |p| p.estimated_bytes).to_string(),
        free_bytes: free_bytes.map(|b| b.to_string()),
        encoder: None,
        still_time: plan.map(|p| p.time),
        can_start: !issues.iter().any(|i| i.is_blocking()),
        issues,
    };
    Ok(Checked {
        check,
        plan: plan.map(TargetPlan::Still),
        path,
    })
}

/// The extensions of a video export.
const VIDEO_EXTENSIONS: &[&str] = &[VIDEO_EXTENSION];

/// The path rules (export.md §5.2) for `raw` with the target's `extensions` (the first is
/// appended when the name has none): `invalidPath`, `outputIsSource`, `folderMissing`,
/// `fileExists`, `fileLocked`. Returns the validated path and the free space of its volume.
fn check_target(
    project: &Project,
    raw: &str,
    extensions: &[&str],
    issues: &mut Vec<ExportIssue>,
    free_space: &FreeSpace,
) -> (Option<PathBuf>, Option<u64>) {
    let path = match validate_output_path(raw, extensions) {
        Ok(path) => Some(path),
        Err(err) => {
            tracing::debug!(%err, "export path refused");
            issues.push(ExportIssue::InvalidPath);
            None
        }
    };
    let mut free_bytes = None;
    if let Some(path) = &path {
        if let Some(asset) = project
            .media
            .iter()
            .find(|a| is_same_file_path(path, Path::new(&a.path.absolute)))
        {
            issues.push(ExportIssue::OutputIsSource { media: asset.id });
        }
        if folder_exists(path) {
            match target_state(path) {
                TargetState::Free => {}
                TargetState::Exists => issues.push(ExportIssue::FileExists),
                TargetState::Locked => issues.push(ExportIssue::FileLocked),
                TargetState::NotAFile => issues.push(ExportIssue::InvalidPath),
            }
            free_bytes = path.parent().and_then(free_space);
        } else {
            issues.push(ExportIssue::FolderMissing);
        }
    }
    (path, free_bytes)
}

/// `lowDiskSpace` when less than 1.2 x the estimate is free.
fn low_disk_space(estimate: Option<u64>, free: Option<u64>, issues: &mut Vec<ExportIssue>) {
    if let (Some(estimate), Some(free)) = (estimate, free)
        && u128::from(free) * 10 < u128::from(estimate) * 12
    {
        issues.push(ExportIssue::LowDiskSpace);
    }
}

/// The media files the timeline uses that are missing, in timeline order, each once; with `at`
/// only those of the clips that cover that time.
fn offline_media(project: &Project, at: Option<app_core::Time>) -> Vec<MediaId> {
    let mut seen = HashSet::new();
    project
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| at.is_none_or(|t| c.start <= t && t < c.end()))
        .filter_map(|c| c.source.media())
        .filter(|&media| seen.insert(media))
        .filter(|&media| {
            project
                .media
                .iter()
                .find(|a| a.id == media)
                .is_some_and(|a| !Path::new(&a.path.absolute).is_file())
        })
        .collect()
}

/// An export that passed `start_export`'s checks.
#[derive(Debug, Clone)]
pub struct Prepared {
    project: Arc<Project>,
    plan: TargetPlan,
    path: PathBuf,
    overwrite: bool,
}

impl Prepared {
    /// The export renders frames (a video or a still) and needs the GPU.
    pub fn needs_gpu(&self) -> bool {
        !matches!(self.plan, TargetPlan::Audio(_))
    }
}

/// `start_export`'s checks on the snapshot `project`: `invalidEdit` for bad settings or a
/// blocking issue, `fileExists` when the target exists and `overwrite` is false.
pub fn prepare(
    project: Arc<Project>,
    settings: &ExportSettings,
    overwrite: bool,
    report: Option<&ProbeReport>,
    free_space: &FreeSpace,
) -> Result<Prepared, IpcError> {
    let checked = check(&project, settings, report, free_space)?;
    let issues = &checked.check.issues;
    if !checked.check.can_start {
        let blocking: Vec<_> = issues.iter().filter(|i| i.is_blocking()).collect();
        return Err(IpcError::InvalidEdit(format!(
            "the export cannot start: {blocking:?}"
        )));
    }
    if issues.contains(&ExportIssue::FileExists) && !overwrite {
        return Err(IpcError::FileExists(format!("{} exists", settings.path)));
    }
    let (Some(plan), Some(path)) = (checked.plan, checked.path) else {
        return Err(IpcError::Internal(
            "a startable check without a plan".into(),
        ));
    };
    Ok(Prepared {
        project,
        plan,
        path,
        overwrite,
    })
}

/// What the export job uses from the app.
#[derive(Clone)]
pub struct ExportEnv {
    /// The shared device; `None` without a GPU (then only audio exports start).
    pub gpu: Option<Arc<GpuContext>>,
    pub probe: Arc<EncoderProbe>,
    pub slot: Arc<ExportSlot>,
    /// The preview transport (export throttles while it plays); `None` without a preview.
    pub transport: Option<Arc<TransportShared>>,
    /// The session's exported files (reveal and open).
    pub files: Arc<ExportedFiles>,
}

impl std::fmt::Debug for ExportEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportEnv").finish_non_exhaustive()
    }
}

/// Starts the export job of `prepared` and returns its id at once. Errors: `busy` while a video
/// or audio export runs (not for stills), `unavailable` without a GPU for video and stills.
pub fn start(jobs: &JobManager, env: ExportEnv, prepared: Prepared) -> Result<JobId, IpcError> {
    if prepared.needs_gpu() && env.gpu.is_none() {
        return Err(IpcError::Unavailable("no GPU for the export".into()));
    }
    if let TargetPlan::Still(_) = prepared.plan {
        let id = jobs.start(
            JobStage::ExportPreparing,
            Priority::Interactive,
            move |ctx| {
                run_job(&ctx, &env, prepared);
            },
        );
        tracing::info!(job = %id.0, "still export started");
        return Ok(id);
    }
    // Held while the job is registered, so the job cannot clear the slot before it is set.
    let slot = Arc::clone(&env.slot);
    let mut running = slot.running.lock().unwrap_or_else(PoisonError::into_inner);
    if running.is_some() {
        return Err(IpcError::Busy("an export is running".into()));
    }
    if let TargetPlan::Video { .. } = prepared.plan {
        env.probe.report_or_start(jobs);
    }
    let id = jobs.start_dedicated(
        JobStage::ExportPreparing,
        "export",
        ThreadPriority::BelowNormal,
        move |ctx| run_job(&ctx, &env, prepared),
    );
    *running = Some(id);
    drop(running);
    tracing::info!(job = %id.0, "export started");
    Ok(id)
}

/// Runs the export of `prepared` on the calling thread.
fn run_target(
    ctx: &JobContext,
    env: &ExportEnv,
    prepared: &Prepared,
) -> Result<ExportSummary, ExportError> {
    let observer = JobObserver {
        ctx,
        transport: env.transport.clone(),
        frames: AtomicU32::new(0),
    };
    let project = Arc::clone(&prepared.project);
    let output = prepared.path.clone();
    let overwrite = prepared.overwrite;
    let gpu = || {
        env.gpu.clone().ok_or_else(|| {
            ExportError::Failed(ExportFailure {
                kind: engine::export::run::ExportErrorKind::Gpu,
                media: None,
                kept_path: None,
                detail: "no GPU".into(),
            })
        })
    };
    match prepared.plan {
        TargetPlan::Video { plan, settings } => {
            let report = env
                .probe
                .wait(|| ctx.is_cancelled())
                .ok_or(ExportError::Cancelled)?;
            let explicit = settings.encoder;
            let request = ExportRequest {
                project,
                plan,
                candidates: report.candidates(settings.codec, explicit),
                explicit_encoder: explicit.is_some(),
                output,
                overwrite,
            };
            tracing::info!(
                path = %request.output.display(),
                plan = ?request.plan,
                candidates = ?request.candidates,
                "export"
            );
            run_export(gpu()?, request, &observer)
        }
        TargetPlan::Audio(plan) => {
            tracing::info!(path = %output.display(), ?plan, "audio export");
            run_audio_export(
                AudioExportRequest {
                    project,
                    plan,
                    output,
                    overwrite,
                },
                &observer,
            )
        }
        TargetPlan::Still(plan) => {
            tracing::info!(path = %output.display(), ?plan, "still export");
            run_still_export(
                gpu()?,
                StillExportRequest {
                    project,
                    plan,
                    output,
                    overwrite,
                },
                &observer,
            )
        }
    }
}

/// The body of the export job.
fn run_job(ctx: &JobContext, env: &ExportEnv, prepared: Prepared) {
    let result = run_target(ctx, env, &prepared);
    let id = ctx.id();
    let finished = match result {
        Ok(summary) => {
            env.files.add(&summary.path);
            ctx.host().export_report(ExportReport {
                job_id: id,
                outcome: done(&summary),
            });
            Ok(())
        }
        Err(ExportError::Cancelled) => Err(IpcError::Cancelled("export cancelled".into())),
        Err(ExportError::Failed(failure)) => {
            tracing::warn!(?failure, "export failed");
            if let Some(asset) = failure
                .media
                .filter(|_| failure.kind == engine::export::run::ExportErrorKind::MediaOffline)
                .and_then(|media| prepared.project.media.iter().find(|a| a.id == media))
            {
                ctx.host()
                    .media_status(vec![(StatusKey::of(asset), MediaStatus::Offline)]);
            }
            let error = job_error(&failure);
            ctx.host().export_report(ExportReport {
                job_id: id,
                outcome: failed(failure),
            });
            Err(error)
        }
    };
    env.slot.clear(id);
    ctx.clone().finish(finished);
}

fn done(summary: &ExportSummary) -> ExportOutcome {
    ExportOutcome::Done {
        path: summary.path.to_string_lossy().into_owned(),
        bytes: summary.bytes.to_string(),
        encoder: summary.encoder.map(Into::into),
        elapsed_ms: u32::try_from(summary.elapsed.as_millis()).unwrap_or(u32::MAX),
    }
}

fn failed(failure: ExportFailure) -> ExportOutcome {
    ExportOutcome::Failed {
        error: failure.kind.into(),
        media: failure.media,
        kept_path: failure.kept_path.map(|p| p.to_string_lossy().into_owned()),
        detail: failure.detail,
    }
}

/// The `job-finished` error of a failed export: `io` for disk and write errors.
fn job_error(failure: &ExportFailure) -> IpcError {
    use engine::export::run::ExportErrorKind as Kind;
    match failure.kind {
        Kind::DiskFull | Kind::WriteFailed => IpcError::Io(failure.detail.clone()),
        _ => IpcError::Internal(failure.detail.clone()),
    }
}

/// The export loop's observer over the job context.
struct JobObserver<'a> {
    ctx: &'a JobContext,
    transport: Option<Arc<TransportShared>>,
    frames: AtomicU32,
}

impl ExportObserver for JobObserver<'_> {
    fn cancelled(&self) -> bool {
        self.ctx.is_cancelled()
    }

    fn stage(&self, stage: ExportStage) {
        let stage = match stage {
            ExportStage::Preparing => JobStage::ExportPreparing,
            ExportStage::Encoding => JobStage::ExportEncoding,
            ExportStage::Finalizing => JobStage::ExportFinalizing,
        };
        self.ctx.set_stage(stage);
        // Progress only while encoding (export.md §5.1).
        if stage != JobStage::ExportEncoding {
            self.ctx.set_total(0);
        } else {
            self.ctx
                .set_total(self.frames.load(Ordering::Relaxed) as usize);
        }
    }

    fn set_total(&self, frames: u32) {
        self.frames.store(frames, Ordering::Relaxed);
        self.ctx.set_total(frames as usize);
    }

    fn frame_done(&self) {
        self.ctx.step_done();
    }

    fn playback_active(&self) -> bool {
        self.transport.as_ref().is_some_and(|t| t.is_playing())
    }
}

#[cfg(test)]
mod tests;
