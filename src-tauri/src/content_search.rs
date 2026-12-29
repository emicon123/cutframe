//! Searching the project's media by what it shows (F4.22, ADR-0017, design `content-search.md`):
//! the models on disk, the job that looks through the media, and the search itself.
//!
//! - **Models** (three files) live in `<app data>/models/search`, downloaded by [`crate::model_files`]
//!   once the user agreed. After that nothing here uses the network.
//! - **The job** ([`ContentSearch::start`], a below-normal `content-index` thread that pauses for
//!   playback, edits and exports) samples every video and image that has no complete index yet, with
//!   one embedding per distinct picture. It follows the open project: media added meanwhile is
//!   looked through too. An index is written when its media is done, and also half-finished when the
//!   job is stopped, so the next run goes on there.
//! - **Indexes** are `content-v1.bin` in the preview cache folder of the media, keyed by its content:
//!   they survive reopening, moving and relinking, and changed media gets a new one. They are
//!   derived data: nothing is stored in the project and there is nothing to undo.
//! - **Searching** compares the query with every index in memory. The text model stays loaded for
//!   [`TEXT_MODEL_IDLE`] after the last use.

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use app_core::media::MediaKind;
use app_core::{MediaAsset, MediaId, Project, Time};
use engine::media::analysis::sampled_frames;
use engine::media::cache::{PreviewCache, Product};
use engine::media::picture::RgbImage;
use engine::media::{MediaError, MediaErrorKind};
use vision::VisionError;
use vision::semantic::{ContentIndex, Embedding, MomentLimits, PICTURE_SIDE, best_moments};

use crate::ipc::IpcError;
use crate::ipc::events::ContentIndexChanged;
use crate::ipc::types::{
    ContentMatch, ContentQuery, ContentSearchStatus, JobId, JobKind, JobStage, MediaStatus,
};
use crate::jobs::{JobContext, JobManager, JobRequest, JobSlot};
use crate::media_status;
use crate::model_files::{RemoteFile, download_file, kib, part_of};

/// Where the models live, under the app data folder.
pub const MODELS_DIR: &str = "models/search";
/// Time between two samples of a video.
const INTERVAL: Time = Time::from_seconds(2);
/// A longer video is sampled this often at most, evenly.
const MAX_POINTS: i64 = 1800;
/// The mean difference per colour value (0-255) below which a picture is the one before.
const SAME_PICTURE: f32 = 3.0;
/// The text model takes about 750 MB of memory; it is let go this long after the last search.
const TEXT_MODEL_IDLE: Duration = Duration::from_secs(90);
/// Characters of a description that are read; the model takes about 60 word pieces.
const MAX_QUERY_CHARS: usize = 300;

/// The SigLIP 2 files (Apache-2.0).
#[derive(Debug, Clone, Copy)]
pub struct ModelFiles {
    pub pictures: RemoteFile,
    pub texts: RemoteFile,
    pub tokenizer: RemoteFile,
}

impl ModelFiles {
    fn all(&self) -> [&RemoteFile; 3] {
        [&self.tokenizer, &self.pictures, &self.texts]
    }
}

/// SigLIP 2 base, 32-pixel patches, 256 x 256 pictures, as half-precision ONNX. The 8-bit versions
/// are much smaller but lose Polish words and a third of the right answers (ADR-0017).
const FILES: ModelFiles = ModelFiles {
    pictures: RemoteFile {
        file: "vision_model_fp16.onnx",
        url: "https://huggingface.co/onnx-community/siglip2-base-patch32-256-ONNX/resolve/7efccb86b5b6601bfe9e14326e1c11b40b68d44c/onnx/vision_model_fp16.onnx",
        bytes: 189_374_263,
        sha256: "44fcd984cf4ac4baba5b4776192c0b141a120c6981df49732c681d4fe8ddc718",
    },
    texts: RemoteFile {
        file: "text_model_fp16.onnx",
        url: "https://huggingface.co/onnx-community/siglip2-base-patch32-256-ONNX/resolve/7efccb86b5b6601bfe9e14326e1c11b40b68d44c/onnx/text_model_fp16.onnx",
        bytes: 564_862_230,
        sha256: "3f8149272095410332433ca84f2c99611ed4679429eff43fbf3983ea15664ef3",
    },
    // Google's own copy.
    tokenizer: RemoteFile {
        file: "tokenizer.model",
        url: "https://storage.googleapis.com/big_vision/gemma_tokenizer.model",
        bytes: 4_241_111,
        sha256: "6969e64047744a44bb3abfb5c50f8de0f7ed8b571d5444426ef931f651d1a0ef",
    },
};

/// The models in one folder.
#[derive(Debug, Clone)]
pub struct ModelStore {
    dir: PathBuf,
    files: ModelFiles,
}

impl ModelStore {
    pub fn new(dir: PathBuf) -> Self {
        Self::with_files(dir, FILES)
    }

    pub fn with_files(dir: PathBuf, files: ModelFiles) -> Self {
        Self { dir, files }
    }

    fn path(&self, file: &RemoteFile) -> PathBuf {
        self.dir.join(file.file)
    }

    /// A file of the right size; the hash was checked before it got its name.
    fn has(&self, file: &RemoteFile) -> bool {
        std::fs::metadata(self.path(file)).is_ok_and(|m| m.len() == file.bytes)
    }

    fn total_bytes(&self) -> u64 {
        self.files.all().iter().map(|f| f.bytes).sum()
    }

    /// Bytes on disk, unfinished downloads included.
    fn bytes_on_disk(&self) -> u64 {
        let size = |path: PathBuf| std::fs::metadata(path).map_or(0, |m| m.len());
        self.files
            .all()
            .iter()
            .map(|file| {
                if self.has(file) {
                    file.bytes
                } else {
                    size(part_of(&self.dir, file)).min(file.bytes)
                }
            })
            .sum()
    }

    fn is_downloaded(&self) -> bool {
        self.files.all().iter().all(|file| self.has(file))
    }

    fn download(&self, ctx: &JobContext) -> Result<(), IpcError> {
        let total = self.total_bytes();
        let mut done = 0;
        for file in self.files.all() {
            if !self.has(file) {
                download_file(
                    &self.dir,
                    file,
                    file.url,
                    ctx.cancel_flag(),
                    &mut |now, _| {
                        ctx.set_progress(kib(done + now), kib(total));
                    },
                )?;
            }
            done += file.bytes;
        }
        Ok(())
    }

    fn delete(&self) -> std::io::Result<()> {
        for file in self.files.all() {
            for path in [self.path(file), part_of(&self.dir, file)] {
                match std::fs::remove_file(path) {
                    Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

/// Pictures to embeddings, as the job sees it; tests use fakes.
pub trait EmbedPicture: Send {
    /// A picture of [`PICTURE_SIDE`] x [`PICTURE_SIDE`].
    fn embed(&mut self, picture: &RgbImage) -> Result<Embedding, VisionError>;
}

impl EmbedPicture for vision::semantic::ImageEncoder {
    fn embed(&mut self, picture: &RgbImage) -> Result<Embedding, VisionError> {
        vision::semantic::ImageEncoder::embed(self, &picture.data)
    }
}

/// Descriptions to embeddings.
pub trait EmbedText: Send {
    fn embed(&mut self, text: &str) -> Result<Embedding, VisionError>;
}

impl EmbedText for vision::semantic::TextEncoder {
    fn embed(&mut self, text: &str) -> Result<Embedding, VisionError> {
        vision::semantic::TextEncoder::embed(self, text)
    }
}

/// Loads the encoders from the downloaded files.
pub trait LoadEncoders: Send + Sync {
    fn pictures(&self, model: &Path) -> Result<Box<dyn EmbedPicture>, VisionError>;
    fn texts(&self, model: &Path, tokenizer: &Path) -> Result<Box<dyn EmbedText>, VisionError>;
}

struct Siglip;

impl LoadEncoders for Siglip {
    fn pictures(&self, model: &Path) -> Result<Box<dyn EmbedPicture>, VisionError> {
        Ok(Box::new(vision::semantic::ImageEncoder::load(model)?))
    }

    fn texts(&self, model: &Path, tokenizer: &Path) -> Result<Box<dyn EmbedText>, VisionError> {
        Ok(Box::new(vision::semantic::TextEncoder::load(
            model, tokenizer,
        )?))
    }
}

/// The text model while it is loaded.
#[derive(Default)]
struct TextModel {
    encoder: Option<Box<dyn EmbedText>>,
    /// Counts the uses, so that only the last one's timer lets it go.
    uses: u64,
}

/// The running job, the indexes read so far and the text model. One per app.
pub struct ContentSearch {
    slot: Arc<JobSlot>,
    loader: Box<dyn LoadEncoders>,
    /// By content hash; complete ones and unfinished ones.
    indexes: Mutex<HashMap<String, Arc<ContentIndex>>>,
    /// Content that could not be read this session: not tried again.
    unreadable: Mutex<HashSet<String>>,
    /// Locked while a text is embedded, so that searches queue up.
    text: Arc<Mutex<TextModel>>,
}

impl std::fmt::Debug for ContentSearch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContentSearch")
            .field("slot", &self.slot)
            .finish_non_exhaustive()
    }
}

impl Default for ContentSearch {
    fn default() -> Self {
        Self::with_loader(Box::new(Siglip))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The media that can be searched: videos and images, each content once.
fn visual_media(project: &Project) -> Vec<&MediaAsset> {
    let mut seen = HashSet::new();
    project
        .media
        .iter()
        .filter(|asset| matches!(asset.kind, MediaKind::Video | MediaKind::Image))
        // Files the app made for removed objects are not listed in the media panel.
        .filter(|asset| !project.is_patch(asset.id))
        .filter(|asset| seen.insert(&asset.fingerprint.hash))
        .collect()
}

/// How often and how many times `asset` is sampled.
fn sampling(asset: &MediaAsset) -> (Time, u32) {
    let duration = match asset.info.duration {
        Some(duration) if asset.kind == MediaKind::Video => duration.flicks().max(1),
        _ => return (INTERVAL, 1),
    };
    // Rounded up; both are positive.
    let parts = |of: i64, size: i64| (of - 1) / size + 1;
    let interval = INTERVAL.flicks().max(parts(duration, MAX_POINTS));
    let points = parts(duration, interval);
    (
        Time::from_flicks(interval),
        u32::try_from(points).unwrap_or(1),
    )
}

/// An empty index for `asset`.
fn fresh(asset: &MediaAsset) -> ContentIndex {
    let end = asset
        .info
        .duration
        .filter(|_| asset.kind == MediaKind::Video);
    ContentIndex::new(end.unwrap_or(Time::ZERO), sampling(asset).1)
}

/// Whether two pictures of the same size look the same.
fn same_picture(a: &RgbImage, b: &RgbImage) -> bool {
    let sum: u64 = a
        .data
        .iter()
        .zip(&b.data)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    a.data.len() == b.data.len() && sum as f32 <= SAME_PICTURE * a.data.len() as f32
}

fn cancelled() -> IpcError {
    IpcError::Cancelled("content indexing cancelled".into())
}

fn model_error(err: VisionError) -> IpcError {
    IpcError::Internal(err.to_string())
}

fn not_downloaded() -> IpcError {
    IpcError::Unavailable("the search model is not downloaded".into())
}

/// How the look through one medium ended without an error of the whole job.
enum Looked {
    Done,
    /// It cannot be read, now or at all.
    Skipped,
}

impl ContentSearch {
    pub fn with_loader(loader: Box<dyn LoadEncoders>) -> Self {
        Self {
            slot: Arc::default(),
            loader,
            indexes: Mutex::default(),
            unreadable: Mutex::default(),
            text: Arc::default(),
        }
    }

    /// Asks the running job to stop (quit).
    pub fn cancel(&self, jobs: &JobManager) {
        self.slot.cancel(jobs);
    }

    /// The index of `asset`, from memory or the cache; also an unfinished one.
    fn index(&self, cache: Option<&PreviewCache>, asset: &MediaAsset) -> Option<Arc<ContentIndex>> {
        let hash = &asset.fingerprint.hash;
        if let Some(index) = lock(&self.indexes).get(hash) {
            return Some(Arc::clone(index));
        }
        let bytes = cache?.get(hash, Product::Content)?;
        let index = ContentIndex::from_bytes(&bytes).filter(|i| i.points() == sampling(asset).1)?;
        let index = Arc::new(index);
        lock(&self.indexes).insert(hash.clone(), Arc::clone(&index));
        Some(index)
    }

    fn keep(&self, cache: Option<&PreviewCache>, asset: &MediaAsset, index: ContentIndex) {
        let hash = &asset.fingerprint.hash;
        if let Some(cache) = cache
            && let Err(err) = cache.put(hash, Product::Content, &index.to_bytes())
        {
            tracing::warn!(%err, "content index not written");
        }
        lock(&self.indexes).insert(hash.clone(), Arc::new(index));
    }

    fn is_searchable(&self, cache: Option<&PreviewCache>, asset: &MediaAsset) -> bool {
        self.index(cache, asset).is_some_and(|i| i.is_complete())
    }

    /// Whether the job can look through `asset` now. A changed file is not what the project knows
    /// under this hash.
    fn is_pending(&self, cache: Option<&PreviewCache>, asset: &MediaAsset) -> bool {
        !self.is_searchable(cache, asset)
            && !lock(&self.unreadable).contains(&asset.fingerprint.hash)
            && media_status::check(asset) == MediaStatus::Online
    }

    /// What can be searched and what the job would still look through. Reads the disk.
    pub fn status(
        &self,
        models: &ModelStore,
        cache: Option<&PreviewCache>,
        project: &Project,
    ) -> ContentSearchStatus {
        let media = visual_media(project);
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let searchable = media.iter().filter(|a| self.is_searchable(cache, a));
        let pending = media.iter().filter(|a| self.is_pending(cache, a));
        let (searchable, pending) = (searchable.count(), pending.count());
        ContentSearchStatus {
            model_bytes: models.total_bytes().to_string(),
            model_bytes_on_disk: models.bytes_on_disk().to_string(),
            downloaded: models.is_downloaded(),
            searchable: count(searchable),
            pending: count(pending),
            skipped: count(media.len().saturating_sub(searchable + pending)),
            job: self.slot.running(),
        }
    }

    /// Starts looking through the open project's media. Errors (immediate): `busy`, `unavailable`
    /// (the model is missing and `allow_download` is false).
    pub fn start(
        self: &Arc<Self>,
        jobs: &JobManager,
        models: ModelStore,
        cache: Option<Arc<PreviewCache>>,
        allow_download: bool,
    ) -> Result<JobId, IpcError> {
        let downloaded = models.is_downloaded();
        if !downloaded && !allow_download {
            return Err(not_downloaded());
        }
        let this = Arc::clone(self);
        self.slot
            .start("the media is being looked through", |token| {
                let stage = if downloaded {
                    JobStage::IndexingContent
                } else {
                    JobStage::DownloadingModel
                };
                let job = JobRequest::new(JobKind::ContentIndex, stage);
                let id = jobs.start_long(job, move |ctx| {
                    let result = this.run(&ctx, &models, cache.as_deref());
                    drop(token);
                    ctx.finish(result);
                });
                tracing::info!(job = %id.0, "content indexing started");
                Ok(id)
            })
    }

    fn run(
        &self,
        ctx: &JobContext,
        models: &ModelStore,
        cache: Option<&PreviewCache>,
    ) -> Result<(), IpcError> {
        models.download(ctx)?;
        ctx.set_stage(JobStage::IndexingContent);
        ctx.set_progress(0, 1);
        let mut encoder: Option<Box<dyn EmbedPicture>> = None;
        // Sampling points of the media finished in this run, and media not to be tried again in it.
        let mut done = 0;
        let mut skipped = HashSet::new();
        loop {
            ctx.checkpoint()?;
            let project = ctx.host().snapshot();
            let pending: Vec<&MediaAsset> = visual_media(&project)
                .into_iter()
                .filter(|a| !skipped.contains(&a.fingerprint.hash) && self.is_pending(cache, a))
                .collect();
            let Some(asset) = pending.first() else {
                return Ok(());
            };
            let encoder = match &mut encoder {
                Some(encoder) => encoder,
                none => none.insert(
                    self.loader
                        .pictures(&models.path(&models.files.pictures))
                        .map_err(model_error)?,
                ),
            };
            let total: usize = pending.iter().map(|a| sampling(a).1 as usize).sum();
            let looked = self.look(ctx, cache, asset, encoder.as_mut(), &mut |visited| {
                ctx.set_progress(done + visited, done + total);
            })?;
            match looked {
                Looked::Done => done += sampling(asset).1 as usize,
                Looked::Skipped => {
                    skipped.insert(asset.fingerprint.hash.clone());
                }
            }
            ctx.host().content_index_changed(ContentIndexChanged {
                job_id: ctx.id(),
                media: asset.id,
            });
        }
    }

    /// Looks through one medium, from where the last run stopped.
    fn look(
        &self,
        ctx: &JobContext,
        cache: Option<&PreviewCache>,
        asset: &MediaAsset,
        encoder: &mut dyn EmbedPicture,
        progress: &mut dyn FnMut(usize),
    ) -> Result<Looked, IpcError> {
        let started = Instant::now();
        let (interval, points) = sampling(asset);
        let mut index = self
            .index(cache, asset)
            .map_or_else(|| fresh(asset), Arc::unwrap_or_clone);
        let first = index.visited();
        let mut before: Option<RgbImage> = None;
        let mut failed = None;
        let mut embedded = 0u32;
        let result = sampled_frames(
            Path::new(&asset.path.absolute),
            asset,
            first..points,
            interval,
            (PICTURE_SIDE, PICTURE_SIDE),
            ctx.cancel_flag(),
            &mut |_, time, picture| {
                if ctx.checkpoint().is_err() {
                    failed = Some(cancelled());
                    return ControlFlow::Break(());
                }
                if before.as_ref().is_some_and(|b| same_picture(b, picture)) {
                    index.push(time, None);
                } else {
                    match encoder.embed(picture) {
                        Ok(embedding) => index.push(time, Some(&embedding)),
                        Err(err) => {
                            failed = Some(model_error(err));
                            return ControlFlow::Break(());
                        }
                    }
                    embedded += 1;
                    before = Some(picture.clone());
                }
                progress(index.visited() as usize);
                ControlFlow::Continue(())
            },
        );
        let complete = index.is_complete();
        if index.visited() > first {
            self.keep(cache, asset, index);
        }
        if let Some(err) = failed {
            return Err(err);
        }
        match result {
            Ok(()) if complete => {
                tracing::info!(media = %asset.id, points, embedded, elapsed = ?started.elapsed(), "content indexed");
                Ok(Looked::Done)
            }
            Ok(()) => Err(cancelled()),
            Err(MediaError {
                kind: MediaErrorKind::Cancelled,
                ..
            }) => Err(cancelled()),
            Err(err) => {
                tracing::warn!(%err, media = %asset.id, "media not indexed by content");
                // A file that is gone or locked may come back.
                if !matches!(
                    err.kind,
                    MediaErrorKind::FileNotFound | MediaErrorKind::AccessDenied
                ) {
                    lock(&self.unreadable).insert(asset.fingerprint.hash.clone());
                }
                Ok(Looked::Skipped)
            }
        }
    }

    /// The moments that fit `query`, best first. Media not looked through yet is left out.
    /// Blocks for about a fifth of a second (longer when the text model has to be loaded).
    /// Errors: `unavailable` (no model), `invalidEdit` (the picture to compare with is not
    /// indexed), `internal`.
    pub fn search(
        &self,
        models: &ModelStore,
        cache: Option<&PreviewCache>,
        project: &Project,
        query: &ContentQuery,
    ) -> Result<Vec<ContentMatch>, IpcError> {
        let media: Vec<(MediaId, Arc<ContentIndex>)> = visual_media(project)
            .into_iter()
            .filter_map(|asset| Some((asset.id, self.index(cache, asset)?)))
            .collect();
        let (embedding, limits) = match query {
            ContentQuery::Text { text } => {
                let text: String = text.trim().chars().take(MAX_QUERY_CHARS).collect();
                if text.is_empty() {
                    return Ok(Vec::new());
                }
                (self.embed_text(models, &text)?, MomentLimits::TEXT)
            }
            ContentQuery::Picture { media: id, time } => {
                let hash = project.media_asset(*id).map(|a| &a.fingerprint.hash);
                // The same content may be listed under another id.
                let picture = hash
                    .and_then(|hash| lock(&self.indexes).get(hash).cloned())
                    .and_then(|index| index.at(*time));
                let picture = picture
                    .ok_or_else(|| IpcError::InvalidEdit("the picture is not indexed".into()))?;
                (picture, MomentLimits::PICTURE)
            }
        };
        let indexes: Vec<&ContentIndex> = media.iter().map(|(_, index)| index.as_ref()).collect();
        Ok(best_moments(&indexes, &embedding, limits)
            .into_iter()
            .map(|moment| ContentMatch {
                media: media[moment.index].0,
                start: moment.start,
                end: moment.end,
                best: moment.best,
            })
            .collect())
    }

    fn embed_text(&self, models: &ModelStore, text: &str) -> Result<Embedding, IpcError> {
        let mut model = lock(&self.text);
        if model.encoder.is_none() {
            if !models.is_downloaded() {
                return Err(not_downloaded());
            }
            let files = &models.files;
            let started = Instant::now();
            let encoder = self
                .loader
                .texts(&models.path(&files.texts), &models.path(&files.tokenizer))
                .map_err(model_error)?;
            tracing::info!(elapsed = ?started.elapsed(), "text model loaded");
            model.encoder = Some(encoder);
        }
        model.uses += 1;
        let uses = model.uses;
        let embedding = model
            .encoder
            .as_mut()
            .ok_or_else(not_downloaded)?
            .embed(text)
            .map_err(model_error);
        drop(model);
        let text_model = Arc::clone(&self.text);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(TEXT_MODEL_IDLE).await;
            let mut model = lock(&text_model);
            if model.uses == uses {
                model.encoder = None;
            }
        });
        embedding
    }

    /// Deletes the models; the indexes stay. Errors: `busy` (the job runs), `io`.
    pub fn delete_models(&self, models: &ModelStore) -> Result<(), IpcError> {
        if self.slot.running().is_some() {
            return Err(IpcError::Busy("the media is being looked through".into()));
        }
        let mut model = lock(&self.text);
        model.encoder = None;
        models.delete().map_err(|err| IpcError::io(&err))
    }
}

#[cfg(test)]
mod tests;
