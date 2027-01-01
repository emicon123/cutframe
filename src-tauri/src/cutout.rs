//! Cutouts in the shell (ADR-0018, design `local-cutout.md` §4.3 and §7): which clips need mattes and
//! have them, and the job that makes them.
//!
//! - **What is needed** is [`needed`] for every clip of the whole project. [`Cutouts::queue_update`]
//!   compares it with the [`MatteStore`] after every edit, change of a media file, eviction and
//!   finished chunk; it pins the files, so that eviction spares them, and tells the UI.
//! - **One job of a kind at a time** ([`JobSlot`], `busy`), on the `cutout` thread. It waits while something
//!   plays, is recorded or exported, and changes nothing in the project, so there is nothing to undo.
//! - **Faces** (`face-retouch.md` §4.3): the points that the retouch effects read are made the same way,
//!   by a job of their own ([`Kind::Faces`]) with an embedded model.
//! - **Order:** the clip nearest to the playhead, there the missing chunk nearest to the frame shown,
//!   and up to [`RUN_CHUNKS`] with it. After every such run it looks again, so the work follows the
//!   playhead and a chunk that was evicted meanwhile is made again.
//! - **Every finished chunk is kept** when the job is cancelled or fails; the next one goes on from
//!   there. The file is looked at before each of them, so that no matte of a changed file is stored.
//! - **Models** ([`CutoutModels`]) are downloaded by [`crate::models`]. Tests and the e2e build use the
//!   ones of `fake`, which need no download.

use std::collections::{HashMap, HashSet};
use std::ops::{ControlFlow, Range};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use app_core::cutout::{CutoutMark, CutoutSubject};
use app_core::effects::EffectCatalog;
use app_core::faces::{FACE_TABLE_SIZE, encode_faces};
use app_core::media::{MediaAsset, MediaKind};
use app_core::tracking::{ANALYSIS_STEP, RegionTrack};
use app_core::{Clip, ClipId, Project, Time};
use engine::media::analysis::{SourceFrame, analysis_frames, source_frames};
use engine::media::derived::StoreError;
use engine::media::mattes::{
    CHUNK, Chunk, ChunkBuilder, MAX_CHUNK_FRAMES, MatteKey, MatteStore, Need, chunk_of,
    chunk_start, needed, needed_faces,
};
use engine::media::picture::RgbImage;
use engine::media::readers::lower_thread_priority;
use engine::media::{MediaError, MediaErrorKind};
use tauri::{AppHandle, Manager};
use tauri_specta::Event;
use vision::{
    Candidate, FACE_SCAN_MARGIN, FACE_SCAN_SIDE, FaceScanner, GreyImage, MatteFilter, ModNet,
    OBJECT_MARGIN, ObjectFrame, ObjectMattes, ObjectModel, PEOPLE_STEP, PeopleFrame, PeopleMattes,
    PeopleModel, PeopleResult, PromptPoint, RgbPicture, ScannedFrame, SceneDetector, SlimSam,
    StableMatte, VisionError, matte_margin, object_matte_size, people_matte_size, people_workers,
    region_at,
};

use crate::derived::OpenMedia;
use crate::ipc::IpcError;
use crate::ipc::events::CutoutStatesChanged;
use crate::ipc::types::{
    ClipCutout, CutoutModel, CutoutModelInfo, CutoutState, CutoutStates, JobId, JobKind, JobStage,
    MediaStatus,
};
use crate::jobs::{JobContext, JobManager, JobRequest, JobSlot, Priority, SlotToken};
use crate::media_status::{self, StatusKey};
use crate::model_files::RemoteFile;
use crate::models::{Model, ModelState, ModelStore};
use crate::state::AppState;

#[cfg(any(test, feature = "e2e"))]
pub mod fake;

/// The most chunks one job makes: an hour, and one more because a clip may start inside a chunk.
const MAX_CHUNKS: usize = (60 * 60 * app_core::FLICKS_PER_SECOND / CHUNK.flicks()) as usize + 1;
/// Chunks made in one go. More saves seeks and margins, fewer follow the playhead sooner.
const RUN_CHUNKS: i64 = 4;
/// Times one job makes the same chunk: again when it was evicted, but not for ever in a cache that is
/// too small for all of them.
const MAX_TRIES: u8 = 2;
/// Long side of the pictures the scene cuts are found in, pixels.
const CUT_SIDE: u32 = 160;
/// Media time around a run that the scene cuts are looked for in.
const CUT_MARGIN: Time = Time::from_seconds(1);
/// Long side of the pictures an object is cut out of; the model gains nothing from more.
const OBJECT_SIDE: u32 = 1920;
/// How often a running job reports the states.
const REPORT_EVERY: Duration = Duration::from_secs(1);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a job makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The mattes of cutouts.
    Mattes,
    /// The points of faces.
    Faces,
}

impl Kind {
    fn need(self, project: &Project, clip: &Clip, catalog: &EffectCatalog) -> Option<Need> {
        match self {
            Self::Mattes => needed(project, clip, catalog),
            Self::Faces => needed_faces(project, clip, catalog),
        }
    }

    /// For messages.
    fn noun(self) -> &'static str {
        match self {
            Self::Mattes => "cutout",
            Self::Faces => "face analysis",
        }
    }

    fn stage(self) -> JobStage {
        match self {
            Self::Mattes => JobStage::CuttingOut,
            Self::Faces => JobStage::DetectingFaces,
        }
    }

    fn job(self) -> JobKind {
        match self {
            Self::Mattes => JobKind::Cutout,
            Self::Faces => JobKind::FaceAnalysis,
        }
    }
}

/// The models as the job sees them.
pub trait CutoutModels: Send + Sync {
    fn state(&self, model: CutoutModel) -> ModelState;
    /// Downloads `model`; `progress` gets bytes done and all.
    fn download(
        &self,
        model: CutoutModel,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), IpcError>;
    /// The model for people in video of `width x height`.
    fn people(&self, width: u32, height: u32) -> Result<Arc<dyn PeopleModel>, VisionError>;
    fn object(&self) -> Result<Box<dyn ObjectModel>, VisionError>;
}

/// The real models: MODNet and SlimSAM.
impl CutoutModels for ModelStore {
    fn state(&self, model: CutoutModel) -> ModelState {
        ModelStore::state(self, &model)
    }

    fn download(
        &self,
        model: CutoutModel,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), IpcError> {
        let url = |file: &RemoteFile| file.url;
        ModelStore::download(self, &model, &url, cancel, progress)
    }

    fn people(&self, width: u32, height: u32) -> Result<Arc<dyn PeopleModel>, VisionError> {
        let file = CutoutModel::People.files()[0];
        Ok(Arc::new(ModNet::load(&self.path(file), width, height)?))
    }

    fn object(&self) -> Result<Box<dyn ObjectModel>, VisionError> {
        let files = CutoutModel::Object.files();
        let [encoder, decoder] = [0, 1].map(|at| self.path(files[at]));
        let model = SlimSam::load(&encoder, &decoder, lower_thread_priority)?;
        Ok(Box::new(model))
    }
}

/// What the cutouts need from the app; tests use fakes.
pub trait CutoutHost: Send + Sync + 'static {
    /// The whole project and the statuses of its media; `None` while the app starts.
    fn media(&self) -> Option<OpenMedia>;
    /// The open timeline and its playhead.
    fn shown(&self) -> Option<(Arc<Project>, Time)>;
    fn states_changed(&self, event: CutoutStatesChanged);
    /// Mattes appeared or are gone; during a job only at its end. Must not block.
    fn mattes_changed(&self);
}

/// The app: [`AppState`], its render cache and Tauri events.
#[derive(Debug)]
pub struct TauriCutoutHost(pub AppHandle);

impl CutoutHost for TauriCutoutHost {
    fn media(&self) -> Option<OpenMedia> {
        Some(self.0.try_state::<AppState>()?.open_media())
    }

    fn shown(&self) -> Option<(Arc<Project>, Time)> {
        let state = self.0.try_state::<AppState>()?;
        Some((state.snapshot(), state.playhead()))
    }

    fn states_changed(&self, event: CutoutStatesChanged) {
        if let Err(err) = event.emit(&self.0) {
            tracing::warn!(%err, "failed to emit cutout-states-changed");
        }
    }

    fn mattes_changed(&self) {
        if let Some(state) = self.0.try_state::<AppState>()
            && let Some(derived) = &state.derived
        {
            derived.timeline_changed();
        }
    }
}

/// Stores a finished chunk: [`MatteStore::commit`] outside tests.
type Commit =
    dyn Fn(&MatteStore, MatteKey, Time, Chunk) -> Result<(), StoreError> + Send + Sync + 'static;

#[derive(Default)]
struct State {
    reported: CutoutStates,
    /// What the running jobs make; empty without one.
    working: Vec<(Kind, Need)>,
    /// What each clip needed when it was last ready, to tell "changed since" from "never made".
    ready: HashMap<(Kind, ClipId), Need>,
    /// The store's generation the host was told about last.
    generation: u64,
}

/// See the module docs.
pub struct Cutouts {
    host: Box<dyn CutoutHost>,
    jobs: Arc<JobManager>,
    mattes: MatteStore,
    catalog: Arc<EffectCatalog>,
    models: Box<dyn CutoutModels>,
    slot: Arc<JobSlot>,
    face_slot: Arc<JobSlot>,
    state: Mutex<State>,
    /// An update waits in the pool.
    queued: AtomicBool,
    /// One update at a time, so that an older one never overwrites a newer one.
    updating: Mutex<()>,
    commit: Box<Commit>,
}

impl std::fmt::Debug for Cutouts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cutouts").finish_non_exhaustive()
    }
}

impl Cutouts {
    pub fn new(
        host: impl CutoutHost,
        jobs: Arc<JobManager>,
        mattes: MatteStore,
        catalog: Arc<EffectCatalog>,
        models: Box<dyn CutoutModels>,
    ) -> Self {
        Self {
            host: Box::new(host),
            jobs,
            mattes,
            catalog,
            models,
            slot: Arc::default(),
            face_slot: Arc::default(),
            state: Mutex::default(),
            queued: AtomicBool::new(false),
            updating: Mutex::new(()),
            commit: Box::new(MatteStore::commit),
        }
    }

    /// Stops the running jobs; their finished chunks stay.
    pub fn cancel(&self) {
        self.slot.cancel(&self.jobs);
        self.face_slot.cancel(&self.jobs);
    }

    pub fn states(&self) -> CutoutStates {
        lock(&self.state).reported.clone()
    }

    /// The states of the project as it is now: those of [`Self::states`] follow an edit a little later.
    pub fn states_now(&self) -> CutoutStates {
        self.update();
        self.states()
    }

    /// The models that the cutouts of `clips` (empty: of every clip) of `project` need and that are not
    /// here. `project` may be one that is only tried out. Reads a folder.
    pub fn downloads_for(&self, project: &Project, clips: &[ClipId]) -> Vec<CutoutModel> {
        let needs: Vec<_> = needs(project, &self.catalog, Kind::Mattes)
            .into_iter()
            .filter(|(clip, need)| {
                (clips.is_empty() || clips.contains(&clip.id)) && !self.mattes.contains(need)
            })
            .map(|(clip, _)| match clip.cutout() {
                Some(CutoutSubject::Object { .. }) => CutoutModel::Object,
                _ => CutoutModel::People,
            })
            .collect();
        [CutoutModel::People, CutoutModel::Object]
            .into_iter()
            .filter(|model| needs.contains(model) && !self.models.state(*model).downloaded)
            .collect()
    }

    /// Reads a folder: call it on a worker.
    pub fn models(&self) -> Vec<CutoutModelInfo> {
        [CutoutModel::People, CutoutModel::Object]
            .map(|model| {
                let on_disk = self.models.state(model);
                CutoutModelInfo {
                    model,
                    bytes: model_bytes(model).to_string(),
                    downloaded: on_disk.downloaded,
                    partial_bytes: on_disk.partial.map(|n| n.to_string()),
                }
            })
            .into()
    }

    /// [`Self::update`] soon, on the pool. Cheap: called with every step of a gesture.
    pub fn queue_update(self: &Arc<Self>) {
        if self.queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let this = Arc::clone(self);
        self.jobs.spawner().run(Priority::Interactive, move || {
            this.queued.store(false, Ordering::Release);
            this.update();
        });
    }

    /// Pins the files of all needed mattes and reports the states if one changed.
    fn update(&self) {
        let _in_order = lock(&self.updating);
        let Some(media) = self.host.media() else {
            return;
        };
        let [mattes, faces] =
            [Kind::Mattes, Kind::Faces].map(|kind| needs(&media.project, &self.catalog, kind));
        let all = mattes.iter().chain(&faces);
        self.mattes.pin(all.flat_map(|(_, need)| need.files()));
        let generation = self.mattes.generation();
        let (event, new_mattes) = {
            let mut state = lock(&self.state);
            let mut states = |needs: Vec<(&Clip, Need)>, kind| -> Vec<ClipCutout> {
                let state_of = |(clip, need): (&Clip, Need)| ClipCutout {
                    clip: clip.id,
                    state: self.clip_state(&mut state, &media, clip, kind, need),
                };
                needs.into_iter().map(state_of).collect()
            };
            let clips = states(mattes, Kind::Mattes);
            let faces = states(faces, Kind::Faces);
            let known = (&state.reported.clips, &state.reported.faces) == (&clips, &faces);
            let event = (!known).then(|| {
                state.reported.revision += 1;
                state.reported.clips = clips;
                state.reported.faces = faces;
                CutoutStatesChanged(state.reported.clone())
            });
            // Not for every chunk of a job: each time the render cache starts over.
            let new_mattes = state.working.is_empty() && state.generation != generation;
            if new_mattes {
                state.generation = generation;
            }
            (event, new_mattes)
        };
        if let Some(event) = event {
            self.host.states_changed(event);
        }
        if new_mattes {
            self.host.mattes_changed();
        }
    }

    fn clip_state(
        &self,
        state: &mut State,
        media: &OpenMedia,
        clip: &Clip,
        kind: Kind,
        need: Need,
    ) -> CutoutState {
        let asset = asset_of(&media.project, clip);
        if asset.is_none_or(|asset| media.statuses.get(asset) != MediaStatus::Online) {
            return CutoutState::Unavailable;
        }
        let missing = self.mattes.missing(&need);
        if missing.is_empty() {
            let track = track_of(&media.project, clip).filter(|_| kind == Kind::Mattes);
            let gaps = track.is_some_and(|track| has_gaps(track, &need));
            state.ready.insert((kind, clip.id), need);
            return CutoutState::Ready { gaps };
        }
        let making = |chunk: &i64| {
            let mut working = state.working.iter();
            working.any(|(_, w)| same_mattes(w, &need) && w.chunks.contains(chunk))
        };
        if missing.iter().all(making) {
            return CutoutState::Preparing;
        }
        CutoutState::Missing {
            outdated: state
                .ready
                .get(&(kind, clip.id))
                .is_some_and(|old| *old != need),
        }
    }

    /// Starts making the missing mattes of `clips`, or of every clip of the project that needs some;
    /// see `startCutout` for the errors. Looks at the model files, so not on the main thread.
    pub fn start(
        self: &Arc<Self>,
        clips: &[ClipId],
        allow_download: bool,
    ) -> Result<JobId, IpcError> {
        self.start_kind(Kind::Mattes, clips, allow_download)
    }

    /// Starts looking for the faces of `clips` that a retouch effect needs, as [`Self::start`]; see
    /// `startFaceAnalysis`. The model is part of the app.
    pub fn start_faces(self: &Arc<Self>, clips: &[ClipId]) -> Result<JobId, IpcError> {
        self.start_kind(Kind::Faces, clips, false)
    }

    fn start_kind(
        self: &Arc<Self>,
        kind: Kind,
        clips: &[ClipId],
        allow_download: bool,
    ) -> Result<JobId, IpcError> {
        let (slot, busy) = match kind {
            Kind::Mattes => (&self.slot, "a cutout is being prepared"),
            Kind::Faces => (&self.face_slot, "faces are being looked for"),
        };
        slot.start(busy, |token| {
                let media = self
                    .host
                    .media()
                    .ok_or_else(|| IpcError::Unavailable("the app is starting".into()))?;
                let work = self.work(&media, clips, kind)?;
                let missing = self.missing(&work);
                if missing.len() > MAX_CHUNKS {
                    let noun = kind.noun();
                    return Err(IpcError::Unavailable(format!(
                        "more than 60 minutes are missing: {noun}"
                    )));
                }
                let downloads = self.downloads(&work);
                if !downloads.is_empty() && !allow_download {
                    return Err(IpcError::Unavailable(format!(
                        "models not downloaded: {downloads:?}"
                    )));
                }
                let stage = if downloads.is_empty() {
                    kind.stage()
                } else {
                    JobStage::DownloadingModel
                };
                let total = missing.iter().map(|(_, step, _)| frames_in_chunk(*step));
                let total = total.sum::<usize>();
                let working = work.iter().map(|w| (kind, w.need.clone()));
                lock(&self.state).working.extend(working);
                let working = Working {
                    cutouts: Arc::clone(self),
                    kind,
                    _token: token,
                };
                let this = Arc::clone(self);
                let subject = work.first().filter(|_| work.len() == 1);
                let subject = subject.and_then(|w| crate::jobs::file_label(&w.path));
                let request = JobRequest::new(kind.job(), stage).subject(subject);
                let id = self.jobs.start_long(request, move |ctx| {
                    let started = Instant::now();
                    let result = Run::new(&this, &ctx, kind, total).run(&work, &downloads);
                    tracing::info!(elapsed = ?started.elapsed(), ok = result.is_ok(), ?kind, "cutout ended");
                    drop(working);
                    this.update();
                    ctx.finish(result);
                });
                tracing::info!(job = %id.0, chunks = missing.len(), ?kind, "cutout started");
                Ok(id)
            })
            .inspect(|_| self.queue_update())
    }

    /// What there is to do for `clips` (all that need something when empty).
    fn work(&self, media: &OpenMedia, clips: &[ClipId], kind: Kind) -> Result<Vec<Work>, IpcError> {
        let project = &media.project;
        let needs = needs(project, &self.catalog, kind);
        if let Some(id) = clips
            .iter()
            .find(|id| !needs.iter().any(|(clip, _)| clip.id == **id))
        {
            return Err(IpcError::InvalidEdit(format!(
                "{id:?} is not there or needs no {}",
                kind.noun()
            )));
        }
        if needs.is_empty() {
            return Err(IpcError::InvalidEdit(format!(
                "no clip needs a {}",
                kind.noun()
            )));
        }
        let mut offline = None;
        let mut work = Vec::new();
        for (clip, need) in needs {
            if !(clips.is_empty() || clips.contains(&clip.id)) {
                continue;
            }
            let Some(asset) = asset_of(project, clip) else {
                continue;
            };
            if media.statuses.get(asset) != MediaStatus::Online {
                offline = Some(clip.id);
                continue;
            }
            let subject = match clip.cutout() {
                _ if kind == Kind::Faces => Subject::Faces,
                Some(CutoutSubject::Object { marks, .. }) => {
                    let track = track_of(project, clip).cloned();
                    let track = track.ok_or_else(|| {
                        IpcError::Internal("an object cutout without its region".into())
                    })?;
                    Subject::Object(track, marks.clone())
                }
                _ => Subject::People,
            };
            work.push(Work {
                clip: clip.id,
                need,
                path: PathBuf::from(&asset.path.absolute),
                asset: asset.clone(),
                subject,
            });
        }
        match offline {
            // Asked for by name, or nothing else to do.
            Some(clip) if !clips.is_empty() || work.is_empty() => Err(IpcError::Unavailable(
                format!("the media of {clip:?} is offline or changed"),
            )),
            _ => Ok(work),
        }
    }

    /// The chunks that are missing for `work`, each once.
    fn missing(&self, work: &[Work]) -> HashSet<(MatteKey, Time, i64)> {
        work.iter()
            .flat_map(|w| {
                let missing = self.mattes.missing(&w.need).into_iter();
                missing.map(|chunk| (w.need.key, w.need.step, chunk))
            })
            .collect()
    }

    /// The models that `work` needs and that are not here.
    fn downloads(&self, work: &[Work]) -> Vec<CutoutModel> {
        [CutoutModel::People, CutoutModel::Object]
            .into_iter()
            .filter(|model| {
                work.iter()
                    .any(|w| w.subject.model() == Some(*model) && !self.mattes.contains(&w.need))
                    && !self.models.state(*model).downloaded
            })
            .collect()
    }
}

/// While a job runs, or waits to: the slot and [`State::working`].
struct Working {
    cutouts: Arc<Cutouts>,
    kind: Kind,
    _token: SlotToken,
}

impl Drop for Working {
    fn drop(&mut self) {
        let mut state = lock(&self.cutouts.state);
        state.working.retain(|(kind, _)| *kind != self.kind);
        drop(state);
        self.cutouts.queue_update();
    }
}

/// Every clip that needs mattes, or faces, those inside compounds too.
fn needs<'a>(project: &'a Project, catalog: &EffectCatalog, kind: Kind) -> Vec<(&'a Clip, Need)> {
    let clips = project.all_clips();
    clips
        .filter_map(|clip| Some((clip, kind.need(project, clip, catalog)?)))
        .collect()
}

fn asset_of<'a>(project: &'a Project, clip: &Clip) -> Option<&'a MediaAsset> {
    project.media_asset(clip.source.media()?)
}

/// The track of the object that `clip` cuts out.
fn track_of<'a>(project: &'a Project, clip: &Clip) -> Option<&'a RegionTrack> {
    Some(&project.tracked_region(clip.cutout_region()?)?.track)
}

fn same_mattes(a: &Need, b: &Need) -> bool {
    (a.key, a.step) == (b.key, b.step)
}

/// The object is not tracked in all of `need`. The track has a box every [`ANALYSIS_STEP`], so its last
/// one lies a little before the end.
fn has_gaps(track: &RegionTrack, need: &Need) -> bool {
    let slack = ANALYSIS_STEP + need.step;
    let (first, last) = track.span();
    first > need.range.start + slack || last < need.range.end - slack
}

/// The tracked box at `time`; the first and the last one also hold for the frames next to them.
fn box_at(track: &RegionTrack, time: Time) -> Option<vision::Region> {
    let (first, last) = track.span();
    let near = time.clamp(first, last);
    let away = Time((time - near).flicks().abs());
    (away <= ANALYSIS_STEP)
        .then(|| region_at(track, near))
        .flatten()
}

fn frames_in_chunk(step: Time) -> usize {
    usize::try_from(CHUNK.flicks() / step.flicks().max(1))
        .unwrap_or(1)
        .max(1)
}

fn model_bytes(model: CutoutModel) -> u64 {
    model.files().iter().map(|file| file.bytes).sum()
}

fn kib(bytes: u64) -> usize {
    usize::try_from(bytes / 1024).unwrap_or(usize::MAX)
}

#[derive(Debug, Clone)]
enum Subject {
    People,
    Object(RegionTrack, Vec<CutoutMark>),
    /// Not a cutout: the points of all faces.
    Faces,
}

impl Subject {
    /// The model that is downloaded for it.
    fn model(&self) -> Option<CutoutModel> {
        match self {
            Self::People => Some(CutoutModel::People),
            Self::Object(..) => Some(CutoutModel::Object),
            Self::Faces => None,
        }
    }
}

/// The mattes of one clip.
#[derive(Debug, Clone)]
struct Work {
    clip: ClipId,
    need: Need,
    path: PathBuf,
    asset: MediaAsset,
    subject: Subject,
}

/// Where `clip` is on the open timeline: how far from the playhead `at`, and the media time shown there
/// or at its nearest end. Clips of other timelines come last, those in a compound by its place.
fn place(shown: &Project, at: Time, clip: ClipId) -> (Time, Option<Time>) {
    let away = |top: &Clip| (top.start - at).max(at - top.end()).max(Time::ZERO);
    for top in shown.clips() {
        if top.id == clip {
            let frame = shown.settings.frame_rate.frame_duration();
            let nearest = at.clamp(top.start, (top.end() - Time(1)).max(top.start));
            return (away(top), top.frame_sample_time(nearest, frame));
        }
        if let Some(timeline) = top.source.timeline() {
            let mut inside = timeline.tracks.iter().flat_map(|track| &track.clips);
            if inside.any(|inner| contains(inner, clip)) {
                return (away(top), None);
            }
        }
    }
    (Time(i64::MAX), None)
}

fn contains(clip: &Clip, id: ClipId) -> bool {
    clip.id == id
        || clip.source.timeline().is_some_and(|timeline| {
            let mut clips = timeline.tracks.iter().flat_map(|track| &track.clips);
            clips.any(|inner| contains(inner, id))
        })
}

/// The chunk of `missing` (in order) nearest to `near`, the later one of two, and those that follow it
/// without a gap, [`RUN_CHUNKS`] at most.
fn next_run(missing: &[i64], near: i64) -> Option<Range<i64>> {
    let first = *missing
        .iter()
        .min_by_key(|chunk| ((**chunk - near).abs(), **chunk < near))?;
    let mut end = first + 1;
    while end - first < RUN_CHUNKS && missing.contains(&end) {
        end += 1;
    }
    Some(first..end)
}

/// The object model of a job, which outlives the [`ObjectMattes`] of one run.
#[derive(Clone)]
struct SharedObject(Arc<Mutex<Box<dyn ObjectModel>>>);

impl ObjectModel for SharedObject {
    fn candidates(
        &mut self,
        crop: &RgbPicture,
        prompts: &[Vec<PromptPoint>],
        cancel: &AtomicBool,
    ) -> Result<Vec<Candidate>, VisionError> {
        lock(&self.0).candidates(crop, prompts, cancel)
    }
}

/// Makes the steady mattes of the frames it gets, in order; they come out some frames later.
enum Maker {
    People {
        /// Of the mattes.
        size: (u32, u32),
        pool: PeopleMattes,
        filter: MatteFilter,
        /// The frame before went through the model.
        inferred: bool,
    },
    Object {
        mattes: ObjectMattes<SharedObject>,
        track: RegionTrack,
    },
    Faces(Box<FaceScanner>),
}

/// A frame of a run that gets a matte.
struct Frame {
    time: Time,
    /// Its number in the media, in steps.
    index: i64,
    cut: bool,
    picture: RgbPicture,
}

impl Maker {
    /// The size of the mattes of pictures like `picture`.
    fn matte_size(&self, picture: &RgbPicture) -> (u32, u32) {
        match self {
            Self::People { size, .. } => *size,
            Self::Object { .. } => object_matte_size(picture.width(), picture.height()),
            Self::Faces(_) => FACE_TABLE_SIZE,
        }
    }

    fn push(&mut self, frame: Frame, cancel: &AtomicBool) -> Result<Vec<StableMatte>, VisionError> {
        let Frame {
            time,
            index,
            cut,
            picture,
        } = frame;
        match self {
            Self::People {
                size: (width, height),
                pool,
                filter,
                inferred,
            } => {
                let picture = if (picture.width(), picture.height()) == (*width, *height) {
                    picture
                } else {
                    picture.scaled(*width, *height)
                };
                // By the number in the media, so that a run starts with the frames that any other
                // would take. Where a number is left out, two neighbours are never both filled.
                let infer = cut || !*inferred || index.rem_euclid(PEOPLE_STEP as i64) == 0;
                *inferred = infer;
                let frame = PeopleFrame {
                    time,
                    picture,
                    infer,
                    cut,
                };
                steady(filter, pool.push(frame, cancel)?)
            }
            Self::Object { mattes, track } => {
                let frame = ObjectFrame {
                    time,
                    picture,
                    region: box_at(track, time),
                    cut,
                };
                mattes.push(frame, cancel)
            }
            Self::Faces(scanner) => {
                let found = scanner.push(time, index, cut, &picture)?;
                Ok(found.into_iter().map(face_table).collect())
            }
        }
    }

    fn finish(self, cancel: &AtomicBool) -> Result<Vec<StableMatte>, VisionError> {
        match self {
            Self::People {
                pool, mut filter, ..
            } => {
                let mut out = steady(&mut filter, pool.finish(cancel)?)?;
                out.extend(filter.finish());
                Ok(out)
            }
            Self::Object { mattes, .. } => mattes.finish(),
            Self::Faces(scanner) => Ok(scanner.finish().into_iter().map(face_table).collect()),
        }
    }
}

/// The faces of a frame in the form that is stored.
fn face_table(frame: ScannedFrame) -> StableMatte {
    let (width, height) = FACE_TABLE_SIZE;
    StableMatte {
        time: frame.time,
        cut: frame.cut,
        matte: Some(GreyImage {
            width,
            height,
            data: encode_faces(&frame.faces),
        }),
    }
}

fn steady(
    filter: &mut MatteFilter,
    results: Vec<PeopleResult>,
) -> Result<Vec<StableMatte>, VisionError> {
    let mut out = Vec::new();
    for PeopleResult { input, error } in results {
        if let Some(err) = error {
            tracing::warn!(%err, "a frame of a cutout failed; its neighbours fill it");
        }
        out.extend(filter.push(input)?);
    }
    Ok(out)
}

/// Sorts the mattes of a run into its chunks. A chunk starts with the matte shown at its start, which may
/// be that of a frame before it.
struct Writer {
    /// The chunk being filled, and the end of the run.
    chunks: Range<i64>,
    size: (u32, u32),
    /// The last matte at or before the start of the chunk being filled, or in it.
    held: Option<Vec<u8>>,
    open: Option<ChunkBuilder>,
    frames: usize,
}

impl Writer {
    fn new(chunks: Range<i64>, size: (u32, u32)) -> Self {
        Self {
            chunks,
            size,
            held: None,
            open: None,
            frames: 0,
        }
    }

    /// Adds a matte; hands every chunk that ended before it to `done`.
    fn push(
        &mut self,
        matte: StableMatte,
        done: &mut dyn FnMut(i64, Chunk) -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        let chunk = chunk_of(matte.time);
        while self.chunks.start < chunk.min(self.chunks.end) {
            self.close(done)?;
        }
        let alpha = match matte.matte {
            Some(grey) if (grey.width, grey.height) == self.size => grey.data,
            Some(_) => return Err(bug("a matte of another size")),
            // Nothing is kept where the object is lost.
            None => vec![0; self.size.0 as usize * self.size.1 as usize],
        };
        if self.chunks.contains(&chunk) {
            if self.open.is_none() && matte.time > chunk_start(chunk) {
                self.open_with_held()?;
            }
            if self.frames < MAX_CHUNK_FRAMES {
                self.add(matte.time, matte.cut, &alpha)?;
            }
        }
        self.held = Some(alpha);
        Ok(())
    }

    /// The end of the run: what the last frame shows goes on.
    fn finish(
        mut self,
        done: &mut dyn FnMut(i64, Chunk) -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        while !self.chunks.is_empty() {
            self.close(done)?;
        }
        Ok(())
    }

    fn open_with_held(&mut self) -> Result<(), IpcError> {
        let Some(held) = self.held.take() else {
            return Ok(());
        };
        self.add(chunk_start(self.chunks.start), false, &held)?;
        self.held = Some(held);
        Ok(())
    }

    fn add(&mut self, time: Time, cut: bool, alpha: &[u8]) -> Result<(), IpcError> {
        let mut builder = match self.open.take() {
            Some(builder) => builder,
            None => ChunkBuilder::new(self.chunks.start, self.size).map_err(bug)?,
        };
        builder.push(time, cut, alpha).map_err(bug)?;
        self.open = Some(builder);
        self.frames += 1;
        Ok(())
    }

    fn close(
        &mut self,
        done: &mut dyn FnMut(i64, Chunk) -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        if self.open.is_none() {
            self.open_with_held()?;
        }
        let Some(builder) = self.open.take() else {
            return Err(IpcError::Io("the video has no frames there".into()));
        };
        let chunk = self.chunks.start;
        self.chunks.start += 1;
        self.frames = 0;
        done(chunk, builder.finish().map_err(bug)?)
    }
}

fn bug(err: impl std::fmt::Display) -> IpcError {
    IpcError::Internal(err.to_string())
}

fn vision_error(err: VisionError) -> IpcError {
    match err {
        VisionError::Cancelled => cancelled(),
        other => bug(other),
    }
}

fn cancelled() -> IpcError {
    IpcError::Cancelled("the preparation was cancelled".into())
}

fn store_error(err: StoreError) -> IpcError {
    let message = err.to_string();
    match err {
        StoreError::DiskFull => IpcError::DiskFull(message),
        StoreError::CacheFull => IpcError::CacheFull(message),
        StoreError::Io(_) => IpcError::Io(message),
    }
}

/// One run of the job.
struct Run<'a> {
    cutouts: &'a Cutouts,
    ctx: &'a JobContext,
    kind: Kind,
    /// Frames of finished runs, and of all.
    done: usize,
    total: usize,
    people: Option<((u32, u32), Arc<dyn PeopleModel>)>,
    object: Option<SharedObject>,
    /// How often each chunk was made.
    tries: HashMap<(MatteKey, Time, i64), u8>,
    reported: Instant,
}

impl<'a> Run<'a> {
    fn new(cutouts: &'a Cutouts, ctx: &'a JobContext, kind: Kind, total: usize) -> Self {
        Self {
            cutouts,
            ctx,
            kind,
            done: 0,
            total,
            people: None,
            object: None,
            tries: HashMap::new(),
            reported: Instant::now(),
        }
    }

    fn run(mut self, work: &[Work], downloads: &[CutoutModel]) -> Result<(), IpcError> {
        self.download(downloads)?;
        self.ctx.set_stage(self.kind.stage());
        self.ctx.set_progress(0, self.total);
        loop {
            self.ctx.checkpoint()?;
            let Some((work, chunks)) = self.next(work) else {
                return Ok(());
            };
            self.make(work, chunks.clone())?;
            self.done += frames_in_chunk(work.need.step) * (chunks.end - chunks.start) as usize;
            self.progress(0);
        }
    }

    fn progress(&self, more: usize) {
        self.ctx
            .set_progress((self.done + more).min(self.total), self.total);
    }

    fn download(&self, models: &[CutoutModel]) -> Result<(), IpcError> {
        let total: u64 = models.iter().map(|model| model_bytes(*model)).sum();
        let mut before = 0;
        for &model in models {
            let mut progress = |done: u64, _: u64| {
                self.ctx.set_progress(kib(before + done), kib(total));
            };
            let models = &self.cutouts.models;
            models.download(model, self.ctx.cancel_flag(), &mut progress)?;
            tracing::info!(?model, "cutout model downloaded");
            before += model_bytes(model);
        }
        Ok(())
    }

    /// The next chunks to make: what is nearest to the playhead now.
    fn next<'w>(&self, work: &'w [Work]) -> Option<(&'w Work, Range<i64>)> {
        let shown = self.cutouts.host.shown();
        let (work, near, missing) = work
            .iter()
            .filter_map(|w| {
                let mut missing = self.cutouts.mattes.missing(&w.need);
                missing.retain(|chunk| {
                    let tries = self.tries.get(&(w.need.key, w.need.step, *chunk));
                    tries.is_none_or(|n| *n < MAX_TRIES)
                });
                let (away, media) = shown.as_ref().map_or((Time::ZERO, None), |(project, at)| {
                    place(project, *at, w.clip)
                });
                let near = media.map_or(w.need.chunks.start, chunk_of);
                (!missing.is_empty()).then_some((away, (w, near, missing)))
            })
            .min_by_key(|(away, _)| *away)?
            .1;
        Some((work, next_run(&missing, near)?))
    }

    fn make(&mut self, work: &Work, chunks: Range<i64>) -> Result<(), IpcError> {
        self.check_file(work)?;
        if work.asset.kind == MediaKind::Image {
            return self.make_photo(work);
        }
        let range = chunk_start(chunks.start)..chunk_start(chunks.end);
        let cuts = self.cuts(work, &range)?;
        let video = work.asset.info.video.as_ref();
        let (width, height) = video.ok_or_else(|| bug("no video"))?.display_size();
        let step = work.need.step;
        let (mut maker, side, margin) = match &work.subject {
            Subject::People => {
                let model = self.people(width, height)?;
                let size = model.size();
                let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
                let maker = Maker::People {
                    size,
                    pool: PeopleMattes::new(model, people_workers(cores), lower_thread_priority)
                        .map_err(|err| IpcError::Io(err.to_string()))?,
                    filter: MatteFilter::new(),
                    inferred: false,
                };
                let margin = Time(step.flicks() * matte_margin(PEOPLE_STEP) as i64);
                (maker, size.0.max(size.1), margin)
            }
            Subject::Object(track, marks) => {
                let side = OBJECT_SIDE.min(width.max(height));
                let maker = Maker::Object {
                    mattes: ObjectMattes::new(self.object()?, marks.clone()),
                    track: track.clone(),
                };
                (maker, side, OBJECT_MARGIN)
            }
            Subject::Faces => {
                let maker = Maker::Faces(Box::new(FaceScanner::new().map_err(vision_error)?));
                let side = FACE_SCAN_SIDE.min(width.max(height));
                (maker, side, Time(step.flicks() * FACE_SCAN_MARGIN as i64))
            }
        };

        let ctx = self.ctx;
        let cancel = ctx.cancel_flag();
        let mut writer = None;
        let mut last: Option<(i64, Time)> = None;
        let mut count = 0;
        let mut failed = None;
        let around = (range.start - margin).max(Time::ZERO)..range.end + margin;
        let mut visit = |frame: SourceFrame<'_>| -> Result<(), IpcError> {
            ctx.checkpoint()?;
            let index = (frame.time.flicks() + step.flicks() / 2).div_euclid(step.flicks());
            if last.is_some_and(|(before, _)| before == index) {
                return Ok(());
            }
            // A cut at a frame that was left out is one at the next.
            let cut = last.is_some_and(|(_, before)| {
                cuts.iter().any(|cut| before < *cut && *cut <= frame.time)
            });
            last = Some((index, frame.time));
            let frame_to_make = Frame {
                time: frame.time,
                index,
                cut,
                picture: picture(frame.picture)?,
            };
            let size = maker.matte_size(&frame_to_make.picture);
            let writer = writer.get_or_insert_with(|| Writer::new(chunks.clone(), size));
            for matte in maker.push(frame_to_make, cancel).map_err(vision_error)? {
                writer.push(matte, &mut |chunk, data| self.store(work, chunk, data))?;
            }
            if range.contains(&frame.time) {
                count += 1;
                self.progress(count);
            }
            Ok(())
        };
        source_frames(
            &work.path,
            &work.asset,
            around,
            side,
            cancel,
            &mut |frame| match visit(frame) {
                Ok(()) => ControlFlow::Continue(()),
                Err(err) => {
                    failed = Some(err);
                    ControlFlow::Break(())
                }
            },
        )
        .map_err(|err| self.media_error(work, &err))?;
        if let Some(err) = failed {
            return Err(err);
        }
        let mut writer =
            writer.ok_or_else(|| IpcError::Io("the video has no frames there".into()))?;
        let mut store = |chunk, data| self.store(work, chunk, data);
        for matte in maker.finish(cancel).map_err(vision_error)? {
            writer.push(matte, &mut store)?;
        }
        writer.finish(&mut store)
    }

    /// A photo has one matte, in chunk 0.
    fn make_photo(&mut self, work: &Work) -> Result<(), IpcError> {
        let matte = match work.subject {
            Subject::Faces => self.photo_faces(work)?,
            _ => self.photo_matte(work)?,
        };
        let size = matte.matte.as_ref().map(|m| (m.width, m.height));
        let mut writer = Writer::new(0..1, size.ok_or_else(|| bug("no matte"))?);
        let mut store = |chunk, data| self.store(work, chunk, data);
        writer.push(matte, &mut store)?;
        writer.finish(&mut store)
    }

    fn photo_faces(&self, work: &Work) -> Result<StableMatte, IpcError> {
        self.photo(work, FACE_SCAN_SIDE, &mut |picture, _| {
            let mut scanner = FaceScanner::new()?;
            scanner.push(Time::ZERO, 0, false, &picture)?;
            let found = scanner.finish().into_iter().next();
            let found = found.ok_or_else(|| VisionError::Model("a frame was lost".into()))?;
            Ok(face_table(found))
        })
    }

    fn photo_matte(&mut self, work: &Work) -> Result<StableMatte, IpcError> {
        let video = work.asset.info.video.as_ref();
        let (width, height) = video.ok_or_else(|| bug("no picture"))?.display_size();
        let model = self.people(width, height)?;
        let (w, h) = model.size();
        self.photo(work, w.max(h), &mut |picture, cancel| {
            Ok(StableMatte {
                time: Time::ZERO,
                cut: false,
                matte: Some(model.matte(&picture.scaled(w, h), cancel)?),
            })
        })
    }

    /// What `make` gets out of the photo, which it sees with a long side of `side` pixels.
    fn photo(
        &self,
        work: &Work,
        side: u32,
        make: &mut dyn FnMut(RgbPicture, &AtomicBool) -> Result<StableMatte, VisionError>,
    ) -> Result<StableMatte, IpcError> {
        let cancel = self.ctx.cancel_flag();
        let mut matte = None;
        let whole = Time::ZERO..CHUNK;
        analysis_frames(
            &work.path,
            &work.asset,
            whole,
            CHUNK,
            side,
            &|_| false,
            cancel,
            &mut |_, image| {
                let made = picture(image);
                matte = Some(made.and_then(|picture| make(picture, cancel).map_err(vision_error)));
                ControlFlow::Break(())
            },
        )
        .map_err(|err| self.media_error(work, &err))?;
        matte.ok_or_else(|| IpcError::Io("the photo has no picture".into()))?
    }

    /// The first frames of the scenes in and around `range`.
    fn cuts(&self, work: &Work, range: &Range<Time>) -> Result<Vec<Time>, IpcError> {
        let around = (range.start - CUT_MARGIN).max(Time::ZERO)..range.end + CUT_MARGIN;
        let mut detector = SceneDetector::new();
        let mut stopped = false;
        let cancel = self.ctx.cancel_flag();
        source_frames(
            &work.path,
            &work.asset,
            around,
            CUT_SIDE,
            cancel,
            &mut |f| {
                if self.ctx.checkpoint().is_err() {
                    stopped = true;
                    return ControlFlow::Break(());
                }
                let RgbImage {
                    data,
                    width,
                    height,
                } = f.picture;
                detector.push(f.time, data, *width, *height);
                ControlFlow::Continue(())
            },
        )
        .map_err(|err| self.media_error(work, &err))?;
        if stopped {
            return Err(cancelled());
        }
        Ok(detector.finish())
    }

    /// Stores a finished chunk, unless the job was cancelled or the file is another one by now.
    fn store(&mut self, work: &Work, chunk: i64, data: Chunk) -> Result<(), IpcError> {
        if self.ctx.is_cancelled() {
            return Err(cancelled());
        }
        self.check_file(work)?;
        let Need { key, step, .. } = work.need;
        let cutouts = self.cutouts;
        (cutouts.commit)(&cutouts.mattes, key, step, data).map_err(store_error)?;
        *self.tries.entry((key, step, chunk)).or_default() += 1;
        if self.reported.elapsed() >= REPORT_EVERY {
            self.reported = Instant::now();
            cutouts.update();
        }
        Ok(())
    }

    fn check_file(&self, work: &Work) -> Result<(), IpcError> {
        let status = media_status::check(&work.asset);
        if status == MediaStatus::Online {
            return Ok(());
        }
        let host = self.ctx.host();
        host.media_status(vec![(StatusKey::of(&work.asset), status)]);
        Err(IpcError::Unavailable(
            "the media file is offline or changed".into(),
        ))
    }

    fn media_error(&self, work: &Work, err: &MediaError) -> IpcError {
        if err.kind == MediaErrorKind::Cancelled {
            return cancelled();
        }
        // A file that is gone or was replaced is the reason, whatever the decoder says.
        match self.check_file(work) {
            Err(offline) => offline,
            Ok(()) => IpcError::Io(err.to_string()),
        }
    }

    fn people(&mut self, width: u32, height: u32) -> Result<Arc<dyn PeopleModel>, IpcError> {
        let size = people_matte_size(width, height);
        if let Some((loaded, model)) = &self.people
            && *loaded == size
        {
            return Ok(Arc::clone(model));
        }
        // One model at a time: each takes hundreds of megabytes.
        self.object = None;
        self.people = None;
        let model = self.cutouts.models.people(width, height);
        let model = model.map_err(vision_error)?;
        self.people = Some((size, Arc::clone(&model)));
        Ok(model)
    }

    fn object(&mut self) -> Result<SharedObject, IpcError> {
        if let Some(model) = &self.object {
            return Ok(model.clone());
        }
        self.people = None;
        let model = self.cutouts.models.object().map_err(vision_error)?;
        let model = SharedObject(Arc::new(Mutex::new(model)));
        self.object = Some(model.clone());
        Ok(model)
    }
}

fn picture(image: &RgbImage) -> Result<RgbPicture, IpcError> {
    RgbPicture::new(image.width, image.height, image.data.clone()).map_err(vision_error)
}

/// The models in `dir`; the e2e build has its own, which need no download, unless
/// [`crate::e2e::CUTOUT_MODELS_ENV`] names a folder with the real ones.
pub fn models(dir: &Path) -> Box<dyn CutoutModels> {
    #[cfg(feature = "e2e")]
    if crate::e2e::ENABLED {
        return match std::env::var_os(crate::e2e::CUTOUT_MODELS_ENV) {
            Some(real) => Box::new(ModelStore::new(real.into())),
            None => Box::new(fake::FakeModels::default()),
        };
    }
    Box::new(ModelStore::new(dir.to_owned()))
}

#[cfg(test)]
mod tests;
