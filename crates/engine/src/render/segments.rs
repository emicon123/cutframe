//! What the render cache holds (design `performance.md` §4.4): which stretches of a timeline are
//! too heavy to composite live, and a content hash for each piece of them. Pure: no GPU, no files.
//!
//! - **Cost.** [`frame_cost`] adds fixed weights over a frame's [`RenderPlan`]. No measured time
//!   goes in, so the same project gives the same segments on every run.
//! - **Segments.** Each maximal run of heavy frames, cut every [`SEGMENT_SECONDS`] from its start.
//!   Runs shorter than half a second are left alone.
//! - **Hash.** BLAKE3 over everything the picture depends on: the plan of every frame (plain data
//!   with keyframes, speed curves, compounds, transitions and effects already evaluated), without
//!   its position on the timeline, plus the contents the plan only names: media, LUTs, effect
//!   packages and fonts. A visible change misses; undo, redo and moving a whole run hit again.
//!   Mattes are named by their content, so the plan is enough; a frame whose mattes are not all there
//!   is not rendered ahead.
//!
//! The analysis measures text with [`NoText`], which needs no font system: the real size of a title
//! follows from its content, style, canvas and fonts, and all of those are in the hash.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use app_core::effects::EffectCatalog;
use app_core::props::BlendMode;
use app_core::{FrameMix, FrameWork, LutId, MediaAsset, MediaId, Project, Time};

use super::fx::LutStore;
use super::plan::{
    BackgroundPlan, EffectPass, LayerContent, LayerPlan, NoText, RenderPlan, build_plan_with,
};
use crate::export::plan::segment_size;
use crate::media::derived::DerivedFile;
use crate::media::mattes::MatteStore;
use crate::media::readers::lower_thread_priority;
use crate::text::FontLibrary;

/// Part of every hash. Raise it when the same plan is drawn or encoded differently.
const CACHE_VERSION: u32 = 1;
/// The longest segment: short enough that an edit re-renders little.
pub const SEGMENT_SECONDS: i64 = 5;
/// Shorter runs of heavy frames are not worth a file.
const MIN_SECONDS: f64 = 0.5;

/// Weights of [`frame_cost`]: one point is roughly 0.1-0.45 ms of GPU time at 1280x720 on an Iris
/// Xe (`render::timing::cost_of_the_parts_of_a_frame`).
mod weight {
    pub const VIDEO: u32 = 2;
    /// Video above 1080p that is read without a proxy.
    pub const LARGE_VIDEO: u32 = 4;
    /// Image, colour, text, shape.
    pub const STILL: u32 = 1;
    /// Each pass of an effect package.
    pub const PASS: u32 = 1;
    /// An adjustment layer, plus its passes.
    pub const ADJUSTMENT: u32 = 2;
    pub const BLEND: u32 = 2;
    /// Frame effects (`retime-image-processing.md` §7): averaging or mixing frames.
    pub const FRAME_MIX: u32 = 1;
    /// Finding the motion between two frames.
    pub const MOTION: u32 = 8;
    /// Drawing what depends on it: frames in between, motion blur.
    pub const MOTION_PASS: u32 = 2;
    pub const DENOISE: u32 = 6;
    pub const BLURRED_BACKGROUND: u32 = 3;
    pub const TRANSITION: u32 = 3;
    /// Reading and uploading the matte of a layer, or the points of its faces.
    pub const MATTE: u32 = 1;
    /// A compound, plus the cost of its own plan.
    pub const COMPOUND: u32 = 1;
}

/// A stretch of the timeline worth rendering ahead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// 32 hex characters: the content (module docs), and the file name in the store.
    pub hash: String,
    /// First project frame.
    pub first_frame: i64,
    pub frames: u32,
    /// The media it shows, sorted, so the caller can leave out segments of missing files.
    pub media: Vec<MediaId>,
}

impl Segment {
    pub fn end_frame(&self) -> i64 {
        self.first_frame + i64::from(self.frames)
    }

    pub fn contains(&self, frame: i64) -> bool {
        (self.first_frame..self.end_frame()).contains(&frame)
    }

    /// Frames between `frame` and this segment, 0 inside it.
    pub fn distance(&self, frame: i64) -> i64 {
        (self.first_frame - frame)
            .max(frame - self.end_frame() + 1)
            .max(0)
    }
}

/// What a plan names but does not contain.
#[derive(Debug, Clone, Copy)]
pub struct SegmentContext<'a> {
    pub catalog: &'a EffectCatalog,
    pub luts: &'a LutStore,
    pub fonts: &'a FontLibrary,
    pub mattes: &'a MatteStore,
    /// Video above 1080p that the preview reads without a proxy ([`large_media`]).
    pub large_media: &'a HashSet<MediaId>,
    /// Another version may draw differently.
    pub app_version: &'a str,
}

/// The video of `project` above 1080p without a file in `proxies` (by content hash).
pub fn large_media(project: &Project, proxies: &HashMap<String, DerivedFile>) -> HashSet<MediaId> {
    let large = |asset: &&MediaAsset| {
        let video = asset.info.video.as_ref();
        video.is_some_and(|v| u64::from(v.width) * u64::from(v.height) > 1920 * 1088)
            && !proxies.contains_key(&asset.fingerprint.hash)
    };
    project.media.iter().filter(large).map(|a| a.id).collect()
}

fn frame_work_cost(work: &FrameWork) -> u32 {
    let mix = match work.mix {
        FrameMix::Hold => 0,
        FrameMix::Blend | FrameMix::Average { .. } => weight::FRAME_MIX,
        FrameMix::Flow => weight::MOTION_PASS,
    };
    let blurred = work.exposure > Time::ZERO;
    let clean = work.denoise > 0.0;
    let motion = work.mix == FrameMix::Flow || blurred || clean;
    mix + u32::from(motion) * weight::MOTION
        + u32::from(blurred) * weight::MOTION_PASS
        + u32::from(clean) * weight::DENOISE
}

/// How expensive the frame is to composite, in the units of the adapter's heavy threshold
/// (`budget::Budgets::heavy_threshold`).
pub fn frame_cost(
    plan: &RenderPlan,
    catalog: &EffectCatalog,
    large_media: &HashSet<MediaId>,
) -> u32 {
    let passes = |effects: &[EffectPass]| -> u32 {
        let count = |pass: &EffectPass| {
            let package = catalog.get(&pass.effect.id);
            package.map_or(1, |manifest| manifest.passes.len().max(1)) as u32
        };
        effects.iter().map(count).sum::<u32>() * weight::PASS
    };
    let layer = |layer: &LayerPlan| {
        let content = match &layer.content {
            LayerContent::Video {
                media,
                frames,
                patches,
                upscale,
                ..
            } => {
                let cost = |media| {
                    if large_media.contains(media) {
                        weight::LARGE_VIDEO
                    } else {
                        weight::VIDEO
                    }
                };
                let video = cost(media) + upscale.as_ref().map_or(0, |u| cost(&u.media));
                video + frame_work_cost(frames) + patches.len() as u32 * weight::VIDEO
            }
            LayerContent::Image { .. }
            | LayerContent::Color(_)
            | LayerContent::Placeholder(_)
            | LayerContent::Text(_)
            | LayerContent::Shape(_) => weight::STILL,
            LayerContent::Adjustment => weight::ADJUSTMENT,
            LayerContent::Compound(inside) => {
                weight::COMPOUND + frame_cost(inside, catalog, large_media)
            }
        };
        let blend = if layer.blend == BlendMode::Normal {
            0
        } else {
            weight::BLEND
        };
        let mattes = u32::from(layer.matte.is_some()) + u32::from(layer.faces.is_some());
        let matte = mattes * weight::MATTE;
        content + blend + matte + passes(&layer.effects)
    };
    let background = match &plan.background {
        BackgroundPlan::Color(_) => 0,
        BackgroundPlan::Blur { .. } => weight::BLURRED_BACKGROUND,
        BackgroundPlan::Image { .. } => weight::STILL,
    };
    background
        + plan.layers.iter().map(layer).sum::<u32>()
        + plan.transitions.len() as u32 * weight::TRANSITION
}

/// The segments of `project`'s timeline where [`frame_cost`] reaches `threshold`, in time order;
/// `None` when `cancelled` said so. Blocking: the work is spread over a few threads of
/// below-normal priority.
pub fn segments(
    project: &Project,
    ctx: &SegmentContext<'_>,
    threshold: u32,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Option<Vec<Segment>> {
    let heavy = heavy_frames(project, ctx, threshold, cancelled)?;
    let rate = project.settings.frame_rate;
    let longest = Time::from_seconds(SEGMENT_SECONDS).to_frames(rate).max(1) as usize;
    let shortest = (MIN_SECONDS * rate.as_f64()).ceil() as usize;

    let mut found = Vec::new();
    let mut first = 0;
    for run in heavy.chunk_by(|a, b| a.is_some() == b.is_some()) {
        if run[0].is_some() && run.len() >= shortest {
            for (n, piece) in run.chunks(longest).enumerate() {
                let start = (first + n * longest) as i64;
                found.push(segment(project, ctx, start, piece));
            }
        }
        first += run.len();
    }
    Some(found)
}

/// A frame over the threshold.
struct Heavy {
    digest: blake3::Hash,
    media: Vec<MediaId>,
}

fn segment(
    project: &Project,
    ctx: &SegmentContext<'_>,
    first_frame: i64,
    frames: &[Option<Heavy>],
) -> Segment {
    let rate = project.settings.frame_rate;
    let size = segment_size((project.settings.width, project.settings.height));
    let mut hasher = blake3::Hasher::new();
    hash_text(
        &mut hasher,
        &format!("{CACHE_VERSION} {} {rate:?} {size:?}", ctx.app_version),
    );
    let mut media = Vec::new();
    for frame in frames.iter().flatten() {
        hasher.update(frame.digest.as_bytes());
        media.extend_from_slice(&frame.media);
    }
    media.sort_unstable();
    media.dedup();
    Segment {
        hash: hasher.finalize().to_hex()[..32].to_owned(),
        first_frame,
        frames: frames.len() as u32,
        media,
    }
}

/// Length-prefixed, so neighbouring texts cannot be confused.
fn hash_text(hasher: &mut blake3::Hasher, text: &str) {
    hasher.update(&(text.len() as u64).to_le_bytes());
    hasher.update(text.as_bytes());
}

/// Frames one thread takes at a time.
const CHUNK: usize = 1_024;

/// Every frame of the timeline: `Some` when it is heavy.
fn heavy_frames(
    project: &Project,
    ctx: &SegmentContext<'_>,
    threshold: u32,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Option<Vec<Option<Heavy>>> {
    let frame = project.settings.frame_rate.frame_duration().flicks();
    let count = (project.duration().flicks().max(0) as u64).div_ceil(frame as u64) as usize;
    let chunks = count.div_ceil(CHUNK);
    let digests = Digests::new(project, ctx);
    let next = AtomicUsize::new(0);
    let worker = || {
        let mut done = Vec::new();
        let mut text = String::new();
        loop {
            let chunk = next.fetch_add(1, Ordering::Relaxed);
            if chunk >= chunks {
                return Some(done);
            }
            let range = chunk * CHUNK..((chunk + 1) * CHUNK).min(count);
            let mut frames = Vec::with_capacity(range.len());
            for n in range {
                if n.is_multiple_of(64) && cancelled() {
                    return None;
                }
                frames.push(heavy_frame(
                    project, ctx, &digests, threshold, n as i64, &mut text,
                ));
            }
            done.push((chunk, frames));
        }
    };
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2);
    let threads = threads.clamp(1, 4).min(chunks.max(1));
    let mut done = std::thread::scope(|s| {
        let spawned: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    lower_thread_priority();
                    worker()
                })
            })
            .collect();
        let mut all = Vec::with_capacity(chunks);
        for thread in spawned {
            // A panic in a worker is a bug: let it surface in the job.
            let part = match thread.join() {
                Ok(part) => part,
                Err(panic) => std::panic::resume_unwind(panic),
            };
            all.extend(part?);
        }
        Some(all)
    })?;
    done.sort_unstable_by_key(|(chunk, _)| *chunk);
    Some(done.into_iter().flat_map(|(_, frames)| frames).collect())
}

fn heavy_frame(
    project: &Project,
    ctx: &SegmentContext<'_>,
    digests: &Digests<'_>,
    threshold: u32,
    n: i64,
    text: &mut String,
) -> Option<Heavy> {
    let rate = project.settings.frame_rate;
    let size = segment_size((project.settings.width, project.settings.height));
    let time = Time::from_frames(n, rate);
    let mut plan = build_plan_with(project, time, size, &mut NoText, ctx.catalog);
    if frame_cost(&plan, ctx.catalog, ctx.large_media) < threshold {
        return None;
    }
    let mut named = Named::default();
    // A file that is not in the project cannot be rendered from the original, and a frame without its
    // matte does not look as it will.
    if !named.collect(&plan, ctx.mattes) {
        return None;
    }
    // The place on the timeline is not content: a moved run keeps its hashes.
    plan.frame = 0;
    plan.time = Time::ZERO;
    text.clear();
    let _ = write!(text, "{plan:?}");
    let mut hasher = blake3::Hasher::new();
    hash_text(&mut hasher, text);
    named.media.sort_unstable();
    named.media.dedup();
    for media in &named.media {
        if let Some(digest) = digests.media.get(media) {
            hasher.update(digest.as_bytes());
        }
    }
    for lut in &named.luts {
        hasher.update(digests.lut(*lut).as_bytes());
    }
    if named.packages {
        hasher.update(digests.catalog().as_bytes());
    }
    if named.text {
        hasher.update(digests.fonts().as_bytes());
    }
    Some(Heavy {
        digest: hasher.finalize(),
        media: named.media,
    })
}

/// What one plan names, compounds included.
#[derive(Default)]
struct Named {
    media: Vec<MediaId>,
    luts: Vec<LutId>,
    packages: bool,
    text: bool,
}

impl Named {
    /// `false` when the plan shows a placeholder or lacks a matte.
    fn collect(&mut self, plan: &RenderPlan, mattes: &MatteStore) -> bool {
        let mut complete = true;
        if let BackgroundPlan::Image { content, .. } = &plan.background {
            complete &= self.content(content, mattes);
        }
        for layer in &plan.layers {
            complete &= self.content(&layer.content, mattes);
            let mut reads = layer.matte.iter().chain(&layer.faces);
            complete &= reads.all(|m| mattes.has(m));
            self.packages |= !layer.effects.is_empty();
            self.luts
                .extend(layer.effects.iter().filter_map(|pass| pass.lut));
        }
        self.packages |= !plan.transitions.is_empty();
        complete
    }

    fn content(&mut self, content: &LayerContent, mattes: &MatteStore) -> bool {
        match content {
            LayerContent::Video {
                media,
                patches,
                upscale,
                ..
            } => {
                self.media.push(*media);
                self.media.extend(patches.iter().map(|p| p.media));
                self.media.extend(upscale.iter().map(|u| u.media));
            }
            LayerContent::Image { media, .. } => self.media.push(*media),
            LayerContent::Text(_) => self.text = true,
            LayerContent::Compound(inside) => return self.collect(inside, mattes),
            LayerContent::Placeholder(_) => return false,
            LayerContent::Color(_) | LayerContent::Shape(_) | LayerContent::Adjustment => {}
        }
        true
    }
}

/// Hashes of the contents plans name, made once per analysis and shared by its threads.
struct Digests<'a> {
    ctx: &'a SegmentContext<'a>,
    media: HashMap<MediaId, blake3::Hash>,
    luts: HashMap<LutId, blake3::Hash>,
    catalog: OnceLock<blake3::Hash>,
    fonts: OnceLock<blake3::Hash>,
}

impl<'a> Digests<'a> {
    fn new(project: &Project, ctx: &'a SegmentContext<'a>) -> Self {
        let media = |asset: &MediaAsset| {
            let print = &asset.fingerprint;
            // The path and the file date are not content.
            let text = format!("{} {} {:?}", print.size, print.hash, asset.info);
            (asset.id, blake3::hash(text.as_bytes()))
        };
        let lut = |id: LutId| {
            let lut = ctx.luts.get(id)?;
            let mut hasher = blake3::Hasher::new();
            hasher.update(&lut.size.to_le_bytes());
            hasher.update(bytemuck::cast_slice(&lut.data));
            Some((id, hasher.finalize()))
        };
        Self {
            ctx,
            media: project.media.iter().map(media).collect(),
            luts: project
                .luts
                .iter()
                .filter_map(|item| lut(item.id))
                .collect(),
            catalog: OnceLock::new(),
            fonts: OnceLock::new(),
        }
    }

    /// A LUT that is not loaded is drawn as none.
    fn lut(&self, id: LutId) -> blake3::Hash {
        let missing = || blake3::hash(b"no LUT");
        self.luts.get(&id).copied().unwrap_or_else(missing)
    }

    fn catalog(&self) -> blake3::Hash {
        *self.catalog.get_or_init(|| {
            let mut hasher = blake3::Hasher::new();
            for package in self.ctx.catalog.packages() {
                hash_text(&mut hasher, &format!("{:?}", package.manifest));
                hash_text(&mut hasher, package.shader().unwrap_or_default());
            }
            hasher.finalize()
        })
    }

    /// Families, faces and files: a font that is installed, removed or replaced can change any
    /// title, also through the fallback for characters its own font lacks.
    fn fonts(&self) -> blake3::Hash {
        *self.fonts.get_or_init(|| font_digest(self.ctx.fonts))
    }
}

fn font_digest(fonts: &FontLibrary) -> blake3::Hash {
    use cosmic_text::fontdb::Source;
    let mut faces: Vec<String> = fonts
        .db
        .faces()
        .map(|face| {
            let (path, content) = match &face.source {
                Source::Binary(data) => (None, (*data).as_ref().as_ref().len() as u64),
                Source::File(path) => (Some(path), 0),
                Source::SharedFile(path, data) => {
                    (Some(path), (*data).as_ref().as_ref().len() as u64)
                }
            };
            let file = path.and_then(|path| std::fs::metadata(path).ok());
            format!(
                "{:?} {} {:?} {:?} {:?} {} {content} {:?}",
                face.families,
                face.post_script_name,
                face.style,
                face.weight,
                face.stretch,
                face.index,
                file.map(|meta| (meta.len(), meta.modified().ok())),
            )
        })
        .collect();
    faces.sort_unstable();
    let mut hasher = blake3::Hasher::new();
    for family in &fonts.families {
        hash_text(&mut hasher, &family.family);
    }
    for face in &faces {
        hash_text(&mut hasher, face);
    }
    hasher.finalize()
}

#[cfg(test)]
mod tests;
