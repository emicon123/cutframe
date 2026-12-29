//! Editing chrome over the preview (task 0360, `docs/design/preview-manipulation.md` §5;
//! ADR-0005 amendment 2026-11-22 §4): the **layout** of the frame on screen that the UI
//! hit-tests and computes drags with, and the **overlay** the engine draws over the picture
//! (selection outlines, corner and rotation handles, snapping guides, and the motion path of a
//! clip with keyframed position, F2.61).
//!
//! - [`layout`] (pure) maps every layer's visible quad and pivot ([`LayerPlan::visible_quad`],
//!   [`LayerPlan::pivot`]) from canvas pixels into preview-window pixels through the present
//!   rectangle (`super::view::present_rect`, which already accounts for the render size, zoom,
//!   pan and the window size), and decides which clip gets handles.
//! - [`tessellate`] (pure) turns a layout and the UI's [`PreviewOverlay`] into solid-colour
//!   triangles in window pixels.
//! - [`OverlayPass`] draws them into the preview surface after the present pass
//!   (`LoadOp::Load`). It exists only in the preview's present path: the compositor, the offline
//!   output pass and `OfflineRenderer` never draw it, so export and golden frames cannot contain
//!   it.
//!
//! Sizes of lines and handles are in logical (CSS) pixels times [`PreviewOverlay::pixel_ratio`].
//!
//! [`LayerPlan::visible_quad`]: super::plan::LayerPlan::visible_quad
//! [`LayerPlan::pivot`]: super::plan::LayerPlan::pivot

use app_core::{ClipId, Project};
use bytemuck::{Pod, Zeroable};

use super::plan::RenderPlan;

mod cutout;
mod extras;
mod region;
pub use cutout::{CutoutTarget, LayoutCutout};
pub use extras::{CanvasGuides, LayoutMask, MASK_EFFECT, MaskTarget};
pub use region::{FaceMark, FacesTarget, LayoutFace, LayoutRegion, RegionBox, RegionTarget};

const SHADER: &str = include_str!("shaders/overlay.wgsl");

/// A point in preview-window pixels (physical, origin at the window's top left, `y` down).
pub type Point = (f32, f32);

/// Smallest accepted [`PreviewOverlay::pixel_ratio`].
pub const MIN_PIXEL_RATIO: f32 = 0.5;
/// Largest accepted [`PreviewOverlay::pixel_ratio`].
pub const MAX_PIXEL_RATIO: f32 = 8.0;
/// At most this many guides are drawn; more are ignored.
pub const MAX_GUIDES: usize = 32;
/// At most this many face boxes are drawn; more are ignored.
pub const MAX_FACES: usize = 256;
/// At most this many points of a brush stroke are drawn; more are ignored.
pub const MAX_STROKE_POINTS: usize = 1024;
/// Distance of the rotation handle from the midpoint of the layer's top edge, logical pixels.
pub const ROTATE_HANDLE_DISTANCE: f32 = 24.0;

/// Width of a selection outline, logical pixels.
const OUTLINE_WIDTH: f32 = 1.0;
/// Width of the dark halo on each side of outlines, handles and the stem, logical pixels.
const HALO_WIDTH: f32 = 1.0;
/// Side of a corner handle's white square, logical pixels.
const CORNER_SIZE: f32 = 8.0;
/// Radius of the rotation handle's white disc, logical pixels.
const ROTATE_RADIUS: f32 = 5.0;
/// Segments of a disc.
const DISC_SEGMENTS: usize = 16;
/// Width of a guide, logical pixels.
const GUIDE_WIDTH: f32 = 1.0;
/// Width of the motion path line, logical pixels.
const PATH_WIDTH: f32 = 1.0;
/// Radius of a keyframe dot on the motion path, logical pixels.
const PATH_KEY_RADIUS: f32 = 3.0;

const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
/// Straight alpha over the picture.
const HALO: [f32; 4] = [0.0, 0.0, 0.0, 0.6];
const MAGENTA: [f32; 4] = [1.0, 0.0, 1.0, 1.0];

/// A snapping guide in canvas pixels (project pixels, origin at the canvas' top left).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Guide {
    /// A vertical line at canvas `x`.
    Vertical(f32),
    /// A horizontal line at canvas `y`.
    Horizontal(f32),
}

impl Guide {
    fn is_finite(self) -> bool {
        match self {
            Self::Vertical(v) | Self::Horizontal(v) => v.is_finite(),
        }
    }
}

/// What the UI asks the engine to draw over the paused picture (`set_preview_overlay`).
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewOverlay {
    /// The selection. Clips without a layer at the frame are ignored.
    pub selected: Vec<ClipId>,
    /// The guides of the current drag; empty otherwise.
    pub guides: Vec<Guide>,
    /// The webview's `devicePixelRatio`: logical to window pixels for line and handle sizes.
    pub pixel_ratio: f32,
    /// The canvas guides the user turned on (task 0560); also drawn while playing.
    pub canvas_guides: CanvasGuides,
    /// The mask whose handles are drawn (the inspector's mask section is open), if any.
    pub mask: Option<MaskTarget>,
    /// The tracking box to draw on a clip (task 0766), if any.
    pub region: Option<RegionTarget>,
    /// The numbered boxes of the faces to choose from (task 0775), if any.
    pub faces: Option<FacesTarget>,
    /// The brush marks of an object cutout and the stroke being drawn (task 0930), if any.
    pub cutout: Option<CutoutTarget>,
}

impl Default for PreviewOverlay {
    /// Nothing selected, no guides, a pixel ratio of 1.
    fn default() -> Self {
        Self {
            selected: Vec::new(),
            guides: Vec::new(),
            pixel_ratio: 1.0,
            canvas_guides: CanvasGuides::default(),
            mask: None,
            region: None,
            faces: None,
            cutout: None,
        }
    }
}

impl PreviewOverlay {
    /// The overlay with non-finite guides dropped, at most [`MAX_GUIDES`] guides, and the pixel
    /// ratio clamped to [`MIN_PIXEL_RATIO`]..=[`MAX_PIXEL_RATIO`] (non-finite: 1).
    pub fn clamped(mut self) -> Self {
        self.guides.retain(|guide| guide.is_finite());
        self.guides.truncate(MAX_GUIDES);
        if let Some(faces) = &mut self.faces {
            faces.marks.truncate(MAX_FACES);
        }
        if let Some(cutout) = &mut self.cutout {
            cutout.draft.retain(|p| p.x.is_finite() && p.y.is_finite());
            cutout.draft.truncate(MAX_STROKE_POINTS);
        }
        self.pixel_ratio = if self.pixel_ratio.is_finite() {
            self.pixel_ratio.clamp(MIN_PIXEL_RATIO, MAX_PIXEL_RATIO)
        } else {
            1.0
        };
        self
    }
}

/// The layout of the frame on screen, in preview-window pixels (module docs).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PreviewLayout {
    /// The canvas size in project pixels the layout was made for (guides are in these pixels).
    pub canvas: (u32, u32),
    /// Where the canvas is drawn: x, y, width, height (`present_rect`). One canvas width is
    /// `canvas_rect[2]` window pixels.
    pub canvas_rect: [f32; 4],
    /// Bottom to top, as composited. Empty for a source preview and before the first frame.
    pub layers: Vec<LayoutLayer>,
    /// The clip with handles, if any; its corner handles are its layer's corners.
    pub handles: Option<LayoutHandles>,
    /// The motion path of the handle clip when its position has two or more keyframes: the
    /// centre at each position keyframe, in time order (task 0520, F2.61). Both axes share a
    /// keyframe's easing, so the path between two keyframes is the straight line between them
    /// (an overshooting curve runs a little past its ends). Empty otherwise.
    pub motion_path: Vec<Point>,
    /// The handles of [`PreviewOverlay::mask`] when its clip is the handle clip (task 0560).
    pub mask: Option<LayoutMask>,
    /// The source-UV mapping of [`PreviewOverlay::region`]'s clip and its boxes, when the clip
    /// has an exposed layer at the frame (task 0766), with or without handles. Without a region
    /// target it is the mapping of [`PreviewOverlay::cutout`]'s clip.
    pub region: Option<LayoutRegion>,
    /// The boxes of [`PreviewOverlay::faces`] that are in the picture at the frame.
    pub faces: Vec<LayoutFace>,
    /// The marks and the stroke of [`PreviewOverlay::cutout`], when its clip has an exposed layer.
    pub cutout: Option<LayoutCutout>,
}

/// One layer of a [`PreviewLayout`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutLayer {
    pub clip: ClipId,
    /// The visible (cropped) quad: the images of the unit-quad corners (0, 0), (1, 0), (1, 1),
    /// (0, 1) (top left, top right, bottom right, bottom left of the upright source).
    pub corners: [Point; 4],
    /// The point scale and rotation keep fixed: the clip centre after position.
    pub pivot: Point,
    /// The clip's track is locked: selectable, never manipulated, no handles.
    pub locked: bool,
}

/// The handles of a [`PreviewLayout`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutHandles {
    pub clip: ClipId,
    /// Centre of the rotation handle: [`ROTATE_HANDLE_DISTANCE`] logical pixels beyond the
    /// midpoint of the edge `corners[0]`-`corners[1]`, away from the pivot.
    pub rotate: Point,
}

impl PreviewLayout {
    /// The layer of `clip`, if it has one.
    pub fn layer(&self, clip: ClipId) -> Option<&LayoutLayer> {
        self.layers.iter().find(|layer| layer.clip == clip)
    }
}

/// The layout of `plan` on screen: the plan's canvas drawn into `rect` (x, y, width, height in
/// window pixels, `super::view::present_rect`). `plan` is the plan the canvas on screen shows;
/// `None` (nothing composited yet, or a source preview) gives no layers. `project` supplies the
/// tracks' lock flags. Handles go to the one selected layer when exactly one selected clip has
/// a layer and its track is unlocked.
pub fn layout(
    plan: Option<&RenderPlan>,
    project: &Project,
    catalog: &app_core::effects::EffectCatalog,
    rect: [f32; 4],
    overlay: &PreviewOverlay,
) -> PreviewLayout {
    let canvas = plan.map_or((project.settings.width, project.settings.height), |plan| {
        plan.canvas
    });
    let [rx, ry, rw, rh] = rect;
    let (sx, sy) = (rw / canvas.0.max(1) as f32, rh / canvas.1.max(1) as f32);
    // A non-finite point (never from a valid project) becomes 0, so equal layouts compare equal
    // and an unchanged frame is not presented again and again.
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let to_window = |(x, y): Point| (finite(rx + x * sx), finite(ry + y * sy));
    let layers: Vec<LayoutLayer> = plan.map_or_else(Vec::new, |plan| {
        plan.layers
            .iter()
            .enumerate()
            .filter(|(index, layer)| {
                !matches!(layer.content, super::plan::LayerContent::Adjustment)
                    && exposed(plan, *index, overlay)
            })
            .map(|(_, layer)| LayoutLayer {
                clip: layer.clip,
                corners: layer.visible_quad().map(to_window),
                pivot: to_window(layer.pivot()),
                locked: project
                    .clip(layer.clip)
                    .is_some_and(|(track, _)| project.tracks[track].locked),
            })
            .collect()
    });
    let mut selected = layers
        .iter()
        .filter(|layer| overlay.selected.contains(&layer.clip));
    let handles = match (selected.next(), selected.next()) {
        (Some(layer), None) if !layer.locked => Some(LayoutHandles {
            clip: layer.clip,
            rotate: rotate_handle(layer, overlay.pixel_ratio),
        }),
        _ => None,
    };
    let (w, h) = (canvas.0 as f32, canvas.1 as f32);
    let motion_path = handles
        .and_then(|handles| project.clip(handles.clip))
        .and_then(|(_, clip)| clip.visual.as_ref())
        .filter(|visual| visual.position.keyframes.len() >= 2)
        .map_or_else(Vec::new, |visual| {
            visual
                .position
                .keyframes
                .iter()
                .map(|k| to_window((w * (0.5 + k.value.x), h * (0.5 + k.value.y))))
                .collect()
        });
    let mask = match (plan, overlay.mask, handles) {
        (Some(plan), Some(target), Some(handles)) if handles.clip == target.clip => plan
            .layers
            .iter()
            .enumerate()
            .find(|(index, layer)| layer.clip == target.clip && exposed(plan, *index, overlay))
            .and_then(|(_, layer)| {
                extras::layout_mask(
                    plan,
                    project,
                    catalog,
                    target,
                    layer,
                    to_window,
                    overlay.pixel_ratio,
                )
            }),
        _ => None,
    };
    let mapped = overlay.region.or_else(|| {
        let clip = overlay.cutout.as_ref()?.clip;
        Some(RegionTarget {
            clip,
            draft: None,
            tracked: None,
        })
    });
    let region = match (plan, mapped) {
        (Some(plan), Some(target)) => plan
            .layers
            .iter()
            .enumerate()
            .find(|(index, layer)| layer.clip == target.clip && exposed(plan, *index, overlay))
            .and_then(|(_, layer)| region::layout_region(project, target, layer, to_window)),
        _ => None,
    };
    let faces = match (plan, &overlay.faces) {
        (Some(plan), Some(target)) => plan
            .layers
            .iter()
            .enumerate()
            .find(|(index, layer)| layer.clip == target.clip && exposed(plan, *index, overlay))
            .map_or_else(Vec::new, |(_, layer)| {
                region::layout_faces(project, target, layer, to_window)
            }),
        _ => Vec::new(),
    };
    let cutout = plan
        .zip(overlay.cutout.as_ref())
        .and_then(|(plan, target)| {
            let mut layers = plan.layers.iter().enumerate();
            let (_, layer) = layers.find(|(index, layer)| {
                layer.clip == target.clip && exposed(plan, *index, overlay)
            })?;
            Some(cutout::layout_cutout(project, target, layer, to_window))
        });
    PreviewLayout {
        canvas,
        canvas_rect: rect,
        layers,
        handles,
        motion_path,
        mask,
        region,
        faces,
        cutout,
    }
}

/// The overlay while playing: only the canvas guides over `rect` (window pixels).
pub fn tessellate_guides(rect: [f32; 4], overlay: &PreviewOverlay) -> Vec<OverlayVertex> {
    let mut mesh = Mesh(Vec::new());
    extras::draw_guides(&mut mesh, overlay.canvas_guides, rect, overlay.pixel_ratio);
    mesh.0
}

/// Whether layer `index` of `plan` is hit-tested and gets handles: every layer except one side
/// of a transition (design `effects.md` §5.1). A transition exposes the side whose clip is
/// selected (side B when both are), else the side a plain cut would show.
fn exposed(plan: &RenderPlan, index: usize, overlay: &PreviewOverlay) -> bool {
    let Some(transition) = plan
        .transitions
        .iter()
        .find(|t| t.from == index || t.to == index)
    else {
        return true;
    };
    let selected = |side: usize| {
        plan.layers
            .get(side)
            .is_some_and(|layer| overlay.selected.contains(&layer.clip))
    };
    let shown = if selected(transition.to) {
        transition.to
    } else if selected(transition.from) {
        transition.from
    } else {
        transition.cut_layer()
    };
    shown == index
}

/// The rotation handle of `layer` (see [`LayoutHandles::rotate`]).
fn rotate_handle(layer: &LayoutLayer, pixel_ratio: f32) -> Point {
    let [c0, c1, ..] = layer.corners;
    let mid = midpoint(c0, c1);
    let edge = sub(c1, c0);
    // The quad is a rectangle, so "away from the pivot" is the edge's outward normal. A quad
    // without height has none: the normal that points up for an upright layer.
    let direction = normalized(sub(mid, layer.pivot))
        .or_else(|| normalized((edge.1, -edge.0)))
        .unwrap_or((0.0, -1.0));
    add(mid, mul(direction, ROTATE_HANDLE_DISTANCE * pixel_ratio))
}

/// One vertex of the overlay: window pixels and a straight-alpha colour.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct OverlayVertex {
    pub position: [f32; 2],
    pub colour: [f32; 4],
}

/// The overlay's triangles (a triangle list) in window pixels, drawn in order: the selection
/// outlines of every selected layer (a 1 px white line on a dark halo), the motion path (a 1 px
/// white polyline on a halo with a dot per keyframe), the guides (1 px magenta across the canvas
/// rectangle, on whole pixels), then the handles of
/// [`PreviewLayout::handles`] (the stem and disc of the rotation handle, white squares with a
/// dark border on the four corners). Sizes are logical pixels times the pixel ratio.
pub fn tessellate(layout: &PreviewLayout, overlay: &PreviewOverlay) -> Vec<OverlayVertex> {
    let ratio = overlay.pixel_ratio;
    let mut mesh = Mesh(Vec::new());
    extras::draw_guides(&mut mesh, overlay.canvas_guides, layout.canvas_rect, ratio);
    let selected = || {
        layout
            .layers
            .iter()
            .filter(|layer| overlay.selected.contains(&layer.clip))
    };
    // Halos first, so a halo never covers the white line of a neighbouring edge.
    let halo = (OUTLINE_WIDTH + 2.0 * HALO_WIDTH) * ratio;
    for layer in selected() {
        mesh.outline(&layer.corners, halo, HALO);
    }
    for layer in selected() {
        mesh.outline(&layer.corners, OUTLINE_WIDTH * ratio, WHITE);
    }

    let path = &layout.motion_path;
    let path_halo = (PATH_WIDTH + 2.0 * HALO_WIDTH) * ratio;
    for (width, colour) in [(path_halo, HALO), (PATH_WIDTH * ratio, WHITE)] {
        for pair in path.windows(2) {
            mesh.line(pair[0], pair[1], width, colour);
        }
    }
    for &key in path {
        mesh.disc(key, (PATH_KEY_RADIUS + HALO_WIDTH) * ratio, HALO);
        mesh.disc(key, PATH_KEY_RADIUS * ratio, WHITE);
    }

    let [rx, ry, rw, rh] = layout.canvas_rect;
    let (sx, sy) = (
        rw / layout.canvas.0.max(1) as f32,
        rh / layout.canvas.1.max(1) as f32,
    );
    let width = (GUIDE_WIDTH * ratio).round().max(1.0);
    for guide in &overlay.guides {
        match *guide {
            Guide::Vertical(x) => {
                let x0 = (rx + x * sx - width / 2.0).round();
                mesh.rect((x0, ry), (x0 + width, ry + rh), MAGENTA);
            }
            Guide::Horizontal(y) => {
                let y0 = (ry + y * sy - width / 2.0).round();
                mesh.rect((rx, y0), (rx + rw, y0 + width), MAGENTA);
            }
        }
    }

    if let Some(handles) = &layout.handles
        && let Some(layer) = layout.layer(handles.clip)
    {
        let stem = midpoint(layer.corners[0], layer.corners[1]);
        mesh.line(stem, handles.rotate, halo, HALO);
        mesh.line(stem, handles.rotate, OUTLINE_WIDTH * ratio, WHITE);
        mesh.disc(handles.rotate, (ROTATE_RADIUS + HALO_WIDTH) * ratio, HALO);
        mesh.disc(handles.rotate, ROTATE_RADIUS * ratio, WHITE);
        for corner in layer.corners {
            mesh.square(corner, (CORNER_SIZE + 2.0 * HALO_WIDTH) * ratio, HALO);
            mesh.square(corner, CORNER_SIZE * ratio, WHITE);
        }
    }
    if let Some(mask) = &layout.mask {
        extras::draw_mask(&mut mesh, mask, ratio);
    }
    region::draw_faces(&mut mesh, &layout.faces, ratio);
    if let Some(region) = &layout.region {
        region::draw_region(&mut mesh, region, ratio);
    }
    if let Some(cutout) = &layout.cutout {
        cutout::draw_cutout(&mut mesh, cutout, ratio);
    }
    mesh.0
}

/// A triangle list under construction.
struct Mesh(Vec<OverlayVertex>);

impl Mesh {
    fn triangle(&mut self, points: [Point; 3], colour: [f32; 4]) {
        self.0.extend(points.map(|(x, y)| OverlayVertex {
            position: [x, y],
            colour,
        }));
    }

    /// The quad `a b c d` (in order around it).
    fn quad(&mut self, [a, b, c, d]: [Point; 4], colour: [f32; 4]) {
        self.triangle([a, b, c], colour);
        self.triangle([a, c, d], colour);
    }

    /// The axis-aligned rectangle from `min` to `max`.
    fn rect(&mut self, min: Point, max: Point, colour: [f32; 4]) {
        self.quad([min, (max.0, min.1), max, (min.0, max.1)], colour);
    }

    /// An axis-aligned square of side `size` centred on `centre`.
    fn square(&mut self, centre: Point, size: f32, colour: [f32; 4]) {
        let half = size / 2.0;
        self.rect(
            (centre.0 - half, centre.1 - half),
            (centre.0 + half, centre.1 + half),
            colour,
        );
    }

    /// A line of `width` from `a` to `b` with square caps (it extends `width / 2` past both
    /// ends, so the lines of a closed outline meet without gaps).
    fn line(&mut self, a: Point, b: Point, width: f32, colour: [f32; 4]) {
        let Some(along) = normalized(sub(b, a)) else {
            self.square(a, width, colour);
            return;
        };
        let half = width / 2.0;
        let cap = mul(along, half);
        let side = mul((-along.1, along.0), half);
        let (a, b) = (sub(a, cap), add(b, cap));
        self.quad(
            [add(a, side), add(b, side), sub(b, side), sub(a, side)],
            colour,
        );
    }

    /// The closed outline through `corners`.
    fn outline(&mut self, corners: &[Point; 4], width: f32, colour: [f32; 4]) {
        for (index, &corner) in corners.iter().enumerate() {
            self.line(corner, corners[(index + 1) % 4], width, colour);
        }
    }

    /// A disc of `radius` around `centre` ([`DISC_SEGMENTS`] triangles).
    fn disc(&mut self, centre: Point, radius: f32, colour: [f32; 4]) {
        let at = |segment: usize| {
            let angle = segment as f32 * std::f32::consts::TAU / DISC_SEGMENTS as f32;
            let (sin, cos) = angle.sin_cos();
            (centre.0 + radius * cos, centre.1 + radius * sin)
        };
        for segment in 0..DISC_SEGMENTS {
            self.triangle([centre, at(segment), at(segment + 1)], colour);
        }
    }
}

fn add(a: Point, b: Point) -> Point {
    (a.0 + b.0, a.1 + b.1)
}

fn sub(a: Point, b: Point) -> Point {
    (a.0 - b.0, a.1 - b.1)
}

fn mul(a: Point, k: f32) -> Point {
    (a.0 * k, a.1 * k)
}

fn midpoint(a: Point, b: Point) -> Point {
    mul(add(a, b), 0.5)
}

/// `v` scaled to length 1; `None` for a (nearly) zero vector.
fn normalized(v: Point) -> Option<Point> {
    let length = v.0.hypot(v.1);
    (length > 1e-6).then(|| mul(v, 1.0 / length))
}

/// The shader's `Params`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    /// Target size in pixels; the other two are padding.
    size: [f32; 4],
}

/// Smallest vertex buffer, in vertices; it grows to the next power of two when needed.
const MIN_VERTICES: u64 = 512;

/// Draws [`tessellate`]'s triangles into a target that already holds the presented picture.
/// Its buffers are written with `Queue::write_buffer`, so submit each encoder before encoding
/// the next overlay with the same pass.
#[derive(Debug)]
pub(crate) struct OverlayPass {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    vertices: Option<wgpu::Buffer>,
}

impl OverlayPass {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("overlay"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("overlay.layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Uniforms>() as u64),
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("overlay.pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("overlay.pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<OverlayVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            // No culling: flips and rotations give either winding.
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("overlay.uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("overlay.bind_group"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        Self {
            pipeline,
            bind_group,
            uniforms,
            vertices: None,
        }
    }

    /// Records `vertices` (window pixels of a `target_size` target) over what `target` holds.
    /// Nothing is recorded for an empty list.
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        target_size: (u32, u32),
        vertices: &[OverlayVertex],
    ) {
        if vertices.is_empty() {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(vertices);
        let needed = bytes.len() as u64;
        if self
            .vertices
            .as_ref()
            .is_none_or(|buffer| buffer.size() < needed)
        {
            let count = (vertices.len() as u64)
                .next_power_of_two()
                .max(MIN_VERTICES);
            self.vertices = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("overlay.vertices"),
                size: count * std::mem::size_of::<OverlayVertex>() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let Some(buffer) = &self.vertices else {
            return;
        };
        queue.write_buffer(buffer, 0, bytes);
        let target_px = [
            target_size.0.max(1) as f32,
            target_size.1.max(1) as f32,
            0.0,
            0.0,
        ];
        queue.write_buffer(
            &self.uniforms,
            0,
            bytemuck::bytes_of(&Uniforms { size: target_px }),
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("overlay.pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..needed));
        let count = u32::try_from(vertices.len()).unwrap_or(u32::MAX);
        pass.draw(0..count, 0..1);
    }
}

#[cfg(test)]
mod tests;
