//! The pure half of the render graph (design `docs/design/render-graph.md` §4.1, §4.2): a
//! [`RenderPlan`] says what one project frame contains, built from a snapshot by [`build_plan`]
//! without a GPU or FFmpeg. The compositor executes it; preview, export, `--smoke-test` and the
//! golden tests share it, and it is compared with the previous plan (`PartialEq`) to skip
//! redundant work.
//!
//! **Placement of a layer** (task 0350, timeline-editing.md §3.6 and §7: crop, fit, transform),
//! with every animatable property evaluated at the clip-local time of the frame start by
//! `VisualProps::values_at` (keyframe interpolation and easing, then clamped into range; design
//! `effects.md` §4.3), so preview and export animate identically:
//!
//! 1. **Crop.** The insets cut fractions of the display-oriented source; the visible part is
//!    `w x (1 - left - right)` by `h x (1 - top - bottom)`. Colour clips and placeholders ignore
//!    crop (they have no source).
//! 2. **Fit.** That visible part is sized into the canvas (`fit` contain, `fill` cover,
//!    `stretch`) and centred: this is the layer's base size `(bw, bh)`.
//! 3. **Transform** about the layer's centre, as `position + R · S · F · local`: in local
//!    coordinates (the centred base rectangle, `x` right, `y` down) flip `F` mirrors first, then
//!    the non-uniform scale `S` stretches along the layer's own axes, then `R` rotates clockwise
//!    by `rotation` degrees, then the centre moves to the canvas centre plus `position` (in
//!    canvas widths and heights, `y` down). Negative scale factors mirror like flip.
//! 4. **Opacity** multiplies the premultiplied layer in the layer pass.
//!
//! The result is [`LayerPlan::transform`] (the unit quad to canvas pixels) and
//! [`LayerPlan::crop`] (the source UV sub-rectangle the unit quad shows).
//!
//! **Canvas background** ([`BackgroundPlan`], §4.2 step 1): a colour, the main-track layer
//! blurred with fill, or an image drawn with fill.
//!
//! **Text layers** (task 0510, design `text.md` §5.1): text tracks draw like overlay video tracks.
//! The base rectangle of a title is its measured size ([`TextMeasure`]: text block, background
//! padding and effect margins, centred), `fit` and `crop` are ignored, then flip, scale, rotation,
//! position and opacity apply as for every layer.
//!
//! **Effects** (task 0540, design `effects.md` §5.1): a layer's enabled, available filter,
//! adjust and effect instances become [`EffectPass`]es in stack order ([`LayerPlan::effects`]),
//! run in source space before the layer is placed. An adjustment clip is a
//! [`LayerContent::Adjustment`] layer whose passes run over the canvas drawn so far. Instances
//! that are disabled, missing (unknown package, newer version, invalid values) or at intensity 0
//! are left out. [`PlanOptions::bypass_looks`] (the preview's before/after split) leaves out
//! every clip instance, every adjustment layer and the patches of removed objects.
//!
//! **Mattes** (task 0930, design `local-cutout.md` §6): when a pass of a clip reads its matte
//! (`EffectManifest::matte`), the layer says which one ([`LayerPlan::matte`]). A plan never asks whether
//! the matte exists; the compositor does. Where a clip can have none (text, colour, shapes, compounds,
//! looping stickers, adjustment clips) such a pass is left out.
//!
//! **Transitions** (task 0550, design `effects.md` §4.5, §5.1): on a video track whose frame lies
//! in a transition window ([`app_core::transition::active_transition`]) both clips are drawn, the
//! left clip as side A, the next clip as side B, each with its own effects and placement, as
//! consecutive layers plus a [`TransitionPlan`]. Outside its own range a side shows its handle:
//! the source is sampled by [`Clip::handle_sample_time`] (clamped to the media, so where the media
//! runs out the edge frame is held for the rest of the window), its properties and effect
//! parameters are evaluated at [`Clip::handle_local_time`] (keyframes hold their edge values) and
//! its in / out / combo animations do not run. A transition whose package is unknown, of another
//! kind, of a newer version or with values that no longer fit is a plain cut (the clip under the
//! frame alone), and so is one whose side draws nothing (media without a picture).
//!
//! **Compounds** (task 0640, design `compound-group-speed-curves.md` §4.6): a compound clip is a
//! layer with a plan of its own ([`LayerContent::Compound`]) for the timeline inside it, built by
//! the same code with the same canvas and render size over a transparent background. Its time is
//! [`Clip::nested_frame_time`], which is not snapped to the frame grid, so at 1x every nested
//! layer samples exactly the time it had before combining. Nested video layers move at the pace
//! of the compound times their own ([`Pace::within`]).

use std::ops::Range;
use std::sync::Arc;

use app_core::captions::{CaptionWord, active_word};
use app_core::effects::{EffectCatalog, EffectInstanceId, EffectKind, EffectRef, RevealValue};
use app_core::media::MediaKind;
use app_core::motion::StabilizeMap;
use app_core::placement::{
    SourcePlacement, media_length, place, place_box, place_source, stabilize_map_of,
    video_sampling, visible_size, visual_values,
};
use app_core::props::{BlendMode, CropInsets, Flip, Vec2, VisualProps};
use app_core::text::{TextSpan, reveal_units};
use app_core::transition::{ActiveTransition, active_transition};
use app_core::upscale::{UPSCALE, Upscale};
use app_core::{
    CanvasBackground, Clip, ClipId, ClipSource, FitMode, FrameWork, LutId, MediaId, ObjectRemoval,
    Project, Rgba8, TextFill, TextGradient, TextStyle, TilePath, Time, TimelineRef, Track,
    TrackKind,
};

use super::convert::ConvertParams;
use super::frames::{Pace, PlaceholderKind};
use crate::media::mattes::{HISTORY_STEP, MatteKey, MatteSource};

/// Everything needed to draw one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderPlan {
    /// The project frame this plan draws: `t` quantised down to the project frame grid.
    pub frame: i64,
    /// Start of [`Self::frame`]: the time clips and properties are evaluated at.
    pub time: Time,
    /// Canvas size in project pixels (`ProjectSettings` width x height).
    pub canvas: (u32, u32),
    /// Size of the composited texture in pixels (§8), as passed to [`build_plan`].
    pub render_size: (u32, u32),
    /// What fills the canvas before the layers.
    pub background: BackgroundPlan,
    /// Bottom to top. Both sides of a transition are ordinary layers, side A right below side B
    /// ([`Self::transitions`]).
    pub layers: Vec<LayerPlan>,
    /// The transitions of this frame, bottom to top (module docs): design `effects.md` §5.1's
    /// `PlanItem::Transition`, with the sides kept in [`Self::layers`] so that fetching, effects,
    /// readers and hit-testing treat them like every other layer.
    pub transitions: Vec<TransitionPlan>,
}

/// A transition between two clips of one track at this frame (design `effects.md` §4.5, §5.2):
/// the compositor draws layer `from` (side A) and layer `to` (side B, always `from + 1`) each
/// into its own transparent canvas-sized texture, runs [`Self::pass`] with `src` = A and
/// `src_b` = B, and draws the premultiplied result over the canvas where side A would have been
/// drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct TransitionPlan {
    /// Index of side A (the clip the transition is stored on) in [`RenderPlan::layers`].
    pub from: usize,
    /// Index of side B (the next clip), `from + 1`.
    pub to: usize,
    /// The transition package at this frame: `progress` is the window progress, `time` the
    /// seconds and `frame` the project frames since the window start, `mix` 1.
    pub pass: EffectPass,
    /// The frame lies at or after the cut: a plain cut would show side B. Used when the pass
    /// cannot run (a shader that does not compile), for the blurred background and for
    /// hit-testing when neither side is selected.
    pub after_cut: bool,
}

impl TransitionPlan {
    /// The layer a plain cut shows at this frame.
    pub fn cut_layer(&self) -> usize {
        if self.after_cut { self.to } else { self.from }
    }
}

/// The canvas background of a plan.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "one background per plan; boxing would only add an allocation per frame"
)]
pub enum BackgroundPlan {
    /// Clear to this colour (taken as R'G'B', straight alpha).
    Color(Rgba8),
    /// The main-track layer's picture with fill, blurred (`CanvasBackground::Blur`). Black where
    /// no main-track clip is drawn (`main` is `None`) or its frame is missing.
    Blur {
        /// 0..=1; the compositor turns it into a Gaussian sigma relative to the render size
        /// (`compositor::blur_sigma`).
        amount: f32,
        main: Option<BlurSource>,
    },
    /// An image drawn with fill over black (`CanvasBackground::Image`). `content` is
    /// [`LayerContent::Image`], or an offline placeholder when the media is not in the project.
    Image {
        content: LayerContent,
        /// The image's fill rectangle in canvas pixels.
        transform: Affine2,
    },
}

/// What a blurred background shows: a layer of the plan, placed again with fill.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlurSource {
    /// Index of the main-track layer in [`RenderPlan::layers`] (its content and crop are used).
    pub layer: usize,
    /// The layer's cropped picture with `fill`, centred, flipped like the clip, in canvas pixels.
    /// Scale, rotation, position and opacity are not applied.
    pub transform: Affine2,
}

/// One clip drawn over the layers below it.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerPlan {
    pub clip: ClipId,
    pub content: LayerContent,
    /// Placement of the layer's unit quad in canvas pixels after crop, fit, flip, scale, rotation
    /// and position (module docs).
    pub transform: Affine2,
    /// Fractions of the upright source cut from each side: the unit quad shows the source UV
    /// rectangle `(left, top)..(1 - right, 1 - bottom)`. Zero for colour clips and placeholders.
    pub crop: CropInsets,
    /// How a stabilised video shows its source (F3.34, design `motion-analysis.md` §6): applied to
    /// the UV after the crop, so to the picture with its clip effects.
    pub stabilize: Option<StabilizeMap>,
    /// 0..=1, `VisualProps::opacity` at the plan's time. Applied to the premultiplied layer.
    pub opacity: f32,
    /// How the layer combines with what is below it (`VisualProps::blend`, design
    /// `compositing.md` §1). Always normal for adjustment layers.
    pub blend: BlendMode,
    /// The clip's effect stack at the plan's time, in order (module docs). For an adjustment
    /// layer, the passes over the canvas.
    pub effects: Vec<EffectPass>,
    /// The matte its effects read; `None` when none of them needs one.
    pub matte: Option<MattePlan>,
    /// The points of the faces its effects read; `None` when none of them needs them.
    pub faces: Option<MattePlan>,
}

/// Which matte the effects of a layer read (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MattePlan {
    pub key: MatteKey,
    /// Media time from one matte to the next, part of the names of the files.
    pub step: Time,
    /// Media time of the matte of this frame; 0 for a photo.
    pub time: Time,
    /// The picture lies between two source frames: two mattes are mixed as well. Face points are mixed
    /// for every picture between two of them ([`MatteSource::between`]).
    pub between: bool,
    /// These are the points of faces ([`app_core::faces`]), not opacities.
    pub faces: bool,
    /// Media times of the earlier mattes, newest first, [`HISTORY_STEP`] of timeline apart. Fewer than
    /// the effects ask for where the media starts; empty when none asks and where nothing moves.
    pub history: Vec<Time>,
}

/// One effect instance evaluated at a frame (design `effects.md` §5.1): plain data, so plans
/// still compare.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectPass {
    /// The installed package (its version, not the stored one: older instances were migrated).
    pub effect: EffectRef,
    /// The `Params` uniform bytes (`fx::pack_params`), every value at the frame, defaults filled
    /// in.
    pub params: Vec<u8>,
    /// The curve table `params` refers to (`fx::pack_curves`); empty without curves.
    pub curves: Vec<f32>,
    /// 0..=1; 1 for packages without `mix`.
    pub mix: f32,
    /// Clip-local seconds at the frame.
    pub time: f32,
    /// 0..=1 over the clip.
    pub progress: f32,
    /// Stable per instance (`fx::seed_of`).
    pub seed: u32,
    /// Project frames since the clip start.
    pub frame: u32,
    /// The LUT of an `adjust` instance (looked up in the compositor's LUT store).
    pub lut: Option<LutId>,
}

/// Choices of [`build_plan_options`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlanOptions {
    /// Leave out every clip instance and adjustment layer, and show removed objects: the "before" half of the preview's
    /// before/after split (task 0540 §G). Transforms, keyframes, animations stay.
    pub bypass_looks: bool,
}

impl LayerPlan {
    /// The visible (cropped) quad in canvas pixels: the images of the unit-quad corners (0, 0),
    /// (1, 0), (1, 1), (0, 1), i.e. the top left, top right, bottom right and bottom left of the
    /// upright source. Flip and rotation can put them anywhere. The layer pass draws exactly this
    /// quad (it maps the unit quad with [`Self::transform`]); the preview's hit-testing and
    /// handles use it too (`super::overlay`), so they cannot disagree.
    pub fn visible_quad(&self) -> [(f32, f32); 4] {
        [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|corner| self.transform.apply(corner))
    }

    /// The canvas point that scale and rotation keep fixed: the centre of the visible quad, which
    /// is the canvas centre plus the clip's position (module docs, step 3).
    pub fn pivot(&self) -> (f32, f32) {
        self.transform.apply((0.5, 0.5))
    }
}

/// What a layer draws.
#[derive(Debug, Clone, PartialEq)]
pub enum LayerContent {
    /// A video frame: the last decoded frame with `pts <= sample_time` (sample and hold). Also
    /// a freeze frame, at its fixed source time with [`Pace::Still`].
    Video {
        media: MediaId,
        /// Media time at the centre of the project frame (§4.1 "Time and sampling"), with the
        /// clip's speed and direction: [`Clip::frame_sample_time`]. With interpolated frames the
        /// time at its start ([`app_core::frame_sampling`]).
        sample_time: Time,
        /// How the source moves from frame to frame; steers the reader.
        pace: Pace,
        /// The frame effects: what is made of the source frames around `sample_time`.
        frames: FrameWork,
        convert: ConvertParams,
        /// The new pixels where objects were taken out, lowest first (F4.03, design
        /// `object-removal.md` §6). None with [`PlanOptions::bypass_looks`].
        patches: Vec<PatchPlan>,
        /// The larger picture drawn instead of the source's (F4.05, design `video-upscaling.md` §6).
        /// None with [`PlanOptions::bypass_looks`].
        upscale: Option<UpscalePlan>,
    },
    /// A still image.
    Image {
        media: MediaId,
        convert: ConvertParams,
    },
    /// A solid colour card (straight alpha) over the whole layer rectangle.
    Color(Rgba8),
    /// Media that cannot be drawn: offline or unreadable (§4.3, §10).
    Placeholder(PlaceholderKind),
    /// A title, rastered by the compositor's text engine (design `text.md` §5.2).
    Text(TextLayer),
    /// A vector shape, rastered by the compositor's raster cache (design `stickers-shapes.md`
    /// §5.4).
    Shape(app_core::ShapeStyle),
    /// An adjustment clip: draws nothing itself, its [`LayerPlan::effects`] run over the canvas
    /// composited so far (task 0540). Placed over the whole canvas; not hit-tested.
    Adjustment,
    /// A compound clip (design `compound-group-speed-curves.md` §4.6): the plan of the timeline
    /// inside it over a transparent canvas, drawn into a texture that is then a premultiplied
    /// source of canvas size.
    Compound(Box<RenderPlan>),
}

/// One object taken out of a video layer: the part of its source frames that comes from another file.
#[derive(Debug, Clone, PartialEq)]
pub struct PatchPlan {
    /// The project media with the new pixels ([`app_core::ObjectRemoval::patch`]).
    pub media: MediaId,
    /// The media time of the video at the patch's time 0, and where it ends.
    pub start: Time,
    pub end: Time,
    /// Size of the video's stored picture and of the tile, in pixels.
    pub picture: (u32, u32),
    pub tile: (u32, u32),
    pub path: Arc<TilePath>,
}

impl PatchPlan {
    fn of(removal: &ObjectRemoval) -> Self {
        Self {
            media: removal.patch,
            start: removal.start,
            end: removal.end,
            picture: removal.picture,
            tile: removal.tile,
            path: Arc::clone(&removal.path),
        }
    }

    pub fn covers(&self, source: Time) -> bool {
        source >= self.start && source < self.end
    }
}

/// The larger picture of a video layer: a file with one frame per source frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UpscalePlan {
    /// The project media with the picture ([`Upscale::enhanced`]).
    pub media: MediaId,
    /// The media time of the video at the file's time 0, and where it ends.
    pub start: Time,
    pub end: Time,
    /// How many times larger it is.
    pub scale: u32,
}

impl UpscalePlan {
    fn of(upscale: &Upscale) -> Self {
        Self {
            media: upscale.enhanced,
            start: upscale.start,
            end: upscale.end,
            scale: UPSCALE,
        }
    }

    pub fn covers(&self, source: Time) -> bool {
        source >= self.start && source < self.end
    }
}

/// What a text layer shows: the clip's content and style, plus fill overrides.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayer {
    /// As typed; the style's case is applied when it is laid out.
    pub content: String,
    pub style: TextStyle,
    /// Fill overrides on byte ranges of `content` (char boundaries, sorted, non-overlapping).
    /// [`build_plan`] puts the spoken word of a caption with the karaoke highlight here (design
    /// `captions.md` §5.3); otherwise empty.
    pub spans: Vec<FillSpan>,
    /// The clip's stored rich-text spans (F2.14, design `text-advanced.md` §5.1): weight, italic,
    /// underline and size change the layout, colour paints.
    pub rich: Vec<TextSpan>,
    /// The text reveal at this frame (F2.20): which chars or words are drawn, and how strongly.
    /// Paint only: the layout and the layer rectangle never change.
    pub reveal: Option<RevealValue>,
}

/// The glyphs of `range` (bytes of [`TextLayer::content`]) use `fill` instead of the style's
/// fill. Paint only: positions never change, so lines never reflow.
#[derive(Debug, Clone, PartialEq)]
pub struct FillSpan {
    pub range: Range<u32>,
    pub fill: TextFill,
    /// A rounded box behind the span's glyphs (the karaoke box), drawn after the text
    /// background.
    pub background: Option<Rgba8>,
}

/// Measures text layers for [`build_plan`] (ADR-0009 §7). The engine's
/// [`crate::text::TextEngine`] lays the text out with its fonts; tests pass [`NoText`] or
/// [`FixedMeasure`].
pub trait TextMeasure {
    /// Size in canvas pixels of the layer's rectangle: text block + background padding + effect
    /// margins, centred on the text. Deterministic for one font library.
    fn measure(&mut self, layer: &TextLayer, canvas: (u32, u32)) -> (f32, f32);
}

/// Measures every text layer as a 100 x 40 box: plans without fonts (tests, tools).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoText;

impl TextMeasure for NoText {
    fn measure(&mut self, _: &TextLayer, _: (u32, u32)) -> (f32, f32) {
        (100.0, 40.0)
    }
}

/// Measures every text layer as the given size (tests).
#[derive(Debug, Clone, Copy)]
pub struct FixedMeasure(pub f32, pub f32);

impl TextMeasure for FixedMeasure {
    fn measure(&mut self, _: &TextLayer, _: (u32, u32)) -> (f32, f32) {
        (self.0, self.1)
    }
}

pub use app_core::placement::Affine2;

/// Builds the plan of the project frame that contains `t` (render-graph.md §4.1, §4.2).
///
/// - `t` is quantised down to frame `n` of the project rate; clips and properties are evaluated
///   at the frame start `t_n`. A clip is active when `start <= t_n < end`.
/// - Layers, bottom to top: the main track, then the overlay video and text tracks from the
///   bottom of the overlay section to the top (timeline-editing.md §3.3, §7). Hidden tracks and
///   audio tracks draw nothing. Text layers are sized by `text` (module docs).
/// - Video layers sample the source at the centre of the project frame, mapped through the
///   clip's speed and direction ([`Clip::frame_sample_time`], `clip-speed-audio.md` §3.2);
///   freeze frames at their source time. Images have no time.
/// - Each layer is placed by crop, fit, flip, scale, rotation and position (module docs).
/// - A media id that is not in `project.media` gives an `Offline` placeholder placed like a
///   colour clip. Media without a video stream (audio-only media, which `Project::validate`
///   keeps off video tracks) draws nothing.
pub fn build_plan(
    project: &Project,
    t: Time,
    render_size: (u32, u32),
    text: &mut dyn TextMeasure,
) -> RenderPlan {
    build_plan_with(project, t, render_size, text, &EffectCatalog::default())
}

/// [`build_plan`] with the effect catalogue that resolves clip animations (design `effects.md`
/// §4.6). An empty catalogue draws clips as if they had no animation; the preview, export, the
/// golden tests and `--smoke-test` pass the session's catalogue.
pub fn build_plan_with(
    project: &Project,
    t: Time,
    render_size: (u32, u32),
    text: &mut dyn TextMeasure,
    catalog: &EffectCatalog,
) -> RenderPlan {
    build_plan_options(
        project,
        t,
        render_size,
        text,
        catalog,
        PlanOptions::default(),
    )
}

/// [`build_plan_with`] with [`PlanOptions`].
pub fn build_plan_options(
    project: &Project,
    t: Time,
    render_size: (u32, u32),
    text: &mut dyn TextMeasure,
    catalog: &EffectCatalog,
    options: PlanOptions,
) -> RenderPlan {
    let rate = project.settings.frame_rate;
    let frame = t.to_frames(rate);
    let time = Time::from_frames(frame, rate);
    let scene = Scene {
        project,
        rate,
        canvas: (project.settings.width, project.settings.height),
        render_size,
        catalog,
        options,
    };
    let root = scene.timeline(project.timeline(), time, Pace::NORMAL, text);
    RenderPlan {
        frame,
        time,
        canvas: scene.canvas,
        render_size,
        background: background(project, scene.canvas, root.main),
        layers: root.layers,
        transitions: root.transitions,
    }
}

/// What the layers of one plan are built from, at every depth of compounds.
#[derive(Clone, Copy)]
struct Scene<'a> {
    project: &'a Project,
    rate: app_core::FrameRate,
    canvas: (u32, u32),
    render_size: (u32, u32),
    catalog: &'a EffectCatalog,
    options: PlanOptions,
}

/// The layers of one timeline at one time.
struct Drawn {
    layers: Vec<LayerPlan>,
    transitions: Vec<TransitionPlan>,
    /// The main-track layer's index and shape, for a blurred background.
    main: Option<(usize, Shape)>,
}

/// One side of a transition: its layer and its shape (for a blurred background).
type Side = (LayerPlan, Shape);

impl Scene<'_> {
    /// The layers of `timeline` at `time`. `outer` is the pace of the compound it belongs to
    /// ([`Pace::NORMAL`] for the project's own timeline).
    fn timeline(
        &self,
        timeline: TimelineRef<'_>,
        time: Time,
        outer: Pace,
        text: &mut dyn TextMeasure,
    ) -> Drawn {
        let tracks = timeline.tracks;
        let main = timeline.main_index();
        // The main track and everything above it; without a main track (a broken project) all
        // tracks.
        let drawn = main.map_or(tracks.len(), |main| main + 1);
        let mut layers = Vec::with_capacity(drawn);
        let mut transitions = Vec::new();
        let mut main_layer = None;
        for (index, track) in tracks[..drawn].iter().enumerate().rev() {
            if track.kind == TrackKind::Audio || track.hidden {
                continue;
            }
            if let Some(active) = active_transition(track, time)
                && let Some((from, to, pass)) = self.transition_sides(&active, time, outer, text)
            {
                let after_cut = time >= active.left.end();
                let at = layers.len();
                let plan = TransitionPlan {
                    from: at,
                    to: at + 1,
                    pass,
                    after_cut,
                };
                if Some(index) == main {
                    let (_, shape) = if after_cut { &to } else { &from };
                    main_layer = Some((plan.cut_layer(), *shape));
                }
                layers.push(from.0);
                layers.push(to.0);
                transitions.push(plan);
                continue;
            }
            let Some(clip) = active_clip(track, time) else {
                continue;
            };
            if track.kind == TrackKind::Adjustment {
                if self.options.bypass_looks {
                    continue;
                }
                let mut effects = effect_passes(clip, time, self.rate, self.catalog);
                effects.retain(|pass| !self.reads_faces(pass));
                effects.retain(|pass| self.matte_history(pass).is_none());
                if !effects.is_empty() {
                    layers.push(LayerPlan {
                        clip: clip.id,
                        content: LayerContent::Adjustment,
                        transform: Affine2::rect(
                            0.0,
                            0.0,
                            self.canvas.0 as f32,
                            self.canvas.1 as f32,
                        ),
                        crop: CropInsets::default(),
                        stabilize: None,
                        opacity: 1.0,
                        blend: BlendMode::Normal,
                        effects,
                        matte: None,
                        faces: None,
                    });
                }
                continue;
            }
            let Some((layer, shape)) = self.clip_layer(clip, time, outer, text) else {
                continue;
            };
            if Some(index) == main {
                main_layer = Some((layers.len(), shape));
            }
            layers.push(layer);
        }
        Drawn {
            layers,
            transitions,
            main: main_layer,
        }
    }

    /// The layer of `clip` at `t` with its effect passes (none for placeholders, none with
    /// [`PlanOptions::bypass_looks`]). `t` may lie in the clip's transition handle.
    fn clip_layer(
        &self,
        clip: &Clip,
        t: Time,
        outer: Pace,
        text: &mut dyn TextMeasure,
    ) -> Option<Side> {
        let (mut layer, shape) = self.layer(clip, t, outer, text)?;
        if !self.options.bypass_looks && !matches!(layer.content, LayerContent::Placeholder(_)) {
            layer.effects = effect_passes(clip, t, self.rate, self.catalog);
            layer.matte = self.matte(clip, t, &layer);
            if layer.matte.is_none() {
                layer
                    .effects
                    .retain(|pass| self.matte_history(pass).is_none());
            }
            layer.faces = self.faces(clip, &layer);
            if layer.faces.is_none() {
                layer.effects.retain(|pass| !self.reads_faces(pass));
            }
        }
        Some((layer, shape))
    }

    /// How many earlier mattes `pass` reads; `None` when it reads no matte.
    fn matte_history(&self, pass: &EffectPass) -> Option<u32> {
        let matte = self.catalog.get(&pass.effect.id)?.matte?;
        Some(matte.history)
    }

    fn reads_faces(&self, pass: &EffectPass) -> bool {
        self.catalog.get(&pass.effect.id).is_some_and(|m| m.faces)
    }

    /// The points of faces the passes of `layer` read, as [`Self::matte`].
    fn faces(&self, clip: &Clip, layer: &LayerPlan) -> Option<MattePlan> {
        if !layer.effects.iter().any(|pass| self.reads_faces(pass)) {
            return None;
        }
        let source = MatteSource::faces(self.project, clip)?;
        let length = media_length(self.project.media_asset(clip.source.media()?)?, clip);
        source_plan(source, true, layer, length)
    }

    /// The matte the passes of `layer` read (module docs), with its frame and passes already set.
    /// What it asks for is always part of [`crate::media::mattes::needed`].
    fn matte(&self, clip: &Clip, t: Time, layer: &LayerPlan) -> Option<MattePlan> {
        let passes = layer.effects.iter();
        let history = passes.filter_map(|pass| self.matte_history(pass)).max()?;
        let source = MatteSource::of(self.project, clip)?;
        let length = media_length(self.project.media_asset(clip.source.media()?)?, clip);
        let now = source_plan(source, false, layer, length)?;
        if !matches!(layer.content, LayerContent::Video { .. }) {
            return Some(now);
        }
        let frame = self.rate.frame_duration();
        let mut earlier = Vec::new();
        let mut last = clip.handle_sample_time(t, frame, length)?;
        for n in 1..=i64::from(history) {
            let then = Time(t.flicks() - n * HISTORY_STEP.flicks());
            let then = clip.handle_sample_time(then, frame, length)?;
            // A freeze frame, or held where the media ends.
            if then == last {
                break;
            }
            earlier.push(then);
            last = then;
        }
        Some(MattePlan {
            history: earlier,
            ..now
        })
    }

    /// Both sides and the pass of `active` at `t` (module docs), or `None` for a plain cut: the
    /// package is not an installed, valid transition, or a side draws nothing.
    fn transition_sides(
        &self,
        active: &ActiveTransition<'_>,
        t: Time,
        outer: Pace,
        text: &mut dyn TextMeasure,
    ) -> Option<(Side, Side, EffectPass)> {
        let transition = active.transition;
        let manifest = self.catalog.get(&transition.effect.id)?;
        if manifest.kind != EffectKind::Transition
            || self
                .catalog
                .check(&transition.effect, &transition.params)
                .is_err()
        {
            return None;
        }
        let params = super::fx::pack_params(manifest, &transition.params);
        let curves = super::fx::pack_curves(manifest, &transition.params);
        if params.is_empty() {
            return None;
        }
        let from = self.clip_layer(active.left, t, outer, text)?;
        let to = self.clip_layer(active.right, t, outer, text)?;
        let since = t - active.start;
        let pass = EffectPass {
            effect: EffectRef {
                id: manifest.id.clone(),
                version: manifest.version,
            },
            params,
            curves,
            mix: 1.0,
            time: since.as_seconds_f64() as f32,
            progress: active.progress,
            seed: super::fx::seed_of(EffectInstanceId(active.left.id.0), active.right.id),
            frame: u32::try_from(since.to_frames(self.rate).max(0)).unwrap_or(u32::MAX),
            lut: None,
        };
        Some((from, to, pass))
    }

    /// The plan of the compound `clip` at `t` (module docs), over nothing; its video layers move
    /// at `outer` times the clip's own pace.
    fn compound(
        &self,
        clip: &Clip,
        timeline: TimelineRef<'_>,
        t: Time,
        outer: Pace,
        text: &mut dyn TextMeasure,
    ) -> Option<RenderPlan> {
        let time = clip.nested_frame_time(t, self.rate.frame_duration())?;
        let nested = self.timeline(timeline, time, Pace::of(clip, t).within(outer), text);
        Some(RenderPlan {
            frame: time.to_frames(self.rate),
            time,
            canvas: self.canvas,
            render_size: self.render_size,
            background: BackgroundPlan::Color(TRANSPARENT),
            layers: nested.layers,
            transitions: nested.transitions,
        })
    }

    fn layer(&self, clip: &Clip, t: Time, outer: Pace, text: &mut dyn TextMeasure) -> Option<Side> {
        let Self {
            project,
            canvas,
            catalog,
            ..
        } = *self;
        let frame_duration = self.rate.frame_duration();
        let mut sampling = None;
        let mut video = |media, asset, info| {
            let pace = Pace::of(clip, t).within(outer);
            let taken = video_sampling(asset, clip, t, frame_duration, pace.speed())?;
            sampling = Some(taken);
            Some(LayerContent::Video {
                media,
                sample_time: taken.time,
                pace,
                frames: taken.work,
                // An animated still arrives as packed RGBA (design `stickers-shapes.md` §5.3):
                // straight alpha, no colour matrix.
                convert: if asset.info.animated {
                    ConvertParams::for_image(info)
                } else {
                    ConvertParams::for_video(info)
                },
                patches: if self.options.bypass_looks || asset.info.animated {
                    Vec::new()
                } else {
                    project.removals_of(clip).map(PatchPlan::of).collect()
                },
                upscale: if self.options.bypass_looks || asset.info.animated {
                    None
                } else {
                    project.upscale_of(clip).map(UpscalePlan::of)
                },
            })
        };
        let (content, source_size) = match &clip.source {
            ClipSource::Adjustment {} => return None,
            // Canvas-sized, placed and cropped like media of that size.
            ClipSource::Compound { timeline, .. } => {
                let nested = self.compound(clip, timeline.view(), t, outer, text)?;
                (LayerContent::Compound(Box::new(nested)), Some(canvas))
            }
            ClipSource::Color { color } => (LayerContent::Color(*color), None),
            ClipSource::Text {
                content,
                style,
                words,
                spans,
            } => {
                // Animations (and so reveals) run inside the clip only, not in a transition handle.
                let reveal = (t >= clip.start && t < clip.end())
                    .then(|| {
                        clip.animations.reveal_at(
                            clip.duration,
                            clip.handle_local_time(t),
                            catalog,
                            |unit| reveal_units(content, unit).len(),
                        )
                    })
                    .flatten();
                let layer = TextLayer {
                    content: content.clone(),
                    style: style.clone(),
                    spans: karaoke_span(style, words, t - clip.start)
                        .into_iter()
                        .collect(),
                    rich: spans.clone(),
                    reveal,
                };
                let size = text.measure(&layer, canvas);
                return Some(text_layer(clip, t, layer, size, canvas, catalog));
            }
            ClipSource::Shape { style } => {
                let size = (
                    style.size.x * canvas.0 as f32,
                    style.size.y * canvas.0 as f32,
                );
                return Some(shape_layer(clip, t, *style, size, canvas, catalog));
            }
            // A freeze frame is a video layer held at its source time (`frame_sample_time`).
            ClipSource::Freeze { media, .. } => match project.media_asset(*media) {
                None => (LayerContent::Placeholder(PlaceholderKind::Offline), None),
                Some(asset) => {
                    let info = asset.info.video.as_ref()?;
                    (video(*media, asset, info)?, Some(info.display_size()))
                }
            },
            ClipSource::Media { media, .. } => match project.media_asset(*media) {
                None => (LayerContent::Placeholder(PlaceholderKind::Offline), None),
                Some(asset) => {
                    let info = asset.info.video.as_ref()?;
                    let content = match asset.kind {
                        MediaKind::Video => video(*media, asset, info)?,
                        MediaKind::Image => LayerContent::Image {
                            media: *media,
                            convert: ConvertParams::for_image(info),
                        },
                        MediaKind::Audio => return None,
                    };
                    (content, Some(info.display_size()))
                }
            },
        };
        let values = visual_values(clip, t, catalog);
        let defaults = VisualProps::default();
        let visual = clip.visual.as_ref().unwrap_or(&defaults);
        // Colour cards and placeholders have no source of their own: canvas-sized, never cropped.
        // Media and freeze layers are placed by `app_core::placement` (`source_placement`).
        let (size, values) = match source_size {
            Some(size) => (size, values),
            None => (
                canvas,
                app_core::VisualValues {
                    crop: CropInsets::default(),
                    ..values
                },
            ),
        };
        let visible = visible_size(size, values.crop);
        let SourcePlacement {
            transform, crop, ..
        } = place_source(clip, &values, size, canvas);
        let stabilize = sampling.and_then(|taken| stabilize_map_of(project, clip, taken));
        let plan = LayerPlan {
            clip: clip.id,
            content,
            transform,
            crop,
            stabilize,
            opacity: values.opacity,
            blend: visual.blend,
            effects: Vec::new(),
            matte: None,
            faces: None,
        };
        let shape = Shape {
            visible,
            flip: visual.flip,
        };
        Some((plan, shape))
    }
}

/// What `layer` reads of `source` for its own frame, without a history; `None` where the content does
/// not fit. `length` is the end of the media.
fn source_plan(
    source: MatteSource,
    faces: bool,
    layer: &LayerPlan,
    length: Option<Time>,
) -> Option<MattePlan> {
    let still = MattePlan {
        key: source.key,
        step: source.step,
        time: Time::ZERO,
        between: false,
        faces,
        history: Vec::new(),
    };
    let LayerContent::Video {
        sample_time,
        frames,
        ..
    } = &layer.content
    else {
        return source.photo.then_some(still);
    };
    Some(MattePlan {
        time: *sample_time,
        between: (source.between || frames.interpolates())
            && length.is_none_or(|length| *sample_time + source.step < length),
        ..still
    })
}

/// The background of a nested plan.
const TRANSPARENT: Rgba8 = Rgba8 {
    r: 0,
    g: 0,
    b: 0,
    a: 0,
};

/// The preview's render size (§8): `canvas` fitted into `bounds` (the preview rectangle times the
/// zoom, in pixels) but never larger than `canvas`, divided by `divisor` (1 full, 2 half,
/// 4 quarter quality). Keeps the canvas aspect, rounds each side down to even, at least 2x2.
/// Integer arithmetic only, so the same inputs always give the same size.
pub fn render_size(canvas: (u32, u32), bounds: (u32, u32), divisor: u32) -> (u32, u32) {
    let (cw, ch) = (u64::from(canvas.0.max(1)), u64::from(canvas.1.max(1)));
    let (bw, bh) = (u64::from(bounds.0), u64::from(bounds.1));
    // Scale factor num/den: the tighter axis, capped at 1.
    let (num, den) = if bw * ch <= bh * cw {
        (bw, cw)
    } else {
        (bh, ch)
    };
    let (num, den) = if num >= den { (1, 1) } else { (num, den) };
    let den = den * u64::from(divisor.max(1));
    let side = |v: u64| {
        u32::try_from(v * num / den / 2 * 2)
            .unwrap_or(u32::MAX - 1)
            .max(2)
    };
    (side(cw), side(ch))
}

/// The karaoke span of a caption at clip-local time `local` (design `captions.md` §5.3): the
/// spoken word in the highlight colour, with the highlight box when on. `None` when the highlight
/// is off, the clip has no word timings or no word is spoken at `local`.
fn karaoke_span(style: &TextStyle, words: &[CaptionWord], local: Time) -> Option<FillSpan> {
    let highlight = &style.highlight;
    if !highlight.enabled {
        return None;
    }
    let word = active_word(words, local)?;
    Some(FillSpan {
        range: word.byte_start..word.byte_end,
        fill: TextFill {
            color: highlight.color,
            gradient: TextGradient {
                enabled: false,
                ..style.fill.gradient
            },
        },
        background: highlight.box_enabled.then_some(highlight.box_color),
    })
}

/// The enabled, available filter, adjust and effect instances of `clip` at `t` (module docs).
/// In a transition handle (`t` outside the clip) parameters and intensity hold their values at
/// the clip's edge; `time` and `frame` run on (not below 0), so moving effects keep moving.
fn effect_passes(
    clip: &Clip,
    t: Time,
    rate: app_core::FrameRate,
    catalog: &EffectCatalog,
) -> Vec<EffectPass> {
    if clip.effects.is_empty() {
        return Vec::new();
    }
    let running = (t - clip.start).max(Time::ZERO);
    let local = clip.handle_local_time(t);
    let progress = if clip.duration > Time::ZERO {
        (local.flicks() as f64 / clip.duration.flicks() as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let frame = u32::try_from(running.to_frames(rate).max(0)).unwrap_or(u32::MAX);
    clip.effects
        .iter()
        .filter(|instance| instance.enabled)
        .filter_map(|instance| {
            let manifest = catalog.check_instance(instance).ok()?;
            if !matches!(
                manifest.kind,
                EffectKind::Filter | EffectKind::Adjust | EffectKind::Effect
            ) {
                return None;
            }
            let mix = if manifest.mix {
                instance.mix_at(local)
            } else {
                1.0
            };
            if mix <= 0.0 {
                return None;
            }
            let values = instance.params_at(manifest, local);
            if manifest.is_idle(&values) {
                return None;
            }
            let params = super::fx::pack_params(manifest, &values);
            if params.is_empty() {
                return None;
            }
            Some(EffectPass {
                effect: EffectRef {
                    id: manifest.id.clone(),
                    version: manifest.version,
                },
                params,
                curves: super::fx::pack_curves(manifest, &values),
                mix,
                time: running.as_seconds_f64() as f32,
                progress,
                seed: super::fx::seed_of(instance.id, clip.id),
                frame,
                lut: if manifest.lut { instance.lut } else { None },
            })
        })
        .collect()
}

/// The clip of `track` active at `t`. Clips are sorted by start and never overlap.
fn active_clip(track: &Track, t: Time) -> Option<&Clip> {
    let started = track.clips.partition_point(|c| c.start <= t);
    track.clips[..started].last().filter(|c| t < c.end())
}

/// What a layer's picture is before the transform: its visible (cropped) size, whose aspect
/// fit and fill use, and the clip's flip. A blurred background places it again with fill.
#[derive(Debug, Clone, Copy)]
struct Shape {
    visible: (f64, f64),
    flip: Flip,
}

/// A text layer of `size` canvas pixels: the measured box, centred, never cropped (module docs).
fn text_layer(
    clip: &Clip,
    t: Time,
    layer: TextLayer,
    size: (f32, f32),
    canvas: (u32, u32),
    catalog: &EffectCatalog,
) -> (LayerPlan, Shape) {
    let values = visual_values(clip, t, catalog);
    let defaults = VisualProps::default();
    let visual = clip.visual.as_ref().unwrap_or(&defaults);
    let size = (f64::from(size.0.max(1.0)), f64::from(size.1.max(1.0)));
    let transform = place_box(
        size,
        (values.scale, values.rotation),
        values.position,
        visual.flip,
        canvas,
    );
    let plan = LayerPlan {
        clip: clip.id,
        content: LayerContent::Text(layer),
        transform,
        crop: CropInsets::default(),
        stabilize: None,
        opacity: values.opacity,
        blend: visual.blend,
        effects: Vec::new(),
        matte: None,
        faces: None,
    };
    let shape = Shape {
        visible: size,
        flip: visual.flip,
    };
    (plan, shape)
}

/// A shape layer of `size` canvas pixels: the full box centred, never cropped (design
/// `stickers-shapes.md` §5.4). The compositor rasters the style for this box.
fn shape_layer(
    clip: &Clip,
    t: Time,
    style: app_core::ShapeStyle,
    size: (f32, f32),
    canvas: (u32, u32),
    catalog: &EffectCatalog,
) -> (LayerPlan, Shape) {
    let defaults = VisualProps::default();
    let visual = clip.visual.as_ref().unwrap_or(&defaults);
    let local = t - clip.start;
    let mut values = visual.values_at(local);
    clip.animations
        .values_at(clip.duration, local, catalog)
        .apply(&mut values);
    let size = (f64::from(size.0.max(1.0)), f64::from(size.1.max(1.0)));
    let transform = place_box(
        size,
        (values.scale, values.rotation),
        values.position,
        visual.flip,
        canvas,
    );
    let plan = LayerPlan {
        clip: clip.id,
        content: LayerContent::Shape(style),
        transform,
        crop: CropInsets::default(),
        stabilize: None,
        opacity: values.opacity,
        blend: visual.blend,
        effects: Vec::new(),
        matte: None,
        faces: None,
    };
    let shape = Shape {
        visible: size,
        flip: visual.flip,
    };
    (plan, shape)
}

fn background(
    project: &Project,
    canvas: (u32, u32),
    main_layer: Option<(usize, Shape)>,
) -> BackgroundPlan {
    let fill = |visible, flip| {
        place(
            visible,
            canvas,
            FitMode::Fill,
            Vec2::ONE,
            0.0,
            Vec2::ZERO,
            flip,
        )
    };
    match project.background {
        CanvasBackground::Color { color } => BackgroundPlan::Color(color),
        CanvasBackground::Blur { amount } => BackgroundPlan::Blur {
            amount,
            main: main_layer.map(|(layer, shape)| BlurSource {
                layer,
                transform: fill(shape.visible, shape.flip),
            }),
        },
        CanvasBackground::Image { media } => {
            let image = project
                .media_asset(media)
                .filter(|asset| asset.kind == MediaKind::Image)
                .and_then(|asset| asset.info.video.as_ref());
            match image {
                Some(info) => {
                    let (w, h) = info.display_size();
                    BackgroundPlan::Image {
                        content: LayerContent::Image {
                            media,
                            convert: ConvertParams::for_image(info),
                        },
                        transform: fill((f64::from(w), f64::from(h)), Flip::default()),
                    }
                }
                None => BackgroundPlan::Image {
                    content: LayerContent::Placeholder(PlaceholderKind::Offline),
                    transform: Affine2::rect(0.0, 0.0, canvas.0 as f32, canvas.1 as f32),
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use app_core::media::{MediaAsset, Rotation, samples};
    use app_core::props::{Flip, Vec2, VisualProps};
    use app_core::{ClipFields, FrameRate, LinkId, ProjectId, Rational, TrackId};
    use uuid::Uuid;

    use super::*;

    const SECOND: i64 = app_core::FLICKS_PER_SECOND;
    const FULL_HD: (u32, u32) = (1920, 1080);

    fn ms(milliseconds: i64) -> Time {
        Time(milliseconds * SECOND / 1000)
    }

    fn track(id: u128, kind: TrackKind, clips: Vec<Clip>) -> Track {
        Track {
            id: TrackId(Uuid::from_u128(id)),
            clips,
            ..Track::new(kind, format!("Track {id}"))
        }
    }

    fn color_clip(id: u128, start: Time, duration: Time, color: Rgba8) -> Clip {
        Clip::from(ClipFields {
            id: ClipId(Uuid::from_u128(id)),
            ..Clip::color(format!("Color {id}"), start, duration, color).into()
        })
    }

    fn media_clip(id: u128, start: Time, duration: Time, media: MediaId, source_in: Time) -> Clip {
        Clip::from(ClipFields {
            source: ClipSource::media_at(media, source_in),
            ..color_clip(id, start, duration, Rgba8::BLACK).into()
        })
    }

    fn with_id(mut asset: MediaAsset, id: u128) -> MediaAsset {
        asset.id = MediaId(Uuid::from_u128(id));
        asset
    }

    /// A project with `overlays` above the main track and `below` under it, at `rate`.
    fn project(overlays: Vec<Track>, main: Track, below: Vec<Track>) -> Project {
        let mut project = Project::new("Plan");
        project.id = ProjectId(Uuid::from_u128(1));
        project.main_track = main.id;
        project.tracks = overlays;
        project.tracks.push(main);
        project.tracks.extend(below);
        project
    }

    fn clip_ids(plan: &RenderPlan) -> Vec<u128> {
        plan.layers.iter().map(|l| l.clip.0.as_u128()).collect()
    }

    fn long(seconds: i64) -> Time {
        Time::from_seconds(seconds)
    }

    #[test]
    fn layers_are_main_then_overlays_bottom_to_top() {
        let all = |id| color_clip(id, Time::ZERO, long(10), Rgba8::BLACK);
        let project = project(
            vec![
                track(10, TrackKind::Video, vec![all(100)]),
                track(
                    11,
                    TrackKind::Text,
                    vec![title(101, Time::ZERO, long(10), "Hi")],
                ),
                track(12, TrackKind::Video, vec![all(102)]),
            ],
            track(13, TrackKind::Video, vec![all(103)]),
            vec![track(14, TrackKind::Audio, vec![all(104)])],
        );
        let plan = build_plan(&project, long(1), FULL_HD, &mut NoText);
        assert_eq!(clip_ids(&plan), [103, 102, 101, 100]);
    }

    #[test]
    fn hidden_tracks_are_skipped() {
        let all = |id| color_clip(id, Time::ZERO, long(10), Rgba8::BLACK);
        let mut hidden_overlay = track(10, TrackKind::Video, vec![all(100)]);
        hidden_overlay.hidden = true;
        let mut project = project(
            vec![hidden_overlay, track(11, TrackKind::Video, vec![all(101)])],
            track(12, TrackKind::Video, vec![all(102)]),
            Vec::new(),
        );
        assert_eq!(
            clip_ids(&build_plan(&project, long(1), FULL_HD, &mut NoText)),
            [102, 101]
        );
        project.tracks[2].hidden = true;
        assert_eq!(
            clip_ids(&build_plan(&project, long(1), FULL_HD, &mut NoText)),
            [101]
        );
    }

    #[test]
    fn a_clip_is_active_from_its_start_until_before_its_end() {
        let project = project(
            Vec::new(),
            track(
                10,
                TrackKind::Video,
                vec![
                    color_clip(100, Time::ZERO, long(2), Rgba8::BLACK),
                    color_clip(101, long(2), long(2), Rgba8::BLACK),
                ],
            ),
            Vec::new(),
        );
        let at = |t| clip_ids(&build_plan(&project, t, FULL_HD, &mut NoText));
        let frame = FrameRate::FPS_30.frame_duration();
        assert_eq!(at(Time::ZERO), [100]);
        assert_eq!(at(long(2) - frame), [100]);
        assert_eq!(at(long(2)), [101], "at a cut point: the next clip");
        assert_eq!(at(long(4) - Time(1)), [101]);
        assert_eq!(at(long(4)), Vec::<u128>::new(), "not at its end");
    }

    #[test]
    fn time_is_quantised_down_to_the_frame_grid() {
        let mut project = project(
            Vec::new(),
            track(10, TrackKind::Video, Vec::new()),
            Vec::new(),
        );
        project.settings.frame_rate = FrameRate::NTSC_30;
        let frame = FrameRate::NTSC_30.frame_duration();
        let plan = |t| {
            let p = build_plan(&project, t, FULL_HD, &mut NoText);
            (p.frame, p.time)
        };
        assert_eq!(plan(Time::ZERO), (0, Time::ZERO));
        assert_eq!(plan(frame - Time(1)), (0, Time::ZERO));
        assert_eq!(plan(frame), (1, frame));
        assert_eq!(
            plan(Time(frame.flicks() * 1000 + 7)),
            (1000, Time(frame.flicks() * 1000))
        );
        assert_eq!(plan(Time(-1)), (-1, -frame));

        // A clip that starts inside a frame is not active in that frame.
        project.tracks[0].clips = vec![color_clip(100, Time(10), long(1), Rgba8::BLACK)];
        assert!(
            build_plan(&project, Time(20), FULL_HD, &mut NoText)
                .layers
                .is_empty()
        );
    }

    /// The source frame each project frame of the first `seconds` shows, from the plan's
    /// `sample_time` and a source with a constant frame period `source_frame`.
    fn shown_source_frames(project_rate: FrameRate, source_frame: Time, seconds: i64) -> Vec<i64> {
        let video = with_id(samples::video(1), 50);
        let media = video.id;
        let mut project = project(
            Vec::new(),
            track(
                10,
                TrackKind::Video,
                vec![media_clip(
                    100,
                    Time::ZERO,
                    long(seconds),
                    media,
                    Time::ZERO,
                )],
            ),
            Vec::new(),
        );
        project.media = vec![video];
        project.settings.frame_rate = project_rate;
        let frames = Time::from_seconds(seconds).to_frames(project_rate);
        (0..frames)
            .map(|n| {
                let plan = build_plan(
                    &project,
                    Time::from_frames(n, project_rate),
                    FULL_HD,
                    &mut NoText,
                );
                match plan.layers[0].content {
                    // Sample and hold: the last source frame with pts <= sample_time.
                    LayerContent::Video { sample_time, .. } => {
                        sample_time.flicks().div_euclid(source_frame.flicks())
                    }
                    ref other => panic!("not a video layer: {other:?}"),
                }
            })
            .collect()
    }

    #[test]
    fn centre_sampling_shows_every_ntsc_frame_once_in_a_30_fps_project() {
        let shown = shown_source_frames(FrameRate::FPS_30, FrameRate::NTSC_30.frame_duration(), 10);
        assert_eq!(shown.len(), 300);
        assert!(
            shown.iter().enumerate().all(|(n, &k)| k == n as i64),
            "source frames 0, 1, 2, ... without repeats: {shown:?}"
        );
    }

    #[test]
    fn centre_sampling_holds_24_fps_frames_in_a_3_2_pattern_at_60_fps() {
        let shown = shown_source_frames(FrameRate::FPS_60, FrameRate::FPS_24.frame_duration(), 10);
        let mut runs: Vec<(i64, usize)> = Vec::new();
        for k in shown {
            match runs.last_mut() {
                Some((last, count)) if *last == k => *count += 1,
                _ => runs.push((k, 1)),
            }
        }
        assert_eq!(runs.len(), 240, "every source frame of 10 s is shown");
        assert!(runs.iter().enumerate().all(|(i, &(k, _))| k == i as i64));
        let counts: Vec<usize> = runs.iter().map(|&(_, c)| c).collect();
        assert!(
            counts.chunks(2).all(|pair| pair == [2, 3]),
            "2:3 pulldown: {counts:?}"
        );
    }

    /// Source frames (of a 30 fps source) shown by the first `frames` project frames (30 fps)
    /// of a clip with `source`, and the pace of each layer.
    fn shown_with(source: ClipSource, duration: Time, frames: i64) -> (Vec<i64>, Vec<Pace>) {
        let video = with_id(samples::video(1), 50);
        let source = match source {
            ClipSource::Media {
                source_in,
                speed,
                reverse,
                loop_len,
                curve,
                ..
            } => ClipSource::Media {
                media: video.id,
                source_in,
                speed,
                reverse,
                loop_len,
                curve,
            },
            ClipSource::Freeze { source_time, .. } => ClipSource::Freeze {
                media: video.id,
                source_time,
            },
            other => other,
        };
        let clip = Clip::from(ClipFields {
            source,
            ..color_clip(100, Time::ZERO, duration, Rgba8::BLACK).into()
        });
        let mut project = project(
            Vec::new(),
            track(10, TrackKind::Video, vec![clip]),
            Vec::new(),
        );
        project.media = vec![video];
        let source_frame = FrameRate::FPS_30.frame_duration().flicks();
        (0..frames)
            .map(|n| {
                let plan = build_plan(
                    &project,
                    Time::from_frames(n, FrameRate::FPS_30),
                    FULL_HD,
                    &mut NoText,
                );
                match plan.layers[0].content {
                    LayerContent::Video {
                        sample_time, pace, ..
                    } => (sample_time.flicks().div_euclid(source_frame), pace),
                    ref other => panic!("not a video layer: {other:?}"),
                }
            })
            .unzip()
    }

    fn media_source(source_in: Time, percent: u16, reverse: bool) -> ClipSource {
        ClipSource::Media {
            media: MediaId(Uuid::from_u128(50)),
            source_in,
            speed: app_core::Speed::new(percent).unwrap(),
            reverse,
            loop_len: None,
            curve: None,
        }
    }

    #[test]
    fn speed_maps_the_frame_centre_through_the_clip() {
        // 2x: project frame n covers source frames 2n and 2n + 1; its centre is the start of
        // 2n + 1, which sample and hold shows.
        let (shown, paces) = shown_with(media_source(Time::ZERO, 200, false), long(1), 30);
        assert_eq!(shown, (0..30).map(|n| 2 * n + 1).collect::<Vec<_>>());
        let speed = app_core::Speed::new(200).unwrap();
        assert!(paces.iter().all(|&p| p == Pace::Forward { speed }));
        // 0.5x: every source frame twice.
        let (shown, _) = shown_with(media_source(long(1), 50, false), long(2), 60);
        assert_eq!(shown, (0..60).map(|n| 30 + n / 2).collect::<Vec<_>>());
        // 1x is the old formula: source_time + half a frame.
        let (shown, paces) = shown_with(media_source(long(1), 100, false), long(1), 30);
        assert_eq!(shown, (30..60).collect::<Vec<_>>());
        assert!(paces.iter().all(|&p| p == Pace::NORMAL));
    }

    /// A curved clip shows the source frames of the integer map, computed here from the closed
    /// form of a ramp: S(t) = t + t^2 / 2 for 1x to 3x over 2 s. Preview and export use this
    /// plan.
    #[test]
    fn a_speed_curve_picks_the_frames_of_the_integer_map() {
        let points = [(0, 100), (10_000, 300)].map(|(x, percent)| app_core::CurvePoint {
            x,
            speed: app_core::Speed::new(percent).unwrap(),
        });
        let ramp = |reverse| {
            let mut source = media_source(long(1), 100, reverse);
            if let ClipSource::Media { curve, .. } = &mut source {
                *curve = app_core::SpeedCurve::build(&points, long(2));
            }
            source
        };
        // In 60ths of a second, the centre of frame n is at 2n + 1 and S = c + c^2 / 120.
        let played = |n: i64| {
            let c = 2 * n + 1;
            (120 * c + c * c, 240)
        };
        let (shown, paces) = shown_with(ramp(false), long(2), 60);
        let want: Vec<i64> = (0..60).map(|n| 30 + played(n).0 / played(n).1).collect();
        assert_eq!(shown, want);
        // The pace hint is the speed at the frame's start.
        let speeds: Vec<u16> = paces
            .iter()
            .map(|p| match p {
                Pace::Forward { speed } => speed.percent(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(speeds.windows(2).all(|w| w[0] < w[1]) && (speeds[0], speeds[59]) == (100, 297));
        // Backwards from the end of the range, 1 s + 4 s (one flick less is one shown).
        let (shown, _) = shown_with(ramp(true), long(2), 60);
        let want: Vec<i64> = (0..60)
            .map(|n| (150 * played(n).1 - played(n).0 - 1).div_euclid(played(n).1))
            .collect();
        assert_eq!(shown, want);
    }

    #[test]
    fn a_reversed_clip_shows_the_end_of_its_range_first() {
        // Source 1..3 s reversed: frame 89 first, frame 30 last.
        let (shown, paces) = shown_with(media_source(long(1), 100, true), long(2), 60);
        assert_eq!(shown, (30..90).rev().collect::<Vec<_>>());
        assert!(paces.iter().all(|&p| p
            == Pace::Reverse {
                speed: app_core::Speed::NORMAL
            }));
        // At 2x: every other frame, downwards from the top of the range (1..5 s).
        let (shown, _) = shown_with(media_source(long(1), 200, true), long(2), 60);
        assert_eq!(shown, (0..60).map(|n| 148 - 2 * n).collect::<Vec<_>>());
    }

    #[test]
    fn a_freeze_frame_is_a_still_video_layer_at_its_source_time() {
        let source_time = Time(42 * FrameRate::FPS_30.frame_duration().flicks() + 7);
        let freeze = ClipSource::Freeze {
            media: MediaId(Uuid::from_u128(50)),
            source_time,
        };
        let (shown, paces) = shown_with(freeze, long(1), 30);
        assert!(shown.iter().all(|&k| k == 42), "{shown:?}");
        assert!(paces.iter().all(|&p| p == Pace::Still));
    }

    #[test]
    fn sample_time_follows_source_in_and_the_clip_start() {
        let video = with_id(samples::video(1), 50);
        let mut project = project(
            Vec::new(),
            track(
                10,
                TrackKind::Video,
                vec![media_clip(100, long(1), long(2), video.id, long(3))],
            ),
            Vec::new(),
        );
        project.media = vec![video];
        let frame = FrameRate::FPS_30.frame_duration();
        let plan = build_plan(&project, long(2) + Time(5), FULL_HD, &mut NoText);
        let LayerContent::Video { sample_time, .. } = plan.layers[0].content else {
            panic!("not a video layer");
        };
        assert_eq!(sample_time, long(4) + Time(frame.flicks() / 2));
    }

    #[test]
    fn missing_media_is_an_offline_placeholder_over_the_canvas() {
        let missing = MediaId(Uuid::from_u128(99));
        let audio = with_id(samples::audio(2), 51);
        let mut project = project(
            vec![track(
                10,
                TrackKind::Video,
                vec![media_clip(100, Time::ZERO, long(2), audio.id, Time::ZERO)],
            )],
            track(
                11,
                TrackKind::Video,
                vec![media_clip(101, Time::ZERO, long(2), missing, Time::ZERO)],
            ),
            Vec::new(),
        );
        project.media = vec![audio];
        let plan = build_plan(&project, Time::ZERO, FULL_HD, &mut NoText);
        assert_eq!(clip_ids(&plan), [101], "audio-only media draws nothing");
        assert_eq!(
            plan.layers[0].content,
            LayerContent::Placeholder(PlaceholderKind::Offline)
        );
        assert_eq!(
            plan.layers[0].transform,
            Affine2::rect(0.0, 0.0, 1920.0, 1080.0)
        );
    }

    #[test]
    fn fit_modes_use_the_display_size() {
        let mut portrait = with_id(samples::video(1), 50);
        let stream = portrait.info.video.as_mut().unwrap();
        // 1920x1080 coded with a quarter turn: upright 1080x1920.
        stream.rotation = Rotation::Cw90;
        let mut anamorphic = with_id(samples::video(2), 51);
        let stream = anamorphic.info.video.as_mut().unwrap();
        // 1440x1080 with 4:3 pixels: 1920x1080 on screen.
        stream.width = 1440;
        stream.sample_aspect = Rational::new(4, 3).unwrap();
        let rect_for = |asset: &MediaAsset, fit: FitMode| {
            let mut clip = media_clip(100, Time::ZERO, long(1), asset.id, Time::ZERO);
            clip.visual = Some(VisualProps {
                fit,
                ..VisualProps::default()
            });
            let mut project = project(
                Vec::new(),
                track(10, TrackKind::Video, vec![clip]),
                Vec::new(),
            );
            project.media = vec![asset.clone()];
            build_plan(&project, Time::ZERO, FULL_HD, &mut NoText).layers[0].transform
        };
        assert_eq!(
            rect_for(&portrait, FitMode::Fit),
            Affine2::rect(656.25, 0.0, 607.5, 1080.0)
        );
        let fill_height = 1920.0_f64 * 1920.0 / 1080.0;
        assert_eq!(
            rect_for(&portrait, FitMode::Fill),
            Affine2::rect(
                0.0,
                ((1080.0 - fill_height) / 2.0) as f32,
                1920.0,
                fill_height as f32
            )
        );
        assert_eq!(
            rect_for(&portrait, FitMode::Stretch),
            Affine2::rect(0.0, 0.0, 1920.0, 1080.0)
        );
        assert_eq!(
            rect_for(&anamorphic, FitMode::Fit),
            Affine2::rect(0.0, 0.0, 1920.0, 1080.0)
        );
        let rect = Affine2::rect(656.25, 0.0, 607.5, 1080.0);
        assert_eq!(rect.apply((0.0, 0.0)), (656.25, 0.0));
        assert_eq!(rect.apply((1.0, 1.0)), (1263.75, 1080.0));
    }

    /// A 1920x1080 project with `clip` alone on the main track and the sample video and photo.
    fn single(clip: Clip) -> Project {
        let mut project = project(
            Vec::new(),
            track(10, TrackKind::Video, vec![clip]),
            Vec::new(),
        );
        project.media = vec![
            with_id(samples::video(1), 50),
            with_id(samples::image(2), 51),
        ];
        project
    }

    const VIDEO: MediaId = MediaId(Uuid::from_u128(50));
    const PHOTO: MediaId = MediaId(Uuid::from_u128(51));

    /// A clip of the 1920x1080 sample video with `edit` applied to its visual props.
    fn video_with(edit: impl FnOnce(&mut VisualProps)) -> Clip {
        let mut clip = media_clip(100, Time::ZERO, long(1), VIDEO, Time::ZERO);
        edit(clip.visual.as_mut().unwrap());
        clip
    }

    fn colour_with(edit: impl FnOnce(&mut VisualProps)) -> Clip {
        let mut clip = color_clip(100, Time::ZERO, long(1), Rgba8::rgb(1, 2, 3));
        edit(clip.visual.as_mut().unwrap());
        clip
    }

    fn first_layer(clip: Clip) -> LayerPlan {
        build_plan(&single(clip), Time::ZERO, FULL_HD, &mut NoText).layers[0].clone()
    }

    /// The canvas points of the unit quad's corners (0,0), (1,0), (1,1), (0,1).
    fn corners(transform: Affine2) -> [(f32, f32); 4] {
        [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|p| transform.apply(p))
    }

    fn assert_near(actual: [(f32, f32); 4], expected: [(f32, f32); 4]) {
        for (a, e) in actual.iter().zip(&expected) {
            assert!(
                (a.0 - e.0).abs() < 1e-2 && (a.1 - e.1).abs() < 1e-2,
                "{actual:?} against {expected:?}"
            );
        }
    }

    #[test]
    fn opacity_is_read_and_colour_clips_ignore_crop() {
        let layer = first_layer(colour_with(|v| {
            v.opacity.value = 0.25;
            v.crop.value.left = 0.5;
        }));
        assert_eq!(layer.opacity, 0.25);
        assert_eq!(layer.crop, CropInsets::default());
        assert_eq!(layer.content, LayerContent::Color(Rgba8::rgb(1, 2, 3)));
        assert_eq!(layer.transform, Affine2::rect(0.0, 0.0, 1920.0, 1080.0));
    }

    /// Keyframed position and opacity are evaluated at each frame start (task 0520): exact at
    /// keyframes, interpolated between, clamped when a curve overshoots.
    #[test]
    fn animated_position_and_opacity_follow_the_keyframes_per_frame() {
        use app_core::{Easing, Keyframe};
        let clip = colour_with(|v| {
            v.position.keyframes = vec![
                Keyframe {
                    time: Time::ZERO,
                    value: Vec2 { x: -0.25, y: 0.0 },
                    easing: Easing::Linear,
                },
                Keyframe {
                    time: ms(600),
                    value: Vec2 { x: 0.25, y: 0.0 },
                    easing: Easing::Linear,
                },
            ];
            v.opacity.keyframes = vec![
                Keyframe {
                    time: Time::ZERO,
                    value: 0.0,
                    easing: Easing::Bezier {
                        x1: 0.5,
                        y1: 2.0,
                        x2: 0.5,
                        y2: 2.0,
                    },
                },
                Keyframe {
                    time: ms(600),
                    value: 1.0,
                    easing: Easing::Hold,
                },
            ];
        });
        let project = single(clip);
        let at = |t: Time| build_plan(&project, t, FULL_HD, &mut NoText).layers[0].clone();
        let start = at(Time::ZERO);
        assert_eq!(start.opacity, 0.0);
        assert_eq!(start.transform, Affine2::rect(-480.0, 0.0, 1920.0, 1080.0));
        let middle = at(ms(300));
        assert_eq!(middle.opacity, 1.0, "the overshoot is clamped");
        assert_eq!(middle.transform, Affine2::rect(0.0, 0.0, 1920.0, 1080.0));
        let end = at(ms(900));
        assert_eq!(end.opacity, 1.0);
        assert_eq!(end.transform, Affine2::rect(480.0, 0.0, 1920.0, 1080.0));
    }

    /// In/out/combo animations modify the evaluated transform and opacity per frame (task 0580),
    /// and an empty catalogue draws the clip as if it had none.
    #[test]
    fn clip_animations_modify_the_plan_only_with_the_catalog() {
        use app_core::effects::{ClipAnimation, EffectCatalog, EffectRef, PackageSource};

        let fade = r#"{
            "id": "fade-in",
            "version": 1,
            "kind": "animation",
            "category": "fade",
            "name": { "en": "Fade in" },
            "animation": {
                "slots": ["in"],
                "defaultDurationMs": 500,
                "motion": {
                    "opacity": [
                        { "p": 0.0, "v": 0.0 },
                        { "p": 1.0, "v": 1.0 }
                    ]
                }
            }
        }"#;
        let slide = r#"{
            "id": "slide-in-left",
            "version": 1,
            "kind": "animation",
            "category": "slide",
            "name": { "en": "Slide in from left" },
            "animation": {
                "slots": ["in"],
                "defaultDurationMs": 500,
                "motion": {
                    "position": [
                        { "p": 0.0, "v": { "x": -1.0, "y": 0.0 } },
                        { "p": 1.0, "v": { "x": 0.0, "y": 0.0 } }
                    ]
                }
            }
        }"#;
        let (catalog, errors) = EffectCatalog::from_packages(vec![
            PackageSource::new("fade-in", fade),
            PackageSource::new("slide-in-left", slide),
        ]);
        assert!(errors.is_empty(), "{errors:?}");

        let animation = |id: &str| ClipAnimation {
            effect: EffectRef {
                id: id.parse().unwrap(),
                version: 1,
            },
            duration: ms(500),
        };
        let mut clip = colour_with(|_| {});
        clip.animations.r#in = Some(animation("fade-in"));
        let project = single(clip);
        let at = |t: Time| {
            build_plan_with(&project, t, FULL_HD, &mut NoText, &catalog).layers[0].clone()
        };
        assert_eq!(at(Time::ZERO).opacity, 0.0);
        // Frame 6 of 30 fps is 200 ms: 0.4 of the 500 ms window.
        assert_eq!(at(Time::from_frames(6, FrameRate::FPS_30)).opacity, 0.4);
        assert_eq!(at(ms(500)).opacity, 1.0);
        // Without the catalogue the package cannot be resolved: no animation.
        let plain = build_plan(&project, Time::ZERO, FULL_HD, &mut NoText).layers[0].clone();
        assert_eq!(plain.opacity, 1.0);
        assert_eq!(plain.transform, Affine2::rect(0.0, 0.0, 1920.0, 1080.0));

        let mut clip = colour_with(|_| {});
        clip.animations.r#in = Some(animation("slide-in-left"));
        let project = single(clip);
        let start =
            build_plan_with(&project, Time::ZERO, FULL_HD, &mut NoText, &catalog).layers[0].clone();
        assert_eq!(start.transform, Affine2::rect(-1920.0, 0.0, 1920.0, 1080.0));
        let end =
            build_plan_with(&project, ms(500), FULL_HD, &mut NoText, &catalog).layers[0].clone();
        assert_eq!(end.transform, Affine2::rect(0.0, 0.0, 1920.0, 1080.0));
    }

    #[test]
    fn crop_cuts_the_source_before_fit() {
        let crop = CropInsets {
            left: 0.25,
            top: 0.0,
            right: 0.25,
            bottom: 0.0,
        };
        // The middle half (960x1080) of the 1920x1080 source is fitted: full height, centred.
        let layer = first_layer(video_with(|v| v.crop.value = crop));
        assert_eq!(layer.crop, crop);
        assert_eq!(layer.transform, Affine2::rect(480.0, 0.0, 960.0, 1080.0));
        // With fill the visible part covers the canvas.
        let layer = first_layer(video_with(|v| {
            v.crop.value = crop;
            v.fit = FitMode::Fill;
        }));
        assert_eq!(layer.transform, Affine2::rect(0.0, -540.0, 1920.0, 2160.0));
        // A top/bottom crop of a 4:3 photo in a 16:9 canvas.
        let mut clip = media_clip(100, Time::ZERO, long(1), PHOTO, Time::ZERO);
        clip.visual.as_mut().unwrap().crop.value = CropInsets {
            top: 0.125,
            bottom: 0.125,
            ..CropInsets::default()
        };
        // 4032 x 2268 visible = 16:9: it fills the canvas exactly.
        assert_eq!(
            first_layer(clip).transform,
            Affine2::rect(0.0, 0.0, 1920.0, 1080.0)
        );
    }

    #[test]
    fn scale_is_non_uniform_about_the_centre() {
        let layer = first_layer(colour_with(|v| v.scale.value = Vec2 { x: 0.5, y: 2.0 }));
        assert_eq!(layer.transform, Affine2::rect(480.0, -540.0, 960.0, 2160.0));
        // Scale multiplies the fitted size: a 4:3 photo is 1440 wide when fitted.
        let mut clip = media_clip(100, Time::ZERO, long(1), PHOTO, Time::ZERO);
        clip.visual.as_mut().unwrap().scale.value = Vec2 { x: 2.0, y: 1.0 };
        assert_eq!(
            first_layer(clip).transform,
            Affine2::rect(-480.0, 0.0, 2880.0, 1080.0)
        );
    }

    #[test]
    fn position_moves_the_centre_in_canvas_widths_and_heights() {
        let layer = first_layer(colour_with(|v| {
            v.position.value = Vec2 { x: 0.25, y: -0.5 };
            v.scale.value = Vec2 { x: 0.5, y: 0.5 };
        }));
        // Centre at (960 + 480, 540 - 540); 960 x 540.
        assert_eq!(layer.transform, Affine2::rect(960.0, -270.0, 960.0, 540.0));
    }

    #[test]
    fn rotation_is_clockwise_about_the_centre() {
        let layer = first_layer(colour_with(|v| v.rotation.value = 90.0));
        // The top-left corner goes to the top right; the quad is 1080 wide and 1920 tall.
        assert_eq!(
            corners(layer.transform),
            [
                (1500.0, -420.0),
                (1500.0, 1500.0),
                (420.0, 1500.0),
                (420.0, -420.0)
            ]
        );
        // -270 and 450 are the same quarter turn, exactly.
        for degrees in [-270.0, 450.0] {
            let other = first_layer(colour_with(|v| v.rotation.value = degrees));
            assert_eq!(other.transform, layer.transform, "{degrees}");
        }
        // 45 degrees keeps the edge lengths and the centre.
        let tilted = first_layer(colour_with(|v| v.rotation.value = 45.0)).transform;
        let [a, b, c, _] = corners(tilted);
        let length = |p: (f32, f32), q: (f32, f32)| (p.0 - q.0).hypot(p.1 - q.1);
        assert!((length(a, b) - 1920.0).abs() < 1e-2);
        assert!((length(b, c) - 1080.0).abs() < 1e-2);
        assert_eq!(tilted.apply((0.5, 0.5)), (960.0, 540.0));
        // Clockwise: the u edge points down-right.
        assert!(b.0 > a.0 && b.1 > a.1);
    }

    #[test]
    fn flip_mirrors_the_picture_in_its_own_frame() {
        let flip = |horizontal, vertical| Flip {
            horizontal,
            vertical,
        };
        let h = first_layer(colour_with(|v| v.flip = flip(true, false))).transform;
        // u = 0 (the source's left edge) is drawn on the right.
        assert_eq!(h.apply((0.0, 0.0)), (1920.0, 0.0));
        assert_eq!(h.apply((1.0, 1.0)), (0.0, 1080.0));
        let v = first_layer(colour_with(|v| v.flip = flip(false, true))).transform;
        assert_eq!(v.apply((0.0, 0.0)), (0.0, 1080.0));
        // Flip horizontal, then a quarter turn clockwise: the source's top-left corner ends up at
        // the bottom right of the turned picture, its top-right corner at the top right.
        let turned = first_layer(colour_with(|v| {
            v.flip = flip(true, false);
            v.rotation.value = 90.0;
        }))
        .transform;
        assert_eq!(turned.apply((0.0, 0.0)), (1500.0, 1500.0));
        assert_eq!(turned.apply((1.0, 0.0)), (1500.0, -420.0));
        // A mirrored layer keeps its crop: the UV sub-rectangle is the same, only drawn mirrored.
        let crop = CropInsets {
            left: 0.5,
            ..CropInsets::default()
        };
        let layer = first_layer(video_with(|v| {
            v.crop.value = crop;
            v.flip = flip(true, false);
        }));
        assert_eq!(layer.crop, crop);
        assert_eq!(layer.transform.apply((0.0, 0.5)), (1440.0, 540.0));
    }

    /// `position + R · S · F · local` about the layer centre, written out for the test.
    fn reference(visual: &VisualProps, base: (f64, f64), canvas: (f64, f64)) -> Affine2 {
        let f = |b: bool| if b { -1.0 } else { 1.0 };
        let (s, p) = (visual.scale.value, visual.position.value);
        let theta = f64::from(visual.rotation.value).to_radians();
        let map = |u: f64, v: f64| {
            // local, then F, then S, then R, then translate.
            let (x, y) = ((u - 0.5) * base.0, (v - 0.5) * base.1);
            let (x, y) = (x * f(visual.flip.horizontal), y * f(visual.flip.vertical));
            let (x, y) = (x * f64::from(s.x), y * f64::from(s.y));
            let (x, y) = (
                x * theta.cos() - y * theta.sin(),
                x * theta.sin() + y * theta.cos(),
            );
            (
                x + canvas.0 / 2.0 + f64::from(p.x) * canvas.0,
                y + canvas.1 / 2.0 + f64::from(p.y) * canvas.1,
            )
        };
        let (o, ue, ve) = (map(0.0, 0.0), map(1.0, 0.0), map(0.0, 1.0));
        Affine2 {
            rows: [
                [(ue.0 - o.0) as f32, (ve.0 - o.0) as f32, o.0 as f32],
                [(ue.1 - o.1) as f32, (ve.1 - o.1) as f32, o.1 as f32],
            ],
        }
    }

    #[test]
    fn placement_is_position_plus_rotation_scale_flip_of_local() {
        let mut checked = 0;
        for rotation in [0.0, 30.0, 90.0, 135.0, -60.0, 720.0 + 10.0] {
            for scale in [(1.0, 1.0), (0.5, 2.0), (-1.5, 0.25)] {
                for position in [(0.0, 0.0), (0.3, -0.2)] {
                    for (horizontal, vertical) in [(false, false), (true, false), (true, true)] {
                        let visual = VisualProps {
                            rotation: app_core::props::Animated::constant(rotation),
                            scale: app_core::props::Animated::constant(Vec2 {
                                x: scale.0,
                                y: scale.1,
                            }),
                            position: app_core::props::Animated::constant(Vec2 {
                                x: position.0,
                                y: position.1,
                            }),
                            flip: Flip {
                                horizontal,
                                vertical,
                            },
                            ..VisualProps::default()
                        };
                        let layer = first_layer(colour_with(|v| *v = visual.clone()));
                        let expected = reference(&visual, (1920.0, 1080.0), (1920.0, 1080.0));
                        assert_near(corners(layer.transform), corners(expected));
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, 108);
    }

    #[test]
    fn colour_clips_and_placeholders_take_the_transform() {
        let mut clip = media_clip(
            100,
            Time::ZERO,
            long(1),
            MediaId(Uuid::from_u128(99)),
            Time::ZERO,
        );
        clip.visual.as_mut().unwrap().scale.value = Vec2 { x: 0.5, y: 0.5 };
        clip.visual.as_mut().unwrap().crop.value.left = 0.5;
        let layer = first_layer(clip);
        assert_eq!(
            layer.content,
            LayerContent::Placeholder(PlaceholderKind::Offline)
        );
        assert_eq!(layer.transform, Affine2::rect(480.0, 270.0, 960.0, 540.0));
        assert_eq!(layer.crop, CropInsets::default(), "no source to crop");
    }

    #[test]
    fn blur_backgrounds_refer_to_the_main_track_layer_with_fill() {
        // A 4:3 photo on the main track, cropped on the left and flipped, a colour overlay above.
        let mut main = media_clip(100, Time::ZERO, long(2), PHOTO, Time::ZERO);
        let visual = main.visual.as_mut().unwrap();
        visual.crop.value.left = 0.25;
        visual.flip.horizontal = true;
        visual.scale.value = Vec2 { x: 0.1, y: 0.1 };
        let mut project = project(
            vec![track(
                9,
                TrackKind::Video,
                vec![color_clip(101, Time::ZERO, long(4), Rgba8::BLACK)],
            )],
            track(10, TrackKind::Video, vec![main]),
            Vec::new(),
        );
        project.media = vec![with_id(samples::image(2), 51)];
        project.background = CanvasBackground::Blur { amount: 0.5 };
        let plan = build_plan(&project, Time::ZERO, FULL_HD, &mut NoText);
        let BackgroundPlan::Blur { amount, main } = plan.background else {
            panic!("{:?}", plan.background);
        };
        assert_eq!(amount, 0.5);
        let main = main.expect("the main-track layer");
        assert_eq!(main.layer, 0);
        assert_eq!(plan.layers[main.layer].clip.0.as_u128(), 100);
        // 3024 x 3024 visible: fill makes it 1920 square, mirrored, no scale.
        assert_eq!(main.transform.apply((0.0, 0.0)), (1920.0, -420.0));
        assert_eq!(main.transform.apply((1.0, 1.0)), (0.0, 1500.0));

        // No main-track clip at 3 s (only the overlay), or a hidden main track: black.
        let plan = build_plan(&project, long(3), FULL_HD, &mut NoText);
        assert_eq!(clip_ids(&plan), [101]);
        assert!(matches!(
            plan.background,
            BackgroundPlan::Blur { main: None, .. }
        ));
        project.tracks[1].hidden = true;
        let plan = build_plan(&project, Time::ZERO, FULL_HD, &mut NoText);
        assert!(matches!(
            plan.background,
            BackgroundPlan::Blur { main: None, .. }
        ));
    }

    #[test]
    fn image_backgrounds_are_drawn_with_fill() {
        let mut project = single(colour_with(|_| {}));
        project.background = CanvasBackground::Image { media: PHOTO };
        let plan = build_plan(&project, Time::ZERO, FULL_HD, &mut NoText);
        let BackgroundPlan::Image { content, transform } = plan.background else {
            panic!("{:?}", plan.background);
        };
        assert!(matches!(content, LayerContent::Image { media, .. } if media == PHOTO));
        // 4032 x 3024 with fill in 1920 x 1080: 1920 x 1440, centred.
        assert_eq!(transform, Affine2::rect(0.0, -180.0, 1920.0, 1440.0));
        // Media that is not in the project (an invalid project): the offline placeholder.
        project.background = CanvasBackground::Image {
            media: MediaId(Uuid::from_u128(99)),
        };
        assert_eq!(
            build_plan(&project, Time::ZERO, FULL_HD, &mut NoText).background,
            BackgroundPlan::Image {
                content: LayerContent::Placeholder(PlaceholderKind::Offline),
                transform: Affine2::rect(0.0, 0.0, 1920.0, 1080.0),
            }
        );
        let white = Rgba8::rgb(255, 255, 255);
        project.background = CanvasBackground::Color { color: white };
        assert_eq!(
            build_plan(&project, Time::ZERO, FULL_HD, &mut NoText).background,
            BackgroundPlan::Color(white)
        );
    }

    #[test]
    fn render_size_fits_caps_divides_and_rounds_to_even() {
        // Full, half, quarter of a canvas that fits.
        assert_eq!(render_size(FULL_HD, (2560, 1440), 1), (1920, 1080));
        assert_eq!(render_size(FULL_HD, (2560, 1440), 2), (960, 540));
        assert_eq!(render_size(FULL_HD, (2560, 1440), 4), (480, 270));
        // A 4K canvas in a 1280x720 preview composites at 1280x720 at most.
        assert_eq!(render_size((3840, 2160), (1280, 720), 1), (1280, 720));
        assert_eq!(render_size((3840, 2160), (1280, 720), 4), (320, 180));
        // Zoom 200 % of fit: the bounds double, still capped at the canvas.
        assert_eq!(render_size(FULL_HD, (1280 * 2, 720 * 2), 1), (1920, 1080));
        // Odd window sizes, portrait canvas, letterboxing on either axis.
        assert_eq!(render_size(FULL_HD, (1279, 719), 1), (1278, 718));
        assert_eq!(render_size((1080, 1920), (1001, 563), 1), (316, 562));
        assert_eq!(render_size((1080, 1920), (1001, 563), 2), (158, 280));
        assert_eq!(render_size(FULL_HD, (1001, 2000), 1), (1000, 562));
        // Odd canvas, degenerate bounds.
        assert_eq!(render_size((1921, 1081), (4000, 4000), 1), (1920, 1080));
        assert_eq!(render_size(FULL_HD, (0, 0), 1), (2, 2));
        assert_eq!(render_size(FULL_HD, (3, 3), 4), (2, 2));
    }

    /// The canonical project of the snapshot tests: a text track, a hidden overlay, two overlays
    /// (a portrait video with fill, a half-transparent image), the main track (a video clip then a
    /// colour clip) and an audio track. Fixed ids keep the snapshots stable.
    fn canonical() -> Project {
        let mut main_video = with_id(samples::video(1), 0x50);
        main_video.info.video.as_mut().unwrap().pixel_format = "yuv420p10le".into();
        let mut portrait = with_id(samples::video(2), 0x51);
        portrait.info.video.as_mut().unwrap().rotation = Rotation::Cw90;
        let image = with_id(samples::image(3), 0x52);
        let song = with_id(samples::audio(4), 0x53);

        let mut text = Clip::text("Title", Time::ZERO, long(6), "Hello");
        text.id = ClipId(Uuid::from_u128(0x100));
        let mut portrait_clip = media_clip(0x102, ms(1000), long(3), portrait.id, ms(500));
        portrait_clip.visual.as_mut().unwrap().fit = FitMode::Fill;
        let mut image_clip = media_clip(0x103, Time::ZERO, long(5), image.id, Time::ZERO);
        image_clip.visual.as_mut().unwrap().opacity.value = 0.5;
        let mut song_clip = media_clip(0x106, Time::ZERO, long(6), song.id, Time::ZERO);
        song_clip.visual = None;
        let link = LinkId(Uuid::from_u128(0x200));
        let mut main_clip = media_clip(0x104, Time::ZERO, long(4), main_video.id, ms(1250));
        main_clip.link = Some(link);

        let mut hidden = track(
            0x11,
            TrackKind::Video,
            vec![color_clip(
                0x101,
                Time::ZERO,
                long(6),
                Rgba8::rgb(255, 0, 0),
            )],
        );
        hidden.hidden = true;
        let mut project = project(
            vec![
                track(0x10, TrackKind::Text, vec![text]),
                hidden,
                track(0x12, TrackKind::Video, vec![portrait_clip]),
                track(0x13, TrackKind::Video, vec![image_clip]),
            ],
            track(
                0x14,
                TrackKind::Video,
                vec![
                    main_clip,
                    color_clip(0x105, long(4), long(2), Rgba8::rgb(0x20, 0x40, 0x60)),
                ],
            ),
            vec![track(0x15, TrackKind::Audio, vec![song_clip])],
        );
        project.media = vec![main_video, portrait, image, song];
        project.background = CanvasBackground::Color {
            color: Rgba8::rgb(0x10, 0x10, 0x10),
        };
        project
    }

    #[test]
    fn canonical_project_snapshots() {
        let project = canonical();
        let times = [
            ("t0_start", Time::ZERO),
            ("t1_all_overlays_mid_frame", ms(1500) + Time(1234)),
            ("t2_cut_to_colour", long(4)),
            ("t3_colour_only_image_ended", ms(5200)),
            ("t4_after_the_end", long(6)),
        ];
        for (name, t) in times {
            insta::assert_debug_snapshot!(name, build_plan(&project, t, (960, 540), &mut NoText));
        }
    }

    /// The canonical project with every visual property in use and a blurred background: the
    /// main video cropped, flipped and rotated, the portrait overlay scaled non-uniformly and
    /// moved, the image at stretch.
    #[test]
    fn transformed_project_snapshot() {
        let mut project = canonical();
        project.background = CanvasBackground::Blur { amount: 0.75 };
        let edit = |project: &mut Project, id: u128, edit: fn(&mut VisualProps)| {
            let clip = project
                .tracks
                .iter_mut()
                .flat_map(|t| t.clips.iter_mut())
                .find(|c| c.id.0.as_u128() == id)
                .expect("clip");
            edit(clip.visual.as_mut().expect("visual"));
        };
        edit(&mut project, 0x104, |v| {
            v.crop.value = CropInsets {
                left: 0.1,
                top: 0.05,
                right: 0.2,
                bottom: 0.0,
            };
            v.flip.horizontal = true;
            v.rotation.value = 15.0;
        });
        edit(&mut project, 0x102, |v| {
            v.scale.value = Vec2 { x: 0.5, y: 0.75 };
            v.position.value = Vec2 { x: -0.25, y: 0.1 };
            v.flip.vertical = true;
        });
        edit(&mut project, 0x103, |v| v.fit = FitMode::Stretch);
        insta::assert_debug_snapshot!(
            "t5_transformed_blur",
            build_plan(&project, ms(1500), (960, 540), &mut NoText)
        );
        // `app_core::placement::source_placement` gives media layers the same numbers (the
        // preview overlay and the follow command rely on it).
        let catalog = EffectCatalog::default();
        let plan = build_plan(&project, ms(1500), (960, 540), &mut NoText);
        let mut compared = 0;
        for layer in &plan.layers {
            let (_, clip) = project.clip(layer.clip).expect("clip");
            if let Some(placement) =
                app_core::placement::source_placement(&project, clip, plan.time, &catalog)
            {
                assert_eq!(placement.transform, layer.transform, "{:?}", layer.clip);
                assert_eq!(placement.crop, layer.crop);
                compared += 1;
            }
        }
        assert!(compared >= 2, "{compared} media layers compared");
    }

    /// Budget §13: `build_plan` for 1,000 clips on 20 tracks in at most 0.2 ms. Timing is only
    /// meaningful in a release build: `cargo test -p engine --release --lib render::plan`.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "timing needs a release build")]
    fn build_plan_meets_the_budget_for_1000_clips_on_20_tracks() {
        let media = with_id(samples::video(1), 0x50);
        let clip_length = long(2);
        let tracks: Vec<Track> = (0..20u128)
            .map(|t| {
                let clips = (0..50u128)
                    .map(|c| {
                        let start = Time(clip_length.flicks() * c as i64);
                        media_clip(t * 1000 + c, start, clip_length, media.id, Time::ZERO)
                    })
                    .collect();
                track(t, TrackKind::Video, clips)
            })
            .collect();
        let main = tracks[19].clone();
        let mut project = project(tracks[..19].to_vec(), main, Vec::new());
        project.media = vec![media];
        let runs = 2_000;
        let start = std::time::Instant::now();
        let mut layers = 0;
        for i in 0..runs {
            let t = Time(i64::from(i) * 50_000_000);
            layers += std::hint::black_box(build_plan(&project, t, FULL_HD, &mut NoText))
                .layers
                .len();
        }
        let per_plan = start.elapsed() / runs;
        println!("build_plan, 1,000 clips on 20 tracks: {per_plan:?} per plan ({layers} layers)");
        assert!(
            per_plan < std::time::Duration::from_micros(200),
            "{per_plan:?} per plan"
        );
    }

    fn title(id: u128, start: Time, duration: Time, content: &str) -> Clip {
        Clip::from(ClipFields {
            id: ClipId(Uuid::from_u128(id)),
            ..Clip::text(format!("Title {id}"), start, duration, content).into()
        })
    }

    /// The animation packages of the text plan tests: fade in/out, a looping combo and the
    /// typewriter reveal.
    fn text_animation_catalog() -> EffectCatalog {
        use app_core::effects::PackageSource;
        let package = |id: &str, slot: &str, extra: &str| {
            format!(
                r#"{{ "id": "{id}", "version": 1, "kind": "animation", "category": "other",
                    "name": {{ "en": "{id}" }},
                    "animation": {{ "slots": ["{slot}"], "defaultDurationMs": 500{extra} }} }}"#
            )
        };
        let fade = r#", "motion": { "opacity": [{ "p": 0.0, "v": 0.0 }, { "p": 1.0, "v": 1.0 }] }"#;
        let gone = r#", "motion": { "opacity": [{ "p": 0.0, "v": 1.0 }, { "p": 1.0, "v": 0.0 }] }"#;
        let grow = r#", "loop": true,
            "motion": { "scale": [{ "p": 0.0, "v": { "x": 1.0, "y": 1.0 } },
                                  { "p": 0.5, "v": { "x": 2.0, "y": 2.0 } },
                                  { "p": 1.0, "v": { "x": 1.0, "y": 1.0 } }] }"#;
        let (catalog, errors) = EffectCatalog::from_packages(vec![
            PackageSource::new("fade-in", package("fade-in", "in", fade)),
            PackageSource::new("fade-out", package("fade-out", "out", gone)),
            PackageSource::new("pulse", package("pulse", "combo", grow)),
            PackageSource::new(
                "typewriter",
                package("typewriter", "in", r#", "reveal": { "unit": "char" }"#),
            ),
        ]);
        assert!(errors.is_empty(), "{errors:?}");
        catalog
    }

    fn text_animation(id: &str, duration: Time) -> app_core::effects::ClipAnimation {
        app_core::effects::ClipAnimation {
            effect: EffectRef {
                id: id.parse().unwrap(),
                version: 1,
            },
            duration,
        }
    }

    /// A title "Hello" (0..2 s) on a text track over a black main track.
    fn titled(edit: impl FnOnce(&mut Clip)) -> Project {
        let mut clip = title(200, Time::ZERO, long(2), "Hello");
        edit(&mut clip);
        project(
            vec![track(2, TrackKind::Text, vec![clip])],
            track(
                1,
                TrackKind::Video,
                vec![color_clip(100, Time::ZERO, long(10), Rgba8::BLACK)],
            ),
            vec![],
        )
    }

    /// F2.18 evidence (design `text-advanced.md` §5.6): a title takes in, out and combo
    /// animations exactly like any clip with `visual`.
    #[test]
    fn text_clips_take_in_out_and_combo_animations() {
        let catalog = text_animation_catalog();
        let project = titled(|clip| {
            clip.animations.r#in = Some(text_animation("fade-in", ms(500)));
            clip.animations.out = Some(text_animation("fade-out", ms(500)));
        });
        let title_at = |project: &Project, t: Time| {
            build_plan_with(
                project,
                t,
                FULL_HD,
                &mut FixedMeasure(200.0, 50.0),
                &catalog,
            )
            .layers[1]
                .clone()
        };
        assert_eq!(title_at(&project, Time::ZERO).opacity, 0.0);
        // Frame-aligned times (30 fps): 200 ms is 0.4 of the in window, 1800 ms 0.6 of the out.
        assert!((title_at(&project, ms(200)).opacity - 0.4).abs() < 1e-6);
        assert_eq!(title_at(&project, ms(1000)).opacity, 1.0);
        assert!((title_at(&project, ms(1800)).opacity - 0.4).abs() < 1e-6);

        let project = titled(|clip| {
            clip.animations.combo = Some(text_animation("pulse", ms(1000)));
        });
        // Half-way through the loop the scale doubles about the centre.
        let layer = title_at(&project, ms(500));
        assert_eq!(layer.transform, Affine2::rect(760.0, 490.0, 400.0, 100.0));
        assert_eq!(
            title_at(&project, Time::ZERO).transform,
            Affine2::rect(860.0, 515.0, 200.0, 50.0)
        );
    }

    /// The typewriter reveal is evaluated in the plan (F2.20): whole chars over the in window,
    /// none after it.
    #[test]
    fn typewriter_reveal_in_the_plan() {
        let catalog = text_animation_catalog();
        let project = titled(|clip| {
            clip.animations.r#in = Some(text_animation("typewriter", long(1)));
        });
        let reveal = |t: Time| {
            let plan = build_plan_with(
                &project,
                t,
                FULL_HD,
                &mut FixedMeasure(200.0, 50.0),
                &catalog,
            );
            match &plan.layers[1].content {
                LayerContent::Text(text) => text.reveal,
                other => panic!("{other:?}"),
            }
        };
        let at_start = reveal(Time::ZERO).unwrap();
        assert_eq!(
            (at_start.unit, at_start.position, at_start.soft),
            (app_core::effects::RevealUnit::Char, 0.0, 0.0)
        );
        // "Hello" has 5 chars: half-way through the 1 s window 2.5 -> 2 whole chars.
        assert_eq!(reveal(ms(500)).unwrap().position, 2.0);
        assert_eq!(reveal(ms(999)).unwrap().position, 4.0);
        assert_eq!(reveal(long(1)), None, "the window is over");
        // Without the catalogue the package is unknown: no reveal.
        let plain = build_plan(&project, ms(500), FULL_HD, &mut FixedMeasure(200.0, 50.0));
        match &plain.layers[1].content {
            LayerContent::Text(text) => assert_eq!(text.reveal, None),
            other => panic!("{other:?}"),
        }
    }

    /// Stored rich-text spans reach the text layer unchanged (F2.14).
    #[test]
    fn rich_spans_reach_the_text_layer() {
        use app_core::text::{SpanStyle, TextSpan};
        let spans = vec![TextSpan {
            start: 1,
            end: 3,
            style: SpanStyle {
                weight: Some(700),
                ..SpanStyle::default()
            },
        }];
        let project = titled(|clip| {
            if let ClipSource::Text { spans: s, .. } = &mut clip.source {
                s.clone_from(&spans);
            }
        });
        let plan = build_plan(&project, ms(10), FULL_HD, &mut FixedMeasure(200.0, 50.0));
        match &plan.layers[1].content {
            LayerContent::Text(text) => assert_eq!(text.rich, spans),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn text_tracks_draw_titles_at_their_measured_size_above_the_main_track() {
        let main = track(
            1,
            TrackKind::Video,
            vec![color_clip(100, Time::ZERO, long(10), Rgba8::BLACK)],
        );
        let mut moved = title(201, Time::ZERO, long(10), "Moved");
        moved.visual.as_mut().unwrap().position.value = Vec2 { x: 0.25, y: 0.0 };
        moved.visual.as_mut().unwrap().scale.value = Vec2 { x: 2.0, y: 2.0 };
        moved.visual.as_mut().unwrap().fit = FitMode::Fill;
        let project = project(
            vec![
                track(3, TrackKind::Text, vec![moved]),
                track(
                    2,
                    TrackKind::Text,
                    vec![title(200, Time::ZERO, long(10), "Hi")],
                ),
            ],
            main,
            vec![],
        );
        let plan = build_plan(
            &project,
            Time::ZERO,
            FULL_HD,
            &mut FixedMeasure(200.0, 50.0),
        );
        assert_eq!(clip_ids(&plan), [100, 200, 201]);
        let hi = &plan.layers[1];
        assert_eq!(hi.transform, Affine2::rect(860.0, 515.0, 200.0, 50.0));
        assert_eq!(hi.crop, CropInsets::default());
        assert_eq!(
            hi.content,
            LayerContent::Text(TextLayer {
                content: "Hi".into(),
                style: app_core::TextStyle::default(),
                spans: Vec::new(),
                rich: Vec::new(),
                reveal: None,
            })
        );
        // Fit is ignored; scale and position apply about the centre.
        let moved = &plan.layers[2];
        assert_eq!(moved.transform, Affine2::rect(1240.0, 490.0, 400.0, 100.0));

        let mut hidden = project.clone();
        hidden.tracks[0].hidden = true;
        let plan = build_plan(&hidden, Time::ZERO, FULL_HD, &mut FixedMeasure(200.0, 50.0));
        assert_eq!(clip_ids(&plan), [100, 200]);
        // A text edit changes the plan; an unchanged title does not.
        let again = build_plan(
            &project,
            Time::ZERO,
            FULL_HD,
            &mut FixedMeasure(200.0, 50.0),
        );
        let mut edited = project.clone();
        if let ClipSource::Text { content, .. } = &mut edited.tracks[1].clips[0].source {
            content.push('!');
        }
        let changed = build_plan(&edited, Time::ZERO, FULL_HD, &mut FixedMeasure(200.0, 50.0));
        assert_eq!(
            again,
            build_plan(
                &project,
                Time::ZERO,
                FULL_HD,
                &mut FixedMeasure(200.0, 50.0)
            )
        );
        assert_ne!(again, changed);
    }

    /// The karaoke span (design `captions.md` §5.3): the word spoken at `t`, nothing between,
    /// before or after words, with the highlight off or without word timings.
    #[test]
    fn caption_tracks_highlight_the_spoken_word() {
        use app_core::captions::CaptionWord;

        let words = vec![
            CaptionWord {
                start: ms(0),
                end: ms(500),
                byte_start: 0,
                byte_end: 10,
            },
            CaptionWord {
                start: ms(700),
                end: ms(1200),
                byte_start: 11,
                byte_end: 19,
            },
        ];
        let mut caption = title(300, ms(1000), long(2), "Zażółć gęślą");
        if let ClipSource::Text {
            style,
            words: clip_words,
            ..
        } = &mut caption.source
        {
            style.highlight.enabled = true;
            style.highlight.box_enabled = true;
            *clip_words = words;
        }
        let main = track(1, TrackKind::Video, vec![]);
        let project = project(
            vec![track(2, TrackKind::Caption, vec![caption])],
            main,
            vec![],
        );
        let spans_at = |project: &Project, at: i64| -> Option<Vec<FillSpan>> {
            let plan = build_plan(project, ms(at), FULL_HD, &mut NoText);
            plan.layers.first().map(|layer| match &layer.content {
                LayerContent::Text(text) => text.spans.clone(),
                other => panic!("{other:?}"),
            })
        };
        let highlight = app_core::TextHighlight {
            enabled: true,
            box_enabled: true,
            ..app_core::TextHighlight::default()
        };
        let spoken = |range: Range<u32>| {
            vec![FillSpan {
                range,
                fill: TextFill {
                    color: highlight.color,
                    ..TextFill::default()
                },
                background: Some(highlight.box_color),
            }]
        };
        assert_eq!(spans_at(&project, 999), None, "before the clip");
        assert_eq!(spans_at(&project, 1000), Some(spoken(0..10)));
        assert_eq!(spans_at(&project, 1499), Some(spoken(0..10)));
        assert_eq!(spans_at(&project, 1600), Some(vec![]), "between words");
        assert_eq!(spans_at(&project, 1700), Some(spoken(11..19)));
        assert_eq!(spans_at(&project, 2500), Some(vec![]), "after the words");

        let mut off = project.clone();
        if let ClipSource::Text { style, .. } = &mut off.tracks[0].clips[0].source {
            style.highlight.enabled = false;
        }
        assert_eq!(spans_at(&off, 1000), Some(vec![]));
        let mut no_box = project.clone();
        if let ClipSource::Text { style, .. } = &mut no_box.tracks[0].clips[0].source {
            style.highlight.box_enabled = false;
        }
        assert_eq!(spans_at(&no_box, 1000).unwrap()[0].background, None);
        let mut untimed = project.clone();
        if let ClipSource::Text { words, .. } = &mut untimed.tracks[0].clips[0].source {
            words.clear();
        }
        assert_eq!(spans_at(&untimed, 1000), Some(vec![]));
        let mut hidden = project.clone();
        hidden.tracks[0].hidden = true;
        assert_eq!(
            spans_at(&hidden, 1000),
            None,
            "hidden captions are not drawn"
        );
    }

    #[test]
    fn a_text_layer_snapshot() {
        let main = track(1, TrackKind::Video, vec![]);
        let project = project(
            vec![track(
                2,
                TrackKind::Text,
                vec![title(200, Time::ZERO, long(3), "Zażółć")],
            )],
            main,
            vec![],
        );
        insta::assert_debug_snapshot!(build_plan(
            &project,
            Time::ZERO,
            (960, 540),
            &mut FixedMeasure(320.0, 90.0)
        ));
    }

    /// A catalog with one filter (`look`, mix on) and one adjust-kind package (`tone`).
    fn look_catalog() -> EffectCatalog {
        use app_core::effects::PackageSource;
        let package = |id: &str, kind: &str, category: &str, extra: &str| {
            let mut source = PackageSource::new(
                id,
                format!(
                    r#"{{"id":"{id}","version":1,"kind":"{kind}","category":"{category}"{extra},
                    "name":{{"en":"{id}"}},"params":[{{"id":"amount","type":"float",
                    "default":0.5,"min":0,"max":1,"name":{{"en":"Amount"}}}}]}}"#
                ),
            );
            source.shader = Some(
                "fn fx_main(uv: vec2<f32>) -> vec4<f32> { return fx_sample(src, uv); }".into(),
            );
            source
        };
        let (catalog, errors) = EffectCatalog::from_packages(vec![
            package("look", "filter", "warm", ""),
            package("tone", "adjust", "adjust", r#","mix":false"#),
        ]);
        assert!(errors.is_empty(), "{errors:?}");
        catalog
    }

    fn instance(id: u128, effect: &str, mix: f32) -> app_core::effects::EffectInstance {
        app_core::effects::EffectInstance::new(
            app_core::effects::EffectInstanceId(Uuid::from_u128(id)),
            EffectRef {
                id: effect.parse().unwrap(),
                version: 1,
            },
            &app_core::effects::EffectSettings {
                mix: Some(mix),
                ..Default::default()
            },
        )
    }

    #[test]
    fn clip_effects_become_passes_and_bypass_leaves_them_out() {
        let catalog = look_catalog();
        let mut clip = color_clip(100, Time::ZERO, long(4), Rgba8::BLACK);
        let mut disabled = instance(2, "look", 1.0);
        disabled.enabled = false;
        clip.effects = vec![
            instance(1, "look", 0.75),
            disabled,
            instance(3, "look", 0.0),
            instance(4, "tone", 0.0),
            instance(5, "missing-package", 1.0),
        ];
        let project = project(
            Vec::new(),
            track(10, TrackKind::Video, vec![clip]),
            Vec::new(),
        );
        let plan = build_plan_with(&project, long(1), FULL_HD, &mut NoText, &catalog);
        let passes = &plan.layers[0].effects;
        // Disabled, zero-mix and missing instances are left out; `tone` ignores mix.
        assert_eq!(passes.len(), 2);
        assert_eq!(passes[0].effect.id.as_str(), "look");
        assert_eq!(passes[0].mix, 0.75);
        assert_eq!(passes[0].params.len(), 16);
        assert_eq!(
            f32::from_le_bytes(passes[0].params[0..4].try_into().unwrap()),
            0.5
        );
        assert!((passes[0].progress - 0.25).abs() < 1e-6);
        assert_eq!(passes[0].frame, 30);
        assert_eq!(passes[1].effect.id.as_str(), "tone");
        assert_eq!(passes[1].mix, 1.0);

        let bypass = build_plan_options(
            &project,
            long(1),
            FULL_HD,
            &mut NoText,
            &catalog,
            PlanOptions { bypass_looks: true },
        );
        assert!(bypass.layers[0].effects.is_empty());
    }

    #[test]
    fn an_adjustment_clip_is_a_canvas_layer_above_the_tracks_below() {
        let catalog = look_catalog();
        let mut adjustment = Clip::from(ClipFields {
            id: ClipId(Uuid::from_u128(101)),
            ..Clip::adjustment("Adjustment", Time::ZERO, long(2)).into()
        });
        adjustment.effects = vec![instance(1, "tone", 1.0)];
        let mut empty = Clip::from(ClipFields {
            id: ClipId(Uuid::from_u128(102)),
            ..Clip::adjustment("Empty", long(2), long(2)).into()
        });
        empty.effects.clear();
        let project = project(
            vec![track(11, TrackKind::Adjustment, vec![adjustment, empty])],
            track(
                10,
                TrackKind::Video,
                vec![color_clip(100, Time::ZERO, long(4), Rgba8::BLACK)],
            ),
            Vec::new(),
        );
        let plan = build_plan_with(&project, long(1), FULL_HD, &mut NoText, &catalog);
        assert_eq!(clip_ids(&plan), [100, 101]);
        assert!(matches!(plan.layers[1].content, LayerContent::Adjustment));
        assert_eq!(plan.layers[1].effects.len(), 1);
        // Without passes (no effects) the adjustment clip draws nothing.
        let later = build_plan_with(&project, long(3), FULL_HD, &mut NoText, &catalog);
        assert_eq!(clip_ids(&later), [100]);
        // The before/after split leaves adjustment layers out.
        let bypass = build_plan_options(
            &project,
            long(1),
            FULL_HD,
            &mut NoText,
            &catalog,
            PlanOptions { bypass_looks: true },
        );
        assert_eq!(clip_ids(&bypass), [100]);
    }

    /// A catalogue with the transition `dissolve` (one float parameter) and the out animation
    /// `fade-out`.
    fn transition_catalog() -> EffectCatalog {
        use app_core::effects::PackageSource;
        let mut dissolve = PackageSource::new(
            "dissolve",
            r#"{"id":"dissolve","version":1,"kind":"transition","category":"basic",
            "name":{"en":"Dissolve"},"params":[{"id":"softness","type":"float","default":0.25,
            "min":0,"max":1,"name":{"en":"Softness"}}],"transition":{"defaultDurationMs":500}}"#,
        );
        dissolve.shader =
            Some("fn fx_main(uv: vec2<f32>) -> vec4<f32> { return fx_sample(src_b, uv); }".into());
        let fade = PackageSource::new(
            "fade-out",
            r#"{"id":"fade-out","version":1,"kind":"animation","category":"fade",
            "name":{"en":"Fade out"},"animation":{"slots":["out"],"defaultDurationMs":500,
            "motion":{"opacity":[{"p":0.0,"v":1.0},{"p":1.0,"v":0.0}]}}}"#,
        );
        let (catalog, errors) = EffectCatalog::from_packages(vec![dissolve, fade]);
        assert!(errors.is_empty(), "{errors:?}");
        catalog
    }

    fn transition(effect: &str, duration: Time) -> app_core::Transition {
        app_core::Transition {
            effect: EffectRef {
                id: effect.parse().unwrap(),
                version: 1,
            },
            duration,
            params: Default::default(),
        }
    }

    /// The 5 s sample video on the main track: clip 0x104 at 0..2 s from source `left_in`, clip
    /// 0x105 at 2..4 s from source `right_in`, a 1 s `dissolve` on the cut at 2 s.
    fn transition_project(left_in: Time, right_in: Time) -> Project {
        let video = with_id(samples::video(1), 0x50);
        let mut left = media_clip(0x104, Time::ZERO, long(2), video.id, left_in);
        left.transition = Some(transition("dissolve", long(1)));
        let right = media_clip(0x105, long(2), long(2), video.id, right_in);
        let mut project = project(
            Vec::new(),
            track(0x14, TrackKind::Video, vec![left, right]),
            Vec::new(),
        );
        project.media = vec![video];
        project.validate().expect("valid");
        project
    }

    fn sample_time(layer: &LayerPlan) -> Time {
        match layer.content {
            LayerContent::Video { sample_time, .. } => sample_time,
            ref other => panic!("not a video layer: {other:?}"),
        }
    }

    const HALF_FRAME: Time = Time(SECOND / 60);

    #[test]
    fn a_transition_draws_both_sides_with_their_handles() {
        let catalog = transition_catalog();
        let project = transition_project(long(1), ms(2500));
        let frame = |n: i64| Time::from_frames(n, FrameRate::FPS_30);
        // Before the window: the left clip alone.
        let before = build_plan_with(&project, ms(1400), FULL_HD, &mut NoText, &catalog);
        assert_eq!(clip_ids(&before), [0x104]);
        assert!(before.transitions.is_empty());

        // Frame 48 (1.6 s): 0.1 s into the window [1.5 s, 2.5 s).
        let plan = build_plan_with(&project, frame(48), FULL_HD, &mut NoText, &catalog);
        assert_eq!(clip_ids(&plan), [0x104, 0x105]);
        let [transition] = plan.transitions.as_slice() else {
            panic!("one transition: {:?}", plan.transitions);
        };
        assert_eq!((transition.from, transition.to), (0, 1));
        assert!(!transition.after_cut);
        assert_eq!(transition.cut_layer(), 0);
        assert_eq!(transition.pass.effect.id.as_str(), "dissolve");
        assert!((transition.pass.progress - 0.1).abs() < 1e-6);
        assert!((transition.pass.time - 0.1).abs() < 1e-6);
        assert_eq!(transition.pass.frame, 3);
        assert_eq!(transition.pass.mix, 1.0);
        assert_eq!(
            f32::from_le_bytes(transition.pass.params[0..4].try_into().unwrap()),
            0.25
        );
        // The left side plays its own range; the right side its handle 0.4 s before its start.
        assert_eq!(sample_time(&plan.layers[0]), ms(2600) + HALF_FRAME);
        assert_eq!(sample_time(&plan.layers[1]), ms(2100) + HALF_FRAME);

        // Frame 69 (2.3 s): after the cut, the left side runs on into its handle.
        let plan = build_plan_with(&project, frame(69), FULL_HD, &mut NoText, &catalog);
        assert!(plan.transitions[0].after_cut);
        assert_eq!(plan.transitions[0].cut_layer(), 1);
        assert_eq!(sample_time(&plan.layers[0]), ms(3300) + HALF_FRAME);
        assert_eq!(sample_time(&plan.layers[1]), ms(2800) + HALF_FRAME);

        // The window ends at 2.5 s: the right clip alone.
        let after = build_plan_with(&project, ms(2500), FULL_HD, &mut NoText, &catalog);
        assert_eq!(clip_ids(&after), [0x105]);
        assert!(after.transitions.is_empty());
    }

    #[test]
    fn without_handle_media_a_side_holds_its_edge_frame() {
        let catalog = transition_catalog();
        // The left clip ends at the media's end (source 3..5 s), the right one starts at 0.
        let project = transition_project(long(3), Time::ZERO);
        let frame = |n: i64| Time::from_frames(n, FrameRate::FPS_30);
        for n in 45..60 {
            let plan = build_plan_with(&project, frame(n), FULL_HD, &mut NoText, &catalog);
            assert_eq!(plan.transitions.len(), 1, "frame {n}");
            assert_eq!(sample_time(&plan.layers[1]), Time::ZERO, "frame {n}");
        }
        let last = long(5) - Time(1);
        for n in 60..75 {
            let plan = build_plan_with(&project, frame(n), FULL_HD, &mut NoText, &catalog);
            assert_eq!(plan.transitions.len(), 1, "frame {n}");
            assert_eq!(sample_time(&plan.layers[0]), last, "frame {n}");
        }
        // Progress still runs over the whole window.
        let plan = build_plan_with(&project, frame(72), FULL_HD, &mut NoText, &catalog);
        assert!((plan.transitions[0].pass.progress - 0.9).abs() < 1e-6);
    }

    #[test]
    fn in_the_handle_keyframes_hold_and_animations_do_not_run() {
        let catalog = transition_catalog();
        let mut project = transition_project(long(1), ms(2500));
        let main = project.main_index().unwrap();
        let left = &mut project.tracks[main].clips[0];
        // Opacity keyed 0.2 at the start and 0.6 at the end; a 0.5 s fade-out animation.
        left.visual.as_mut().unwrap().opacity = app_core::props::Animated {
            value: 1.0,
            keyframes: vec![
                app_core::props::Keyframe {
                    time: Time::ZERO,
                    value: 0.2,
                    easing: app_core::props::Easing::Linear,
                },
                app_core::props::Keyframe {
                    time: long(2),
                    value: 0.6,
                    easing: app_core::props::Easing::Linear,
                },
            ],
        };
        left.animations.out = Some(app_core::effects::ClipAnimation {
            effect: EffectRef {
                id: "fade-out".parse().unwrap(),
                version: 1,
            },
            duration: ms(500),
        });
        let opacity = |t: Time| {
            build_plan_with(&project, t, FULL_HD, &mut NoText, &catalog).layers[0].opacity
        };
        // 1.8 s: inside the clip, keyframes 0.56 times the animation at 0.6 of its window (0.4).
        assert!(
            (opacity(ms(1800)) - 0.224).abs() < 1e-5,
            "{}",
            opacity(ms(1800))
        );
        // 2.2 s: in the handle the keyframes hold their end value and the animation is off.
        assert!((opacity(ms(2200)) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn an_unusable_transition_is_a_plain_cut() {
        let catalog = transition_catalog();
        let at = |project: &Project, t: Time| {
            let plan = build_plan_with(project, t, FULL_HD, &mut NoText, &catalog);
            assert!(plan.transitions.is_empty());
            clip_ids(&plan)
        };
        let mut project = transition_project(long(1), ms(2500));
        let main = project.main_index().unwrap();
        // Unknown package.
        project.tracks[main].clips[0].transition = Some(transition("unknown", long(1)));
        assert_eq!(at(&project, ms(1900)), [0x104]);
        assert_eq!(at(&project, ms(2100)), [0x105]);
        // A package of another kind.
        project.tracks[main].clips[0].transition = Some(transition("fade-out", long(1)));
        assert_eq!(at(&project, ms(1900)), [0x104]);
        // A newer version than installed.
        let mut newer = transition("dissolve", long(1));
        newer.effect.version = 2;
        project.tracks[main].clips[0].transition = Some(newer);
        assert_eq!(at(&project, ms(1900)), [0x104]);
        // A value that does not fit.
        let mut invalid = transition("dissolve", long(1));
        invalid.params.insert(
            "softness".into(),
            app_core::effects::ParamValue::Number(4.0),
        );
        project.tracks[main].clips[0].transition = Some(invalid);
        assert_eq!(at(&project, ms(2100)), [0x105]);
        // Without a catalogue (`build_plan`): a plain cut too.
        let project = transition_project(long(1), ms(2500));
        let plan = build_plan(&project, ms(1900), FULL_HD, &mut NoText);
        assert_eq!(clip_ids(&plan), [0x104]);
    }

    #[test]
    fn a_blurred_background_follows_the_side_a_cut_would_show() {
        let catalog = transition_catalog();
        let mut project = transition_project(long(1), ms(2500));
        project.background = CanvasBackground::Blur { amount: 0.5 };
        let main_of = |t: Time| match build_plan_with(&project, t, FULL_HD, &mut NoText, &catalog)
            .background
        {
            BackgroundPlan::Blur {
                main: Some(main), ..
            } => main.layer,
            other => panic!("{other:?}"),
        };
        assert_eq!(main_of(ms(1900)), 0);
        assert_eq!(main_of(ms(2100)), 1);
    }

    #[test]
    fn a_transition_snapshot() {
        let catalog = transition_catalog();
        let project = transition_project(long(1), ms(2500));
        insta::assert_debug_snapshot!(
            "t6_transition",
            build_plan_with(&project, ms(2100), (960, 540), &mut NoText, &catalog)
        );
    }

    /// The media layers of `plan` with the ones inside compounds, bottom to top.
    fn media_layers(plan: &RenderPlan) -> Vec<(MediaId, Time, Pace)> {
        let mut found = Vec::new();
        for layer in &plan.layers {
            match &layer.content {
                LayerContent::Video {
                    media,
                    sample_time,
                    pace,
                    ..
                } => found.push((*media, *sample_time, *pace)),
                LayerContent::Compound(nested) => found.extend(media_layers(nested)),
                _ => {}
            }
        }
        found
    }

    /// Two videos, one of them from frame 7 on, a third of a frame into its source.
    fn two_videos() -> Project {
        let videos = [1, 2].map(|n| with_id(samples::video(n), 50 + u128::from(n)));
        let frame = FrameRate::FPS_30.frame_duration().flicks();
        let clip = |id, at: i64, video: &MediaAsset, source| {
            media_clip(id, Time(at * frame), long(2), video.id, Time(source))
        };
        let mut project = project(
            vec![track(
                10,
                TrackKind::Video,
                vec![clip(100, 7, &videos[0], frame / 3)],
            )],
            track(11, TrackKind::Video, vec![clip(101, 0, &videos[1], SECOND)]),
            Vec::new(),
        );
        project.media = videos.into();
        project
    }

    fn combined(project: &Project) -> (Project, ClipId) {
        use app_core::command::{CombineClips, Command};
        let clips = project.clips().map(|c| c.id).collect();
        let mut command = CombineClips::new(clips, "Compound");
        let mut combined = project.clone();
        command.apply(&mut combined).expect("combine");
        (combined, command.clip_id())
    }

    #[test]
    fn a_compound_at_1x_samples_exactly_what_its_clips_would() {
        let plain = two_videos();
        let (once, compound) = combined(&plain);
        let (twice, _) = combined(&once);
        for frame in 0..70 {
            let t = Time::from_frames(frame, FrameRate::FPS_30);
            let at = |project| build_plan(project, t, FULL_HD, &mut NoText);
            let expected = media_layers(&at(&plain));
            assert_eq!(media_layers(&at(&once)), expected, "frame {frame}");
            assert_eq!(media_layers(&at(&twice)), expected, "nested, frame {frame}");
        }
        let plan = build_plan(&once, long(1), FULL_HD, &mut NoText);
        assert_eq!(clip_ids(&plan), [compound.0.as_u128()], "one layer");
        let LayerContent::Compound(nested) = &plan.layers[0].content else {
            panic!("a compound");
        };
        assert_eq!(nested.render_size, plan.render_size);
        assert_eq!(nested.background, BackgroundPlan::Color(TRANSPARENT));
    }

    #[test]
    fn the_pace_inside_a_compound_is_its_own_times_the_compounds() {
        let (mut project, id) = combined(&two_videos());
        let main = project.main_index().unwrap();
        let compound = &mut project.tracks[main].clips[0];
        assert_eq!(compound.id, id);
        let ClipSource::Compound { speed, reverse, .. } = &mut compound.source else {
            panic!("a compound");
        };
        *speed = app_core::Speed::new(200).unwrap();
        *reverse = true;
        compound.duration = long(1);
        let plan = build_plan(&project, ms(500), FULL_HD, &mut NoText);
        let layers = media_layers(&plan);
        assert_eq!(layers.len(), 2);
        let twice = Pace::Reverse {
            speed: app_core::Speed::new(200).unwrap(),
        };
        assert!(layers.iter().all(|(_, _, pace)| *pace == twice));
    }

    // ---- mattes (task 0930) --------------------------------------------------------------------

    fn matte_catalog() -> EffectCatalog {
        let package = |id: &str, manifest: &str, shader: &str| {
            let mut source = app_core::effects::PackageSource::new(id, manifest);
            source.shader = Some(shader.into());
            source
        };
        let (catalog, errors) = EffectCatalog::from_packages(vec![
            package(
                "cutout",
                include_str!("../../../../effects/cutout/effect.json"),
                include_str!("../../../../effects/cutout/shader.wgsl"),
            ),
            package(
                "person-trail",
                include_str!("../../../../effects/person-trail/effect.json"),
                include_str!("../../../../effects/person-trail/shader.wgsl"),
            ),
        ]);
        assert!(errors.is_empty(), "{errors:?}");
        catalog
    }

    /// Ten seconds of the 1x video from 5 s, at 30 fps, with `effects`.
    fn cut_out(effects: &[&str], edit: impl FnOnce(&mut Clip)) -> Project {
        let mut media = with_id(samples::video(1), 0x50);
        media.info.duration = Some(long(60));
        let mut clip = media_clip(100, Time::ZERO, long(10), media.id, long(5));
        clip.effects = effects
            .iter()
            .enumerate()
            .map(|(n, id)| instance(900 + n as u128, id, 1.0))
            .collect();
        edit(&mut clip);
        let main = track(10, TrackKind::Video, vec![clip]);
        let mut project = project(Vec::new(), main, Vec::new());
        project.settings.frame_rate = FrameRate::FPS_30;
        project.media = vec![media];
        project
    }

    fn matte_layers(project: &Project, t: Time) -> Vec<LayerPlan> {
        build_plan_with(project, t, FULL_HD, &mut NoText, &matte_catalog()).layers
    }

    fn matte_at(project: &Project, t: Time) -> MattePlan {
        let mut layers = matte_layers(project, t);
        assert_eq!(layers.len(), 1);
        layers.remove(0).matte.expect("a matte")
    }

    #[test]
    fn a_layer_with_a_matte_snapshot() {
        let project = cut_out(&["cutout", "person-trail"], |_| {});
        insta::assert_debug_snapshot!(matte_layers(&project, ms(200)));
    }

    #[test]
    fn matte_times_follow_the_picture() {
        let project = cut_out(&["cutout", "person-trail"], |_| {});
        let whole = matte_at(&project, long(4));
        let [layer] = &matte_layers(&project, long(4))[..] else {
            panic!("one layer");
        };
        assert_eq!(whole.time, sample_time(layer));
        assert!(!whole.between);
        // 0.48 s back, 0.08 s apart.
        let back: Vec<Time> = (1..=6).map(|n| whole.time - ms(80 * n)).collect();
        assert_eq!(whole.history, back);
        // Only the trail reads them.
        assert!(
            matte_at(&cut_out(&["cutout"], |_| {}), long(4))
                .history
                .is_empty()
        );

        // A split changes nothing, also right after it: the earlier ones come from the handle.
        let mut split = project.clone();
        app_core::command::Command::apply(
            &mut app_core::command::SplitClips::new(vec![ClipId(Uuid::from_u128(100))], long(4)),
            &mut split,
        )
        .unwrap();
        for t in [long(4), ms(4200), ms(3900)] {
            assert_eq!(matte_at(&split, t), matte_at(&project, t), "{t:?}");
        }

        // Twice the speed: twice as far apart. Backwards: later in the media.
        let source = |speed: u16, reverse| ClipSource::Media {
            media: project.media[0].id,
            source_in: long(5),
            speed: app_core::Speed::new(speed).unwrap(),
            reverse,
            loop_len: None,
            curve: None,
        };
        let fast = cut_out(&["person-trail"], |clip| clip.source = source(200, false));
        let fast = matte_at(&fast, long(4));
        assert_eq!(fast.history[1], fast.time - ms(320));
        let back = cut_out(&["person-trail"], |clip| clip.source = source(100, true));
        let back = matte_at(&back, long(4));
        assert_eq!(back.history[1], back.time + ms(160));
    }

    #[test]
    fn a_trail_is_short_where_the_media_starts_and_absent_on_stills() {
        let start = cut_out(&["person-trail"], |clip| {
            clip.source = ClipSource::media_at(MediaId(Uuid::from_u128(0x50)), Time::ZERO);
        });
        // Held at the first frame.
        assert_eq!(matte_at(&start, Time::ZERO).history, [Time::ZERO]);
        let few = matte_at(&start, ms(200)).history;
        assert!((2..=3).contains(&few.len()), "{few:?}");
        let freeze = cut_out(&["person-trail"], |clip| {
            clip.source = ClipSource::Freeze {
                media: MediaId(Uuid::from_u128(0x50)),
                source_time: long(9),
            };
        });
        let matte = matte_at(&freeze, long(4));
        assert_eq!((matte.time, matte.history), (long(9), Vec::new()));
    }

    #[test]
    fn mixed_frames_mix_their_mattes() {
        let slow = |interpolation| {
            cut_out(&["cutout"], |clip| {
                clip.source = ClipSource::Media {
                    media: MediaId(Uuid::from_u128(0x50)),
                    source_in: long(5),
                    speed: app_core::Speed::new(50).unwrap(),
                    reverse: false,
                    loop_len: None,
                    curve: None,
                };
                clip.visual.as_mut().unwrap().frame_fx.interpolation = interpolation;
            })
        };
        use app_core::frame_fx::FrameInterpolation;
        let blended = slow(FrameInterpolation::Blend);
        assert!(matte_at(&blended, long(1)).between);
        assert!(!matte_at(&slow(FrameInterpolation::Off), long(1)).between);
    }

    #[test]
    fn a_layer_without_a_matte_loses_the_passes_that_read_it() {
        let passes = |edit: fn(&mut Clip)| {
            let project = cut_out(&["cutout", "person-trail"], edit);
            let mut layers = matte_layers(&project, long(1));
            let layer = layers.remove(0);
            assert_eq!(layer.matte, None);
            layer.effects.len()
        };
        assert_eq!(
            passes(
                |clip| clip.source = Clip::color("C", Time::ZERO, long(1), Rgba8::BLACK)
                    .source
                    .clone()
            ),
            0
        );
        assert_eq!(
            passes(|clip| clip.effects.iter_mut().for_each(|e| e.enabled = false)),
            0
        );
        // An adjustment clip has no picture of its own: nothing is left of it.
        let mut project = cut_out(&[], |_| {});
        let mut look = Clip::adjustment("A", Time::ZERO, long(1));
        look.effects = vec![instance(1, "cutout", 1.0)];
        project
            .tracks
            .insert(0, track(2, TrackKind::Adjustment, vec![look]));
        assert_eq!(matte_layers(&project, ms(500)).len(), 1);
    }

    /// The preview renders smaller than the export and asks for the same mattes.
    #[test]
    fn the_render_size_does_not_change_the_mattes() {
        let project = cut_out(&["cutout", "person-trail"], |_| {});
        for t in [ms(33), ms(3990), long(4)] {
            let small =
                build_plan_with(&project, t, (640, 360), &mut NoText, &matte_catalog()).layers;
            assert_eq!(small[0].matte, matte_layers(&project, t)[0].matte);
        }
    }

    /// Whatever a plan reads is in [`crate::media::mattes::needed`], so the job makes it and the
    /// pins keep it.
    #[test]
    fn every_matte_of_a_plan_is_needed() {
        use crate::media::mattes::{chunk_of, needed};
        let source = |speed: u16, reverse, at: Time| ClipSource::Media {
            media: MediaId(Uuid::from_u128(0x50)),
            source_in: at,
            speed: app_core::Speed::new(speed).unwrap(),
            reverse,
            loop_len: None,
            curve: None,
        };
        let cases = [
            (100, false, long(5)),
            (100, true, ms(7990)),
            (250, false, ms(120)),
            (250, true, long(8)),
            (33, false, ms(3999)),
            (33, true, ms(4001)),
            (50, false, long(8)),
        ];
        use app_core::frame_fx::FrameInterpolation;
        let blend = [FrameInterpolation::default(), FrameInterpolation::Blend];
        for ((speed, reverse, at), mix) in cases.iter().flat_map(|c| blend.map(|b| (*c, b))) {
            let project = cut_out(&["person-trail"], |clip| {
                clip.source = source(speed, reverse, at);
                clip.visual.as_mut().unwrap().frame_fx.interpolation = mix;
            });
            let clip = &project.tracks[0].clips[0];
            let need = needed(&project, clip, &matte_catalog()).unwrap();
            for frame in 0..300 {
                let matte = matte_at(&project, Time::from_frames(frame, FrameRate::FPS_30));
                assert_eq!((matte.key, matte.step), (need.key, need.step));
                let next = matte.between.then(|| matte.time + matte.step);
                for time in matte
                    .history
                    .iter()
                    .copied()
                    .chain([matte.time])
                    .chain(next)
                {
                    assert!(
                        need.chunks.contains(&chunk_of(time)),
                        "{speed} {reverse} frame {frame}: {time:?} not in {need:?}"
                    );
                }
            }
        }
    }
}
