//! The render cache in the shell (design `docs/design/performance.md` §4.4): which parts of the
//! open timeline are worth rendering ahead, and the job that renders them.
//!
//! - There is one live job at a time. It analyses the timeline the preview shows and then renders
//!   the missing segments, nearest to the playhead first. A job that waits reads the timeline when
//!   it starts, so edits leave it alone; an edit during its run cancels it and queues a new one,
//!   which the job lane starts 1 s after the last edit.
//! - The analysis always runs: it is what the strip above the ruler shows, and it finds segments
//!   made before (undo, a project opened again). Rendering needs `autoRenderCache` or the user.
//! - A segment is offered to the preview only together with the snapshot, LUTs and fonts it was
//!   computed for ([`SegmentMap`]); the preview compares them on every frame. Nothing here has to
//!   be fast for a stale picture never to show.
//! - The job stays out of the job list until it has something to render.
//!
//! Everything lives under the locks of [`Derived`], in their order.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use app_core::effects::EffectCatalog;
use app_core::{MediaAsset, MediaId, Project, Time};
use engine::export::encoders::EncoderCandidate;
use engine::export::plan::plan_segment;
use engine::export::run::{
    ExportError, ExportErrorKind, ExportObserver, ExportRequest, ExportStage, ExportSummary,
    OutputKind,
};
use engine::media::derived::{DerivedFile, DerivedKind, DerivedStore, StoreError};
use engine::media::mattes::MatteStore;
use engine::media::readers::SegmentMap;
use engine::render::segments::{Segment, SegmentContext, large_media, segments};
use engine::render::{GpuContext, LutStore};
use engine::text::FontLibraryHandle;

use super::{
    CLOSE_RETRY, CLOSE_WAIT, Derived, End, OpenMedia, Phase, Problem, State, Ticket, Token, lock,
};
use crate::ipc::IpcError;
use crate::ipc::events::RenderCacheChanged;
use crate::ipc::types::{
    JobId, JobKind, JobStage, MediaStatus, RenderCacheRange, RenderCacheState, RenderCacheView,
};
use crate::jobs::{JobContext, JobManager, JobRequest, Priority};

/// Automatic rendering stops when the segments of the open timeline would take more than this
/// share of the size limit.
const AUTO_SHARE: u64 = 2;

/// The timeline the preview shows and all it is drawn with.
#[derive(Debug, Clone)]
pub struct ShownTimeline {
    /// The very `Arc` the preview reads.
    pub project: Arc<Project>,
    /// Its `ProjectState::revision`.
    pub revision: u64,
    pub luts: LutStore,
    pub mattes: MatteStore,
    pub fonts: FontLibraryHandle,
    pub catalog: Arc<EffectCatalog>,
    /// `None` once the preview gave up.
    pub gpu: Option<RenderGpu>,
}

#[derive(Debug, Clone)]
pub struct RenderGpu {
    pub context: Arc<GpuContext>,
    /// `Budgets::heavy_threshold` of the adapter.
    pub heavy_threshold: u32,
}

/// Renders one segment: `run_export` in the app, a fake in tests.
pub(super) type SegmentMaker = dyn Fn(Arc<GpuContext>, ExportRequest, &dyn ExportObserver) -> Result<ExportSummary, ExportError>
    + Send
    + Sync;

/// What the segments of a timeline depend on.
#[derive(Debug, Clone)]
struct Inputs {
    project: Arc<Project>,
    luts: u64,
    fonts: u64,
    /// A frame is rendered ahead only with all its mattes, so new ones make more segments possible.
    mattes: u64,
    /// Changes when a proxy is made or deleted.
    large_media: HashSet<MediaId>,
}

impl Inputs {
    fn of(shown: &ShownTimeline, proxies: &HashMap<String, DerivedFile>) -> Self {
        Self {
            luts: shown.luts.generation(),
            fonts: shown.fonts.generation(),
            mattes: shown.mattes.generation(),
            large_media: large_media(&shown.project, proxies),
            project: Arc::clone(&shown.project),
        }
    }

    fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.project, &other.project)
            && (self.luts, self.fonts, self.mattes) == (other.luts, other.fonts, other.mattes)
            && self.large_media == other.large_media
    }
}

#[derive(Debug)]
struct Analysis {
    inputs: Inputs,
    revision: u64,
    /// In time order.
    segments: Vec<Segment>,
}

#[derive(Debug)]
struct RenderJob {
    id: JobId,
    by_user: bool,
    ticket: Arc<Ticket>,
    /// What it works on; `None` until it started.
    inputs: Option<Inputs>,
}

impl RenderJob {
    fn is_live(&self) -> bool {
        !self.ticket.withdrawn.load(Ordering::Relaxed)
    }

    fn withdraw(&self, jobs: &JobManager) {
        if !self.ticket.withdrawn.swap(true, Ordering::Relaxed) {
            jobs.cancel(self.id);
        }
    }
}

/// The part of [`State`] about the render cache.
#[derive(Debug, Default)]
pub(super) struct RenderState {
    /// At most one live job, and withdrawn ones that have not ended.
    jobs: Vec<RenderJob>,
    analysis: Option<Analysis>,
    /// Segments of the analysis on disk, by hash.
    ready: HashMap<String, DerivedFile>,
    /// Segments of the analysis that show offline or changed media.
    away: HashSet<String>,
    rendering: Option<String>,
    /// Segments that could not be made or read this session.
    failed: HashSet<String>,
    /// Segments made for the open project this session, also of earlier states of it.
    made: HashSet<String>,
    /// The user stopped or cleared it, or it cannot work here: nothing automatic until the next
    /// import or open.
    pub(super) suspended: bool,
    reported: RenderCacheView,
}

impl RenderState {
    /// Takes over how finished jobs ended; the reason to stop automatic work, if one gave it.
    pub(super) fn settle(&mut self) -> Vec<End> {
        let mut ends = Vec::new();
        let suspended = &mut self.suspended;
        self.jobs.retain(|job| {
            let Phase::Ended(end) = job.ticket.phase() else {
                return true;
            };
            // Withdrawn jobs are not the user's cancel.
            *suspended |= end == End::Failed || end == End::Cancelled && job.is_live();
            ends.push(end);
            false
        });
        ends
    }

    fn live(&mut self) -> Option<&mut RenderJob> {
        self.jobs.iter_mut().find(|job| job.is_live())
    }

    pub(super) fn has_jobs(&self) -> bool {
        !self.jobs.is_empty()
    }

    pub(super) fn withdraw_all(&self, jobs: &JobManager) {
        for job in &self.jobs {
            job.withdraw(jobs);
        }
    }

    /// The analysis, if there is one of `inputs`, is also that of the later `revision`: revisions
    /// grow without another timeline (a cancelled gesture, a media status, a compound opened and
    /// closed). Returns whether there is.
    fn is_analysed(&mut self, inputs: &Inputs, revision: u64) -> bool {
        match &mut self.analysis {
            Some(analysis) if analysis.inputs.same(inputs) => {
                analysis.revision = analysis.revision.max(revision);
                true
            }
            _ => false,
        }
    }

    fn analysed(&self) -> &[Segment] {
        self.analysis.as_ref().map_or(&[], |a| &a.segments)
    }

    pub(super) fn knows(&self, hash: &str) -> bool {
        self.made.contains(hash) || self.analysed().iter().any(|s| s.hash == hash)
    }

    pub(super) fn fail(&mut self, hash: &str) {
        self.failed.insert(hash.to_owned());
        self.ready.remove(hash);
    }

    /// The segments whose files the preview may use, and which ones it must not.
    pub(super) fn look_up(&mut self, media: &OpenMedia, leaving: &HashSet<String>) -> Vec<String> {
        let away: HashSet<String> = self
            .analysed()
            .iter()
            .filter(|segment| {
                segment.media.iter().any(|&id| {
                    let asset = media.project.media_asset(id);
                    asset.is_none_or(|a| media.statuses.get(a) != MediaStatus::Online)
                })
            })
            .map(|segment| segment.hash.clone())
            .collect();
        let wanted = self
            .analysed()
            .iter()
            .map(|segment| &segment.hash)
            .filter(|&hash| {
                !away.contains(hash) && !self.failed.contains(hash) && !leaving.contains(hash)
            })
            .cloned()
            .collect();
        self.away = away;
        wanted
    }

    pub(super) fn set_ready(&mut self, ready: HashMap<String, DerivedFile>) {
        self.made.extend(ready.keys().cloned());
        self.ready = ready;
    }

    pub(super) fn ready_hashes(&self) -> impl Iterator<Item = &String> {
        self.ready.keys()
    }

    /// What the preview gets; `None` without a segment.
    pub(super) fn segment_map(&self) -> Option<SegmentMap> {
        let analysis = self.analysis.as_ref()?;
        let ready: Vec<_> = analysis
            .segments
            .iter()
            .filter_map(|segment| Some((segment.clone(), self.ready.get(&segment.hash)?.clone())))
            .collect();
        (!ready.is_empty()).then(|| SegmentMap {
            project: Arc::clone(&analysis.inputs.project),
            luts: analysis.inputs.luts,
            fonts: analysis.inputs.fonts,
            ready,
        })
    }

    /// Segments that can be rendered and are not there.
    fn missing(&self) -> impl Iterator<Item = &Segment> {
        self.analysed().iter().filter(|segment| {
            let hash = &segment.hash;
            !self.ready.contains_key(hash)
                && !self.away.contains(hash)
                && !self.failed.contains(hash)
        })
    }

    /// The segment to render next: the one nearest to `playhead`.
    fn next(&self, playhead: Time) -> Option<&Segment> {
        let rate = self.analysis.as_ref()?.inputs.project.settings.frame_rate;
        let frame = playhead.to_frames(rate);
        self.missing()
            .min_by_key(|segment| (segment.distance(frame), segment.first_frame))
    }

    /// `segment` keeps the timeline's segments within the share of automatic work.
    fn fits_automatically(&self, segment: &Segment, limit: u64) -> bool {
        let Some(analysis) = &self.analysis else {
            return false;
        };
        let bytes = |s: &Segment| segment_bytes(&analysis.inputs.project, s);
        let ready = analysis.segments.iter();
        let used: u64 = ready
            .filter(|s| self.ready.contains_key(&s.hash))
            .map(bytes)
            .sum();
        used + bytes(segment) <= limit / AUTO_SHARE
    }

    fn view(&self) -> RenderCacheView {
        let Some(analysis) = &self.analysis else {
            return RenderCacheView::default();
        };
        let rate = analysis.inputs.project.settings.frame_rate;
        let mut ranges: Vec<RenderCacheRange> = Vec::new();
        for segment in &analysis.segments {
            if self.away.contains(&segment.hash) {
                continue;
            }
            let state = if self.ready.contains_key(&segment.hash) {
                RenderCacheState::Ready
            } else if self.rendering.as_ref() == Some(&segment.hash) {
                RenderCacheState::Rendering
            } else {
                RenderCacheState::Needed
            };
            let start = Time::from_frames(segment.first_frame, rate);
            let end = Time::from_frames(segment.end_frame(), rate);
            match ranges.last_mut() {
                Some(last) if last.end == start && last.state == state => last.end = end,
                _ => ranges.push(RenderCacheRange { start, end, state }),
            }
        }
        RenderCacheView {
            project_revision: analysis.revision,
            ranges,
        }
    }
}

fn segment_bytes(project: &Project, segment: &Segment) -> u64 {
    let first = u32::try_from(segment.first_frame).unwrap_or(u32::MAX);
    plan_segment(project, first, segment.frames).estimated_bytes
}

impl State {
    /// Segments are rendered without being asked.
    fn renders_automatically(&self) -> bool {
        self.settings.auto_render_cache
            && self.stop.is_none()
            && !self.clearing
            && !self.render.suspended
    }

    /// What the job renders next, for the user (`by_user`) or by itself.
    fn next_segment(&self, by_user: bool, playhead: Time) -> Option<&Segment> {
        if !by_user && !self.renders_automatically() {
            return None;
        }
        self.render.next(playhead).filter(|segment| {
            by_user || self.render.fits_automatically(segment, self.settings.limit)
        })
    }

    /// Stops an automatic job that is rendering when automatic rendering was turned off.
    pub(super) fn stop_unwanted_render(&mut self, jobs: &JobManager) {
        let unwanted = !self.renders_automatically() && self.render.rendering.is_some();
        if unwanted
            && let Some(job) = self.render.live()
            && !job.by_user
        {
            job.withdraw(jobs);
        }
    }
}

struct Observer<'a>(&'a JobContext);

impl ExportObserver for Observer<'_> {
    fn cancelled(&self) -> bool {
        self.0.is_cancelled()
    }

    fn stage(&self, _: ExportStage) {}

    // The job counts the frames of all its segments.
    fn set_total(&self, _: u32) {}

    fn frame_done(&self) {
        self.0.step_done();
    }

    // Playback holds the job at its next frame instead.
    fn playback_active(&self) -> bool {
        false
    }

    fn checkpoint(&self) {
        // Also when the app closes, which does not set the flag.
        if self.0.checkpoint().is_err() {
            self.0.cancel_flag().store(true, Ordering::Relaxed);
        }
    }
}

impl From<ExportError> for Problem {
    fn from(err: ExportError) -> Self {
        let failure = match err {
            ExportError::Cancelled => return Self::cancelled(),
            ExportError::Failed(failure) => failure,
        };
        let message = failure.to_string();
        match failure.kind {
            ExportErrorKind::DiskFull => Self(End::DiskFull, IpcError::DiskFull(message)),
            ExportErrorKind::NoEncoder | ExportErrorKind::EncoderFailed | ExportErrorKind::Gpu => {
                Self(End::Failed, IpcError::Unavailable(message))
            }
            _ => Self(End::Failed, IpcError::Io(message)),
        }
    }
}

/// Why a segment was not made.
enum Miss {
    /// This one cannot be made; the others may.
    Segment(Problem),
    /// The job ends.
    Job(Problem),
}

impl<T: Into<Problem>> From<T> for Miss {
    fn from(problem: T) -> Self {
        Self::Job(problem.into())
    }
}

impl Derived {
    /// The preview shows another timeline, or other LUTs or fonts: [`Self::follow_timeline`]
    /// soon, on the pool. Never blocks, takes no lock but the pool's; the app calls it for every
    /// edit.
    pub fn timeline_changed(self: &Arc<Self>) {
        if self.follow_queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let this = Arc::clone(self);
        self.jobs.spawner().run(Priority::Interactive, move || {
            this.follow_queued.store(false, Ordering::Release);
            this.follow_timeline();
        });
    }

    /// Cancels a job that works on what is not shown any more, and queues one if there is
    /// something to analyse or to render.
    pub(super) fn follow_timeline(self: &Arc<Self>) {
        let Some(shown) = self.host.shown() else {
            return;
        };
        let playhead = self.host.playhead();
        {
            let mut state = lock(&self.state);
            state.settle();
            let now = Inputs::of(&shown, &state.published.proxies);
            let analysed = state.render.is_analysed(&now, shown.revision);
            let live = match state.render.live() {
                Some(job) if job.inputs.as_ref().is_none_or(|inputs| inputs.same(&now)) => true,
                Some(job) => {
                    job.withdraw(&self.jobs);
                    false
                }
                None => false,
            };
            if !live
                && shown.gpu.is_some()
                && !state.clearing
                && (!analysed || state.next_segment(false, playhead).is_some())
            {
                self.start_render(&mut state, false);
            }
        }
        self.report_render();
    }

    fn start_render(self: &Arc<Self>, state: &mut State, by_user: bool) -> JobId {
        let ticket = Arc::new(Ticket::default());
        let token = Token {
            derived: Arc::clone(self),
            ticket: Arc::clone(&ticket),
        };
        let request = JobRequest::new(JobKind::RenderCache, JobStage::RenderingPreview);
        let request = if by_user {
            request.priority(Priority::Interactive)
        } else {
            request.quiet()
        };
        // The body waits for the state, which the caller holds, so it finds its entry.
        let id = self.jobs.start_long(request, move |ctx| {
            Arc::clone(&token.derived).run_render(ctx, &token);
        });
        // Ended at once: the app is closing.
        if !matches!(ticket.phase(), Phase::Ended(_)) {
            state.render.jobs.push(RenderJob {
                id,
                by_user,
                ticket,
                inputs: None,
            });
        }
        id
    }

    /// Renders what is missing because the user asked (`render_preview_cache`), whatever the
    /// preference says and whatever failed before. Returns the job: a new one, or the live one.
    pub fn render_now(self: &Arc<Self>) -> Result<JobId, IpcError> {
        let mut state = lock(&self.state);
        if state.clearing {
            return Err(IpcError::Busy("the cache is being cleared".into()));
        }
        state.settle();
        state.render.failed.clear();
        state.render.suspended = false;
        if let Some(job) = state.render.live() {
            job.by_user = true;
            let id = job.id;
            self.jobs.raise(id);
            return Ok(id);
        }
        Ok(self.start_render(&mut state, true))
    }

    /// Deletes the segments of the open timeline, and those made for earlier states of it this
    /// session (`clear_preview_cache`). Nothing is rendered by itself until the next import or
    /// open. Blocks: call it on a worker.
    pub fn clear_segments(self: &Arc<Self>) {
        let hashes: HashSet<String> = {
            let mut state = lock(&self.state);
            state.render.suspended = true;
            state.render.withdraw_all(&self.jobs);
            let render = &mut state.render;
            let mut hashes = std::mem::take(&mut render.made);
            hashes.extend(render.analysed().iter().map(|s| s.hash.clone()));
            hashes
        };
        // Without the slot: the job may be waiting for it.
        let deadline = Instant::now() + CLOSE_WAIT;
        while self.has_render_jobs() && Instant::now() < deadline {
            std::thread::sleep(CLOSE_RETRY);
        }
        let mut slot = lock(&self.slot);
        self.sync_without(&mut slot, &hashes);
        self.delete(&slot, DerivedKind::Render, &hashes);
        self.sync_without(&mut slot, &HashSet::new());
    }

    fn has_render_jobs(&self) -> bool {
        let mut state = lock(&self.state);
        state.settle();
        state.render.jobs.iter().any(|job| !job.is_live())
    }

    /// The view last sent as `render-cache-changed`.
    pub fn render_cache(&self) -> RenderCacheView {
        lock(&self.state).render.reported.clone()
    }

    /// Sends the view if it changed: after an analysis, a media change and once per segment, so
    /// far below 10 per second.
    pub(super) fn report_render(&self) {
        let mut state = lock(&self.state);
        let view = state.render.view();
        if state.render.reported != view {
            state.render.reported = view.clone();
            // Under the lock, so events keep the order of the changes.
            self.host.render_cache_changed(RenderCacheChanged(view));
        }
    }

    /// The job, on the thread of the derived lane.
    fn run_render(self: &Arc<Self>, ctx: JobContext, token: &Token) {
        token.set(Phase::Running);
        let result = self.render_missing(&ctx, token);
        lock(&self.state).render.rendering = None;
        let result = result.map_err(|Problem(end, err)| {
            token.set(Phase::Ended(end));
            err
        });
        // Published before `job-finished`; takes over how it ended.
        self.sync();
        ctx.finish(result);
    }

    /// The end `Made` is set here, under the lock that decides there is nothing left to do, so
    /// [`Self::render_now`] never joins a job that is about to end.
    fn render_missing(self: &Arc<Self>, ctx: &JobContext, token: &Token) -> Result<(), Problem> {
        let (shown, inputs) = self.claim_timeline(ctx)?;
        let gpu = shown.gpu.clone().ok_or_else(|| {
            let message = "no preview engine";
            Problem(End::Moot, IpcError::Unavailable(message.into()))
        })?;
        self.analyse(ctx, &shown, &inputs, gpu.heavy_threshold)?;

        let mut encoders = None;
        let mut done = 0;
        let mut problem = None;
        loop {
            ctx.checkpoint().map_err(|_| Problem::cancelled())?;
            let playhead = self.host.playhead();
            let segment = {
                let mut state = lock(&self.state);
                if ctx.is_cancelled() {
                    return Err(Problem::cancelled());
                }
                let by_user = state.render.live().is_some_and(|job| job.by_user);
                let next = state.next_segment(by_user, playhead).cloned();
                state.render.rendering = next.as_ref().map(|segment| segment.hash.clone());
                let Some(segment) = next else {
                    token.set(Phase::Ended(End::Made));
                    return problem.map_or(Ok(()), Err);
                };
                let left: usize = state.render.missing().map(|s| s.frames as usize).sum();
                ctx.set_progress(done, done + left);
                segment
            };
            ctx.show();
            self.report_render();
            let encoders = match &encoders {
                Some(encoders) => encoders,
                None => encoders.insert(self.encoders(ctx)?),
            };
            match self.render_segment(ctx, &shown, &inputs, &gpu.context, encoders, &segment) {
                Ok(()) => done += segment.frames as usize,
                Err(Miss::Job(problem)) => return Err(problem),
                Err(Miss::Segment(Problem(end, err))) => {
                    tracing::warn!(?err, hash = segment.hash, "cannot render a segment");
                    let mut state = lock(&self.state);
                    if end == End::Moot {
                        state.render.away.insert(segment.hash.clone());
                    } else {
                        state.render.fail(&segment.hash);
                    }
                    problem = Some(Problem(End::Made, err));
                }
            }
        }
    }

    /// Reads the shown timeline and records it as what this job works on.
    fn claim_timeline(&self, ctx: &JobContext) -> Result<(ShownTimeline, Inputs), Problem> {
        let shown = || {
            self.host.shown().ok_or_else(|| {
                Problem(
                    End::Moot,
                    IpcError::Unavailable("the app is starting".into()),
                )
            })
        };
        let mut now = shown()?;
        loop {
            let inputs = {
                let mut state = lock(&self.state);
                let inputs = Inputs::of(&now, &state.published.proxies);
                let id = ctx.id();
                if let Some(job) = state.render.jobs.iter_mut().find(|job| job.id == id) {
                    job.inputs = Some(inputs.clone());
                }
                inputs
            };
            // An edit before the inputs were recorded could not see that this job is outdated.
            let again = shown()?;
            if Arc::ptr_eq(&again.project, &now.project) {
                return Ok((now, inputs));
            }
            now = again;
        }
    }

    /// Finds the segments, unless the last analysis was of the same.
    fn analyse(
        self: &Arc<Self>,
        ctx: &JobContext,
        shown: &ShownTimeline,
        inputs: &Inputs,
        threshold: u32,
    ) -> Result<(), Problem> {
        if lock(&self.state).render.is_analysed(inputs, shown.revision) {
            self.report_render();
            return Ok(());
        }
        let started = Instant::now();
        let context = SegmentContext {
            catalog: &shown.catalog,
            luts: &shown.luts,
            fonts: &shown.fonts.library(),
            mattes: &shown.mattes,
            large_media: &inputs.large_media,
            app_version: env!("CARGO_PKG_VERSION"),
        };
        let found = segments(&shown.project, &context, threshold, &|| {
            ctx.checkpoint().is_err()
        })
        .ok_or_else(Problem::cancelled)?;
        tracing::debug!(
            segments = found.len(),
            elapsed = ?started.elapsed(),
            "render cache analysis"
        );
        let mut slot = lock(&self.slot);
        {
            let mut state = lock(&self.state);
            if ctx.is_cancelled() {
                return Err(Problem::cancelled());
            }
            let render = &mut state.render;
            let other = |a: &Analysis| a.inputs.project.id != inputs.project.id;
            if render.analysis.as_ref().is_some_and(other) {
                render.made.clear();
            }
            render.analysis = Some(Analysis {
                inputs: inputs.clone(),
                revision: shown.revision,
                segments: found,
            });
        }
        self.sync_without(&mut slot, &HashSet::new());
        Ok(())
    }

    fn render_segment(
        &self,
        ctx: &JobContext,
        shown: &ShownTimeline,
        inputs: &Inputs,
        gpu: &Arc<GpuContext>,
        encoders: &[EncoderCandidate],
        segment: &Segment,
    ) -> Result<(), Miss> {
        // The hash names the contents the project expects, so it must be made from them.
        let originals: Vec<&MediaAsset> = segment
            .media
            .iter()
            .filter_map(|&id| shown.project.media_asset(id))
            .collect();
        let check = || {
            originals
                .iter()
                .try_for_each(|asset| self.check_original(ctx, asset))
                .map_err(Miss::Segment)
        };
        check()?;
        let (store, out) = {
            let mut slot = lock(&self.slot);
            if ctx.is_cancelled() {
                return Err(Problem::cancelled().into());
            }
            let limit = lock(&self.state).settings.limit;
            let store = slot.open(limit).map_err(StoreError::from)?.clone();
            if let Some(file) = store.get(DerivedKind::Render, &segment.hash) {
                self.add_segment(&store, file);
                return Ok(());
            }
            slot.make_room(segment_bytes(&shown.project, segment))?;
            let out = store
                .begin(DerivedKind::Render, &segment.hash)
                .map_err(StoreError::from)?;
            (store, out)
        };
        let first = u32::try_from(segment.first_frame).unwrap_or(u32::MAX);
        let plan = plan_segment(&shown.project, first, segment.frames);
        let request = ExportRequest {
            output_kind: OutputKind::PreviewSegment,
            project: Arc::clone(&shown.project),
            plan,
            candidates: encoders.to_vec(),
            explicit_encoder: false,
            output: out.path().to_owned(),
            overwrite: false,
            cover: None,
            fonts: shown.fonts.clone(),
            catalog: Arc::clone(&shown.catalog),
            luts: shown.luts.clone(),
            mattes: shown.mattes.clone(),
        };
        let made = (self.segment_maker)(Arc::clone(gpu), request, &Observer(ctx));
        // LUTs and fonts are shared with the app: replaced during the run, it drew with others.
        if ctx.is_cancelled() {
            return Err(Problem::cancelled().into());
        }
        if (shown.luts.generation(), shown.fonts.generation()) != (inputs.luts, inputs.fonts) {
            let message = "LUTs or fonts changed";
            return Err(Problem(End::Moot, IpcError::Cancelled(message.into())).into());
        }
        // An original that was overwritten or went away explains any failure.
        check()?;
        let summary = made.map_err(|err| {
            let whole_job = matches!(&err, ExportError::Cancelled)
                || matches!(&err, ExportError::Failed(f) if matches!(
                    f.kind,
                    ExportErrorKind::NoEncoder
                        | ExportErrorKind::EncoderFailed
                        | ExportErrorKind::Gpu
                        | ExportErrorKind::DiskFull
                ));
            if whole_job {
                Miss::Job(err.into())
            } else {
                Miss::Segment(err.into())
            }
        })?;
        if summary.frames != segment.frames {
            let message = format!("{} of {} frames", summary.frames, segment.frames);
            return Err(Miss::Segment(Problem(
                End::Failed,
                IpcError::Internal(message),
            )));
        }
        let _slot = lock(&self.slot);
        let file = out.commit(Time::ZERO, (plan.width, plan.height), segment.frames)?;
        self.add_segment(&store, file);
        Ok(())
    }

    /// A segment is on disk: the preview may read it. The caller holds the slot.
    fn add_segment(&self, store: &DerivedStore, file: DerivedFile) {
        let mut state = lock(&self.state);
        state.render.made.insert(file.hash.clone());
        state.render.ready.insert(file.hash.clone(), file);
        let proxies = state.published.proxies.clone();
        self.publish(Some(store), &mut state, proxies);
    }
}

#[cfg(test)]
mod tests;
