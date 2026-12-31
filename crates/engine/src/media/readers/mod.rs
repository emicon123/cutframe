//! Video readers and the frame provider of the render graph (render-graph.md §4.1, §5.3, §5.4,
//! §6, §10; playback.md §7).
//!
//! [`ReaderPool`] implements [`FrameProvider`] over a project snapshot. It opens a reader thread
//! per (media, video stream) on first use, at most [`ReaderOptions::max_readers`] of them, of
//! which at most [`ReaderOptions::max_hw_readers`] decode in hardware (D3D12VA on the render
//! device, zero-copy when the device samples NV12/P010; VideoToolbox with frames copied back on
//! macOS). Readers that the frames of the last 5 s did not use are closed. Images are decoded
//! once on a worker thread. The preview lowers these limits when GPU memory runs short
//! ([`ReaderPool::set_limits`], `crate::budget`).
//!
//! Each reader runs forward (decode ahead from a seek point) or, for reversed clips, in
//! GOP-reverse mode (`clip-speed-audio.md` §5.2, `window.rs`): the pool binds readers per media
//! and direction, at most [`MAX_REVERSE_READERS`] of them in reverse mode. How a lookup steers
//! its reader follows the layer's [`Pace`] and the transport rate set with
//! [`ReaderPool::set_rate`].
//!
//! Readers never take the document lock: the owner hands the pool project snapshots
//! ([`ReaderPool::set_project`]), from which it only reads media paths and streams.
//!
//! The owner gets [`ReaderEvent`]s through the callback given to [`ReaderPool::new`], from
//! reader threads: `FrameReady` (coalesced: at most one until the next lookup that waits) and
//! `MediaUnavailable` (once per media and pool).
//!
//! **Originals only.** [`ReaderPool::new`] reads the files of the project's media and nothing
//! else. Only the preview's pool, made with [`ReaderPool::for_preview`], can be given derived
//! files ([`PreviewSources`]): it reads a media's proxy where there is one, with the original's
//! stream info, and goes back to the original when the proxy fails (`DerivedFailed`). Rendered
//! segments of the timeline ([`SegmentMap`]) are not media: only `ReaderPool::segment_frame`
//! reads them.

mod decode_path;
mod image;
mod queue;
mod sources;
mod window;
mod worker;

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app_core::media::{MediaId, VideoStreamInfo};
use app_core::{Project, Time};
use arc_swap::ArcSwap;

pub use decode_path::DecodePath;
pub(crate) use decode_path::software_threads_here as software_decode_threads;
pub(crate) use sources::segment_stream;
pub use sources::{PreviewSources, SegmentMap};

use self::decode_path::{
    HwSlots, PathInputs, PathMemory, hw_decode_allowed_by_env, initial_path, software_threads_here,
};
use self::image::{ImageCache, ImageJob};
use self::queue::{CPU_QUEUE_BYTES, Mode, Reach};
use self::sources::{BindingFile, segment_media};
use self::window::REVERSE_WINDOW_BYTES;
use self::worker::{Reader, ReaderConfig, ReaderSource, Steering};
use super::derived::DerivedFile;
use super::error::{MediaError, MediaErrorKind};
use crate::render::GpuContext;
use crate::render::frames::{
    FetchPolicy, FrameLookup, FrameProvider, FrameRef, FrameSpan, Pace, PlaceholderKind,
};
use crate::render::segments::Segment;

#[cfg(windows)]
use super::d3d12::{HwDevice, MIN_HW_EXTENT, READER_QUEUE_DEPTH};
#[cfg(target_os = "macos")]
use super::videotoolbox::{HwDevice, MIN_HW_EXTENT, READER_QUEUE_DEPTH};
#[cfg(not(any(windows, target_os = "macos")))]
const READER_QUEUE_DEPTH: usize = 6;
#[cfg(not(any(windows, target_os = "macos")))]
const MIN_HW_EXTENT: i32 = 256;

/// Readers in GOP-reverse mode at most (counted against [`ReaderOptions::max_readers`]): each
/// holds up to two windows of CPU frames.
pub const MAX_REVERSE_READERS: usize = 2;

/// Readers that `Exact` lookups of one frame may open at most, also when
/// [`ReaderOptions::max_readers`] is lower: an offline render never leaves a video out for want of a
/// reader. It is what the preview has at most. A frame that shows more videos reopens readers whose
/// picture it already has: slow, but complete.
const EXACT_READERS: usize = 8;

/// Above this effective rate (transport rate x clip speed, in percent of normal) a playing
/// reader decodes keyframes only and sample and hold shows the latest (`clip-speed-audio.md`
/// §5.1). Up to it every frame is decoded, with catch-up when behind.
pub const KEYFRAMES_ONLY_ABOVE: u32 = 400;

/// Above this transport rate (shuttle) playing readers decode keyframes only (playback.md §7).
const SHUTTLE_KEYFRAMES_ABOVE: u8 = 2;

/// Readers that no frame used for this long are closed (playback.md §7).
const IDLE_CLOSE: Duration = Duration::from_secs(5);

/// A failed media (offline, decoder failed) is tried again after this long, so a file that
/// comes back (a USB drive plugged in again) shows up without a relink.
pub(crate) const RETRY_AFTER: Duration = Duration::from_secs(5);

/// The longest an `Exact` lookup waits for one frame before the source counts as failed.
pub(crate) const EXACT_TIMEOUT: Duration = Duration::from_secs(60);

/// What the pool reports to its owner (called from reader threads).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReaderEvent {
    /// A frame that a `BestAvailable` lookup did not have yet arrived (or its reader failed):
    /// draw again. Coalesced: sent at most once until a later lookup has to wait again.
    FrameReady,
    /// The media's file is missing or unreadable. Sent once per media; the shell sets
    /// `MediaStatus::Offline` (media-import.md §6.6).
    MediaUnavailable(MediaId),
    /// The derived file with this hash cannot be read. Sent once, from the pool's thread, and
    /// only by a pool made with [`ReaderPool::for_preview`]. The pool reads the original again
    /// until sources without this file were published; the shell deletes it.
    DerivedFailed(String),
}

/// Reader limits (playback.md §7; export uses fewer, render-graph.md §4.5). A `BestAvailable` lookup
/// without a free reader is `Missing`; an `Exact` one goes over `max_readers`, up to
/// [`EXACT_READERS`], and the next frame closes the readers over it that no layer used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReaderOptions {
    pub max_readers: usize,
    pub max_hw_readers: usize,
    /// CPU bytes of decoded images. Images on screen are kept above it.
    pub image_cache_bytes: u64,
    /// Reader and image threads run below normal priority, so an export does not starve the
    /// preview (Windows; FFmpeg's own decode threads keep their priority).
    pub below_normal_priority: bool,
}

impl Default for ReaderOptions {
    fn default() -> Self {
        Self {
            max_readers: 8,
            max_hw_readers: 4,
            image_cache_bytes: image::IMAGE_CACHE_BYTES,
            below_normal_priority: false,
        }
    }
}

/// Lowers the calling thread to below-normal priority (Windows); logs a failure.
pub fn lower_thread_priority() {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        // SAFETY: `GetCurrentThread` returns a pseudo handle that is always valid for the
        // calling thread and needs no closing.
        let result = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        if let Err(err) = result {
            tracing::debug!(%err, "cannot lower the thread priority");
        }
    }
}

/// The placeholder for a source that failed with `err`.
pub(crate) fn placeholder_for(err: &MediaError) -> PlaceholderKind {
    match err.kind {
        MediaErrorKind::FileNotFound
        | MediaErrorKind::AccessDenied
        | MediaErrorKind::UnsupportedPath => PlaceholderKind::Offline,
        _ => PlaceholderKind::DecodeError,
    }
}

/// The owner's event callback, with the coalescing flag and the once-per-media reports.
pub(crate) struct Notifier {
    sink: Box<dyn Fn(ReaderEvent) + Send + Sync>,
    /// `FrameReady` was sent and no lookup has waited since.
    sent: AtomicBool,
    unavailable: Mutex<HashSet<MediaId>>,
    warned: Mutex<HashSet<MediaId>>,
}

impl std::fmt::Debug for Notifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Notifier")
            .field("sent", &self.sent)
            .finish_non_exhaustive()
    }
}

impl Notifier {
    fn new(sink: Box<dyn Fn(ReaderEvent) + Send + Sync>) -> Self {
        Self {
            sink,
            sent: AtomicBool::new(false),
            unavailable: Mutex::new(HashSet::new()),
            warned: Mutex::new(HashSet::new()),
        }
    }

    /// Sends `FrameReady` unless one is pending.
    pub fn frame_ready(&self) {
        if !self.sent.swap(true, Ordering::AcqRel) {
            (self.sink)(ReaderEvent::FrameReady);
        }
    }

    /// A lookup is about to wait: the next ready frame sends `FrameReady` again.
    pub fn rearm(&self) {
        self.sent.store(false, Ordering::Release);
    }

    fn first(set: &Mutex<HashSet<MediaId>>, media: MediaId) -> bool {
        set.lock().map(|mut set| set.insert(media)).unwrap_or(false)
    }

    /// Reports a derived file that cannot be read (the pool does this once per file).
    fn derived_failed(&self, hash: &str) {
        (self.sink)(ReaderEvent::DerivedFailed(hash.to_owned()));
    }

    /// Reports an offline media once.
    pub fn media_unavailable(&self, media: MediaId, err: &MediaError) {
        if Self::first(&self.unavailable, media) {
            tracing::info!(%media, %err, "media unavailable");
            (self.sink)(ReaderEvent::MediaUnavailable(media));
        }
    }

    /// Logs a failed decoder once per media.
    pub fn decode_failed(&self, media: MediaId, err: &MediaError) {
        if Self::first(&self.warned, media) {
            tracing::warn!(%media, %err, "decoding failed; showing the placeholder");
        }
    }
}

/// One source frame when the stream's frame rate is unknown.
const DEFAULT_SOURCE_FRAME: Time = Time(app_core::FLICKS_PER_SECOND / 30);

/// What the pool knows about one media of the snapshot.
#[derive(Debug, Clone)]
struct Binding {
    /// The fingerprint hash: the key of derived files.
    hash: String,
    /// The original's stream info, whatever file is read.
    video: Option<VideoStreamInfo>,
    original: BindingFile,
    /// The file video readers open: the original, or a derived file in the preview.
    file: BindingFile,
    /// [`crate::render::frames::FrameId::source`] of the video frames read from `file`.
    source: u64,
    /// An animated WebP: served from [`ReaderPool`]'s decoded animations, not a video reader.
    webp_animation: bool,
}

impl Binding {
    /// Bound to the original.
    fn of(asset: &app_core::MediaAsset) -> Self {
        let video = asset.info.video.clone();
        let original = BindingFile::original(asset, video.as_ref());
        Self {
            hash: asset.fingerprint.hash.clone(),
            video,
            file: original.clone(),
            source: original.source(),
            original,
            webp_animation: asset.info.webp_animation(),
        }
    }

    /// Reads `file` from now on.
    fn bind(&mut self, file: BindingFile) {
        self.source = file.source();
        self.file = file;
    }

    /// One source frame, from the stream's average frame rate.
    fn source_frame(&self) -> Time {
        self.video
            .as_ref()
            .and_then(|video| video.frame_rate)
            .filter(|rate| rate.num() > 0)
            .map_or(DEFAULT_SOURCE_FRAME, |rate| {
                let flicks =
                    app_core::FLICKS_PER_SECOND * i64::from(rate.den()) / i64::from(rate.num());
                Time(flicks.max(1))
            })
    }

    /// The source id of the image decoded with long side at most `max_long_side`.
    fn image_source(&self, max_long_side: u32) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.original.source().hash(&mut hasher);
        max_long_side.hash(&mut hasher);
        hasher.finish()
    }
}

/// A decoded animated WebP in the pool.
#[derive(Debug)]
struct WebpEntry {
    /// [`Binding::source`] of the file it was decoded from: a relink drops it.
    source: u64,
    animation: Arc<super::webp::Animation>,
    bytes: u64,
    last_used: u64,
}

/// Animated WebPs kept at once, and the RGBA memory they may use (design `stickers-shapes.md`
/// §5.2).
const WEBP_CACHE_ENTRIES: usize = 4;
const WEBP_CACHE_BYTES: u64 = 128 << 20;

/// The readers and decoded images of one consumer (the preview, or one export).
///
/// Call [`FrameProvider::begin_frame`] once per composited frame (the compositor does), then
/// look frames up. `BestAvailable` never blocks; `Exact` blocks until the frame is decoded or
/// the source fails.
pub struct ReaderPool {
    options: ReaderOptions,
    #[cfg(windows)]
    gpu: Option<Arc<GpuContext>>,
    #[cfg(any(windows, target_os = "macos"))]
    hw_device: Option<Arc<HwDevice>>,
    hw_allowed: bool,
    zero_copy: bool,
    hw_slots: Arc<HwSlots>,
    software_threads: i32,
    memory: Arc<PathMemory>,
    notifier: Arc<Notifier>,
    /// Shared, so a lookup keeps its binding without copying the paths.
    bindings: HashMap<MediaId, Arc<Binding>>,
    /// `None`: originals only.
    derived: Option<Derived>,
    canvas_long_side: u32,
    readers: Vec<Reader>,
    images: ImageCache,
    /// Decoded animated WebPs, by media (design `stickers-shapes.md` §5.2).
    webp: HashMap<MediaId, WebpEntry>,
    /// Lookups so far (the WebP cache's clock).
    webp_clock: u64,
    /// The transport rate: 0 paused, else the playing rate (playback.md §7).
    rate: i8,
    frame: u64,
    /// Slows every reader down (catch-up tests).
    #[cfg(test)]
    decode_delay: Duration,
    /// Bytes of one reverse window (tests use a tiny cap).
    #[cfg(test)]
    window_bytes: usize,
}

/// The derived files of a preview pool.
struct Derived {
    published: Arc<ArcSwap<PreviewSources>>,
    /// The sources the bindings were made with.
    bound: Arc<PreviewSources>,
    /// Hashes of files that failed. They are not tried again until sources without them were
    /// published (the shell deletes the file, and may make it again).
    failed: HashSet<String>,
    /// Lookups answered from proxies in this frame.
    proxy_layers: u32,
    /// Bindings of the segments of `bound` played so far, by hash.
    segments: HashMap<String, Arc<Binding>>,
}

impl Derived {
    /// The file `binding` reads now.
    fn file_for(&self, binding: &Binding) -> BindingFile {
        self.bound
            .proxies
            .get(&binding.hash)
            .filter(|file| !binding.webp_animation && !self.failed.contains(&file.hash))
            .filter(|_| binding.video.is_some())
            .map_or_else(|| binding.original.clone(), BindingFile::proxy)
    }

    /// Whether the render-cache segment `hash` may be read.
    fn has_segment(&self, hash: &str) -> bool {
        let map = self.bound.segments.as_ref();
        map.is_some_and(|map| map.ready.iter().any(|(_, file)| file.hash == hash))
            && !self.failed.contains(hash)
    }

    /// The segment that shows frame `frame` of `project`, unless its file failed.
    fn segment_at(&self, project: &Arc<Project>, frame: i64) -> Option<&(Segment, DerivedFile)> {
        let map = self.bound.segments.as_ref()?;
        map.at(frame).filter(|(_, file)| {
            Arc::ptr_eq(&map.project, project) && !self.failed.contains(&file.hash)
        })
    }
}

impl std::fmt::Debug for ReaderPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReaderPool")
            .field("options", &self.options)
            .field("readers", &self.readers.len())
            .field("hw_readers", &self.hw_slots.used())
            .field("rate", &self.rate)
            .finish_non_exhaustive()
    }
}

impl ReaderPool {
    /// The preview's pool: like [`Self::new`], but video frames of media that have a file in
    /// `sources` are read from it. Only the preview may call this: exports, stills, colour
    /// sampling and analysis read originals.
    pub fn for_preview(
        gpu: Option<Arc<GpuContext>>,
        options: ReaderOptions,
        sources: Arc<ArcSwap<PreviewSources>>,
        events: impl Fn(ReaderEvent) + Send + Sync + 'static,
    ) -> Self {
        let mut pool = Self::new(gpu, options, events);
        pool.derived = Some(Derived {
            bound: sources.load_full(),
            published: sources,
            failed: HashSet::new(),
            proxy_layers: 0,
            segments: HashMap::new(),
        });
        pool
    }

    /// A pool of originals, decoding for `gpu` (hardware decode needs it; `None` decodes everything in
    /// software into CPU frames). `events` is called from reader threads.
    pub fn new(
        gpu: Option<Arc<GpuContext>>,
        options: ReaderOptions,
        events: impl Fn(ReaderEvent) + Send + Sync + 'static,
    ) -> Self {
        let hw_allowed = hw_decode_allowed_by_env();
        if !hw_allowed {
            tracing::info!(
                "{} turns hardware video decode off",
                decode_path::HWDECODE_ENV
            );
        }
        #[cfg(windows)]
        let hw_device = match &gpu {
            Some(gpu) if hw_allowed && options.max_hw_readers > 0 => match HwDevice::new(gpu) {
                Ok(device) => Some(Arc::new(device)),
                Err(err) => {
                    tracing::info!(%err, "no hardware video decode; decoding in software");
                    None
                }
            },
            _ => None,
        };
        // VideoToolbox copies frames back, so it needs no GPU; a pool without one still decodes
        // everything in software, as on Windows.
        #[cfg(target_os = "macos")]
        let hw_device = match &gpu {
            Some(_) if hw_allowed && options.max_hw_readers > 0 => match HwDevice::new() {
                Ok(device) => Some(Arc::new(device)),
                Err(err) => {
                    tracing::info!(%err, "no VideoToolbox decode; decoding in software");
                    None
                }
            },
            _ => None,
        };
        let zero_copy = gpu.as_ref().is_some_and(|g| g.supports_zero_copy_video());
        let notifier = Arc::new(Notifier::new(Box::new(events)));
        Self {
            options,
            #[cfg(windows)]
            gpu,
            #[cfg(any(windows, target_os = "macos"))]
            hw_device,
            hw_allowed,
            zero_copy,
            hw_slots: HwSlots::new(options.max_hw_readers),
            software_threads: software_threads_here(),
            memory: Arc::new(PathMemory::default()),
            images: ImageCache::new(
                Arc::clone(&notifier),
                options.below_normal_priority,
                options.image_cache_bytes,
            ),
            notifier,
            bindings: HashMap::new(),
            derived: None,
            canvas_long_side: 0,
            readers: Vec::new(),
            webp: HashMap::new(),
            webp_clock: 0,
            rate: 0,
            frame: 0,
            #[cfg(test)]
            decode_delay: Duration::ZERO,
            #[cfg(test)]
            window_bytes: REVERSE_WINDOW_BYTES,
        }
    }

    /// Changes the limits of [`ReaderOptions`] while the pool runs, and closes readers and drops
    /// images over them now ([`Self::trim`] keeps what is on screen or starts soon). A pool made
    /// without hardware readers never gets any.
    pub fn set_limits(&mut self, max_readers: usize, max_hw_readers: usize, image_bytes: u64) {
        let more_hw = max_hw_readers > self.hw_slots.max();
        self.options.max_readers = max_readers;
        self.options.max_hw_readers = max_hw_readers;
        self.options.image_cache_bytes = image_bytes;
        self.hw_slots.set_max(max_hw_readers);
        self.images.set_budget(image_bytes);
        if more_hw {
            // Idle readers that had to decode in software open again in hardware when needed.
            let frame = self.frame;
            self.readers
                .retain(|r| !r.no_hw_slot || r.used_in_frame == frame || r.primed.is_some());
        }
        self.trim();
    }

    /// The limits in force: readers, hardware readers, image bytes (tests).
    #[cfg(test)]
    pub(crate) fn limits(&self) -> (usize, usize, u64) {
        let options = &self.options;
        (
            options.max_readers,
            self.hw_slots.max(),
            options.image_cache_bytes,
        )
    }

    /// Closes the least recently used readers over the limits, but none that served the last
    /// frame and none primed for a clip that starts soon: those go when they fall idle.
    fn trim(&mut self) {
        let frame = self.frame;
        let idle = |r: &Reader| r.used_in_frame != frame && r.primed.is_none();
        while self.readers.len() > self.options.max_readers {
            let Some(index) = lru(&self.readers, &idle) else {
                break;
            };
            self.readers.remove(index);
        }
        while self.hw_slots.used() > self.hw_slots.max() {
            let hw = |r: &Reader| idle(r) && r.decode_path() != DecodePath::Software;
            let Some(index) = lru(&self.readers, &hw) else {
                break;
            };
            self.readers.remove(index);
        }
    }

    /// Takes a new project snapshot (only its media and canvas size are read). Readers of media
    /// that are gone or whose file or stream changed (relink) close; images are decoded again
    /// when their size cap changes.
    pub fn set_project(&mut self, project: &Project) {
        self.canvas_long_side = project.settings.width.max(project.settings.height);
        self.bindings = project
            .media
            .iter()
            .map(|asset| (asset.id, Arc::new(Binding::of(asset))))
            .collect();
        self.rebind();
        let bindings = &self.bindings;
        self.webp.retain(|media, entry| {
            bindings
                .get(media)
                .is_some_and(|b| b.webp_animation && b.source == entry.source)
        });
    }

    /// Binds every media to the file it is read from now, and closes the readers of others.
    fn rebind(&mut self) {
        if let Some(derived) = &self.derived {
            for binding in self.bindings.values_mut() {
                let file = derived.file_for(binding);
                if file != binding.file {
                    Arc::make_mut(binding).bind(file);
                }
            }
        }
        let (bindings, derived) = (&self.bindings, &self.derived);
        self.readers.retain(|reader| {
            bindings
                .get(&reader.media())
                .is_some_and(|b| b.source == reader.source())
                || reader
                    .derived()
                    .zip(derived.as_ref())
                    .is_some_and(|(hash, derived)| derived.has_segment(hash))
        });
    }

    /// Takes the sources published last, if they are new: readers of files that are not in them
    /// any more are closed, so the files can be deleted. Every frame does this too; call it when
    /// no frame may come (the preview is hidden).
    pub fn refresh_sources(&mut self) {
        let Some(derived) = &mut self.derived else {
            return;
        };
        let published = derived.published.load_full();
        if Arc::ptr_eq(&published, &derived.bound) {
            return;
        }
        derived.bound = published;
        let bound = &derived.bound;
        let segment = |hash: &String| {
            let map = bound.segments.as_ref();
            map.is_some_and(|map| map.ready.iter().any(|(_, file)| file.hash == *hash))
        };
        derived
            .failed
            .retain(|hash| bound.proxies.contains_key(hash) || segment(hash));
        derived.segments.retain(|hash, _| segment(hash));
        self.rebind();
    }

    /// How many video lookups of the current frame were served from proxies (0 for a pool of
    /// originals): the visible layers drawn from one.
    pub fn proxy_layers(&self) -> u32 {
        self.derived.as_ref().map_or(0, |d| d.proxy_layers)
    }

    /// The picture of frame `frame` of `project` from the render cache, when its segment is ready
    /// and that very frame is decoded; `None`: draw the frame live. Steers the segment's reader
    /// either way. Call [`FrameProvider::begin_frame`] first; `project` must be the snapshot on
    /// screen (a segment of any other one is never used).
    pub(crate) fn segment_frame(&mut self, project: &Arc<Project>, frame: i64) -> Option<FrameRef> {
        let (media, binding, sample_time) = self.segment_source(project, frame)?;
        let (reverse, steering) = self.steering(FetchPolicy::BestAvailable, Pace::NORMAL);
        let policy = FetchPolicy::BestAvailable;
        let index = self.pick(media, &binding, sample_time, reverse, policy)?;
        let reader = &mut self.readers[index];
        reader.last_used = Instant::now();
        reader.used_in_frame = self.frame;
        let reach = Reach::default();
        match reader
            .lookup(sample_time, reach, steering, FetchPolicy::BestAvailable)
            .frame
        {
            FrameLookup::Exact(frame) => Some(frame),
            FrameLookup::Failed(_) => {
                self.derived_failed(&binding.hash);
                None
            }
            FrameLookup::Stale(_) | FrameLookup::Missing => None,
        }
    }

    /// Playback gets to `frame` soon, the first one of a segment: [`Self::prime`] for its file.
    pub(crate) fn prime_segment(&mut self, project: &Arc<Project>, frame: i64) {
        if let Some((media, binding, sample_time)) = self.segment_source(project, frame) {
            self.prime_binding(media, &binding, sample_time, Reach::default(), Pace::NORMAL);
        }
    }

    /// The segments of `project` that can be played, in time order.
    pub(crate) fn segments(&self, project: &Arc<Project>) -> impl Iterator<Item = &Segment> {
        let derived = self.derived.as_ref();
        let map = derived.and_then(|derived| derived.bound.segments.as_ref());
        map.filter(|map| Arc::ptr_eq(&map.project, project))
            .into_iter()
            .flat_map(|map| &map.ready)
            .filter(move |(_, file)| derived.is_some_and(|d| !d.failed.contains(&file.hash)))
            .map(|(segment, _)| segment)
    }

    /// Whether the bound segments were made with these generations of LUTs and fonts.
    pub(crate) fn segments_match(&self, luts: u64, fonts: u64) -> bool {
        let derived = self.derived.as_ref();
        derived
            .and_then(|derived| derived.bound.segments.as_ref())
            .is_some_and(|map| (map.luts, map.fonts) == (luts, fonts))
    }

    /// Where frame `frame` of `project` is in the render cache: the file, and the time in it.
    fn segment_source(
        &mut self,
        project: &Arc<Project>,
        frame: i64,
    ) -> Option<(MediaId, Arc<Binding>, Time)> {
        let derived = self.derived.as_mut()?;
        let (segment, file) = derived.segment_at(project, frame)?;
        let media = segment_media(&file.hash)?;
        let rate = project.settings.frame_rate;
        let middle = Time(rate.frame_duration().flicks() / 2);
        let sample_time = Time::from_frames(frame - segment.first_frame, rate) + middle;
        let binding = match derived.segments.get(&file.hash) {
            Some(binding) => Arc::clone(binding),
            None => {
                let binding = Arc::new(sources::segment_binding(file, project));
                let hash = file.hash.clone();
                derived.segments.insert(hash, Arc::clone(&binding));
                binding
            }
        };
        Some((media, binding, sample_time))
    }

    /// A derived file failed: reports it once and reads the original from now on (for a segment:
    /// the timeline is drawn live).
    fn derived_failed(&mut self, hash: &str) {
        let Some(derived) = &mut self.derived else {
            return;
        };
        if derived.failed.insert(hash.to_owned()) {
            tracing::warn!(hash, "a derived video file failed; doing without it");
            self.notifier.derived_failed(hash);
        }
        self.rebind();
    }

    /// Finds derived files whose readers failed without a lookup (primed ones).
    fn check_derived(&mut self) {
        let failed: Vec<String> = self
            .readers
            .iter()
            .filter(|reader| reader.failed().is_some())
            .filter_map(|reader| reader.derived().map(str::to_owned))
            .collect();
        for hash in failed {
            self.derived_failed(&hash);
        }
    }

    /// The transport: 0 paused (the default), else the playing rate (+-1, +-2, +-4, +-8).
    /// Export renders as if playing at 1x. Steers every later lookup (see `steering`).
    pub fn set_rate(&mut self, rate: i8) {
        self.rate = rate;
    }

    pub(crate) fn rate(&self) -> i8 {
        self.rate
    }

    /// Which reader direction serves a layer of `pace` (true: GOP-reverse), and how its lookups
    /// steer it (playback.md §7, `clip-speed-audio.md` §5.1):
    /// - A source moving forward while playing decodes ahead (`Mode::Playing`): every frame up to
    ///   an effective rate (transport rate x clip speed) of [`KEYFRAMES_ONLY_ABOVE`] (with
    ///   catch-up), keyframes only above it or above the shuttle's 2x. Back to every frame costs
    ///   a seek to the next keyframe.
    /// - A reversed clip with the transport paused or playing forward goes to a GOP-reverse
    ///   reader, which prepares the next earlier window while playing.
    /// - Reverse transport (J) over a forward clip stays the timed scrub: a forward reader, one
    ///   request per frame (`Mode::Paused`); over a reversed clip the source moves forward.
    /// - `Still` (a freeze frame) and paused: the exact frame and a little ahead.
    /// - `FetchPolicy::Exact` never skips frames.
    fn steering(&self, policy: FetchPolicy, pace: Pace) -> (bool, Steering) {
        let (speed, clip_reversed) = match pace {
            Pace::Forward { speed } => (speed, false),
            Pace::Reverse { speed } => (speed, true),
            Pace::Still => {
                let still = Steering {
                    mode: Mode::Paused,
                    keyframes_only: false,
                    catch_up: false,
                };
                return (false, still);
            }
        };
        let reverse = clip_reversed && self.rate >= 0;
        let playing = self.rate > 0 || (self.rate < 0 && clip_reversed);
        let exact = policy == FetchPolicy::Exact;
        let effective = u32::from(self.rate.unsigned_abs()) * u32::from(speed.percent());
        let keyframes_only = playing
            && !exact
            && (self.rate.unsigned_abs() > SHUTTLE_KEYFRAMES_ABOVE
                || effective > KEYFRAMES_ONLY_ABOVE);
        let steering = Steering {
            mode: if playing { Mode::Playing } else { Mode::Paused },
            keyframes_only,
            catch_up: playing && !exact && !keyframes_only && !reverse,
        };
        (reverse, steering)
    }

    /// The playback scheduler (playback.md §7): a clip of `media` starts soon and needs
    /// `sample_time` first. Call after the lookups of the current frame. A reader already
    /// primed for it is kept; else an idle reader of the media decodes towards it now (without
    /// a seek when it gets there by decoding forward), else a new reader opens within the
    /// limits, else the least recently used idle reader is reassigned. Readers that serve the
    /// current frame are never taken.
    ///
    /// `neighbours` is what the clip's lookups will ask for ([`FrameProvider::video_span`]).
    pub fn prime(&mut self, media: MediaId, sample_time: Time, neighbours: (u8, u8), pace: Pace) {
        let Some(binding) = self.bindings.get(&media).cloned() else {
            return;
        };
        if binding.video.is_none() {
            return;
        }
        if binding.webp_animation {
            return;
        }
        self.prime_binding(media, &binding, sample_time, reach_of(neighbours), pace);
    }

    fn prime_binding(
        &mut self,
        media: MediaId,
        binding: &Binding,
        sample_time: Time,
        reach: Reach,
        pace: Pace,
    ) {
        let source = binding.source;
        let frame = self.frame;
        let (reverse, steering) = self.steering(FetchPolicy::BestAvailable, pace);
        let mine =
            |r: &Reader| r.serves(media, source) && r.reverse == reverse && r.failed().is_none();
        // Free: not serving this frame and not primed for another clip in this pass.
        let free = |r: &Reader| r.used_in_frame != frame && r.primed_in_frame != frame;
        if let Some(reader) = self
            .readers
            .iter_mut()
            .find(|r| mine(r) && r.primed == Some(sample_time))
        {
            reader.primed_in_frame = frame;
            reader.last_used = Instant::now();
            return;
        }
        let reachable = self
            .readers
            .iter()
            .enumerate()
            .filter(|(_, r)| mine(r) && free(r))
            .filter_map(|(index, r)| r.distance(sample_time).map(|d| (d, index)))
            .min()
            .map(|(_, index)| index);
        let index = reachable
            .or_else(|| lru(&self.readers, &|r| mine(r) && free(r)))
            .or_else(|| {
                if reverse && self.reverse_readers() >= MAX_REVERSE_READERS {
                    let index = lru(&self.readers, &|r| r.reverse && free(r))?;
                    self.readers.remove(index);
                }
                if self.readers.len() >= self.options.max_readers {
                    let index = lru(&self.readers, &free)?;
                    self.readers.remove(index);
                }
                let reader = self.spawn(media, binding, reverse)?;
                self.readers.push(reader);
                Some(self.readers.len() - 1)
            });
        if let Some(index) = index {
            tracing::trace!(%media, ?sample_time, "priming a video reader");
            self.readers[index].prime(sample_time, reach, steering, frame);
        }
    }

    /// Seeks the readers of `media` started so far (diagnostics, tests).
    pub fn seek_count(&self, media: MediaId) -> u32 {
        self.readers
            .iter()
            .filter(|r| r.media() == media)
            .map(Reader::seeks)
            .sum()
    }

    /// Catch-up jumps of the readers of `media` so far (diagnostics, tests).
    pub fn catch_up_count(&self, media: MediaId) -> u32 {
        self.readers
            .iter()
            .filter(|r| r.media() == media)
            .map(Reader::catch_ups)
            .sum()
    }

    /// Closes every reader and forgets every decoded image (e.g. when the preview is hidden).
    pub fn close_all(&mut self) {
        self.readers.clear();
        self.images.clear();
    }

    /// The decode path of the most recently used reader of `media` (diagnostics, tests).
    pub fn decode_path(&self, media: MediaId) -> Option<DecodePath> {
        self.readers
            .iter()
            .filter(|r| r.media() == media)
            .max_by_key(|r| r.last_used)
            .map(Reader::decode_path)
    }

    /// Open readers.
    pub fn reader_count(&self) -> usize {
        self.readers.len()
    }

    /// Open readers that hold a hardware decoder.
    pub fn hw_reader_count(&self) -> usize {
        self.hw_slots.used()
    }

    /// Open readers in GOP-reverse mode.
    pub fn reverse_readers(&self) -> usize {
        self.readers.iter().filter(|r| r.reverse).count()
    }

    /// Closing waits for the decoder thread, tens of milliseconds for 4K hardware decoders. The
    /// caller may be drawing, so another thread waits.
    fn close_idle(&mut self, now: Instant) {
        let idle = |reader: &mut Reader| now.duration_since(reader.last_used) >= IDLE_CLOSE;
        let closed: Vec<Reader> = self.readers.extract_if(.., idle).collect();
        if closed.is_empty() {
            return;
        }
        let thread = std::thread::Builder::new().name("close-readers".into());
        // If the thread does not start, they are dropped here.
        if let Err(err) = thread.spawn(move || drop(closed)) {
            tracing::warn!(%err, "closed idle readers on the calling thread");
        }
    }

    fn spawn(&self, media: MediaId, binding: &Binding, reverse: bool) -> Option<Reader> {
        binding.video.as_ref()?;
        let path = initial_path(PathInputs {
            hw_allowed: self.hw_allowed,
            hw_device: self.has_hw_device(),
            zero_copy: self.zero_copy,
            extent: binding.file.extent,
            min_extent: MIN_HW_EXTENT as u32,
            remembered: self.memory.get(binding.source),
        });
        let wanted = path;
        #[cfg(windows)]
        let hw = match (path, &self.hw_device, &self.gpu) {
            (DecodePath::Software, ..) => None,
            (_, Some(device), Some(gpu)) => {
                self.hw_slots.try_acquire().map(|slot| worker::HwContext {
                    device: Arc::clone(device),
                    gpu: Arc::clone(gpu),
                    slot,
                })
            }
            _ => None,
        };
        #[cfg(windows)]
        let path = if hw.is_some() {
            path
        } else {
            DecodePath::Software
        };
        // VideoToolbox copy-back (task 0450 step 1): `zero_copy` is false on Metal, so a hardware
        // path is always `Download`.
        #[cfg(target_os = "macos")]
        let hw = match (path, &self.hw_device) {
            (DecodePath::Software, _) | (_, None) => None,
            (_, Some(device)) => self.hw_slots.try_acquire().map(|slot| worker::HwContext {
                device: Arc::clone(device),
                slot,
            }),
        };
        #[cfg(target_os = "macos")]
        let path = if hw.is_some() {
            DecodePath::Download
        } else {
            DecodePath::Software
        };
        #[cfg(not(any(windows, target_os = "macos")))]
        let path = {
            let _ = path;
            DecodePath::Software
        };
        // A reverse window outlives the decoder's small surface pool: hardware frames are
        // downloaded into the window's CPU ring.
        let path = if reverse && path == DecodePath::ZeroCopy {
            DecodePath::Download
        } else {
            path
        };
        #[cfg(test)]
        let window_bytes = self.window_bytes;
        #[cfg(not(test))]
        let window_bytes = REVERSE_WINDOW_BYTES;
        let config = ReaderConfig {
            source: ReaderSource {
                media,
                source: binding.source,
                path: binding.file.path.clone(),
                stream: binding.file.stream,
                origin: binding.file.origin,
                frame: binding.source_frame(),
                derived: binding.file.derived.clone(),
            },
            path,
            #[cfg(any(windows, target_os = "macos"))]
            hw,
            software_threads: self.software_threads,
            depth: READER_QUEUE_DEPTH,
            byte_cap: if reverse {
                window_bytes
            } else {
                CPU_QUEUE_BYTES
            },
            reverse,
            memory: Arc::clone(&self.memory),
            notifier: Arc::clone(&self.notifier),
            below_normal_priority: self.options.below_normal_priority,
            #[cfg(test)]
            decode_delay: self.decode_delay,
        };
        let no_hw_slot = path == DecodePath::Software && wanted != DecodePath::Software;
        let mut reader = Reader::spawn(config)
            .inspect_err(|err| tracing::error!(%err, "cannot start a video reader thread"))
            .ok()?;
        reader.no_hw_slot = no_hw_slot;
        Some(reader)
    }

    fn has_hw_device(&self) -> bool {
        #[cfg(any(windows, target_os = "macos"))]
        return self.hw_device.is_some();
        #[cfg(not(any(windows, target_os = "macos")))]
        false
    }

    /// The reader for `media` at `t` in direction `reverse` (playback.md §7 reader assignment,
    /// without lookahead): one that gets there without a seek, else an idle reader of the
    /// media, else a new one under the limits, else the least recently used idle reader,
    /// reassigned.
    ///
    /// With every reader busy in this frame, `BestAvailable` gets `None` (or the media's own busy
    /// reader). `Exact` opens one more, up to [`EXACT_READERS`], then takes over the reader used
    /// last: its lookup has returned the frame, and the readers of the layers before it stay as
    /// they are for the next frame.
    fn pick(
        &mut self,
        media: MediaId,
        binding: &Binding,
        t: Time,
        reverse: bool,
        policy: FetchPolicy,
    ) -> Option<usize> {
        let exact = policy == FetchPolicy::Exact;
        let source = binding.source;
        let frame = self.frame;
        let now = Instant::now();
        // A failed source answers until it is retried.
        if let Some(index) = self
            .readers
            .iter()
            .position(|r| r.serves(media, source) && r.failed().is_some())
        {
            match self.readers[index].failed() {
                Some((_, at)) if now.duration_since(at) < RETRY_AFTER => return Some(index),
                _ => {
                    self.readers.remove(index);
                }
            }
        }
        let mine = |r: &Reader| r.serves(media, source) && r.reverse == reverse;
        let idle = |r: &Reader| r.used_in_frame != frame;
        // Another layer of this frame already asked for exactly this time.
        if let Some(index) = self
            .readers
            .iter()
            .position(|r| mine(r) && r.target() == Some(t))
        {
            return Some(index);
        }
        // Reached by decoding forward; readers busy with another time in this frame are kept.
        let nearest = self
            .readers
            .iter()
            .enumerate()
            .filter(|(_, r)| mine(r) && idle(r))
            .filter_map(|(index, r)| r.distance(t).map(|d| (d, index)))
            .min();
        if let Some((_, index)) = nearest {
            return Some(index);
        }
        if let Some(index) = lru(&self.readers, &|r| mine(r) && idle(r)) {
            return Some(index);
        }
        if reverse && self.reverse_readers() >= MAX_REVERSE_READERS {
            let index = lru(&self.readers, &|r| r.reverse && idle(r))
                .or_else(|| lru(&self.readers, &mine))
                .or_else(|| exact.then(|| last_used(&self.readers, &|r| r.reverse))?)?;
            if mine(&self.readers[index]) {
                return Some(index);
            }
            self.readers.remove(index);
        }
        if self.readers.len() >= self.options.max_readers {
            let index = match lru(&self.readers, &idle) {
                Some(index) => Some(index),
                None if exact && self.readers.len() < EXACT_READERS => None,
                None => {
                    let index = lru(&self.readers, &mine)
                        .or_else(|| exact.then(|| last_used(&self.readers, &|_| true))?)?;
                    if mine(&self.readers[index]) {
                        return Some(index);
                    }
                    Some(index)
                }
            };
            if let Some(index) = index {
                self.readers.remove(index);
            }
        }
        let reader = self.spawn(media, binding, reverse)?;
        self.readers.push(reader);
        Some(self.readers.len() - 1)
    }
}

fn reach_of((before, after): (u8, u8)) -> Reach {
    Reach {
        before: before.into(),
        after: after.into(),
    }
}

/// The least recently used reader that passes `filter`, preferring readers the scheduler has
/// not primed for an upcoming clip.
fn lru(readers: &[Reader], filter: &dyn Fn(&Reader) -> bool) -> Option<usize> {
    let pick = |primed: bool| {
        readers
            .iter()
            .enumerate()
            .filter(|(_, r)| filter(r) && r.primed.is_some() == primed)
            .min_by_key(|(_, r)| r.last_used)
            .map(|(index, _)| index)
    };
    pick(false).or_else(|| pick(true))
}

/// The most recently used reader that passes `filter`.
fn last_used(readers: &[Reader], filter: &dyn Fn(&Reader) -> bool) -> Option<usize> {
    readers
        .iter()
        .enumerate()
        .filter(|(_, r)| filter(r))
        .max_by_key(|(_, r)| r.last_used)
        .map(|(index, _)| index)
}

impl ReaderPool {
    /// Answers a frame of an animated WebP (design `stickers-shapes.md` §5.2), decoding the whole
    /// animation on first use in this pool.
    fn webp_frame(&mut self, media: MediaId, binding: &Binding, sample_time: Time) -> FrameLookup {
        self.webp_clock += 1;
        let now = self.webp_clock;
        let inserted = match self.webp.entry(media) {
            std::collections::hash_map::Entry::Occupied(_) => false,
            std::collections::hash_map::Entry::Vacant(slot) => {
                let cancel = AtomicBool::new(false);
                match super::webp::decode_animation(
                    &binding.original.path,
                    media,
                    binding.source,
                    &cancel,
                ) {
                    Ok(animation) => {
                        let bytes = animation.frames.len() as u64
                            * u64::from(animation.size.0)
                            * u64::from(animation.size.1)
                            * 4;
                        slot.insert(WebpEntry {
                            source: binding.source,
                            animation: Arc::new(animation),
                            bytes,
                            last_used: now,
                        });
                        true
                    }
                    Err(err) => {
                        self.notifier.decode_failed(media, &err);
                        return FrameLookup::Failed(PlaceholderKind::DecodeError);
                    }
                }
            }
        };
        if inserted {
            self.evict_webp(media);
        }
        let entry = self.webp.get_mut(&media).expect("inserted above");
        entry.last_used = now;
        FrameLookup::Exact(
            super::webp::frame_at(&entry.animation, sample_time)
                .frame
                .clone(),
        )
    }

    /// Drops animations until the cache of [`WEBP_CACHE_ENTRIES`] / [`WEBP_CACHE_BYTES`] holds,
    /// keeping `keep`.
    fn evict_webp(&mut self, keep: MediaId) {
        let mut bytes: u64 = self.webp.values().map(|entry| entry.bytes).sum();
        while self.webp.len() > WEBP_CACHE_ENTRIES || bytes > WEBP_CACHE_BYTES {
            let Some(key) = self
                .webp
                .iter()
                .filter(|(media, _)| **media != keep)
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(media, _)| *media)
            else {
                break;
            };
            if let Some(entry) = self.webp.remove(&key) {
                bytes = bytes.saturating_sub(entry.bytes);
            }
        }
    }
}

impl FrameProvider for ReaderPool {
    fn begin_frame(&mut self) {
        self.trim();
        self.frame += 1;
        self.images.begin_frame();
        self.notifier.rearm();
        self.close_idle(Instant::now());
        self.refresh_sources();
        if self.derived.is_some() {
            self.check_derived();
        }
        if let Some(derived) = &mut self.derived {
            derived.proxy_layers = 0;
        }
    }

    fn video(
        &mut self,
        media: MediaId,
        sample_time: Time,
        pace: Pace,
        policy: FetchPolicy,
    ) -> FrameLookup {
        self.video_span(media, sample_time, (0, 0), pace, policy)
            .frame
    }

    fn video_span(
        &mut self,
        media: MediaId,
        sample_time: Time,
        neighbours: (u8, u8),
        pace: Pace,
        policy: FetchPolicy,
    ) -> FrameSpan {
        let Some(mut binding) = self.bindings.get(&media).cloned() else {
            tracing::debug!(%media, "video lookup of a media that is not in the project");
            return FrameLookup::Failed(PlaceholderKind::Offline).into();
        };
        if binding.video.is_none() {
            return FrameLookup::Failed(PlaceholderKind::DecodeError).into();
        }
        if binding.webp_animation {
            return self.webp_frame(media, &binding, sample_time).into();
        }
        let (reverse, steering) = self.steering(policy, pace);
        // Keyframes are too far apart to mix.
        let reach = if steering.keyframes_only {
            Reach::default()
        } else {
            reach_of(neighbours)
        };
        loop {
            let Some(index) = self.pick(media, &binding, sample_time, reverse, policy) else {
                if policy == FetchPolicy::BestAvailable {
                    return FrameLookup::Missing.into();
                }
                // No reader thread could start. An offline render reports it, or shows the
                // placeholder, instead of a picture without the layer.
                tracing::warn!(%media, "no video reader for an exact frame");
                return FrameLookup::Failed(PlaceholderKind::DecodeError).into();
            };
            let frame = self.frame;
            let reader = &mut self.readers[index];
            reader.last_used = Instant::now();
            reader.used_in_frame = frame;
            let answer = reader.lookup(sample_time, reach, steering, policy);
            let Some(hash) = &binding.file.derived else {
                return answer;
            };
            if !matches!(answer.frame, FrameLookup::Failed(_)) {
                if let Some(derived) = &mut self.derived {
                    derived.proxy_layers += 1;
                }
                return answer;
            }
            // No placeholder for a broken derived file: ask the original instead.
            self.derived_failed(hash);
            let original = binding.original.clone();
            Arc::make_mut(&mut binding).bind(original);
        }
    }

    fn image(&mut self, media: MediaId, policy: FetchPolicy) -> FrameLookup {
        let Some(binding) = self.bindings.get(&media) else {
            tracing::debug!(%media, "image lookup of a media that is not in the project");
            return FrameLookup::Failed(PlaceholderKind::Offline);
        };
        let Some(video) = binding.video.clone() else {
            return FrameLookup::Failed(PlaceholderKind::DecodeError);
        };
        let max_long_side = match self.canvas_long_side {
            0 => u32::MAX,
            long => long.saturating_mul(2),
        };
        let job = ImageJob {
            media,
            source: binding.image_source(max_long_side),
            path: binding.original.path.clone(),
            video,
            origin: binding.original.origin,
            max_long_side,
        };
        self.images.lookup(job, policy)
    }
}

#[cfg(test)]
mod preview_sources_tests;
#[cfg(test)]
mod tests;
