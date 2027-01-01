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
//! - **Range and cover** (task 0650): video and audio targets take an optional timeline range
//!   (`invalidRange` when it is empty or outside the timeline; offline media only of the clips
//!   in it); a video takes an optional cover (`coverMissing` for an image that is not there, a
//!   `Frame` cover adds the offline media at its time). A finished export with a cover hands
//!   its home-screen JPEG to [`crate::jobs::JobHost::export_cover`] before its report.

pub mod files;
pub mod probe;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use app_core::effects::EffectCatalog;
use app_core::footage_rate::FootageRates;
use app_core::{MediaId, Project, ProjectId, Time};
use engine::export::cover::{CoverSource, cover_frame};
use engine::export::encoders::ProbeReport;
pub use engine::export::output::free_space;
use engine::export::output::{
    TargetState, VIDEO_EXTENSION, folder_exists, is_same_file_path, target_state,
    validate_output_path,
};
use engine::export::plan::{
    AUDIO_KBPS, AudioFormat, AudioPlan, ExportPlan, ExportRange, PlanError, StillFormat, StillPlan,
    VideoExportSettings, output_size, plan_audio_export, plan_still_export, plan_video_export,
    video_kbps,
};
use engine::export::run::{
    AudioExportRequest, ExportError, ExportFailure, ExportObserver, ExportRequest, ExportStage,
    ExportSummary, run_audio_export, run_export,
};
use engine::export::still::{StillExportRequest, run_still_export};
use engine::media::mattes::{MatteStore, Need, needed, needed_faces};
use engine::render::GpuContext;
use engine::transport::TransportShared;

pub use self::files::ExportedFiles;
pub use self::probe::EncoderProbe;
use crate::ipc::IpcError;
use crate::ipc::events::ExportReport;
use crate::ipc::types::{
    COVER_IMAGE_EXTENSIONS, ExportCheck, ExportCover, ExportIssue, ExportOutcome, ExportSettings,
    ExportTarget, JobId, JobKind, JobStage, LoudnessMeasurement, MediaStatus,
};
use crate::jobs::{HoldReason, JobContext, JobManager, JobRequest, JobSlot, SlotToken, file_label};
use crate::media_status::StatusKey;
use crate::state::AppState;

/// Free space on the volume of a folder; [`free_space`] outside tests.
pub type FreeSpace = dyn Fn(&Path) -> Option<u64> + Send + Sync;

/// The running export, if any.
pub type ExportSlot = JobSlot;

/// The plan of one export target.
#[derive(Debug, Clone)]
enum TargetPlan {
    Video {
        plan: ExportPlan,
        settings: VideoExportSettings,
        cover: Option<CoverSource>,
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

/// Largest time accepted over IPC (ADR-0003 §3).
const MAX_IPC_TIME: i64 = 1 << 53;

/// `invalidEdit` for a `what` time outside ±2^53 flicks.
fn check_ipc_time(time: Time, what: &str) -> Result<(), IpcError> {
    if (-MAX_IPC_TIME..=MAX_IPC_TIME).contains(&time.flicks()) {
        return Ok(());
    }
    Err(IpcError::InvalidEdit(format!(
        "{what} {} is outside ±2^53 flicks",
        time.flicks()
    )))
}

/// [`check_ipc_time`] of both ends of a range.
fn check_ipc_range(range: Option<crate::ipc::types::ExportRange>) -> Result<(), IpcError> {
    if let Some(range) = range {
        check_ipc_time(range.start, "range start")?;
        check_ipc_time(range.end, "range end")?;
    }
    Ok(())
}

/// The plan and issues of `settings` for `project` (export.md §6 `check_export`). `report` is
/// the session's probe result (`None` while it runs: then no `codecUnavailable` and no encoder;
/// audio and stills never need it). Errors: `invalidEdit` for a frame rate or bitrate outside
/// the allowed values, or a still, range or cover time outside ±2^53 flicks.
pub fn check(
    project: &Project,
    settings: &ExportSettings,
    report: Option<&ProbeReport>,
    cutouts: Cutouts<'_>,
    free_space: &FreeSpace,
) -> Result<Checked, IpcError> {
    match &settings.target {
        ExportTarget::Video {
            settings: video,
            range,
            cover,
        } => {
            check_ipc_range(*range)?;
            if let Some(ExportCover::Frame { time }) = cover {
                check_ipc_time(*time, "cover time")?;
            }
            let video = VideoTarget {
                settings: (*video).into(),
                range: range.map(Into::into),
                cover: cover.as_ref(),
            };
            check_video(project, settings, video, report, cutouts, free_space)
        }
        ExportTarget::Audio { format, range } => {
            check_ipc_range(*range)?;
            let range = range.map(Into::into);
            check_audio(project, settings, (*format).into(), range, free_space)
        }
        ExportTarget::Still { format, time } => {
            check_ipc_time(*time, "time")?;
            let format = (*format).into();
            check_still(project, settings, format, *time, cutouts, free_space)
        }
    }
}

/// A video target as the engine takes it.
struct VideoTarget<'a> {
    settings: VideoExportSettings,
    range: Option<ExportRange>,
    cover: Option<&'a ExportCover>,
}

/// The plan, or the issue an empty timeline or a bad range is (no plan then).
fn plan_or_issue<P>(
    planned: Result<P, PlanError>,
    issues: &mut Vec<ExportIssue>,
) -> Result<Option<P>, IpcError> {
    match planned {
        Ok(plan) => Ok(Some(plan)),
        Err(PlanError::EmptyTimeline) => {
            issues.push(ExportIssue::EmptyTimeline);
            Ok(None)
        }
        Err(PlanError::InvalidRange) => {
            issues.push(ExportIssue::InvalidRange);
            Ok(None)
        }
        Err(err) => Err(IpcError::InvalidEdit(err.to_string())),
    }
}

/// The engine's cover source of `cover`, or `coverMissing` for an image that is not an
/// absolute path to an existing file with an image extension.
fn cover_source(cover: &ExportCover, issues: &mut Vec<ExportIssue>) -> Option<CoverSource> {
    match cover {
        ExportCover::Frame { time } => Some(CoverSource::Frame { time: *time }),
        ExportCover::Image { path } => {
            let path = PathBuf::from(path);
            let extension_ok = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| COVER_IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()));
            if path.is_absolute() && extension_ok && path.is_file() {
                Some(CoverSource::Image { path })
            } else {
                issues.push(ExportIssue::CoverMissing);
                None
            }
        }
    }
}

fn check_video(
    project: &Project,
    settings: &ExportSettings,
    target: VideoTarget<'_>,
    report: Option<&ProbeReport>,
    cutouts: Cutouts<'_>,
    free_space: &FreeSpace,
) -> Result<Checked, IpcError> {
    let video = target.settings;
    let mut issues = Vec::new();
    let plan = plan_or_issue(
        plan_video_export(project, &video, target.range),
        &mut issues,
    )?;
    let cover = target
        .cover
        .and_then(|cover| cover_source(cover, &mut issues));
    let (path, free_bytes) = check_target(
        project,
        &settings.path,
        VIDEO_EXTENSIONS,
        &mut issues,
        free_space,
    );
    let window = plan.map_or(Window::Whole, |p| {
        Window::Span(p.start(), p.start() + p.duration())
    });
    let mut offline = offline_media(project, window);
    let mut unprepared = cutouts.unprepared(project, window);
    if let Some(CoverSource::Frame { time }) = &cover
        && project.duration() > Time::ZERO
    {
        let at = Time::from_frames(cover_frame(project, *time), project.settings.frame_rate);
        for media in offline_media(project, Window::At(at)) {
            if !offline.contains(&media) {
                offline.push(media);
            }
        }
        for issue in cutouts.unprepared(project, Window::At(at)) {
            if !unprepared.contains(&issue) {
                unprepared.push(issue);
            }
        }
    }
    issues.extend(
        offline
            .into_iter()
            .map(|media| ExportIssue::MediaOffline { media }),
    );
    issues.extend(unprepared);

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
    if let Some(footage) = FootageRates::of(project).mismatch(frame_rate) {
        issues.push(ExportIssue::FrameRateDiffers { footage });
    }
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
            cover,
        }),
        path,
    })
}

fn check_audio(
    project: &Project,
    settings: &ExportSettings,
    format: AudioFormat,
    range: Option<ExportRange>,
    free_space: &FreeSpace,
) -> Result<Checked, IpcError> {
    let mut issues = Vec::new();
    let plan = plan_or_issue(plan_audio_export(project, format, range), &mut issues)?;
    let (path, free_bytes) = check_target(
        project,
        &settings.path,
        &[format.extension()],
        &mut issues,
        free_space,
    );
    let window = plan.map_or(Window::Whole, |p| {
        Window::Span(p.start(), p.start() + p.duration())
    });
    issues.extend(
        offline_media(project, window)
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
    cutouts: Cutouts<'_>,
    free_space: &FreeSpace,
) -> Result<Checked, IpcError> {
    let mut issues = Vec::new();
    let plan = plan_or_issue(plan_still_export(project, format, time), &mut issues)?;
    let (path, free_bytes) = check_target(
        project,
        &settings.path,
        &[format.extension()],
        &mut issues,
        free_space,
    );
    if let Some(plan) = plan {
        issues.extend(
            offline_media(project, Window::At(plan.time))
                .into_iter()
                .map(|media| ExportIssue::MediaOffline { media }),
        );
        issues.extend(cutouts.unprepared(project, Window::At(plan.time)));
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

/// What tells whether the cutouts of a project are prepared.
#[derive(Debug, Clone, Copy)]
pub struct Cutouts<'a> {
    pub catalog: &'a EffectCatalog,
    pub mattes: &'a MatteStore,
}

impl Cutouts<'_> {
    /// An issue for every clip seen in `window` that lacks a matte or the points of its faces. All mattes of such a clip count, also those of
    /// the part outside of the window: the UI prepares whole clips.
    fn unprepared(self, project: &Project, window: Window) -> Vec<ExportIssue> {
        let (from, to) = window.bounds(project);
        let clips = project.visible_clips_in(from, to);
        let lacks = |need: Option<Need>| need.is_some_and(|need| !self.mattes.contains(&need));
        let mut issues = Vec::new();
        for clip in &clips {
            if lacks(needed(project, clip, self.catalog)) {
                issues.push(ExportIssue::CutoutNotReady { clip: clip.id });
            }
        }
        for clip in &clips {
            if lacks(needed_faces(project, clip, self.catalog)) {
                issues.push(ExportIssue::FacesNotReady { clip: clip.id });
            }
        }
        issues
    }
}

/// The part of the timeline [`offline_media`] and [`Cutouts::unprepared`] look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Window {
    Whole,
    /// `start..end`.
    Span(Time, Time),
    /// One time.
    At(Time),
}

impl Window {
    /// Start and end on the timeline.
    fn bounds(self, project: &Project) -> (Time, Time) {
        match self {
            Self::Whole => (Time::ZERO, project.duration()),
            Self::Span(start, end) => (start, end),
            Self::At(t) => (t, t + Time(1)),
        }
    }
}

/// The media files `window` shows or plays ([`Project::media_in`]) that are missing, in timeline
/// order, each once.
fn offline_media(project: &Project, window: Window) -> Vec<MediaId> {
    let (from, to) = window.bounds(project);
    let mut media = project.media_in(from, to);
    media.retain(|&id| {
        project
            .media_asset(id)
            .is_some_and(|a| !Path::new(&a.path.absolute).is_file())
    });
    media
}

/// An export that passed `start_export`'s checks.
#[derive(Debug, Clone)]
pub struct Prepared {
    project: Arc<Project>,
    plan: TargetPlan,
    path: PathBuf,
    overwrite: bool,
    /// The open project's file at `start_export` (the home-screen cover goes to its recent
    /// entry); `None` for an unsaved project.
    project_file: Option<PathBuf>,
    /// The `ProjectState.revision` of `project`, for the report's loudness (0 when unknown).
    revision: u64,
}

impl Prepared {
    /// Records the revision `project` was taken at.
    pub fn at_revision(mut self, revision: u64) -> Self {
        self.revision = revision;
        self
    }

    /// The export renders frames (a video or a still) and needs the GPU.
    pub fn needs_gpu(&self) -> bool {
        !matches!(self.plan, TargetPlan::Audio(_))
    }
}

/// `start_export`'s checks on the snapshot `project` (opened from or saved to `project_file`):
/// `invalidEdit` for bad settings or a blocking issue, `fileExists` when the target exists and
/// `overwrite` is false.
pub fn prepare(
    project: Arc<Project>,
    project_file: Option<PathBuf>,
    settings: &ExportSettings,
    overwrite: bool,
    report: Option<&ProbeReport>,
    cutouts: Cutouts<'_>,
    free_space: &FreeSpace,
) -> Result<Prepared, IpcError> {
    let checked = check(&project, settings, report, cutouts, free_space)?;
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
        project_file,
        revision: 0,
    })
}

/// The home-screen cover of a finished export (task 0650), for
/// [`crate::jobs::JobHost::export_cover`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedCover {
    /// The exported project.
    pub project: ProjectId,
    /// Its file at `start_export`; `None` for an unsaved project.
    pub project_file: Option<PathBuf>,
    /// JPEG, long side `POSTER_LONG_SIDE`.
    pub jpeg: Vec<u8>,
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
    /// The preview's font library, so titles export as they preview.
    pub fonts: engine::text::FontLibraryHandle,
    /// The effect packages clip animations resolve against.
    pub catalog: Arc<app_core::effects::EffectCatalog>,
    /// The project's parsed LUTs (task 0540 §B).
    pub luts: engine::render::LutStore,
    /// The mattes of the cutouts (ADR-0018): a frame that lacks one fails the export.
    pub mattes: MatteStore,
}

impl std::fmt::Debug for ExportEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportEnv").finish_non_exhaustive()
    }
}

/// The session's probe result, if `settings` need one (starts the probe the first time).
fn probe_report(state: &AppState, settings: &ExportSettings) -> Option<Arc<ProbeReport>> {
    matches!(settings.target, ExportTarget::Video { .. })
        .then(|| state.encoder_probe.report_or_start(&state.jobs))
        .flatten()
}

/// `check_export`: [`check`] of the whole open project, also while a compound clip is open.
pub async fn check_session(
    state: &AppState,
    settings: ExportSettings,
) -> Result<ExportCheck, IpcError> {
    let project = state.root_snapshot();
    let report = probe_report(state, &settings);
    let (catalog, mattes) = (Arc::clone(&state.effects), state.mattes.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let cutouts = Cutouts {
            catalog: &catalog,
            mattes: &mattes,
        };
        check(&project, &settings, report.as_deref(), cutouts, &free_space)
            .map(|checked| checked.check)
    })
    .await?
}

/// `start_export` and the MCP `export_video`: [`prepare`] and [`start`] for the whole open
/// project, also while a compound clip is open.
pub async fn start_session(
    state: &AppState,
    settings: ExportSettings,
    overwrite: bool,
) -> Result<JobId, IpcError> {
    let still = matches!(settings.target, ExportTarget::Still { .. });
    if !still && state.exports.running().is_some() {
        return Err(IpcError::Busy("an export is running".into()));
    }
    let preview = state
        .preview
        .as_ref()
        .filter(|preview| preview.is_available());
    let env = ExportEnv {
        gpu: preview.and_then(|preview| preview.gpu()),
        probe: Arc::clone(&state.encoder_probe),
        slot: Arc::clone(&state.exports),
        transport: preview.map(|preview| Arc::clone(preview.playback().shared())),
        files: Arc::clone(&state.exported_files),
        fonts: state.fonts.handle.clone(),
        catalog: Arc::clone(&state.effects),
        luts: state.luts.clone(),
        mattes: state.mattes.clone(),
    };
    let (project, revision) = state.root_at_revision();
    let project_file = state.open_file();
    let report = probe_report(state, &settings);
    let (catalog, mattes) = (Arc::clone(&state.effects), state.mattes.clone());
    let prepared = tauri::async_runtime::spawn_blocking(move || {
        let cutouts = Cutouts {
            catalog: &catalog,
            mattes: &mattes,
        };
        prepare(
            project,
            project_file,
            &settings,
            overwrite,
            report.as_deref(),
            cutouts,
            &free_space,
        )
        .map(|prepared| prepared.at_revision(revision))
    })
    .await??;
    start(&state.jobs, env, prepared)
}

/// Starts the export job of `prepared` and returns its id at once. Errors: `busy` while a video
/// or audio export runs (not for stills), `unavailable` without a GPU for video and stills.
pub fn start(jobs: &JobManager, env: ExportEnv, prepared: Prepared) -> Result<JobId, IpcError> {
    if prepared.needs_gpu() && env.gpu.is_none() {
        return Err(IpcError::Unavailable("no GPU for the export".into()));
    }
    let job = JobRequest::new(JobKind::Export, JobStage::ExportPreparing)
        .subject(file_label(&prepared.path));
    if let TargetPlan::Still(_) = prepared.plan {
        // On the pool: a still does not wait for a running video or audio export.
        let id = jobs.start(job, move |ctx| run_job(&ctx, &env, prepared, None));
        tracing::info!(job = %id.0, "still export started");
        return Ok(id);
    }
    let slot = Arc::clone(&env.slot);
    slot.start("an export is running", |token| {
        if let TargetPlan::Video { .. } = prepared.plan {
            env.probe.report_or_start(jobs);
        }
        let id = jobs.start_long(job, move |ctx| run_job(&ctx, &env, prepared, Some(token)));
        tracing::info!(job = %id.0, "export started");
        Ok(id)
    })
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
    match &prepared.plan {
        TargetPlan::Video {
            plan,
            settings,
            cover,
        } => {
            let report = env
                .probe
                .wait(|| ctx.is_cancelled())
                .ok_or(ExportError::Cancelled)?;
            let explicit = settings.encoder;
            let request = ExportRequest {
                output_kind: Default::default(),
                project,
                plan: *plan,
                candidates: report.candidates(settings.codec, explicit),
                explicit_encoder: explicit.is_some(),
                output,
                overwrite,
                cover: cover.clone(),
                fonts: env.fonts.clone(),
                catalog: Arc::clone(&env.catalog),
                luts: env.luts.clone(),
                mattes: env.mattes.clone(),
            };
            tracing::info!(
                path = %request.output.display(),
                plan = ?request.plan,
                candidates = ?request.candidates,
                cover = ?request.cover,
                "export"
            );
            // Proxies and rendered previews wait: they need the same encoder and GPU.
            let _hold = ctx.hold(HoldReason::Export);
            run_export(gpu()?, request, &observer)
        }
        TargetPlan::Audio(plan) => {
            tracing::info!(path = %output.display(), ?plan, "audio export");
            run_audio_export(
                AudioExportRequest {
                    project,
                    plan: *plan,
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
                    plan: *plan,
                    fonts: env.fonts.clone(),
                    catalog: Arc::clone(&env.catalog),
                    luts: env.luts.clone(),
                    mattes: env.mattes.clone(),
                    output,
                    overwrite,
                },
                &observer,
            )
        }
    }
}

/// The body of the export job. `token` is the export slot (stills do not take it).
fn run_job(ctx: &JobContext, env: &ExportEnv, prepared: Prepared, token: Option<SlotToken>) {
    let result = run_target(ctx, env, &prepared);
    let id = ctx.id();
    let finished = match result {
        Ok(mut summary) => {
            env.files.add(&summary.path);
            if let Some(jpeg) = summary.home_cover.take() {
                ctx.host().export_cover(ExportedCover {
                    project: prepared.project.id,
                    project_file: prepared.project_file.clone(),
                    jpeg,
                });
            }
            ctx.host().export_report(ExportReport {
                job_id: id,
                outcome: done(&summary, &prepared),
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
    drop(token);
    ctx.clone().finish(finished);
}

fn done(summary: &ExportSummary, prepared: &Prepared) -> ExportOutcome {
    ExportOutcome::Done {
        path: summary.path.to_string_lossy().into_owned(),
        bytes: summary.bytes.to_string(),
        encoder: summary.encoder.map(Into::into),
        elapsed_ms: u32::try_from(summary.elapsed.as_millis()).unwrap_or(u32::MAX),
        loudness: summary.loudness.map(|measured| {
            LoudnessMeasurement::new(measured, prepared.project.master_volume, prepared.revision)
        }),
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
