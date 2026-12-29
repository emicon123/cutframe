//! GPU rendering with wgpu: the render graph of `docs/design/render-graph.md`.
//!
//! [`build_plan`] (pure) says what a project frame contains; [`Compositor`] draws it into an
//! `Rgba16Float` canvas. The preview presents the canvas into its window
//! (`crate::preview`), [`OfflineRenderer`] reads it back or hands it to an encoder. The preview
//! alone draws editing chrome over the presented picture (`overlay`).

pub mod compositor;
pub(crate) mod convert;
#[cfg(test)]
mod convert_parity;
pub mod frames;
pub mod fx;
mod gpu;
mod matte;
pub mod offline;
mod offscreen;
pub mod overlay;
pub mod plan;
pub(crate) mod present;
mod retime;
pub mod sample;
pub mod segments;
#[cfg(test)]
mod timing;
pub mod view;

pub use compositor::{
    CANVAS_FORMAT, CacheBudget, Compositor, CompositorConfig, MissingLayers, RenderOutcome,
    StepTimes, create_canvas,
};
pub use convert::{AlphaMode, ConvertParams, TransferPath};
pub use frames::{
    FetchPolicy, FrameId, FrameLookup, FrameProvider, FrameRef, FrameSpan, Pace, PlaceholderKind,
};
pub use fx::LutStore;
pub use gpu::{AdapterMode, DeviceKind, FallbackReason, GpuContext, GpuError, GpuInfo};
pub use offline::{
    FailedMedia, OfflineOptions, OfflineRenderer, OutputFormat, RenderError, RenderedFrame,
};
pub(crate) use offscreen::{MAP_CALLBACK_TIMEOUT, Readback};
pub use offscreen::{OUTPUT_FORMAT, OffscreenFrame};
pub use overlay::{
    CanvasGuides, CutoutTarget, FaceMark, FacesTarget, Guide, LayoutCutout, LayoutFace,
    LayoutHandles, LayoutLayer, LayoutMask, LayoutRegion, MASK_EFFECT, MaskTarget, PreviewLayout,
    PreviewOverlay, RegionBox, RegionTarget, layout as preview_layout, tessellate_guides,
};
pub use plan::{
    Affine2, BackgroundPlan, BlurSource, EffectPass, FillSpan, FixedMeasure, LayerContent,
    LayerPlan, MattePlan, NoText, PlanOptions, RenderPlan, TextLayer, TextMeasure, TransitionPlan,
    build_plan, build_plan_options, build_plan_with, render_size,
};
pub use sample::{
    PICK_LONG_SIDE, SAMPLE_FRAMES, SAMPLE_WIDTH, SampledFrame, pick_color, pick_project,
    sample_clip,
};
pub use view::{
    MAX_ZOOM_PERCENT, MIN_ZOOM_PERCENT, PreviewQuality, PreviewView, PreviewZoom, present_rect,
    preview_render_size,
};
