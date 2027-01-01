//! Cover suggestions (F4.21, design `auto-enhance-cover.md` §3): renders frames spread over the
//! timeline as the export shows them, measures each ([`vision::cover`]) and offers the best three.
//!
//! - Works on the whole project like the export, or on its range; nothing in the project changes.
//! - Starting again cancels the search still running ([`CoverSuggestions::start`]).
//! - The pictures stay in memory, those of the last search only, and are served as
//!   `media://cover-suggestion/<job>/<index>`.
//! - On success `cover-suggestion-report` comes just before `job-finished` `Ok`.

use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use app_core::effects::EffectCatalog;
use app_core::transition::active_transition;
use app_core::{Project, Time};
use engine::media::mattes::MatteStore;
use engine::media::picture::{RgbImage, encode_jpeg, fit_long_side};
use engine::render::{
    FailedMedia, GpuContext, LutStore, OfflineOptions, OfflineRenderer, OutputFormat, RenderError,
    RenderedFrame,
};
use engine::text::FontLibraryHandle;
use vision::cover::{CoverLook, choose, look};

use crate::face_blur::LoadDetector;
use crate::ipc::IpcError;
use crate::ipc::events::CoverSuggestionReport;
use crate::ipc::types::{CoverSuggestion, ExportRange, JobId, JobKind, JobStage};
use crate::jobs::{JobContext, JobManager, JobOutput, JobRequest};

/// Covers offered.
pub const SUGGESTIONS: usize = 3;
/// Most frames one search looks at.
const MAX_FRAMES: i64 = 60;
/// Frames looked at per second of a short timeline.
const PER_SECOND: i64 = 2;
/// Long side of the measured frames.
const LONG_SIDE: u32 = 640;
/// Long side of the pictures shown to the user.
const PICTURE_LONG_SIDE: u32 = 480;

/// What the renderer and the measuring need besides the project.
#[derive(Clone)]
pub struct Env {
    pub gpu: Arc<GpuContext>,
    pub fonts: FontLibraryHandle,
    pub catalog: Arc<EffectCatalog>,
    pub luts: LutStore,
    pub mattes: MatteStore,
    pub load: Arc<LoadDetector>,
}

/// The JPEGs of one finished search, best first.
#[derive(Debug)]
struct Pictures {
    job: JobId,
    jpegs: Vec<Vec<u8>>,
}

/// The running search and the pictures of the last one.
#[derive(Debug, Default)]
pub struct CoverSuggestions {
    running: Mutex<Option<JobId>>,
    pictures: Mutex<Option<Pictures>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl CoverSuggestions {
    /// The JPEG of suggestion `index` of `job`, while that is the last finished search.
    pub fn picture(&self, job: JobId, index: usize) -> Option<Vec<u8>> {
        lock(&self.pictures)
            .as_ref()
            .filter(|p| p.job == job)
            .and_then(|p| p.jpegs.get(index).cloned())
    }

    /// Asks the running search to stop (quit).
    pub fn cancel(&self, jobs: &JobManager) {
        if let Some(id) = lock(&self.running).take() {
            jobs.cancel(id);
        }
    }

    /// Starts a search of `project`, or of `range` of it, in place of the one still running.
    /// Errors (immediate): `invalidEdit` when there is no frame to look at.
    pub fn start(
        self: &Arc<Self>,
        jobs: &JobManager,
        env: Env,
        project: Arc<Project>,
        range: Option<ExportRange>,
    ) -> Result<JobId, IpcError> {
        let frames = frame_range(&project, range)
            .ok_or_else(|| IpcError::InvalidEdit("no frames to choose a cover from".into()))?;
        let store = Arc::clone(self);
        let mut running = lock(&self.running);
        if let Some(previous) = running.take() {
            jobs.cancel(previous);
        }
        let job = JobRequest::new(JobKind::CoverSuggestion, JobStage::ChoosingCover);
        let id = jobs.start_long(job, move |ctx| {
            let result = run(&ctx, &env, &project, frames).map(|(covers, jpegs)| {
                *lock(&store.pictures) = Some(Pictures {
                    job: ctx.id(),
                    jpegs,
                });
                ctx.set_output(JobOutput::Covers(covers.clone()));
                ctx.host().cover_suggestion_report(CoverSuggestionReport {
                    job_id: ctx.id(),
                    covers,
                });
            });
            ctx.finish(result);
        });
        *running = Some(id);
        Ok(id)
    }
}

/// The project frames of `range`, clamped to the timeline; `None` without one.
fn frame_range(project: &Project, range: Option<ExportRange>) -> Option<Range<i64>> {
    let rate = project.settings.frame_rate;
    let end = project.duration();
    let (start, end) = range.map_or((Time::ZERO, end), |r| {
        (r.start.max(Time::ZERO), r.end.min(end))
    });
    (start < end).then(|| start.to_frames(rate)..(end - Time(1)).to_frames(rate) + 1)
}

/// The frames to look at: evenly spread, away from the ends, none inside a transition (half of
/// one picture and half of the next) unless there are no others.
fn candidates(project: &Project, frames: &Range<i64>) -> Vec<i64> {
    let rate = project.settings.frame_rate;
    let length = frames.end - frames.start;
    let per_second = Time::from_seconds(1).to_frames(rate).max(1);
    let count = (length * PER_SECOND / per_second)
        .clamp(1, MAX_FRAMES)
        .max(length.min(SUGGESTIONS as i64));
    let all: Vec<i64> = (0..count)
        .map(|i| frames.start + length * (2 * i + 1) / (2 * count))
        .collect();
    let steady: Vec<i64> = all
        .iter()
        .copied()
        .filter(|&n| {
            let at = Time::from_frames(n, rate);
            project
                .tracks
                .iter()
                .filter(|track| !track.hidden)
                .all(|track| active_transition(track, at).is_none())
        })
        .collect();
    if steady.is_empty() { all } else { steady }
}

/// One measured frame.
struct Seen {
    frame: i64,
    look: CoverLook,
    /// Empty when the frame is not usable.
    jpeg: Vec<u8>,
}

fn run(
    ctx: &JobContext,
    env: &Env,
    project: &Project,
    frames: Range<i64>,
) -> Result<(Vec<CoverSuggestion>, Vec<Vec<u8>>), IpcError> {
    let started = Instant::now();
    let internal = |err: &dyn std::fmt::Display| IpcError::Internal(err.to_string());
    let frames = candidates(project, &frames);
    let total = frames.len();
    ctx.set_progress(0, total);
    let mut detector = (env.load)().map_err(|err| internal(&err))?;
    let mut renderer = OfflineRenderer::new(
        Arc::clone(&env.gpu),
        OfflineOptions {
            max_readers: 2,
            max_hw_readers: 1,
            below_normal_priority: true,
            failed_media: FailedMedia::Error,
        },
    );
    renderer.set_fonts(env.fonts.clone());
    renderer.set_catalog(Arc::clone(&env.catalog));
    renderer.set_luts(env.luts.clone());
    renderer.set_mattes(env.mattes.clone());
    let size = (project.settings.width, project.settings.height);
    let (w, h) = if size.0.max(size.1) > LONG_SIDE {
        fit_long_side(size.0, size.1, LONG_SIDE)
    } else {
        size
    };

    let mut seen: Vec<Seen> = Vec::new();
    let mut failure = None;
    for (done, frame) in frames.into_iter().enumerate() {
        if ctx.is_cancelled() {
            return Err(IpcError::Cancelled("cover search cancelled".into()));
        }
        let picture = match renderer.render_frame(project, frame, (w, h), OutputFormat::Rgba8) {
            Ok(RenderedFrame::Rgba8(rgba)) => RgbImage::from_rgba(w, h, rgba),
            Ok(RenderedFrame::Gpu(_)) => None,
            Err(RenderError::Gpu) => return Err(IpcError::Unavailable("the GPU failed".into())),
            // Media that is offline there: other frames may do.
            Err(err) => {
                tracing::debug!(%err, frame, "no cover from this frame");
                failure = Some(err);
                None
            }
        };
        if let Some(picture) = picture {
            let faces = detector.detect(&picture).map_err(|err| internal(&err))?;
            let look = look(&picture.data, w, h, &faces).map_err(|err| internal(&err))?;
            let jpeg = if look.usable {
                shown(&picture).map_err(|err| internal(&err))?
            } else {
                Vec::new()
            };
            seen.push(Seen { frame, look, jpeg });
        }
        ctx.set_progress(done + 1, total);
    }
    if seen.is_empty()
        && let Some(err) = failure
    {
        return Err(IpcError::Unavailable(err.to_string()));
    }
    if ctx.is_cancelled() {
        return Err(IpcError::Cancelled("cover search cancelled".into()));
    }

    let looks: Vec<CoverLook> = seen.iter().map(|s| s.look).collect();
    let chosen = choose(&looks, SUGGESTIONS);
    tracing::info!(
        frames = total,
        usable = looks.iter().filter(|l| l.usable).count(),
        chosen = ?chosen.iter().map(|&i| seen[i].frame).collect::<Vec<_>>(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "covers suggested"
    );
    Ok(chosen
        .into_iter()
        .map(|i| {
            let cover = CoverSuggestion {
                time: Time::from_frames(seen[i].frame, project.settings.frame_rate),
                has_face: seen[i].look.face.is_some(),
            };
            (cover, std::mem::take(&mut seen[i].jpeg))
        })
        .unzip())
}

/// `picture` as the user sees it among the suggestions.
fn shown(picture: &RgbImage) -> Result<Vec<u8>, engine::media::MediaError> {
    if picture.width.max(picture.height) <= PICTURE_LONG_SIDE {
        return encode_jpeg(picture);
    }
    let (w, h) = fit_long_side(picture.width, picture.height, PICTURE_LONG_SIDE);
    encode_jpeg(&picture.resized(w, h)?)
}

#[cfg(test)]
mod tests;
