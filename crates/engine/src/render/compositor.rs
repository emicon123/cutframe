//! The GPU half of the render graph (design `docs/design/render-graph.md` §4.1–§4.3, §6, §7):
//! [`Compositor::render`] executes a [`RenderPlan`] into an `Rgba16Float` canvas. It is the only
//! drawing code for timeline content: the preview, the [`OfflineRenderer`] (export, golden
//! tests) and `--smoke-test` call it and differ only in the fetch policy and the output pass.
//!
//! Per frame:
//! 1. **Fetch.** One [`FrameProvider`] lookup per media layer, with the compositor's
//!    [`FetchPolicy`]. A missing frame (`BestAvailable` only) leaves the layer out, or keeps the
//!    whole canvas ([`MissingLayers::KeepCanvas`], the preview's 250 ms rule of §7).
//! 2. **Skip.** When the canvas, the plan and every frame identity equal the last composite,
//!    nothing is recorded (§6 "last canvas").
//! 3. **Convert** (§4.2 step 2) once per distinct source frame, at its convert size (the
//!    on-canvas size in render pixels, capped at the display size, even; the larger size wins
//!    when two layers share a frame), into a cached `Rgba16Float` texture. Hardware frames are
//!    sampled through their plane views and released in the same encoder
//!    (`GpuFrame::record_release`); their [`FrameRef`]s are held until that submission has
//!    completed ([`Compositor::submitted`]).
//! 4. **Background** (§4.2 step 1, task 0350). `Color` is the clear colour of the layer pass.
//!    `Blur` draws the main-track layer's picture with fill into a quarter-size texture (over
//!    black), blurs it with a separable Gaussian (two passes, `blur.wgsl`) and draws the result
//!    over the whole canvas first; without a main-track layer the background is black. `Image`
//!    draws the image with fill over black as the first quad of the layer pass.
//! 5. **Layers** (§4.2 step 3): one render pass that clears and draws each layer bottom to top as
//!    a quad (texture, solid colour or placeholder stripes) through its affine transform (so
//!    rotated, mirrored and non-uniformly scaled quads are plain draws), showing the crop's UV
//!    sub-rectangle, opacity applied to the premultiplied colour, blended premultiplied-over.
//!    A layer with a blend mode other than normal (design `compositing.md` §1) ends the pass: it
//!    is drawn alone into a transparent pool texture, the canvas so far is copied into another,
//!    and `blend.wgsl` writes their blend over the whole canvas; then the pass continues.
//!
//! **Effects** (task 0540, design `effects.md` §5.2): before the layer pass, each layer with
//! [`LayerPlan::effects`] runs them over its converted source, text raster or (colour clips) a
//! texture filled with the colour, at that texture's size, through the [`FxRunner`]; the layer
//! pass then draws the result in place of the source (so effects move, scale and rotate with the
//! clip, and a blurred background shows the main clip after its effects). An adjustment layer
//! ends the layer pass: the canvas so far is copied into a pooled texture, the adjustment's
//! passes run over that copy and the last one writes the canvas, then the layer pass continues
//! with the canvas loaded. Effect textures are pooled; nothing is cached across frames.
//!
//! **Mattes** (task 0930, design `local-cutout.md` §6.1). A layer with a [`LayerPlan::matte`] also
//! looks up its mattes in the [`MatteStore`], at the time of the frame that is drawn, so a stale frame has
//! its own. While they are read from disk the layer counts as missing. Where there is none, the
//! passes that need it are skipped and [`RenderOutcome::missing_mattes`] says so.
//!
//! **Frame effects** (task 0780, design `retime-image-processing.md` §5). A video layer with
//! [`app_core::FrameWork`] also looks up the source frames next to its own. They are converted like
//! any source, and before the layer pass the [`Retimer`] makes one picture of them (interpolated,
//! averaged, blurred along the motion, with less noise), which is then drawn in place of the
//! source. A layer whose neighbours are not decoded yet shows its own frame and counts as stale.
//!
//! **Transitions** (task 0550, design `effects.md` §5.2): the two sides of each
//! [`super::plan::TransitionPlan`] are not drawn into the canvas. Before the layer pass each side's
//! quad (after its effects, with its own transform and opacity) is drawn into its own transparent
//! render-sized pool texture, the transition package runs with `src` = side A and `src_b` = side B,
//! and the layer pass draws its premultiplied result over the whole canvas where side A would have
//! been drawn. When the package cannot run, the side a plain cut shows is drawn instead.
//!
//! **Text layers** (design `text.md` §5.2, §5.3): the compositor's [`TextEngine`] rasters a title
//! on the CPU into a premultiplied RGBA8 texture, which the layer pass draws like a converted
//! source. Rasters are cached by layer content, style, spans and canvas plus the raster-scale
//! bucket (LRU, at most [`RASTER_CACHE_ENTRIES`] entries and [`CacheBudget::max_raster_bytes`]); a
//! new font library generation clears the cache.
//!
//! **Compounds** (task 0640, design `compound-group-speed-curves.md` §4.6). A layer with a plan of
//! its own ([`LayerContent::Compound`]) is drawn during the fetch by a child compositor, one per
//! depth, into a render-sized texture kept for that clip, and submitted at once in an encoder of
//! its own (uniform buffers hold one composite per submission). The parent then draws the
//! texture like any premultiplied source, so effects, crop, blend modes, transitions and a
//! blurred background need nothing special. The child shares the pipelines and the text engine
//! but has its own uniforms, source cache (half the parent's budget) and effect textures. A
//! compound whose plan and frames did not change is not drawn again. Without compounds none of
//! this exists.
//!
//! **Caller contract.** Submit the encoder passed to `render` before the next `render` (the
//! layer uniforms and the reused upload textures are written with `Queue::write_*`), then call
//! [`Compositor::submitted`] so the hardware frames it sampled can be released after the GPU is
//! done with them.
//!
//! [`OfflineRenderer`]: super::offline::OfflineRenderer

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app_core::motion::StabilizeMap;
use app_core::props::{BlendMode, CropInsets};
use app_core::removal::MAX_CLIP_REMOVALS;
use app_core::{ClipId, FrameWork, MediaId, Time};
use bytemuck::{Pod, Zeroable};

use super::GpuContext;
use super::convert::{
    CONVERT_FORMAT, ConvertParams, ConvertPass, PatchRect, SourceTextures, convert_size,
};
use super::frames::{
    FetchPolicy, FrameId, FrameLookup, FrameProvider, FrameRef, Pace, PlaceholderKind,
};
use super::fx::{FxRunner, LutStore, Reads};
use super::matte::{FaceTextures, LayerMattes, MatteTextures};
use super::plan::{
    Affine2, BackgroundPlan, LayerContent, LayerPlan, MattePlan, PatchPlan, RenderPlan,
    TextMeasure, UpscalePlan,
};
use super::retime::{Picture, Retimer};
use crate::media::FrameData;
use crate::media::mattes::{Matte, MatteId, MatteLookup, MatteStore, chunk_of, chunk_start};
use crate::shape;
use crate::text::{FontLibraryHandle, TextEngine, layer_key};

const SHADER: &str = include_str!("shaders/layer.wgsl");
const BLUR_SHADER: &str = include_str!("shaders/blur.wgsl");
const BLEND_SHADER: &str = include_str!("shaders/blend.wgsl");

/// Gaussian sigma of a blurred background at `amount` 1, as a fraction of the short side of the
/// blur texture (a quarter of the render size): about 65 canvas pixels on a 1080p canvas.
const BLUR_SIGMA_PER_SHORT_SIDE: f32 = 0.06;
/// Most taps on each side of a blur kernel (the kernel is cut at 3 sigma, or here).
const MAX_BLUR_RADIUS: f32 = 128.0;

/// Format of the canvas and of every working texture (render-graph.md §5.1): premultiplied
/// R'G'B'A, Rec.709 primaries, BT.1886 encoding.
pub const CANVAS_FORMAT: wgpu::TextureFormat = CONVERT_FORMAT;

/// Bytes per texel of [`CANVAS_FORMAT`].
const TEXEL_BYTES: u64 = 8;

/// Spare textures kept for reuse (converted sources and upload planes).
const SPARE_TEXTURES: usize = 8;

/// Text rasters kept (design `text.md` §5.3). A text reveal makes one raster per revealed unit
/// (1/8 unit when soft, design `text-advanced.md` §5.4); each is drawn until the next unit and
/// then never again, so it is the least recently used entry and goes first, while titles drawn
/// in every composite are never evicted.
pub const RASTER_CACHE_ENTRIES: usize = 64;
/// GPU memory of all cached text and shape rasters, unless the budget is smaller.
pub const RASTER_CACHE_BYTES: u64 = 256 << 20;
/// A text raster not drawn for this many composites is dropped.
const RASTER_CACHE_AGE: u64 = 300;
/// Largest side of a text raster, in pixels.
const MAX_RASTER_SIDE: f32 = 4096.0;
/// Smallest raster scale of a text layer.
const MIN_RASTER_SCALE: f32 = 1.0 / 16.0;

/// The two colours of each placeholder (§4.3), R'G'B' 0..=255, opaque.
const OFFLINE_STRIPES: [[u8; 3]; 2] = [[0x40, 0x40, 0x40], [0x70, 0x70, 0x70]];
const DECODE_ERROR_STRIPES: [[u8; 3]; 2] = [[0x60, 0x20, 0x20], [0xa0, 0x30, 0x30]];
/// Stripe period as a fraction of the canvas's long side.
const STRIPES_PER_LONG_SIDE: f32 = 24.0;

/// Creates a canvas texture of `size` for [`Compositor::render`]: a render target that the
/// output passes sample and that can be copied out.
pub fn create_canvas(
    device: &wgpu::Device,
    size: (u32, u32),
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("compositor.canvas"),
        size: wgpu::Extent3d {
            width: size.0.max(1),
            height: size.1.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: CANVAS_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

/// Bounds of the source-texture cache (§6) and of the raster cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheBudget {
    /// GPU memory of all converted source textures.
    pub max_bytes: u64,
    /// Converted frames kept per media (`None`: only the byte budget applies).
    pub max_per_media: Option<usize>,
    /// GPU memory of all text and shape rasters.
    pub max_raster_bytes: u64,
}

impl CacheBudget {
    /// The preview: 256 MB, so paused edits re-composite without converting again. The preview
    /// thread lowers it on small machines and under memory pressure (`crate::budget`).
    pub const PREVIEW: Self = Self {
        max_bytes: 256 << 20,
        max_per_media: None,
        max_raster_bytes: RASTER_CACHE_BYTES,
    };
    /// Export: frames come in order, so about two frames per source are enough.
    pub const EXPORT: Self = Self {
        max_bytes: 512 << 20,
        max_per_media: Some(2),
        max_raster_bytes: RASTER_CACHE_BYTES,
    };

    /// The budget of the compositor for compounds: half the source textures.
    fn child(self) -> Self {
        Self {
            max_bytes: self.max_bytes / 2,
            ..self
        }
    }
}

/// CPU time of the steps of one render (module docs), for the present-rate log. Compounds count in
/// the step they spend it in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StepTimes {
    /// Step 1: the lookups.
    pub fetch: Duration,
    /// Step 3: uploads and convert passes. Zero when nothing was drawn, like `composite`.
    pub convert: Duration,
    /// Steps 4 and 5, with the rasters of new titles.
    pub composite: Duration,
}

/// How a compositor fetches frames and how much it caches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompositorConfig {
    pub policy: FetchPolicy,
    pub budget: CacheBudget,
}

impl CompositorConfig {
    /// The preview: never wait for a frame.
    pub const PREVIEW: Self = Self {
        policy: FetchPolicy::BestAvailable,
        budget: CacheBudget::PREVIEW,
    };
    /// Export, golden tests: wait for every exact frame.
    pub const EXPORT: Self = Self {
        policy: FetchPolicy::Exact,
        budget: CacheBudget::EXPORT,
    };
}

/// What to do when a layer's frame is not decoded yet (`BestAvailable` only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingLayers {
    /// Draw the frame without the layer.
    LeaveOut,
    /// Record nothing, so the canvas keeps the previous frame (the preview within 250 ms of the
    /// request, §7: cut points and scrubs do not flash black).
    KeepCanvas,
}

/// The result of [`Compositor::render`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RenderOutcome {
    /// Layers drawn with a stale frame (`BestAvailable`).
    pub stale_layers: u32,
    /// Layers whose frame (or its matte) was missing (`BestAvailable`): left out, or the canvas was
    /// kept.
    pub missing_layers: u32,
    /// Layers without a matte their effects need, because it was not made yet or is gone: drawn without
    /// those effects.
    pub missing_mattes: u32,
    /// Whether anything was recorded into the encoder. `false` when the canvas already shows
    /// this plan with these frames, or with [`MissingLayers::KeepCanvas`] and a missing layer.
    pub drawn: bool,
}

/// What one layer of the last composite showed, compared to skip redundant composites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayerKey {
    /// Drawn from the plan alone (colour, placeholder in the plan).
    Plan,
    Frame(FrameId),
    /// A source frame next to the layer's own.
    Neighbour(FrameId),
    /// The new pixels of a place where an object was taken out.
    Patch(FrameId),
    /// The larger picture drawn instead of a source frame.
    Larger(FrameId),
    /// The layer's matte, or an earlier one; `None` where there is none.
    Matte(Option<MatteId>),
    Missing,
    Failed(PlaceholderKind),
    /// A compound: the number of the draw its texture holds ([`NestedSlot::draw`]).
    Nested(u64),
}

/// A layer after the fetch.
#[derive(Debug)]
enum Resolved {
    /// Draw `targets[index]`'s converted texture.
    Source(usize),
    /// Draw the picture made of the frames of `retimes[index]`.
    Retimed(usize),
    /// Draw the cached text raster (made in step 3 if missing).
    Raster(RasterKey),
    /// Draw the texture of compound `nested[index]`.
    Nested(usize),
    /// Premultiplied colour.
    Solid([f32; 4]),
    Stripes(PlaceholderKind),
    Skip,
}

/// One distinct source frame of the current composite.
#[derive(Debug)]
struct Target {
    frame: FrameRef,
    params: ConvertParams,
    /// Drawn instead of `frame`: the same picture with more pixels.
    base: Option<Larger>,
    patches: Vec<Patch>,
    /// Largest on-canvas size of the layers that use it, then the convert size.
    size: (u32, u32),
    /// The cache entry after the convert; `None` if the frame could not be converted.
    key: Option<CacheKey>,
}

/// The larger picture of one source frame, and how many times larger it is.
#[derive(Debug, Clone)]
struct Larger {
    frame: FrameRef,
    scale: u32,
}

/// The new pixels for one source frame, drawn over it when it is converted.
#[derive(Debug, Clone)]
struct Patch {
    frame: FrameRef,
    rect: PatchRect,
}

/// What [`CacheKey`] knows of the patches of a frame: a hash of which they are and where they lie, 0
/// without any.
fn patch_key(patches: &[Patch]) -> u64 {
    if patches.is_empty() {
        return 0;
    }
    let mut hasher = DefaultHasher::new();
    for patch in patches {
        (patch.frame.id(), patch.rect).hash(&mut hasher);
    }
    hasher.finish()
}

/// How far the timestamp of a patch may be from that of its frame (a proxy's are rounded).
const PATCH_SLACK: Time = Time::from_flicks(app_core::FLICKS_PER_SECOND / 1000);

/// The source frame a layer shows.
#[derive(Debug, Clone, Copy)]
struct Shown {
    /// `None` for an image.
    pts: Option<Time>,
    /// Not the frame that was asked for.
    stale: bool,
}

/// The frames of a file that go with the source frames a layer shows.
enum Beside {
    /// The file has none of them.
    Outside,
    /// The one of the layer's own frame is not decoded yet.
    Missing,
    /// The file cannot be read.
    Failed,
    /// For each source frame its time in the file and the frame there; `None` outside the file, or while
    /// a neighbour is decoded (`complete` is then false).
    Found(Vec<Option<(Time, FrameRef)>>),
}

/// Looks up the frames of `media`, which starts at `start` and ends at `end` of the source, for the
/// source frames `shown` of a layer (`main` is the layer's own).
#[allow(clippy::too_many_arguments)]
fn beside(
    media: MediaId,
    (start, end): (Time, Time),
    shown: &[&FrameRef],
    main: usize,
    pace: Pace,
    policy: FetchPolicy,
    provider: &mut dyn FrameProvider,
    complete: &mut bool,
) -> Beside {
    // The times in the file.
    let wanted: Vec<Option<Time>> = shown
        .iter()
        .map(|frame| {
            let pts = frame.pts()?;
            (start..end)
                .contains(&(pts + PATCH_SLACK))
                .then(|| pts - start)
        })
        .collect();
    if wanted.iter().all(Option::is_none) {
        return Beside::Outside;
    }
    let at = shown[main].pts().map_or(Time::ZERO, |pts| pts - start);
    let at = (at + PATCH_SLACK).clamp(Time::ZERO, end - start - Time::from_flicks(1));
    let reach = |n: usize| u8::try_from(n).unwrap_or(u8::MAX);
    let neighbours = (reach(main), reach(shown.len() - 1 - main));
    let span = provider.video_span(media, at, neighbours, pace, policy);
    let own = match span.frame {
        FrameLookup::Exact(frame) => frame,
        FrameLookup::Stale(_) | FrameLookup::Missing => return Beside::Missing,
        FrameLookup::Failed(_) => return Beside::Failed,
    };
    *complete &= span.complete || shown.len() == 1;
    let found: Vec<FrameRef> = span
        .before
        .into_iter()
        .chain([own])
        .chain(span.after)
        .collect();
    let frames = wanted.into_iter().map(|time| {
        let time = time?;
        let fits = |frame: &&FrameRef| frame.pts().is_some_and(|t| t <= time + PATCH_SLACK);
        let frame = found.iter().rev().find(fits);
        *complete &= frame.is_some();
        Some((time, frame?.clone()))
    });
    Beside::Found(frames.collect())
}

/// Answer of [`patches_for`].
enum Patched {
    /// For each frame, in order.
    Ready(Vec<Vec<Patch>>),
    Missing,
}

/// The patches of the source frames of a layer (`main` is the layer's own). Patches of the other frames
/// may be missing while they are decoded; `complete` then turns false.
fn patches_for(
    plans: &[PatchPlan],
    shown: &[&FrameRef],
    main: usize,
    pace: Pace,
    policy: FetchPolicy,
    provider: &mut dyn FrameProvider,
    complete: &mut bool,
) -> Patched {
    let mut all = vec![Vec::new(); shown.len()];
    for plan in plans.iter().take(MAX_CLIP_REMOVALS) {
        let found = match beside(
            plan.media,
            (plan.start, plan.end),
            shown,
            main,
            pace,
            policy,
            provider,
            complete,
        ) {
            Beside::Found(found) => found,
            Beside::Missing => return Patched::Missing,
            // Nothing to show: the picture as it was filmed.
            Beside::Outside | Beside::Failed => continue,
        };
        for (found, patches) in found.into_iter().zip(&mut all) {
            let Some((time, frame)) = found else { continue };
            let (x, y) = plan.path.at(time + PATCH_SLACK);
            patches.push(Patch {
                frame,
                rect: PatchRect {
                    x,
                    y,
                    tile: plan.tile,
                    picture: plan.picture,
                },
            });
        }
    }
    Patched::Ready(all)
}

/// The larger pictures of the source frames of a layer, in order. While they are decoded, and outside the
/// stretch that has them, the source frames show (`complete` turns false in the first case).
fn larger_for(
    plan: &UpscalePlan,
    shown: &[&FrameRef],
    main: usize,
    pace: Pace,
    policy: FetchPolicy,
    provider: &mut dyn FrameProvider,
    complete: &mut bool,
) -> Vec<Option<Larger>> {
    let stretch = (plan.start, plan.end);
    match beside(
        plan.media, stretch, shown, main, pace, policy, provider, complete,
    ) {
        Beside::Found(found) => {
            let larger = |(_, frame)| Larger {
                frame,
                scale: plan.scale,
            };
            found.into_iter().map(|f| f.map(larger)).collect()
        }
        outcome => {
            *complete &= !matches!(outcome, Beside::Missing);
            vec![None; shown.len()]
        }
    }
}

/// The picture of a layer with frame effects.
#[derive(Debug)]
struct Retime {
    /// Its source frames in time order (index into `targets`), and which is the layer's own.
    frames: Vec<usize>,
    main: usize,
    time: Time,
    work: FrameWork,
    /// Its texture and size in the current composite. `None`: the own frame shows as it is.
    out: Option<(wgpu::TextureView, (u32, u32))>,
    /// Layer bind group of `out`.
    bind_group: Option<wgpu::BindGroup>,
}

/// What a cached raster is: a title or a shape (both raster to premultiplied RGBA8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum RasterKind {
    Text,
    Shape,
}

/// A cached raster: its kind, the layer's [`layer_key`] and the raster scale's bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct RasterKey {
    kind: RasterKind,
    layer: [u8; 32],
    scale: u32,
}

/// A cached raster (text or shape).
#[derive(Debug)]
struct RasterEntry {
    view: wgpu::TextureView,
    size: (u32, u32),
    bind_group: Option<wgpu::BindGroup>,
    bytes: u64,
    last_used: u64,
}

/// The rasters of one compositor.
#[derive(Debug, Default)]
struct RasterCache {
    entries: HashMap<RasterKey, RasterEntry>,
    bytes: u64,
    max_bytes: u64,
}

impl RasterCache {
    fn new(max_bytes: u64) -> Self {
        Self {
            max_bytes,
            ..Self::default()
        }
    }

    /// Drops the entries `keep` rejects, and entries unused for [`RASTER_CACHE_AGE`] composites.
    fn remove(&mut self, keep: impl Fn(&RasterKey) -> bool) {
        let before = self.entries.len();
        self.entries.retain(|key, _| keep(key));
        if self.entries.len() != before {
            self.bytes = self.entries.values().map(|e| e.bytes).sum();
        }
    }

    /// Drops entries composite `now` does not use while over budget, and entries unused for
    /// [`RASTER_CACHE_AGE`] composites.
    fn evict(&mut self, now: u64) {
        let before = self.entries.len();
        self.entries
            .retain(|_, e| now.saturating_sub(e.last_used) <= RASTER_CACHE_AGE);
        if self.entries.len() != before {
            self.bytes = self.entries.values().map(|e| e.bytes).sum();
        }
        while self.entries.len() > RASTER_CACHE_ENTRIES || self.bytes > self.max_bytes {
            let Some(key) = self
                .entries
                .iter()
                .filter(|(_, e)| e.last_used < now)
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| *k)
            else {
                break;
            };
            if let Some(entry) = self.entries.remove(&key) {
                self.bytes -= entry.bytes;
            }
        }
    }
}

/// The raster scale of a text `layer` whose measured base size is `base` canvas pixels, drawn
/// into a target with `render_scale` pixels per canvas pixel (design `text.md` §5.3): the
/// largest on-target pixels per base pixel, rounded up to a quarter octave, kept so both sides
/// stay at most 4096 px and at least 1/16.
fn raster_scale(layer: &LayerPlan, base: (f32, f32), render_scale: (f32, f32)) -> f32 {
    let [x, y] = layer.transform.rows;
    let su = x[0].hypot(y[0]) / base.0.max(1.0);
    let sv = x[1].hypot(y[1]) / base.1.max(1.0);
    let s = render_scale.0.max(render_scale.1) * su.max(sv);
    let bucket = if s.is_finite() && s > 0.0 {
        2f32.powf((4.0 * s.log2()).ceil() / 4.0)
    } else {
        1.0
    };
    let most = MAX_RASTER_SIDE / base.0.max(base.1).max(1.0);
    bucket.min(most).max(MIN_RASTER_SCALE)
}

/// A converted source frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct CacheKey {
    pub frame: FrameId,
    pub size: (u32, u32),
    pub params: ConvertParams,
    /// The larger picture it was made from instead.
    pub base: Option<FrameId>,
    pub patches: u64,
}

#[derive(Debug)]
struct CacheEntry {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// Layer bind group of this texture; rebuilt when the uniform buffer is replaced.
    bind_group: Option<wgpu::BindGroup>,
    bytes: u64,
    /// Composite number of the last use.
    last_used: u64,
}

/// The LRU of converted source textures (§6).
#[derive(Debug)]
struct SourceCache {
    budget: CacheBudget,
    entries: HashMap<CacheKey, CacheEntry>,
    bytes: u64,
    /// Textures of evicted entries, reused for new ones of the same size.
    spare: Vec<wgpu::Texture>,
}

impl SourceCache {
    fn new(budget: CacheBudget) -> Self {
        Self {
            budget,
            entries: HashMap::new(),
            bytes: 0,
            spare: Vec::new(),
        }
    }

    fn touch(&mut self, key: &CacheKey, now: u64) -> bool {
        match self.entries.get_mut(key) {
            Some(entry) => {
                entry.last_used = now;
                true
            }
            None => false,
        }
    }

    /// A texture for a new entry of `size`: a spare one of that size, else a new one.
    fn texture(&mut self, device: &wgpu::Device, size: (u32, u32)) -> wgpu::Texture {
        if let Some(index) = self
            .spare
            .iter()
            .position(|t| (t.width(), t.height()) == size)
        {
            return self.spare.swap_remove(index);
        }
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("compositor.source"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CANVAS_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    }

    fn insert(&mut self, key: CacheKey, texture: wgpu::Texture, now: u64) {
        let bytes = u64::from(key.size.0) * u64::from(key.size.1) * TEXEL_BYTES;
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.bytes += bytes;
        let entry = CacheEntry {
            texture,
            view,
            bind_group: None,
            bytes,
            last_used: now,
        };
        if let Some(old) = self.entries.insert(key, entry) {
            self.bytes -= old.bytes;
        }
    }

    /// Evicts least recently used entries that composite `now` does not use, until the budget
    /// holds.
    fn evict(&mut self, now: u64) {
        if let Some(per_media) = self.budget.max_per_media {
            let mut media: Vec<MediaId> = self.entries.keys().map(|k| k.frame.media).collect();
            media.sort_unstable();
            media.dedup();
            for id in media {
                while self.entries.keys().filter(|k| k.frame.media == id).count() > per_media {
                    if !self.evict_one(now, Some(id)) {
                        break;
                    }
                }
            }
        }
        while self.bytes > self.budget.max_bytes {
            if !self.evict_one(now, None) {
                break;
            }
        }
    }

    fn evict_one(&mut self, now: u64, media: Option<MediaId>) -> bool {
        let victim = self
            .entries
            .iter()
            .filter(|(key, entry)| {
                entry.last_used != now && media.is_none_or(|id| key.frame.media == id)
            })
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| *key);
        let Some(key) = victim else {
            return false;
        };
        if let Some(entry) = self.entries.remove(&key) {
            self.bytes -= entry.bytes;
            if self.spare.len() < SPARE_TEXTURES {
                self.spare.push(entry.texture);
            }
        }
        true
    }

    fn forget_bind_groups(&mut self) {
        for entry in self.entries.values_mut() {
            entry.bind_group = None;
        }
    }
}

/// The shader's `Layer` uniform.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
struct LayerUniforms {
    row0: [f32; 4],
    row1: [f32; 4],
    dest: [f32; 4],
    uv: [f32; 4],
    source0: [f32; 4],
    source1: [f32; 4],
    color: [f32; 4],
    color2: [f32; 4],
    params: [f32; 4],
    mode: [u32; 4],
}

const MODE_TEXTURE: u32 = 0;
const MODE_SOLID: u32 = 1;
const MODE_STRIPES: u32 = 2;

/// Layers a new uniform buffer holds.
const LAYER_CAPACITY: usize = 16;

/// The layer pipeline and its per-layer uniforms (one buffer, dynamic offsets).
#[derive(Debug)]
struct LayerPass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Bound for colour and placeholder layers.
    blank: wgpu::TextureView,
    uniforms: wgpu::Buffer,
    /// Bytes between two layers' uniforms (the device's offset alignment).
    stride: u64,
    /// Layers the buffer holds.
    capacity: usize,
    /// The bind group with `blank`.
    solid: wgpu::BindGroup,
    /// CPU copy of the uniforms of one composite, reused.
    staging: Vec<u8>,
}

impl LayerPass {
    /// The same pipeline with uniforms of its own.
    fn share(&self, device: &wgpu::Device) -> Self {
        let uniforms = Self::buffer(device, self.stride, LAYER_CAPACITY);
        let solid =
            Self::bind_group_for(device, &self.layout, &uniforms, &self.sampler, &self.blank);
        Self {
            pipeline: self.pipeline.clone(),
            layout: self.layout.clone(),
            sampler: self.sampler.clone(),
            blank: self.blank.clone(),
            uniforms,
            stride: self.stride,
            capacity: LAYER_CAPACITY,
            solid,
            staging: Vec::new(),
        }
    }

    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("layer"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("layer.layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<LayerUniforms>() as u64,
                        ),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("layer.pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("layer.pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: CANVAS_FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("layer.sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let blank = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("layer.blank"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: CANVAS_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        let alignment = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(1);
        let stride = (std::mem::size_of::<LayerUniforms>() as u64).div_ceil(alignment) * alignment;
        let capacity = LAYER_CAPACITY;
        let uniforms = Self::buffer(device, stride, capacity);
        let solid = Self::bind_group_for(device, &layout, &uniforms, &sampler, &blank);
        Self {
            pipeline,
            layout,
            sampler,
            blank,
            uniforms,
            stride,
            capacity,
            solid,
            staging: Vec::new(),
        }
    }

    fn buffer(device: &wgpu::Device, stride: u64, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("layer.uniforms"),
            size: stride * capacity as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn bind_group_for(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
        view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("layer.bind_group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: uniforms,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<LayerUniforms>() as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(view),
                },
            ],
        })
    }

    fn bind_group(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        Self::bind_group_for(device, &self.layout, &self.uniforms, &self.sampler, view)
    }

    /// Makes room for `layers` uniforms. Returns `true` when the buffer was replaced (every
    /// bind group that refers to it must be rebuilt).
    fn reserve(&mut self, device: &wgpu::Device, layers: usize) -> bool {
        if layers <= self.capacity {
            return false;
        }
        self.capacity = layers.next_power_of_two();
        self.uniforms = Self::buffer(device, self.stride, self.capacity);
        self.solid = Self::bind_group_for(
            device,
            &self.layout,
            &self.uniforms,
            &self.sampler,
            &self.blank,
        );
        true
    }
}

/// Which texture a layer-pipeline draw samples.
#[derive(Debug, Clone, Copy)]
enum Bind {
    /// The 1x1 blank texture (solid colour, stripes).
    Solid,
    /// A converted source in the cache.
    Source(CacheKey),
    /// A text raster in the text cache.
    Raster(RasterKey),
    /// The picture of `retimes[n]`.
    Retimed(usize),
    /// The texture of compound `n` (`nested`).
    Nested(usize),
    /// The blurred background.
    Blurred,
    /// The effect output of layer `n` (this composite's `fx_out`).
    Fx(usize),
    /// Not a draw: the adjustment layer `n` runs here, between two layer passes.
    Adjust(usize),
    /// The result of transition `n` of the plan (this composite's `transition_out`).
    Transition(usize),
}

/// The index of `mode` in `blend.wgsl`'s `MODE` (the order of [`BlendMode::ALL`]).
fn blend_index(mode: BlendMode) -> u32 {
    BlendMode::ALL
        .iter()
        .position(|&m| m == mode)
        .expect("every mode is listed") as u32
}

/// The blend pass (design `compositing.md` §1): one pipeline per mode (`MODE` override constant),
/// made when first used and shared with the child compositors. Writes the whole canvas without
/// hardware blending.
#[derive(Debug, Clone)]
struct BlendPass {
    module: wgpu::ShaderModule,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipelines: Arc<Mutex<HashMap<BlendMode, wgpu::RenderPipeline>>>,
}

impl BlendPass {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blend"),
            source: wgpu::ShaderSource::Wgsl(BLEND_SHADER.into()),
        });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blend.layout"),
            entries: &[texture(0), texture(1)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("blend.pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        Self {
            module,
            layout,
            pipeline_layout,
            pipelines: Arc::default(),
        }
    }

    /// Draws `layer` blended with `mode` over `backdrop` (a copy of `canvas`) into `canvas`.
    fn draw(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        mode: BlendMode,
        layer: &wgpu::TextureView,
        backdrop: &wgpu::TextureView,
        canvas: &wgpu::TextureView,
    ) {
        let (module, pipeline_layout) = (&self.module, &self.pipeline_layout);
        let mut pipelines = self
            .pipelines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let pipeline = pipelines.entry(mode).or_insert_with(|| {
            let constants = [("MODE", f64::from(blend_index(mode)))];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("blend.pipeline"),
                layout: Some(pipeline_layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &constants,
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::ColorTargetState {
                        format: CANVAS_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blend.group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(layer),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(backdrop),
                },
            ],
        });
        let mut pass = canvas_pass_with(encoder, "compositor.blend", canvas, None);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The shader's `Blur` uniform.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
struct BlurUniforms {
    step: [f32; 2],
    sigma: f32,
    radius: f32,
}

/// The two quarter-size textures of a blurred background and their bind groups.
#[derive(Debug)]
struct BlurTargets {
    size: (u32, u32),
    /// Holds the fill, then the result.
    a: wgpu::TextureView,
    /// Holds the horizontal pass.
    b: wgpu::TextureView,
    /// Blur pipeline: horizontal pass reads `a`, vertical pass reads `b`.
    horizontal: wgpu::BindGroup,
    vertical: wgpu::BindGroup,
    /// Layer pipeline over `a`, for drawing the result onto the canvas; rebuilt when the layer
    /// uniform buffer is replaced.
    composite: Option<wgpu::BindGroup>,
}

/// The separable Gaussian of the `Blur` background (render-graph.md §4.2 step 1).
#[derive(Debug)]
struct BlurPass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    horizontal: wgpu::Buffer,
    vertical: wgpu::Buffer,
    targets: Option<BlurTargets>,
}

impl BlurPass {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blur"),
            source: wgpu::ShaderSource::Wgsl(BLUR_SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blur.layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<BlurUniforms>() as u64,
                        ),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("blur.pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("blur.pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: CANVAS_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("blur.sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        Self::from_parts(device, pipeline, layout, sampler)
    }

    /// The same pipeline with uniforms and textures of its own.
    fn share(&self, device: &wgpu::Device) -> Self {
        Self::from_parts(
            device,
            self.pipeline.clone(),
            self.layout.clone(),
            self.sampler.clone(),
        )
    }

    fn from_parts(
        device: &wgpu::Device,
        pipeline: wgpu::RenderPipeline,
        layout: wgpu::BindGroupLayout,
        sampler: wgpu::Sampler,
    ) -> Self {
        let buffer = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: std::mem::size_of::<BlurUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            pipeline,
            layout,
            sampler,
            horizontal: buffer("blur.horizontal"),
            vertical: buffer("blur.vertical"),
            targets: None,
        }
    }

    /// Creates the targets of `size` when the size changes.
    fn ensure_targets(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            let texture = |label| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width: size.0,
                            height: size.1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: CANVAS_FORMAT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default())
            };
            let a = texture("blur.a");
            let b = texture("blur.b");
            let bind = |buffer: &wgpu::Buffer, view: &wgpu::TextureView| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("blur.bind_group"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(view),
                        },
                    ],
                })
            };
            let horizontal = bind(&self.horizontal, &a);
            let vertical = bind(&self.vertical, &b);
            self.targets = Some(BlurTargets {
                size,
                a,
                b,
                horizontal,
                vertical,
                composite: None,
            });
        }
    }
}

/// The size of a blurred background's textures: a quarter of the render size, rounded up.
fn blur_size(render_size: (u32, u32)) -> (u32, u32) {
    (
        render_size.0.div_ceil(4).max(1),
        render_size.1.div_ceil(4).max(1),
    )
}

/// The Gaussian sigma (in blur texels) and taps per side of a blurred background of `amount` in
/// a blur texture of `size`: relative to the short side, so every render size looks alike.
fn blur_kernel(amount: f32, size: (u32, u32)) -> (f32, f32) {
    let short = size.0.min(size.1) as f32;
    let sigma = amount.clamp(0.0, 1.0) * BLUR_SIGMA_PER_SHORT_SIDE * short;
    let radius = (3.0 * sigma).ceil().min(MAX_BLUR_RADIUS);
    (sigma, radius)
}

/// Frames sampled by one submission, dropped once it has completed.
#[derive(Debug)]
struct Hold {
    done: Arc<AtomicBool>,
    frames: Vec<FrameRef>,
}

/// The last composite (§6 "last canvas").
#[derive(Debug)]
struct Last {
    canvas: wgpu::TextureView,
    plan: RenderPlan,
    keys: Vec<LayerKey>,
    /// The LUT store's generation: a relinked LUT redraws an otherwise unchanged plan.
    luts: u64,
}

/// The picture of one compound clip (module docs).
#[derive(Debug)]
struct NestedSlot {
    clip: ClipId,
    size: (u32, u32),
    view: wgpu::TextureView,
    /// Layer bind group of `view`; rebuilt when the uniform buffer is replaced.
    bind_group: Option<wgpu::BindGroup>,
    /// What the child compositor last drew into `view`.
    last: Option<Last>,
    /// The number of that draw, unique in its compositor.
    draw: u64,
    /// [`Compositor::fetches`] at the last use.
    last_used: u64,
}

/// Fetches after which the texture of a compound that is not shown is dropped. More than the
/// compounds of one depth that a frame shows, because they share the child compositor of the next.
const NESTED_AGE: u64 = 32;

/// Pipelines, the source-texture cache and the hold list of one consumer (the preview, or one
/// export) on one device. Drop it when the device is lost.
#[derive(Debug)]
pub struct Compositor {
    config: CompositorConfig,
    convert: ConvertPass,
    layers: LayerPass,
    blur: BlurPass,
    fx: FxRunner,
    /// The layer bind group of each layer's effect output in the current composite.
    fx_out: Vec<Option<wgpu::BindGroup>>,
    cache: SourceCache,
    /// Lays out and rasters text layers; also the plan's [`TextMeasure`] (`text_engine`).
    text: TextEngine,
    rasters: RasterCache,
    /// Text layers of the current composite whose raster is not cached: (layer index, key).
    raster_misses: Vec<(usize, RasterKey)>,
    /// Upload textures of CPU frames, reused by later composites (never within one).
    spare_uploads: Vec<SourceTextures>,
    used_uploads: Vec<SourceTextures>,
    /// Hardware frames sampled by the encoder of the last `render`, not yet submitted.
    unsubmitted: Vec<FrameRef>,
    holds: Vec<Hold>,
    last: Option<Last>,
    /// Composites so far (the cache's clock).
    count: u64,
    // Per-composite scratch, reused.
    resolved: Vec<Resolved>,
    /// The image of an `Image` background.
    background: Option<Resolved>,
    keys: Vec<LayerKey>,
    targets: Vec<Target>,
    /// The layers with frame effects of the current composite.
    retimes: Vec<Retime>,
    retimer: Retimer,
    mattes: MatteStore,
    /// The source frame of the last [`Self::resolve`].
    shown: Option<Shown>,
    /// The mattes of each layer of the current composite.
    layer_mattes: Vec<Option<LayerMattes>>,
    matte_textures: MatteTextures,
    /// The face points of each layer of the current composite.
    layer_faces: Vec<Option<Arc<Matte>>>,
    face_textures: FaceTextures,
    /// The first clip of the last render whose matte was missing.
    missing_matte: Option<ClipId>,
    /// (uniform offset, texture) of each draw of the canvas pass, bottom to top.
    draws: Vec<(u32, Bind)>,
    /// The draws (index into `draws`) with a blend mode other than normal, in order.
    blended: Vec<(usize, BlendMode)>,
    blend: BlendPass,
    /// The fill draw into the blur texture of a `Blur` background.
    blur_fill: Option<(u32, Bind)>,
    /// The draws of side A and side B of each transition of the plan, into their own textures.
    sides: Vec<[Option<(u32, Bind)>; 2]>,
    /// The layer bind group of each transition's result in the current composite.
    transition_out: Vec<Option<wgpu::BindGroup>>,
    /// Draws the compounds of this compositor's plans (module docs); made for the first one.
    child: Option<Box<Compositor>>,
    nested: Vec<NestedSlot>,
    /// Draws of compounds so far.
    nested_draws: u64,
    /// Fetches so far (the clock of `nested`).
    fetches: u64,
    times: StepTimes,
}

impl Compositor {
    /// A compositor for the preview ([`CompositorConfig::PREVIEW`]).
    pub fn new(gpu: &GpuContext) -> Self {
        Self::with_config(gpu, CompositorConfig::PREVIEW)
    }

    pub fn with_config(gpu: &GpuContext, config: CompositorConfig) -> Self {
        let device = &gpu.device;
        Self::from_passes(
            config,
            ConvertPass::new(device),
            LayerPass::new(device),
            BlurPass::new(device),
            FxRunner::new(device, &gpu.queue),
            BlendPass::new(device),
            Retimer::default(),
        )
    }

    /// The compositor for the compounds of this one's plans (module docs).
    fn make_child(&self, gpu: &GpuContext) -> Self {
        let device = &gpu.device;
        let mut child = Self::from_passes(
            CompositorConfig {
                budget: self.config.budget.child(),
                ..self.config
            },
            self.convert.clone(),
            self.layers.share(device),
            self.blur.share(device),
            self.fx.share(device),
            self.blend.clone(),
            self.retimer.share(),
        );
        child.mattes = self.mattes.clone();
        child
    }

    fn from_passes(
        config: CompositorConfig,
        convert: ConvertPass,
        layers: LayerPass,
        blur: BlurPass,
        fx: FxRunner,
        blend: BlendPass,
        retimer: Retimer,
    ) -> Self {
        Self {
            config,
            convert,
            layers,
            blur,
            fx,
            fx_out: Vec::new(),
            cache: SourceCache::new(config.budget),
            text: TextEngine::new(FontLibraryHandle::empty()),
            rasters: RasterCache::new(config.budget.max_raster_bytes),
            raster_misses: Vec::new(),
            spare_uploads: Vec::new(),
            used_uploads: Vec::new(),
            unsubmitted: Vec::new(),
            holds: Vec::new(),
            last: None,
            count: 0,
            resolved: Vec::new(),
            keys: Vec::new(),
            targets: Vec::new(),
            retimes: Vec::new(),
            retimer,
            mattes: MatteStore::default(),
            shown: None,
            layer_mattes: Vec::new(),
            matte_textures: MatteTextures::default(),
            layer_faces: Vec::new(),
            face_textures: FaceTextures::default(),
            missing_matte: None,
            draws: Vec::new(),
            blended: Vec::new(),
            blend,
            blur_fill: None,
            background: None,
            sides: Vec::new(),
            transition_out: Vec::new(),
            child: None,
            nested: Vec::new(),
            nested_draws: 0,
            fetches: 0,
            times: StepTimes::default(),
        }
    }

    pub fn config(&self) -> CompositorConfig {
        self.config
    }

    /// Changes the cache budget and drops what is over it now, except what the last composite
    /// drew. The next render re-makes what it misses, so the picture never changes.
    pub fn set_budget(&mut self, budget: CacheBudget) {
        self.config.budget = budget;
        self.cache.budget = budget;
        self.rasters.max_bytes = budget.max_raster_bytes;
        self.cache.evict(self.count);
        self.rasters.evict(self.count);
        // Evicted textures wait here for reuse: that is memory too.
        self.cache.spare.clear();
        self.spare_uploads.clear();
        self.retimer.trim();
        self.matte_textures.clear();
        self.face_textures.clear();
        if let Some(child) = &mut self.child {
            child.set_budget(budget.child());
        }
    }

    /// GPU bytes of the converted source frames, those of compounds included.
    pub fn source_bytes(&self) -> u64 {
        self.cache.bytes + self.child.as_ref().map_or(0, |child| child.source_bytes())
    }

    /// CPU time of the steps of the last render.
    pub fn step_times(&self) -> StepTimes {
        self.times
    }

    /// Draws text with `fonts` from now on (a new compositor has no fonts).
    pub fn set_fonts(&mut self, fonts: FontLibraryHandle) {
        self.text.set_fonts(fonts);
        self.forget_text();
    }

    /// Drops what was drawn with other fonts, inside compounds too.
    fn forget_text(&mut self) {
        self.rasters.remove(|key| key.kind != RasterKind::Text);
        self.forget_composites();
        if let Some(child) = &mut self.child {
            child.forget_text();
        }
    }

    /// Forgets the last composite and those of the compounds.
    fn forget_composites(&mut self) {
        self.last = None;
        for slot in &mut self.nested {
            slot.last = None;
        }
    }

    /// Runs effect passes with `catalog`'s packages (a new compositor has none: every pass is
    /// bypassed). Pass the catalogue the plans are built with.
    pub fn set_catalog(&mut self, catalog: Arc<app_core::effects::EffectCatalog>) {
        if let Some(child) = &mut self.child {
            child.set_catalog(Arc::clone(&catalog));
        }
        self.fx.set_catalog(catalog);
        self.forget_composites();
    }

    /// Looks LUTs up in `luts` (a new compositor has an empty store: LUTs render as none).
    pub fn set_luts(&mut self, luts: LutStore) {
        if let Some(child) = &mut self.child {
            child.set_luts(luts.clone());
        }
        self.fx.set_luts(luts);
        self.forget_composites();
    }

    /// Looks mattes up in `mattes` (a new compositor has an empty store: every matte is missing).
    pub fn set_mattes(&mut self, mattes: MatteStore) {
        if let Some(child) = &mut self.child {
            child.set_mattes(mattes.clone());
        }
        self.mattes = mattes;
        self.forget_composites();
    }

    /// The first clip whose matte was missing in the last render, compounds included
    /// ([`RenderOutcome::missing_mattes`]).
    pub fn missing_matte(&self) -> Option<ClipId> {
        self.missing_matte
    }

    /// The text engine, also the [`TextMeasure`] to pass to `build_plan`, so the plan and the
    /// rasters use the same layout.
    pub fn text_engine(&mut self) -> &mut TextEngine {
        &mut self.text
    }

    /// Draws `plan` into `canvas`, an [`CANVAS_FORMAT`] view of `plan.render_size`, leaving
    /// missing layers out. See the module docs for the caller contract.
    pub fn render(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        plan: &RenderPlan,
        frames: &mut dyn FrameProvider,
        canvas: &wgpu::TextureView,
    ) -> RenderOutcome {
        self.render_with(gpu, encoder, plan, frames, canvas, MissingLayers::LeaveOut)
    }

    /// [`Self::render`] with a choice for missing layers.
    pub fn render_with(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        plan: &RenderPlan,
        frames: &mut dyn FrameProvider,
        canvas: &wgpu::TextureView,
        missing: MissingLayers,
    ) -> RenderOutcome {
        // Frames of an encoder the caller did not report: it is submitted by now (contract).
        self.submitted(gpu);
        self.release_completed();
        if self.text.refresh() {
            self.forget_text();
        }
        frames.begin_frame();
        let outcome = self.prepare(gpu, plan, frames, canvas, missing);
        if outcome.drawn {
            self.record(gpu, encoder, plan, canvas);
        }
        outcome
    }

    /// Steps 1 and 2: fetches (compounds are drawn here) and says whether [`Self::record`] has to
    /// draw (`drawn`).
    fn prepare(
        &mut self,
        gpu: &GpuContext,
        plan: &RenderPlan,
        frames: &mut dyn FrameProvider,
        canvas: &wgpu::TextureView,
        missing: MissingLayers,
    ) -> RenderOutcome {
        self.times = StepTimes::default();
        let started = Instant::now();
        let outcome = {
            let _span = tracing::trace_span!("fetch").entered();
            self.fetch(gpu, plan, frames, missing)
        };
        // The compounds drawn meanwhile added their converts and composites.
        let nested = self.times.convert + self.times.composite;
        self.times.fetch = started.elapsed().saturating_sub(nested);
        let keep = outcome.missing_layers > 0 && missing == MissingLayers::KeepCanvas;
        let luts = self.fx.lut_generation();
        let unchanged = self.last.as_ref().is_some_and(|last| {
            last.canvas == *canvas
                && last.plan == *plan
                && last.keys == self.keys
                && last.luts == luts
        });
        if keep || unchanged {
            self.resolved.clear();
            self.targets.clear();
            self.retimes.clear();
            self.layer_mattes.clear();
            self.layer_faces.clear();
            self.raster_misses.clear();
            return outcome;
        }
        RenderOutcome {
            drawn: true,
            ..outcome
        }
    }

    /// Steps 3 to 5 for the plan of the last [`Self::prepare`].
    fn record(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        plan: &RenderPlan,
        canvas: &wgpu::TextureView,
    ) {
        let luts = self.fx.lut_generation();
        self.count += 1;
        let started = Instant::now();
        {
            let _span = tracing::trace_span!("convert").entered();
            self.convert_sources(gpu, encoder);
        }
        let converted = Instant::now();
        {
            let _span = tracing::trace_span!("composite").entered();
            self.retime(gpu, encoder);
            self.raster_pending(gpu, plan);
            self.draw_layers(gpu, encoder, plan, canvas);
        }
        self.times.convert += converted - started;
        self.times.composite += converted.elapsed();
        self.cache.evict(self.count);
        self.rasters.evict(self.count);
        self.matte_textures.expire(self.count);
        self.face_textures.expire(self.count);
        self.spare_uploads.append(&mut self.used_uploads);
        if self.spare_uploads.len() > SPARE_TEXTURES {
            let excess = self.spare_uploads.len() - SPARE_TEXTURES;
            self.spare_uploads.drain(..excess);
        }
        self.resolved.clear();
        self.targets.clear();
        self.retimes.clear();
        self.layer_mattes.clear();
        self.layer_faces.clear();
        let keys = std::mem::take(&mut self.keys);
        match &mut self.last {
            Some(last) => {
                last.canvas = canvas.clone();
                last.plan.clone_from(plan);
                last.luts = luts;
                self.keys = std::mem::replace(&mut last.keys, keys);
            }
            None => {
                self.last = Some(Last {
                    canvas: canvas.clone(),
                    plan: plan.clone(),
                    keys,
                    luts,
                });
            }
        }
    }

    /// Call right after submitting the encoder of the last [`Self::render`]: the hardware frames
    /// it sampled are dropped once that submission has completed (seen by a later
    /// `Device::poll` or `Queue::submit`, then [`Self::release_completed`] or the next render).
    pub fn submitted(&mut self, gpu: &GpuContext) {
        if self.unsubmitted.is_empty() {
            return;
        }
        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);
        gpu.queue
            .on_submitted_work_done(move || flag.store(true, Ordering::Release));
        self.holds.push(Hold {
            done,
            frames: std::mem::take(&mut self.unsubmitted),
        });
    }

    /// Drops the held hardware frames whose submission has completed.
    pub fn release_completed(&mut self) {
        self.holds.retain(|hold| !hold.done.load(Ordering::Acquire));
        if let Some(child) = &mut self.child {
            child.release_completed();
        }
    }

    /// Hardware frames held until their submission completes (diagnostics, tests).
    pub fn held_frames(&self) -> usize {
        self.unsubmitted.len()
            + self.holds.iter().map(|h| h.frames.len()).sum::<usize>()
            + self.child.as_ref().map_or(0, |child| child.held_frames())
    }

    /// Forgets the last composite, so the next render draws even if nothing changed (the
    /// canvas was overwritten or recreated by its owner).
    pub fn invalidate(&mut self) {
        self.last = None;
    }

    /// Step 1: one lookup per layer (and for an `Image` background) into `resolved`,
    /// `background`, `keys` and `targets`. Compounds are drawn ([`Self::draw_nested`]).
    fn fetch(
        &mut self,
        gpu: &GpuContext,
        plan: &RenderPlan,
        frames: &mut dyn FrameProvider,
        missing: MissingLayers,
    ) -> RenderOutcome {
        self.fetches += 1;
        self.expire_nested();
        self.resolved.clear();
        self.background = None;
        self.keys.clear();
        self.targets.clear();
        self.retimes.clear();
        self.layer_mattes.clear();
        self.layer_mattes.resize_with(plan.layers.len(), || None);
        self.layer_faces.clear();
        self.layer_faces.resize_with(plan.layers.len(), || None);
        self.missing_matte = None;
        let mut outcome = RenderOutcome::default();
        self.raster_misses.clear();
        let scale = render_scale(plan.render_size, plan.canvas);
        for (index, layer) in plan.layers.iter().enumerate() {
            let raster = match &layer.content {
                LayerContent::Text(text) => Some((
                    RasterKind::Text,
                    layer_key(text, plan.canvas),
                    self.text.measure(text, plan.canvas),
                )),
                LayerContent::Shape(style) => Some((
                    RasterKind::Shape,
                    shape::layer_key(style, plan.canvas),
                    shape::base_size(style, plan.canvas),
                )),
                _ => None,
            };
            if let Some((kind, layer_key, base)) = raster {
                let key = RasterKey {
                    kind,
                    layer: layer_key,
                    scale: raster_scale(layer, base, scale).to_bits(),
                };
                match self.rasters.entries.get_mut(&key) {
                    // Marked used now, so an eviction in this composite keeps it.
                    Some(entry) => entry.last_used = self.count + 1,
                    None => self.raster_misses.push((index, key)),
                }
                self.keys.push(LayerKey::Plan);
                self.resolved.push(Resolved::Raster(key));
                continue;
            }
            if let LayerContent::Compound(nested) = &layer.content {
                let resolved =
                    self.draw_nested(gpu, layer.clip, nested, frames, missing, &mut outcome);
                self.resolved.push(resolved);
                continue;
            }
            let size = on_canvas_size(layer.transform, layer.crop, zoom_of(layer), scale);
            let mut resolved = self.resolve(&layer.content, size, frames, &mut outcome);
            for matte in layer.matte.iter().chain(&layer.faces) {
                if matches!(resolved, Resolved::Source(_) | Resolved::Retimed(_))
                    && !self.fetch_mattes(index, layer.clip, matte, &resolved, &mut outcome)
                {
                    resolved = Resolved::Skip;
                }
            }
            self.resolved.push(resolved);
        }
        match &plan.background {
            BackgroundPlan::Color(_) => {}
            BackgroundPlan::Image { content, transform } => {
                let size = on_canvas_size(*transform, CropInsets::default(), 1.0, scale);
                self.background = Some(self.resolve(content, size, frames, &mut outcome));
            }
            BackgroundPlan::Blur {
                main: Some(main), ..
            } => {
                // The fill into the quarter-size texture may need more source pixels than the
                // layer itself (a small or scaled-down main clip).
                let used: &[usize] = match self.resolved.get(main.layer) {
                    Some(Resolved::Source(index)) => std::slice::from_ref(index),
                    Some(Resolved::Retimed(index)) => &self.retimes[*index].frames,
                    _ => &[],
                };
                if let Some(layer) = plan.layers.get(main.layer) {
                    let blur_scale = render_scale(blur_size(plan.render_size), plan.canvas);
                    let size =
                        on_canvas_size(main.transform, layer.crop, zoom_of(layer), blur_scale);
                    for &index in used {
                        let target = &mut self.targets[index];
                        target.size = (target.size.0.max(size.0), target.size.1.max(size.1));
                    }
                }
            }
            BackgroundPlan::Blur { main: None, .. } => {}
        }
        outcome
    }

    /// Looks up the mattes, or the face points, of layer `index` (module docs) and pushes their keys. `false` while they are
    /// being read: the layer cannot be drawn yet.
    fn fetch_mattes(
        &mut self,
        index: usize,
        clip: ClipId,
        plan: &MattePlan,
        resolved: &Resolved,
        outcome: &mut RenderOutcome,
    ) -> bool {
        let policy = self.config.policy;
        let pts = self.shown.and_then(|shown| shown.pts);
        let stale = self.shown.is_some_and(|shown| shown.stale);
        let mixed = plan.between && matches!(resolved, Resolved::Retimed(_));
        let time = match pts {
            Some(pts) if !mixed && stale => pts,
            // The frame shown where a chunk starts may have started before. That chunk has its matte
            // too, and the one before may not be needed at all.
            Some(pts) if !mixed => pts.max(chunk_start(chunk_of(plan.time))),
            _ => plan.time,
        };
        let held = MattePlan {
            between: mixed || (plan.faces && plan.between),
            ..plan.clone()
        };
        let mut late = false;
        let mut gone = false;
        let now = match self.mattes.frame(&held, time, policy) {
            MatteLookup::Ready(matte) => Some(matte),
            MatteLookup::Loading => {
                late = true;
                None
            }
            MatteLookup::Missing => {
                // An old frame from outside the analysed part, while the right one is on its way.
                late = stale && self.mattes.has(plan);
                gone = !late;
                None
            }
        };
        let mut earlier = Vec::with_capacity(plan.history.len());
        if now.is_some() {
            for &then in &plan.history {
                earlier.push(match self.mattes.earlier(plan, then, time, policy) {
                    Some(MatteLookup::Ready(matte)) => Some(matte),
                    Some(MatteLookup::Loading) => {
                        late = true;
                        None
                    }
                    Some(MatteLookup::Missing) => {
                        gone = true;
                        None
                    }
                    None => None,
                });
            }
        }
        if late {
            outcome.missing_layers += 1;
            self.keys.push(LayerKey::Missing);
            return false;
        }
        if gone {
            outcome.missing_mattes += 1;
            self.missing_matte = self.missing_matte.or(Some(clip));
        }
        self.keys.push(LayerKey::Matte(now.as_ref().map(|m| m.id)));
        for matte in &earlier {
            self.keys
                .push(LayerKey::Matte(matte.as_ref().map(|m| m.id)));
        }
        if plan.faces {
            self.layer_faces[index] = now;
        } else {
            self.layer_mattes[index] = now.map(|now| LayerMattes { now, earlier });
        }
        true
    }

    /// Drops the textures of compounds that were not shown lately, and with the last of them the
    /// child compositor once the GPU is done with its frames.
    fn expire_nested(&mut self) {
        let now = self.fetches;
        self.nested
            .retain(|slot| now.saturating_sub(slot.last_used) <= NESTED_AGE);
        if self.nested.is_empty()
            && let Some(child) = &self.child
            && child.held_frames() == 0
        {
            self.child = None;
        }
    }

    /// Draws `plan`, the inside of the compound `clip`, into the clip's texture unless that shows
    /// it already, and submits it (module docs). Adds its late layers to `outcome` and pushes its
    /// key.
    fn draw_nested(
        &mut self,
        gpu: &GpuContext,
        clip: ClipId,
        plan: &RenderPlan,
        frames: &mut dyn FrameProvider,
        missing: MissingLayers,
        outcome: &mut RenderOutcome,
    ) -> Resolved {
        let size = (plan.render_size.0.max(1), plan.render_size.1.max(1));
        let known = |slot: &NestedSlot| slot.clip == clip && slot.size == size;
        let index = self.nested.iter().position(known).unwrap_or_else(|| {
            self.nested.push(NestedSlot {
                clip,
                size,
                view: create_canvas(&gpu.device, size).1,
                bind_group: None,
                last: None,
                draw: 0,
                last_used: 0,
            });
            self.nested.len() - 1
        });
        let mut child = match self.child.take() {
            Some(child) => child,
            None => Box::new(self.make_child(gpu)),
        };
        // One text engine for every depth: it has the plan's layouts.
        std::mem::swap(&mut child.text, &mut self.text);
        let slot = &mut self.nested[index];
        slot.last_used = self.fetches;
        std::mem::swap(&mut child.last, &mut slot.last);
        let drawn = child.prepare(gpu, plan, frames, &slot.view, missing);
        if drawn.drawn {
            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("compositor.compound"),
                });
            child.record(gpu, &mut encoder, plan, &slot.view);
            gpu.queue.submit([encoder.finish()]);
            child.submitted(gpu);
            self.times.convert += child.times.convert;
            self.times.composite += child.times.composite;
            self.nested_draws += 1;
            slot.draw = self.nested_draws;
        }
        std::mem::swap(&mut child.last, &mut slot.last);
        std::mem::swap(&mut child.text, &mut self.text);
        outcome.stale_layers += drawn.stale_layers;
        outcome.missing_layers += drawn.missing_layers;
        outcome.missing_mattes += drawn.missing_mattes;
        self.missing_matte = self.missing_matte.or(child.missing_matte);
        self.keys.push(LayerKey::Nested(slot.draw));
        self.child = Some(child);
        Resolved::Nested(index)
    }

    /// Looks up the frame of `content` drawn at `size` render pixels; pushes its key.
    fn resolve(
        &mut self,
        content: &LayerContent,
        size: (u32, u32),
        frames: &mut dyn FrameProvider,
        outcome: &mut RenderOutcome,
    ) -> Resolved {
        let policy = self.config.policy;
        self.shown = None;
        let mut retimed = None;
        let (plans, upscale, layer_pace): (&[PatchPlan], _, Pace) = match content {
            LayerContent::Video {
                patches,
                upscale,
                pace,
                ..
            } => (patches, upscale.as_ref(), *pace),
            _ => (&[], None, Pace::NORMAL),
        };
        let (lookup, params) = match content {
            LayerContent::Video {
                media,
                sample_time,
                pace,
                frames: work,
                convert,
                ..
            } if !work.is_none() => {
                let reach = work.neighbours();
                let span = frames.video_span(*media, *sample_time, reach, *pace, policy);
                if span.complete {
                    retimed = Some((span.before, span.after, *sample_time, *work));
                } else {
                    outcome.stale_layers += 1;
                }
                (span.frame, *convert)
            }
            LayerContent::Video {
                media,
                sample_time,
                pace,
                convert,
                ..
            } => (frames.video(*media, *sample_time, *pace, policy), *convert),
            LayerContent::Image { media, convert } => (frames.image(*media, policy), *convert),
            LayerContent::Color(color) => {
                self.keys.push(LayerKey::Plan);
                return Resolved::Solid(premultiplied([color.r, color.g, color.b], color.a));
            }
            LayerContent::Placeholder(kind) => {
                self.keys.push(LayerKey::Plan);
                return Resolved::Stripes(*kind);
            }
            // Text, shape and compound layers are resolved by `fetch`; adjustment layers have no
            // source.
            LayerContent::Text(_)
            | LayerContent::Shape(_)
            | LayerContent::Compound(_)
            | LayerContent::Adjustment => {
                self.keys.push(LayerKey::Plan);
                return Resolved::Skip;
            }
        };
        let stale = matches!(lookup, FrameLookup::Stale(_));
        let frame = match lookup {
            FrameLookup::Exact(frame) => frame,
            FrameLookup::Stale(frame) => {
                outcome.stale_layers += 1;
                // Another frame than the one asked for: nothing to mix it with.
                retimed = None;
                frame
            }
            FrameLookup::Missing => {
                outcome.missing_layers += 1;
                self.keys.push(LayerKey::Missing);
                return Resolved::Skip;
            }
            FrameLookup::Failed(kind) => {
                self.keys.push(LayerKey::Failed(kind));
                return Resolved::Stripes(kind);
            }
        };
        self.shown = Some(Shown {
            pts: frame.pts(),
            stale,
        });
        // The new pixels of every frame that is shown or mixed.
        let around: (&[FrameRef], &[FrameRef]) = match &retimed {
            Some((before, after, ..)) => (before, after),
            None => (&[], &[]),
        };
        let shown: Vec<&FrameRef> = around.0.iter().chain([&frame]).chain(around.1).collect();
        let main = around.0.len();
        let mut bases = vec![None; shown.len()];
        if let Some(plan) = upscale {
            let mut complete = true;
            bases = larger_for(
                plan,
                &shown,
                main,
                layer_pace,
                policy,
                frames,
                &mut complete,
            );
            // Softer for a moment, but the right picture.
            outcome.stale_layers += u32::from(!complete);
        }
        let mut patches = vec![Vec::new(); shown.len()];
        if !plans.is_empty() {
            let mut complete = true;
            match patches_for(
                plans,
                &shown,
                main,
                layer_pace,
                policy,
                frames,
                &mut complete,
            ) {
                Patched::Ready(found) => patches = found,
                Patched::Missing => {
                    // Never the object for a moment.
                    outcome.missing_layers += 1;
                    self.keys.push(LayerKey::Missing);
                    return Resolved::Skip;
                }
            }
            if !complete && retimed.take().is_some() {
                outcome.stale_layers += 1;
                patches = vec![std::mem::take(&mut patches[main])];
                bases = vec![bases[main].take()];
            }
        }
        self.keys.push(LayerKey::Frame(frame.id()));
        for patch in patches.iter().flatten() {
            self.keys.push(LayerKey::Patch(patch.frame.id()));
        }
        for base in bases.iter().flatten() {
            self.keys.push(LayerKey::Larger(base.frame.id()));
        }
        let Some((before, after, time, work)) = retimed else {
            let (base, patches) = (bases.pop().flatten(), patches.pop().unwrap_or_default());
            return Resolved::Source(self.target(frame, base, patches, params, size));
        };
        for near in before.iter().chain(&after) {
            self.keys.push(LayerKey::Neighbour(near.id()));
        }
        let frames = before
            .into_iter()
            .chain([frame])
            .chain(after)
            .zip(bases)
            .zip(patches)
            .map(|((frame, base), patches)| self.target(frame, base, patches, params, size))
            .collect();
        self.retimes.push(Retime {
            frames,
            main,
            time,
            work,
            out: None,
            bind_group: None,
        });
        Resolved::Retimed(self.retimes.len() - 1)
    }

    /// The index in `targets` of `frame` (or `base` in its place) with `patches`, drawn at `size` render pixels.
    fn target(
        &mut self,
        frame: FrameRef,
        base: Option<Larger>,
        patches: Vec<Patch>,
        params: ConvertParams,
        size: (u32, u32),
    ) -> usize {
        let key = patch_key(&patches);
        let base_key = base.as_ref().map(|b| b.frame.id());
        let same = |t: &Target| {
            t.frame.id() == frame.id()
                && t.params == params
                && t.base.as_ref().map(|b| b.frame.id()) == base_key
                && patch_key(&t.patches) == key
        };
        match self.targets.iter().position(same) {
            Some(index) => {
                let target = &mut self.targets[index];
                target.size = (target.size.0.max(size.0), target.size.1.max(size.1));
                index
            }
            None => {
                self.targets.push(Target {
                    frame,
                    params,
                    base,
                    patches,
                    size,
                    key: None,
                });
                self.targets.len() - 1
            }
        }
    }

    /// Makes the pictures of the layers with frame effects.
    fn retime(&mut self, gpu: &GpuContext, encoder: &mut wgpu::CommandEncoder) {
        self.retimer.begin(self.count);
        for job in &mut self.retimes {
            if self.targets[job.frames[job.main]].key.is_none() {
                continue;
            }
            let mut main = 0;
            let mut pictures = Vec::with_capacity(job.frames.len());
            for (at, &index) in job.frames.iter().enumerate() {
                // A neighbour that could not be converted is left out.
                if let Some(key) = self.targets[index].key
                    && let Some(entry) = self.cache.entries.get(&key)
                {
                    main += usize::from(at < job.main);
                    let view = entry.view.clone();
                    pictures.push(Picture { key, view });
                }
            }
            job.out = self
                .retimer
                .run(&gpu.device, encoder, &pictures, main, job.time, &job.work);
        }
    }

    /// Step 3: converts every target that is not cached.
    fn convert_sources(&mut self, gpu: &GpuContext, encoder: &mut wgpu::CommandEncoder) {
        let now = self.count;
        for index in 0..self.targets.len() {
            let target = &self.targets[index];
            let (width, height) = target.params.display_size;
            let scale = target.base.as_ref().map_or(1, |base| base.scale);
            let size = convert_size(target.size, (width * scale, height * scale));
            let key = CacheKey {
                frame: target.frame.id(),
                size,
                params: target.params,
                base: target.base.as_ref().map(|base| base.frame.id()),
                patches: patch_key(&target.patches),
            };
            if self.cache.touch(&key, now) {
                self.targets[index].key = Some(key);
                continue;
            }
            let mut upload = |frame: &FrameRef| match frame.data() {
                FrameData::Cpu(cpu) => {
                    let spares = &mut self.spare_uploads;
                    let reuse = spares.iter().position(|spare| spare.fits(cpu));
                    let reuse = reuse.map(|i| spares.swap_remove(i));
                    match SourceTextures::upload(&gpu.device, &gpu.queue, cpu, reuse) {
                        Ok(source) => Some(source),
                        Err(err) => {
                            tracing::warn!(
                                media = %frame.id().media, %err,
                                "cannot upload a decoded frame"
                            );
                            None
                        }
                    }
                }
                #[cfg(windows)]
                FrameData::Gpu(surface) => Some(gpu_source(surface)),
            };
            let drawn = target.base.as_ref().map_or(&target.frame, |b| &b.frame);
            // Without it the layer shows the placeholder.
            let Some(source) = upload(drawn) else {
                continue;
            };
            let patches: Vec<(SourceTextures, &Patch)> = target
                .patches
                .iter()
                .filter_map(|patch| Some((upload(&patch.frame)?, patch)))
                .collect();
            let texture = self.cache.texture(&gpu.device, size);
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.convert
                .encode(&gpu.device, encoder, &source, &target.params, &view, size);
            for (patch, Patch { rect, .. }) in &patches {
                self.convert.encode_patch(
                    &gpu.device,
                    encoder,
                    patch,
                    &target.params,
                    &view,
                    size,
                    rect,
                );
            }
            #[cfg(windows)]
            for frame in [drawn]
                .into_iter()
                .chain(target.patches.iter().map(|p| &p.frame))
            {
                if let FrameData::Gpu(surface) = frame.data() {
                    // The convert was the surface's last use in this encoder (§5.4 release state).
                    surface.record_release(encoder);
                    self.unsubmitted.push(frame.clone());
                }
            }
            let sources = patches.into_iter().map(|(patch, _)| patch).chain([source]);
            self.used_uploads
                .extend(sources.filter(SourceTextures::is_owned));
            self.cache.insert(key, texture, now);
            self.targets[index].key = Some(key);
        }
    }

    /// Step 3 for text: rasters and uploads the text layers that are not cached.
    fn raster_pending(&mut self, gpu: &GpuContext, plan: &RenderPlan) {
        let now = self.count;
        for (index, key) in std::mem::take(&mut self.raster_misses) {
            if self.rasters.entries.contains_key(&key) {
                continue;
            }
            let content = plan.layers.get(index).map(|l| &l.content);
            let scale = f32::from_bits(key.scale);
            let image = match content {
                Some(LayerContent::Text(layer)) => self.text.raster(layer, plan.canvas, scale),
                Some(LayerContent::Shape(style)) => {
                    shape::raster::raster(style, plan.canvas, scale)
                }
                _ => continue,
            };
            let size = wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            };
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("compositor.text"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            gpu.queue.write_texture(
                texture.as_image_copy(),
                &image.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(image.width * 4),
                    rows_per_image: Some(image.height),
                },
                size,
            );
            let bytes = u64::from(image.width) * u64::from(image.height) * 4;
            self.rasters.bytes += bytes;
            self.rasters.entries.insert(
                key,
                RasterEntry {
                    view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
                    size: (image.width, image.height),
                    bind_group: None,
                    bytes,
                    last_used: now,
                },
            );
        }
    }

    /// Steps 4 and 5: the background (with the blur passes of a `Blur` background) and the
    /// layers.
    fn draw_layers(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        plan: &RenderPlan,
        canvas: &wgpu::TextureView,
    ) {
        let device = &gpu.device;
        // Every layer, the background image or blur composite, the blur fill and the result of
        // each transition.
        let slots = plan.layers.len() + 2 + plan.transitions.len();
        if self.layers.reserve(device, slots) {
            self.cache.forget_bind_groups();
            for entry in self.rasters.entries.values_mut() {
                entry.bind_group = None;
            }
            for slot in &mut self.nested {
                slot.bind_group = None;
            }
            if let Some(targets) = self.blur.targets.as_mut() {
                targets.composite = None;
            }
        }
        let render = plan.render_size;
        self.run_layer_effects(gpu, encoder, plan);
        let period = (plan.canvas.0.max(plan.canvas.1) as f32 / STRIPES_PER_LONG_SIDE)
            .round()
            .max(2.0);
        let stride = self.layers.stride as usize;
        self.layers.staging.clear();
        self.layers.staging.resize(stride * slots, 0);
        self.draws.clear();
        self.blended.clear();
        self.blur_fill = None;
        self.sides.clear();
        self.sides.resize(plan.transitions.len(), [None, None]);
        let mut slot = 0;
        let mut put = |staging: &mut Vec<u8>, uniforms: &LayerUniforms| {
            let offset = slot * stride;
            slot += 1;
            staging[offset..offset + std::mem::size_of::<LayerUniforms>()]
                .copy_from_slice(bytemuck::bytes_of(uniforms));
            offset as u32
        };

        // The background.
        let mut clear = [0.0, 0.0, 0.0, 1.0];
        let mut blur = None;
        match &plan.background {
            BackgroundPlan::Color(color) => {
                clear = premultiplied([color.r, color.g, color.b], color.a);
            }
            BackgroundPlan::Image { transform, .. } => {
                if let Some(resolved) = &self.background
                    && let Some((uniforms, bind)) = layer_uniforms(
                        resolved,
                        (&self.targets, &self.retimes),
                        *transform,
                        CropInsets::default(),
                        None,
                        1.0,
                        render,
                        plan.canvas,
                        period,
                    )
                {
                    let offset = put(&mut self.layers.staging, &uniforms);
                    self.draws.push((offset, bind));
                }
            }
            BackgroundPlan::Blur { amount, main } => {
                let size = blur_size(render);
                if let Some(main) = main
                    && let (Some(resolved), Some(layer)) =
                        (self.resolved.get(main.layer), plan.layers.get(main.layer))
                    && let Some((uniforms, bind)) = with_fx(
                        &self.fx_out,
                        main.layer,
                        layer_uniforms(
                            resolved,
                            (&self.targets, &self.retimes),
                            main.transform,
                            layer.crop,
                            layer.stabilize,
                            1.0,
                            size,
                            plan.canvas,
                            period,
                        ),
                    )
                {
                    let offset = put(&mut self.layers.staging, &uniforms);
                    self.blur_fill = Some((offset, bind));
                    let whole = Affine2::rect(0.0, 0.0, plan.canvas.0 as f32, plan.canvas.1 as f32);
                    let uniforms = texture_uniforms(whole, render, plan.canvas);
                    let offset = put(&mut self.layers.staging, &uniforms);
                    self.draws.push((offset, Bind::Blurred));
                    blur = Some((size, blur_kernel(*amount, size)));
                }
            }
        }

        for (index, (layer, resolved)) in plan.layers.iter().zip(&self.resolved).enumerate() {
            if matches!(layer.content, LayerContent::Adjustment) {
                self.draws.push((0, Bind::Adjust(index)));
                continue;
            }
            // A transition side is drawn into its own texture; the result goes where side A is.
            let side = plan.transitions.iter().enumerate().find_map(|(n, t)| {
                (t.from == index)
                    .then_some((n, 0))
                    .or_else(|| (t.to == index).then_some((n, 1)))
            });
            if let Some((n, which)) = side {
                if let Some((uniforms, bind)) = with_fx(
                    &self.fx_out,
                    index,
                    layer_uniforms(
                        resolved,
                        (&self.targets, &self.retimes),
                        layer.transform,
                        layer.crop,
                        layer.stabilize,
                        layer.opacity,
                        render,
                        plan.canvas,
                        period,
                    ),
                ) {
                    let offset = put(&mut self.layers.staging, &uniforms);
                    self.sides[n][which] = Some((offset, bind));
                }
                if which == 0 {
                    let whole = Affine2::rect(0.0, 0.0, plan.canvas.0 as f32, plan.canvas.1 as f32);
                    let uniforms = texture_uniforms(whole, render, plan.canvas);
                    let offset = put(&mut self.layers.staging, &uniforms);
                    if !layer.blend.is_normal() {
                        self.blended.push((self.draws.len(), layer.blend));
                    }
                    self.draws.push((offset, Bind::Transition(n)));
                }
                continue;
            }
            if let Some((uniforms, bind)) = with_fx(
                &self.fx_out,
                index,
                layer_uniforms(
                    resolved,
                    (&self.targets, &self.retimes),
                    layer.transform,
                    layer.crop,
                    layer.stabilize,
                    layer.opacity,
                    render,
                    plan.canvas,
                    period,
                ),
            ) {
                let offset = put(&mut self.layers.staging, &uniforms);
                if !layer.blend.is_normal() {
                    self.blended.push((self.draws.len(), layer.blend));
                }
                self.draws.push((offset, bind));
            }
        }
        gpu.queue
            .write_buffer(&self.layers.uniforms, 0, &self.layers.staging);
        let side_draws = self.sides.iter().flatten().flatten();
        for (_, bind) in self.draws.iter().chain(&self.blur_fill).chain(side_draws) {
            if let Bind::Source(key) = bind
                && let Some(entry) = self.cache.entries.get_mut(key)
                && entry.bind_group.is_none()
            {
                entry.bind_group = Some(self.layers.bind_group(device, &entry.view));
            }
            if let Bind::Retimed(index) = bind
                && let Some(job) = self.retimes.get_mut(*index)
                && job.bind_group.is_none()
                && let Some((view, _)) = &job.out
            {
                job.bind_group = Some(self.layers.bind_group(device, view));
            }
            if let Bind::Nested(index) = bind
                && let Some(slot) = self.nested.get_mut(*index)
                && slot.bind_group.is_none()
            {
                slot.bind_group = Some(self.layers.bind_group(device, &slot.view));
            }
            if let Bind::Raster(key) = bind
                && let Some(entry) = self.rasters.entries.get_mut(key)
                && entry.bind_group.is_none()
            {
                entry.bind_group = Some(self.layers.bind_group(device, &entry.view));
            }
        }

        if let (Some((size, (sigma, radius))), Some((fill_offset, fill_bind))) =
            (blur, self.blur_fill)
        {
            let texel = (1.0 / size.0 as f32, 1.0 / size.1 as f32);
            for (buffer, step) in [
                (&self.blur.horizontal, [texel.0, 0.0]),
                (&self.blur.vertical, [0.0, texel.1]),
            ] {
                let uniforms = BlurUniforms {
                    step,
                    sigma,
                    radius,
                };
                gpu.queue
                    .write_buffer(buffer, 0, bytemuck::bytes_of(&uniforms));
            }
            let fill_group = match fill_bind {
                Bind::Fx(index) => self
                    .fx_out
                    .get(index)
                    .and_then(Option::as_ref)
                    .unwrap_or(&self.layers.solid),
                Bind::Nested(index) => self
                    .nested
                    .get(index)
                    .and_then(|slot| slot.bind_group.as_ref())
                    .unwrap_or(&self.layers.solid),
                Bind::Retimed(index) => self
                    .retimes
                    .get(index)
                    .and_then(|job| job.bind_group.as_ref())
                    .unwrap_or(&self.layers.solid),
                other => bind_group_of(&self.cache, &self.layers, other),
            };
            self.blur.ensure_targets(device, size);
            let targets = self
                .blur
                .targets
                .as_mut()
                .expect("ensure_targets made them");
            if targets.composite.is_none() {
                targets.composite = Some(self.layers.bind_group(device, &targets.a));
            }
            {
                let mut pass = canvas_pass(encoder, "compositor.blur_fill", &targets.a, clear);
                pass.set_pipeline(&self.layers.pipeline);
                pass.set_bind_group(0, fill_group, &[fill_offset]);
                pass.draw(0..6, 0..1);
            }
            for (label, target, group) in [
                ("compositor.blur_h", &targets.b, &targets.horizontal),
                ("compositor.blur_v", &targets.a, &targets.vertical),
            ] {
                let mut pass = canvas_pass(encoder, label, target, clear);
                pass.set_pipeline(&self.blur.pipeline);
                pass.set_bind_group(0, group, &[]);
                pass.draw(0..3, 0..1);
            }
        }

        self.run_transitions(gpu, encoder, plan);

        // Layer passes, split at adjustment layers and blended layers (module docs).
        let mut load = Some(clear);
        let mut start = 0;
        let draws = std::mem::take(&mut self.draws);
        let blended = std::mem::take(&mut self.blended);
        let mut next_blend = blended.iter().peekable();
        for end in 0..=draws.len() {
            let blend = next_blend
                .next_if(|&&(index, _)| index == end)
                .map(|&(_, mode)| mode);
            let adjust = match draws.get(end) {
                Some(&(_, Bind::Adjust(index))) => Some(index),
                Some(_) if blend.is_some() => None,
                Some(_) => continue,
                None => None,
            };
            if load.is_some() || start < end {
                let mut pass = canvas_pass_with(encoder, "compositor.layers", canvas, load);
                pass.set_pipeline(&self.layers.pipeline);
                for &(offset, bind) in &draws[start..end] {
                    pass.set_bind_group(0, self.group_of(bind), &[offset]);
                    pass.draw(0..6, 0..1);
                }
            }
            load = None;
            start = end + 1;
            if let (Some(mode), Some(&(offset, bind))) = (blend, draws.get(end)) {
                let size = (render.0.max(1), render.1.max(1));
                let layer = self.fx.target(device, size);
                {
                    let mut pass = canvas_pass(encoder, "compositor.blend_layer", &layer, [0.0; 4]);
                    pass.set_pipeline(&self.layers.pipeline);
                    pass.set_bind_group(0, self.group_of(bind), &[offset]);
                    pass.draw(0..6, 0..1);
                }
                let backdrop = self.fx.target(device, size);
                encoder.copy_texture_to_texture(
                    canvas.texture().as_image_copy(),
                    backdrop.texture().as_image_copy(),
                    wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                );
                self.blend
                    .draw(device, encoder, mode, &layer, &backdrop, canvas);
            }
            if let Some(index) = adjust
                && let Some(layer) = plan.layers.get(index)
            {
                let size = (render.0.max(1), render.1.max(1));
                let copy = self.fx.target(device, size);
                encoder.copy_texture_to_texture(
                    canvas.texture().as_image_copy(),
                    copy.texture().as_image_copy(),
                    wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                );
                self.fx.run(
                    device,
                    &gpu.queue,
                    encoder,
                    &layer.effects,
                    &copy,
                    Reads::default(),
                    size,
                    Some(canvas),
                );
            }
        }
        self.draws = draws;
        self.blended = blended;
        self.fx.finish(&gpu.queue);
    }

    /// The layer-pipeline bind group of a draw.
    fn group_of(&self, bind: Bind) -> &wgpu::BindGroup {
        match bind {
            Bind::Blurred => self
                .blur
                .targets
                .as_ref()
                .and_then(|t| t.composite.as_ref())
                .unwrap_or(&self.layers.solid),
            Bind::Raster(key) => self
                .rasters
                .entries
                .get(&key)
                .and_then(|e| e.bind_group.as_ref())
                .unwrap_or(&self.layers.solid),
            Bind::Nested(index) => self
                .nested
                .get(index)
                .and_then(|slot| slot.bind_group.as_ref())
                .unwrap_or(&self.layers.solid),
            Bind::Fx(index) => self
                .fx_out
                .get(index)
                .and_then(Option::as_ref)
                .unwrap_or(&self.layers.solid),
            Bind::Retimed(index) => self
                .retimes
                .get(index)
                .and_then(|job| job.bind_group.as_ref())
                .unwrap_or(&self.layers.solid),
            Bind::Transition(index) => self
                .transition_out
                .get(index)
                .and_then(Option::as_ref)
                .unwrap_or(&self.layers.solid),
            other => bind_group_of(&self.cache, &self.layers, other),
        }
    }

    /// Runs each layer's effects over its source (module docs); fills `fx_out`. Also starts the
    /// effect runner's composite (adjustment layers run later, in [`Self::draw_layers`]).
    fn run_layer_effects(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        plan: &RenderPlan,
    ) {
        let device = &gpu.device;
        let slots = plan
            .layers
            .iter()
            .map(|layer| self.fx.slots_of(&layer.effects))
            .chain(
                plan.transitions
                    .iter()
                    .map(|t| self.fx.slots_of(std::slice::from_ref(&t.pass))),
            )
            .sum();
        self.fx.begin(device, slots);
        self.fx_out.clear();
        self.fx_out.resize_with(plan.layers.len(), || None);
        let scale = render_scale(plan.render_size, plan.canvas);
        for (index, (layer, resolved)) in plan.layers.iter().zip(&self.resolved).enumerate() {
            if layer.effects.is_empty() || matches!(layer.content, LayerContent::Adjustment) {
                continue;
            }
            let source = |target: usize| {
                let key = self.targets[target].key?;
                let entry = self.cache.entries.get(&key)?;
                Some((entry.view.clone(), key.size))
            };
            let input = match resolved {
                Resolved::Source(target) => source(*target),
                Resolved::Retimed(index) => {
                    let job = &self.retimes[*index];
                    job.out.clone().or_else(|| source(job.frames[job.main]))
                }
                Resolved::Raster(key) => self
                    .rasters
                    .entries
                    .get(key)
                    .map(|entry| (entry.view.clone(), entry.size)),
                Resolved::Nested(index) => self
                    .nested
                    .get(*index)
                    .map(|slot| (slot.view.clone(), slot.size)),
                Resolved::Solid(color) => {
                    let size = on_canvas_size(layer.transform, layer.crop, zoom_of(layer), scale);
                    let view = self.fx.target(device, size);
                    drop(canvas_pass(encoder, "compositor.fx_fill", &view, *color));
                    Some((view, (size.0.max(1), size.1.max(1))))
                }
                Resolved::Stripes(_) | Resolved::Skip => None,
            };
            let Some((view, size)) = input else {
                continue;
            };
            let matte = self
                .layer_mattes
                .get(index)
                .and_then(Option::as_ref)
                .map(|m| self.matte_textures.view(device, &gpu.queue, m, self.count));
            let faces = self
                .layer_faces
                .get(index)
                .and_then(Option::as_ref)
                .and_then(|m| self.face_textures.view(device, &gpu.queue, m, self.count));
            if let Some(out) = self.fx.run(
                device,
                &gpu.queue,
                encoder,
                &layer.effects,
                &view,
                Reads {
                    matte: matte.as_ref(),
                    faces: faces.as_ref(),
                },
                size,
                None,
            ) {
                self.fx_out[index] = Some(self.layers.bind_group(device, &out));
            }
        }
    }
}

impl Compositor {
    /// Draws both sides of each transition into transparent render-sized textures and runs its
    /// pass over them (module docs); fills `transition_out`. Where the pass cannot run (its
    /// package is broken), the side a plain cut shows is used.
    fn run_transitions(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        plan: &RenderPlan,
    ) {
        let device = &gpu.device;
        let size = (plan.render_size.0.max(1), plan.render_size.1.max(1));
        self.transition_out.clear();
        for (n, transition) in plan.transitions.iter().enumerate() {
            let mut views = Vec::with_capacity(2);
            for draw in self.sides[n] {
                let view = self.fx.target(device, size);
                {
                    let mut pass =
                        canvas_pass(encoder, "compositor.transition_side", &view, [0.0; 4]);
                    if let Some((offset, bind)) = draw {
                        pass.set_pipeline(&self.layers.pipeline);
                        pass.set_bind_group(0, self.group_of(bind), &[offset]);
                        pass.draw(0..6, 0..1);
                    }
                }
                views.push(view);
            }
            let out = self
                .fx
                .run_transition(
                    device,
                    &gpu.queue,
                    encoder,
                    &transition.pass,
                    &views[0],
                    &views[1],
                    size,
                )
                .unwrap_or_else(|| views[usize::from(transition.after_cut)].clone());
            self.transition_out
                .push(Some(self.layers.bind_group(device, &out)));
        }
    }
}

/// `drawn` with the effect output of layer `index` in place of its source, when there is one.
fn with_fx(
    fx_out: &[Option<wgpu::BindGroup>],
    index: usize,
    drawn: Option<(LayerUniforms, Bind)>,
) -> Option<(LayerUniforms, Bind)> {
    let (mut uniforms, bind) = drawn?;
    if fx_out.get(index).is_some_and(Option::is_some) {
        uniforms.mode = [MODE_TEXTURE, 0, 0, 0];
        return Some((uniforms, Bind::Fx(index)));
    }
    Some((uniforms, bind))
}

/// A render pass over `view` that clears it to the premultiplied colour `clear`.
fn canvas_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    label: &str,
    view: &wgpu::TextureView,
    clear: [f32; 4],
) -> wgpu::RenderPass<'e> {
    canvas_pass_with(encoder, label, view, Some(clear))
}

/// A render pass over `view` that clears it to `clear`, or keeps its contents (`None`).
fn canvas_pass_with<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    label: &str,
    view: &wgpu::TextureView,
    clear: Option<[f32; 4]>,
) -> wgpu::RenderPass<'e> {
    let load = match clear {
        Some([r, g, b, a]) => wgpu::LoadOp::Clear(wgpu::Color {
            r: f64::from(r),
            g: f64::from(g),
            b: f64::from(b),
            a: f64::from(a),
        }),
        None => wgpu::LoadOp::Load,
    };
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

/// The layer-pipeline bind group of a solid or cached-source draw.
fn bind_group_of<'a>(
    cache: &'a SourceCache,
    layers: &'a LayerPass,
    bind: Bind,
) -> &'a wgpu::BindGroup {
    match bind {
        Bind::Source(key) => cache
            .entries
            .get(&key)
            .and_then(|entry| entry.bind_group.as_ref())
            .unwrap_or(&layers.solid),
        Bind::Solid
        | Bind::Blurred
        | Bind::Raster(_)
        | Bind::Retimed(_)
        | Bind::Nested(_)
        | Bind::Fx(_)
        | Bind::Adjust(_)
        | Bind::Transition(_) => &layers.solid,
    }
}

/// Render pixels per canvas pixel of a `size` target.
fn render_scale(size: (u32, u32), canvas: (u32, u32)) -> (f32, f32) {
    (
        size.0 as f32 / canvas.0.max(1) as f32,
        size.1 as f32 / canvas.1.max(1) as f32,
    )
}

/// The uniforms of one layer-pipeline draw of `resolved` into a `target`-sized texture, or
/// `None` when it draws nothing (its frame is missing).
#[allow(clippy::too_many_arguments)]
fn layer_uniforms(
    resolved: &Resolved,
    (targets, retimes): (&[Target], &[Retime]),
    transform: Affine2,
    crop: CropInsets,
    stabilize: Option<StabilizeMap>,
    opacity: f32,
    target: (u32, u32),
    canvas: (u32, u32),
    period: f32,
) -> Option<(LayerUniforms, Bind)> {
    let source = |index: usize| match targets[index].key {
        Some(key) => (MODE_TEXTURE, [0.0; 4], [0.0; 4], Bind::Source(key)),
        None => {
            let [a, b] = stripes(PlaceholderKind::DecodeError);
            (MODE_STRIPES, a, b, Bind::Solid)
        }
    };
    let (mode, color, color2, bind) = match resolved {
        Resolved::Skip => return None,
        Resolved::Raster(key) => (MODE_TEXTURE, [0.0; 4], [0.0; 4], Bind::Raster(*key)),
        Resolved::Nested(index) => (MODE_TEXTURE, [0.0; 4], [0.0; 4], Bind::Nested(*index)),
        Resolved::Solid(color) => (MODE_SOLID, *color, [0.0; 4], Bind::Solid),
        Resolved::Stripes(kind) => {
            let [a, b] = stripes(*kind);
            (MODE_STRIPES, a, b, Bind::Solid)
        }
        Resolved::Source(index) => source(*index),
        Resolved::Retimed(index) => match &retimes[*index] {
            Retime { out: Some(_), .. } => {
                (MODE_TEXTURE, [0.0; 4], [0.0; 4], Bind::Retimed(*index))
            }
            job => source(job.frames[job.main]),
        },
    };
    let mut uniforms = texture_uniforms(transform, target, canvas);
    uniforms.uv = [crop.left, crop.top, 1.0 - crop.right, 1.0 - crop.bottom];
    if let Some(map) = stabilize {
        uniforms.source0 = scaled_row(map.to_source, 0, 1.0);
        uniforms.source1 = scaled_row(map.to_source, 1, 1.0);
    }
    uniforms.color = color;
    uniforms.color2 = color2;
    uniforms.params = [opacity.clamp(0.0, 1.0), period, 0.0, 0.0];
    uniforms.mode = [mode, 0, 0, 0];
    Some((uniforms, bind))
}

/// The uniforms of an opaque, uncropped texture draw of `transform` into a `target`-sized
/// texture.
fn texture_uniforms(transform: Affine2, target: (u32, u32), canvas: (u32, u32)) -> LayerUniforms {
    let scale = render_scale(target, canvas);
    LayerUniforms {
        row0: scaled_row(transform, 0, scale.0),
        row1: scaled_row(transform, 1, scale.1),
        dest: [
            target.0.max(1) as f32,
            target.1.max(1) as f32,
            scale.0,
            scale.1,
        ],
        uv: [0.0, 0.0, 1.0, 1.0],
        source0: [1.0, 0.0, 0.0, 0.0],
        source1: [0.0, 1.0, 0.0, 0.0],
        color: [0.0; 4],
        color2: [0.0; 4],
        params: [1.0, 2.0, 0.0, 0.0],
        mode: [MODE_TEXTURE, 0, 0, 0],
    }
}

/// The planes of a zero-copy hardware frame: `Plane0` / `Plane1` views of the coded surface,
/// with the visible picture inside it (§5.4 "Surface size").
#[cfg(windows)]
pub(crate) fn gpu_source(surface: &crate::media::GpuFrame) -> SourceTextures {
    use super::convert::SourcePlane;
    use crate::media::{PlaneLayout, SampleDepth};

    let [luma, chroma] = surface.plane_views();
    let depth = if surface.texture.format() == wgpu::TextureFormat::P010 {
        SampleDepth::U16 {
            bits: 10,
            msb_aligned: true,
        }
    } else {
        SampleDepth::U8
    };
    let (w, h) = surface.coded;
    SourceTextures::from_planes(
        PlaneLayout::SemiPlanar,
        depth,
        surface.visible,
        [
            Some(SourcePlane {
                view: luma,
                size: (w, h),
            }),
            Some(SourcePlane {
                view: chroma,
                size: (w.div_ceil(2), h.div_ceil(2)),
            }),
            None,
        ],
    )
}

/// The size on a target of a quad with `transform` (canvas pixels) and `crop`, in target
/// pixels (`scale` per canvas pixel): the lengths of the transformed unit quad's edges, divided by
/// the visible fraction after crop (so the whole source is converted at that resolution), rounded
/// up. Rotation, flip and negative scale do not change it.
///
/// `zoom` is the constant enlargement of a stabilised picture ([`zoom_of`]); its motion must not count,
/// or every frame would need textures of another size.
fn on_canvas_size(
    transform: Affine2,
    crop: CropInsets,
    zoom: f32,
    (sx, sy): (f32, f32),
) -> (u32, u32) {
    let [x, y] = transform.rows;
    let width = (x[0] * sx).hypot(y[0] * sy);
    let height = (x[1] * sx).hypot(y[1] * sy);
    let visible_w = (1.0 - crop.left - crop.right).max(1e-3);
    let visible_h = (1.0 - crop.top - crop.bottom).max(1e-3);
    let side = |v: f32| v.ceil().clamp(1.0, 16384.0) as u32;
    (
        side(width * zoom / visible_w),
        side(height * zoom / visible_h),
    )
}

/// How much the stabilisation of `layer` enlarges its source.
fn zoom_of(layer: &LayerPlan) -> f32 {
    layer.stabilize.map_or(1.0, |map| map.zoom)
}

/// Row `row` of `transform` in render pixels.
fn scaled_row(transform: Affine2, row: usize, scale: f32) -> [f32; 4] {
    let [a, b, c] = transform.rows[row];
    [a * scale, b * scale, c * scale, 0.0]
}

/// A straight-alpha 8-bit colour as premultiplied floats.
fn premultiplied(rgb: [u8; 3], alpha: u8) -> [f32; 4] {
    let a = f32::from(alpha) / 255.0;
    let [r, g, b] = rgb.map(|c| f32::from(c) / 255.0 * a);
    [r, g, b, a]
}

/// The two premultiplied colours of a placeholder.
fn stripes(kind: PlaceholderKind) -> [[f32; 4]; 2] {
    let colors = match kind {
        PlaceholderKind::Offline => OFFLINE_STRIPES,
        PlaceholderKind::DecodeError => DECODE_ERROR_STRIPES,
    };
    colors.map(|rgb| premultiplied(rgb, 255))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::plan::{Affine2, LayerPlan};

    fn plan(canvas: (u32, u32), render: (u32, u32), transform: Affine2) -> (RenderPlan, LayerPlan) {
        let layer = LayerPlan {
            clip: app_core::ClipId::new(),
            content: LayerContent::Color(app_core::Rgba8::BLACK),
            transform,
            crop: Default::default(),
            stabilize: None,
            opacity: 1.0,
            blend: app_core::props::BlendMode::Normal,
            effects: Vec::new(),
            matte: None,
            faces: None,
        };
        let plan = RenderPlan {
            frame: 0,
            time: app_core::Time::ZERO,
            canvas,
            render_size: render,
            background: BackgroundPlan::Color(app_core::Rgba8::BLACK),
            layers: vec![layer.clone()],
            transitions: Vec::new(),
        };
        (plan, layer)
    }

    #[test]
    fn on_canvas_size_is_in_render_pixels() {
        let (p, l) = plan(
            (1920, 1080),
            (960, 540),
            Affine2::rect(656.25, 0.0, 607.5, 1080.0),
        );
        assert_eq!(
            on_canvas_size(
                l.transform,
                l.crop,
                zoom_of(&l),
                render_scale(p.render_size, p.canvas)
            ),
            (304, 540)
        );
        let (p, l) = plan(
            (1920, 1080),
            (1920, 1080),
            Affine2::rect(0.0, 0.0, 1920.0, 1080.0),
        );
        assert_eq!(
            on_canvas_size(
                l.transform,
                l.crop,
                zoom_of(&l),
                render_scale(p.render_size, p.canvas)
            ),
            (1920, 1080)
        );
        // A quarter turn swaps nothing: the u edge is still the source's width.
        let rotated = Affine2 {
            rows: [[0.0, -100.0, 200.0], [50.0, 0.0, 0.0]],
        };
        let (p, l) = plan((400, 400), (400, 400), rotated);
        assert_eq!(
            on_canvas_size(
                l.transform,
                l.crop,
                zoom_of(&l),
                render_scale(p.render_size, p.canvas)
            ),
            (50, 100)
        );
        // Mirrored: the same size. Cropped to the middle half: the whole source is converted at
        // twice the on-canvas width.
        let mirrored = Affine2 {
            rows: [[-100.0, 0.0, 100.0], [0.0, 50.0, 0.0]],
        };
        assert_eq!(
            on_canvas_size(mirrored, CropInsets::default(), 1.0, (1.0, 1.0)),
            (100, 50)
        );
        let crop = CropInsets {
            left: 0.25,
            right: 0.25,
            ..CropInsets::default()
        };
        assert_eq!(on_canvas_size(mirrored, crop, 1.0, (1.0, 1.0)), (200, 50));
    }

    #[test]
    fn blur_textures_are_a_quarter_and_the_kernel_scales_with_them() {
        assert_eq!(blur_size((1920, 1080)), (480, 270));
        assert_eq!(blur_size((962, 541)), (241, 136));
        assert_eq!(blur_size((2, 2)), (1, 1));
        assert_eq!(blur_kernel(0.0, (480, 270)), (0.0, 0.0));
        let (sigma, radius) = blur_kernel(1.0, (480, 270));
        assert!((sigma - 16.2).abs() < 1e-4, "{sigma}");
        assert_eq!(radius, 49.0);
        // Half the render size: half the sigma in blur texels, the same look on the canvas.
        let (half, _) = blur_kernel(1.0, (240, 135));
        assert!((half * 2.0 - sigma).abs() < 1e-4);
        assert_eq!(blur_kernel(1.0, (3840, 2160)).1, MAX_BLUR_RADIUS);
    }

    /// Provides nothing: the plans of these tests show colours only.
    struct NoFrames;

    impl FrameProvider for NoFrames {
        fn begin_frame(&mut self) {}

        fn video(
            &mut self,
            _: MediaId,
            _: app_core::Time,
            _: crate::render::Pace,
            _: crate::render::FetchPolicy,
        ) -> FrameLookup {
            FrameLookup::Missing
        }

        fn image(&mut self, _: MediaId, _: crate::render::FetchPolicy) -> FrameLookup {
            FrameLookup::Missing
        }
    }

    #[test]
    fn an_unchanged_compound_is_not_drawn_again_and_none_costs_nothing() {
        let gpu = GpuContext::for_tests().expect("the test GPU");
        let size = (64, 36);
        let full = Affine2::rect(0.0, 0.0, 64.0, 36.0);
        let (flat, _) = plan(size, size, full);
        let (_canvas, view) = create_canvas(&gpu.device, size);
        let mut compositor = Compositor::new(&gpu);
        let draw = |compositor: &mut Compositor, plan: &RenderPlan| {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            let outcome = compositor.render(&gpu, &mut encoder, plan, &mut NoFrames, &view);
            gpu.queue.submit([encoder.finish()]);
            compositor.submitted(&gpu);
            outcome.drawn
        };
        assert!(draw(&mut compositor, &flat));
        assert!(compositor.child.is_none() && compositor.nested.is_empty());

        let mut outer = flat.clone();
        outer.layers[0].content = LayerContent::Compound(Box::new(flat.clone()));
        assert!(draw(&mut compositor, &outer));
        assert_eq!(compositor.nested_draws, 1);
        assert!(!draw(&mut compositor, &outer), "the same frame");
        outer.layers[0].opacity = 0.5;
        assert!(draw(&mut compositor, &outer));
        assert_eq!(compositor.nested_draws, 1, "only the outer clip changed");
        if let LayerContent::Compound(nested) = &mut outer.layers[0].content {
            nested.layers[0].opacity = 0.5;
        }
        assert!(draw(&mut compositor, &outer));
        assert_eq!(compositor.nested_draws, 2);

        // Not shown for a while: everything made for it goes.
        for step in 0..=NESTED_AGE {
            let mut changed = flat.clone();
            changed.layers[0].opacity = step as f32 / 100.0;
            draw(&mut compositor, &changed);
        }
        assert!(compositor.child.is_none() && compositor.nested.is_empty());
    }

    #[test]
    fn colours_are_premultiplied() {
        assert_eq!(premultiplied([255, 0, 51], 255), [1.0, 0.0, 0.2, 1.0]);
        let [r, g, b, a] = premultiplied([255, 255, 255], 0);
        assert_eq!([r, g, b, a], [0.0; 4]);
        let half = premultiplied([255, 0, 0], 51);
        assert!((half[0] - 0.2).abs() < 1e-6 && (half[3] - 0.2).abs() < 1e-6);
    }

    #[test]
    fn a_smaller_budget_frees_textures_at_once() {
        let gpu = crate::render::GpuContext::for_tests()
            .expect("the test GPU (WARP on Windows, Metal on macOS)");
        let mut compositor = Compositor::new(&gpu);
        let bytes = 4 * 4 * TEXEL_BYTES;
        for n in 1..=4 {
            compositor.count = n;
            let key = CacheKey {
                frame: FrameId {
                    media: MediaId::new(),
                    source: 1,
                    pts: None,
                },
                size: (4, 4),
                base: None,
                patches: 0,
                params: crate::render::ConvertParams {
                    matrix: None,
                    range: crate::color::ColorRange::Full,
                    transfer: crate::render::TransferPath::Sdr,
                    rotation: app_core::media::Rotation::None,
                    alpha: crate::render::AlphaMode::Opaque,
                    display_size: (4, 4),
                },
            };
            let texture = compositor.cache.texture(&gpu.device, (4, 4));
            compositor.cache.insert(key, texture, n);
        }
        let mut child = compositor.make_child(&gpu);
        assert_eq!(child.config.budget, CacheBudget::PREVIEW.child());
        child.cache.bytes = 7;
        compositor.child = Some(Box::new(child));
        assert_eq!(compositor.source_bytes(), 4 * bytes + 7);
        compositor.child.as_mut().expect("a child").cache.bytes = 0;

        let budget = CacheBudget {
            max_bytes: 2 * bytes,
            max_raster_bytes: 5,
            max_per_media: None,
        };
        compositor.set_budget(budget);
        assert_eq!(compositor.source_bytes(), 2 * bytes);
        assert!(compositor.cache.spare.is_empty(), "freed, not kept");
        assert_eq!(compositor.rasters.max_bytes, 5);
        let child = compositor.child.as_ref().expect("a child");
        assert_eq!(child.config.budget, budget.child());
        // What the last composite drew stays, whatever the budget.
        compositor.set_budget(CacheBudget {
            max_bytes: 0,
            ..budget
        });
        assert_eq!(compositor.source_bytes(), bytes);
    }

    #[test]
    fn the_cache_evicts_least_recently_used_entries_outside_the_current_composite() {
        let budget = CacheBudget {
            max_bytes: 3 * 4 * 4 * TEXEL_BYTES,
            max_per_media: Some(2),
            max_raster_bytes: RASTER_CACHE_BYTES,
        };
        let mut cache = SourceCache::new(budget);
        let gpu = crate::render::GpuContext::for_tests()
            .expect("the test GPU (WARP on Windows, Metal on macOS)");
        let media = MediaId::new();
        let other = MediaId::new();
        let key = |media, pts| CacheKey {
            frame: FrameId {
                media,
                source: 1,
                pts: Some(app_core::Time(pts)),
            },
            size: (4, 4),
            base: None,
            patches: 0,
            params: crate::render::ConvertParams {
                matrix: None,
                range: crate::color::ColorRange::Full,
                transfer: crate::render::TransferPath::Sdr,
                rotation: app_core::media::Rotation::None,
                alpha: crate::render::AlphaMode::Opaque,
                display_size: (4, 4),
            },
        };
        for (now, pts) in [(1, 0), (2, 1), (3, 2)] {
            let texture = cache.texture(&gpu.device, (4, 4));
            cache.insert(key(media, pts), texture, now);
            cache.evict(now);
        }
        // Two per media: the oldest frame of `media` went, its texture is spare.
        assert!(!cache.entries.contains_key(&key(media, 0)));
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.spare.len(), 1);
        let texture = cache.texture(&gpu.device, (4, 4));
        assert!(cache.spare.is_empty(), "the spare texture is reused");
        cache.insert(key(other, 0), texture, 4);
        cache.evict(4);
        assert_eq!(cache.entries.len(), 3);
        // Over the byte budget: the least recently used entry goes, never one of composite 5.
        let texture = cache.texture(&gpu.device, (4, 4));
        cache.insert(key(other, 1), texture, 5);
        cache.touch(&key(media, 1), 5);
        cache.evict(5);
        assert_eq!(cache.entries.len(), 3);
        assert!(!cache.entries.contains_key(&key(media, 2)));
        assert!(cache.entries.contains_key(&key(media, 1)));
        assert_eq!(cache.bytes, 3 * 4 * 4 * TEXEL_BYTES);
    }
}
