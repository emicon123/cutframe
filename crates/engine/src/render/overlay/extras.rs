//! Task 0560 additions to the preview overlay (design `compositing.md` §5, §7): the mask handles
//! of the mask the inspector is editing, and the canvas guides (safe areas, thirds, centre lines,
//! a generic vertical-video UI). Pure geometry; [`super::tessellate`] draws the result.

use app_core::effects::{EffectCatalog, EffectInstanceId, ParamValue};
use app_core::placement::SourcePlacement;
use app_core::{ClipId, Project};

use super::{Mesh, Point, add, mul, normalized, sub};
use crate::render::plan::{LayerContent, LayerPlan, RenderPlan};

/// The mask package's id (`effects/mask`).
pub const MASK_EFFECT: &str = "mask";
/// The body reshape package (`effects/body-reshape`): its box has the handles of a rectangular mask.
pub const BODY_EFFECT: &str = "body-reshape";
/// Distance of the mask rotation handle beyond the mask's top, logical pixels.
const MASK_ROTATE_DISTANCE: f32 = 28.0;
/// Segments of an ellipse outline.
const ELLIPSE_SEGMENTS: usize = 64;

/// The mask the inspector is editing (`setPreviewOverlay.mask`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaskTarget {
    pub clip: ClipId,
    pub instance: EffectInstanceId,
}

/// Which canvas guides are shown (a UI preference in `localStorage`, `preview.guides.v1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CanvasGuides {
    /// Action-safe (93 %) and title-safe (90 %) rectangles.
    pub safe_areas: bool,
    /// Lines at a third and two thirds of each side.
    pub thirds: bool,
    /// A vertical and a horizontal line through the centre.
    pub center: bool,
    /// Shaded blocks where vertical short-video apps put their controls and captions.
    pub social_ui: bool,
}

impl CanvasGuides {
    pub fn any(self) -> bool {
        self.safe_areas || self.thirds || self.center || self.social_ui
    }
}

/// The handles of the mask being edited, in preview-window pixels (design §5).
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutMask {
    pub clip: ClipId,
    pub instance: EffectInstanceId,
    /// The window point of the clip's source UV (0, 0), and the window vectors of +1 u and +1 v
    /// (the whole uncropped source): `window = origin + u * uv.x + v * uv.y`.
    pub origin: Point,
    pub u: Point,
    pub v: Point,
    /// Width / height of the effect input (the upright source), which the mask's input-height
    /// units refer to.
    pub aspect: f32,
    /// The centre handle (moves the mask).
    pub center: Point,
    /// The width handle (the middle of the mask's right edge); `None` for a linear or mirror mask.
    pub width: Option<Point>,
    /// The height handle (the middle of the mask's bottom edge, a mirror band's lower edge); `None`
    /// for a linear mask.
    /// linear mask.
    pub height: Option<Point>,
    /// The rotation handle.
    pub rotate: Point,
    /// The outline: closed polylines in window pixels (the shape, or for a linear / mirror mask
    /// its lines).
    pub outline: Vec<Vec<Point>>,
}

/// The mask values the handles need, from an instance's evaluated parameters.
struct MaskValues {
    shape: String,
    center: (f32, f32),
    half: (f32, f32),
    rotation: f32,
    roundness: f32,
}

fn mask_values(params: &app_core::effects::ParamMap) -> Option<MaskValues> {
    let number = |key: &str| match params.get(key) {
        Some(ParamValue::Number(n)) => Some(*n),
        _ => None,
    };
    let shape = match params.get("shape") {
        Some(ParamValue::Choice(c)) => c.clone(),
        None => "rectangle".to_owned(),
        Some(_) => return None,
    };
    let center = match params.get("center") {
        Some(ParamValue::Point(p)) => (p.x, p.y),
        _ => return None,
    };
    Some(MaskValues {
        shape,
        center,
        half: (number("width")? / 2.0, number("height")? / 2.0),
        rotation: number("rotation")?,
        roundness: number("roundness").unwrap_or(0.0),
    })
}

/// The mask handles of `target` when its clip is the handle clip and its layer is in `plan`.
/// `to_window` maps canvas pixels to window pixels.
pub(super) fn layout_mask(
    plan: &RenderPlan,
    project: &Project,
    catalog: &EffectCatalog,
    target: MaskTarget,
    layer: &LayerPlan,
    to_window: impl Fn(Point) -> Point,
    pixel_ratio: f32,
) -> Option<LayoutMask> {
    let (_, clip) = project.clip(target.clip)?;
    let instance = clip.effects.iter().find(|i| i.id == target.instance)?;
    if ![MASK_EFFECT, BODY_EFFECT].contains(&instance.effect.id.as_str()) || !instance.enabled {
        return None;
    }
    let manifest = catalog.check_instance(instance).ok()?;
    let local = clip.handle_local_time(plan.time);
    let values = mask_values(&instance.params_at(manifest, local))?;

    // Source UV to canvas: the unit quad shows the crop rectangle of the source.
    let placement = SourcePlacement {
        transform: layer.transform,
        crop: layer.crop,
        stabilize: layer.stabilize,
    };
    let canvas_of = |uv: Point| placement.canvas_point(uv);
    let origin = to_window(canvas_of((0.0, 0.0)));
    let u = sub(to_window(canvas_of((1.0, 0.0))), origin);
    let v = sub(to_window(canvas_of((0.0, 1.0))), origin);
    let aspect = match &layer.content {
        LayerContent::Video { convert, .. } | LayerContent::Image { convert, .. } => {
            let (w, h) = convert.display_size;
            w as f32 / h.max(1) as f32
        }
        LayerContent::Compound(_) => plan.canvas.0 as f32 / plan.canvas.1.max(1) as f32,
        _ => {
            let (lu, lv) = (u.0.hypot(u.1), v.0.hypot(v.1));
            if lv > 0.0 { lu / lv } else { 1.0 }
        }
    };
    // The mask's frame (input heights, y down, rotated clockwise) to window pixels.
    let (sin, cos) = values.rotation.to_radians().sin_cos();
    let window = |(lx, ly): Point| {
        let p = (cos * lx - sin * ly, sin * lx + cos * ly);
        let uv = (values.center.0 + p.0 / aspect, values.center.1 + p.1);
        add(origin, add(mul(u, uv.0), mul(v, uv.1)))
    };
    let (hx, hy) = values.half;
    let center = window((0.0, 0.0));
    let (width, height, top, outline) = match values.shape.as_str() {
        "linear" => {
            let reach = 2.0 * aspect.max(1.0);
            let line = vec![window((-reach, 0.0)), window((reach, 0.0))];
            (None, None, 0.2, vec![line])
        }
        "mirror" => {
            let reach = 2.0 * aspect.max(1.0);
            let lines = [-hy, hy]
                .map(|y| vec![window((-reach, y)), window((reach, y))])
                .to_vec();
            (None, Some(window((0.0, hy))), hy, lines)
        }
        shape => {
            let local = shape_outline(shape, (hx, hy), values.roundness);
            let mut ring: Vec<Point> = local.into_iter().map(window).collect();
            if let Some(&first) = ring.first() {
                ring.push(first);
            }
            (
                Some(window((hx, 0.0))),
                Some(window((0.0, hy))),
                hy,
                vec![ring],
            )
        }
    };
    let top_point = window((0.0, -top));
    let up = normalized(sub(top_point, center))
        .or_else(|| normalized(sub(window((0.0, -1.0)), center)))
        .unwrap_or((0.0, -1.0));
    let rotate = add(top_point, mul(up, MASK_ROTATE_DISTANCE * pixel_ratio));
    Some(LayoutMask {
        clip: target.clip,
        instance: target.instance,
        origin,
        u,
        v,
        aspect,
        center,
        width,
        height,
        rotate,
        outline,
    })
}

/// The outline of a closed mask shape of half size `half` in its own frame (input heights,
/// y down), as the shader draws it (the heart and star approximately).
fn shape_outline(shape: &str, (hx, hy): Point, roundness: f32) -> Vec<Point> {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    match shape {
        "rectangle" => {
            let r = roundness.clamp(0.0, 1.0) * hx.min(hy);
            let corners = [
                ((hx - r, -hy + r), -FRAC_PI_2),
                ((hx - r, hy - r), 0.0),
                ((-hx + r, hy - r), FRAC_PI_2),
                ((-hx + r, -hy + r), PI),
            ];
            let steps = if r > 0.0 { 8 } else { 0 };
            let mut points = Vec::new();
            for ((cx, cy), start) in corners {
                for step in 0..=steps {
                    let a = start + FRAC_PI_2 * step as f32 / steps.max(1) as f32;
                    points.push((cx + r * a.cos(), cy + r * a.sin()));
                }
            }
            points
        }
        "star" => {
            // Five points, outer radius 1 (up), inner radius about 0.45 of it.
            (0..10)
                .map(|i| {
                    let a = -FRAC_PI_2 + i as f32 * PI / 5.0;
                    let r = if i % 2 == 0 { 1.0 } else { 0.45 };
                    (hx * r * a.cos(), hy * r * a.sin())
                })
                .collect()
        }
        "heart" => (0..ELLIPSE_SEGMENTS)
            .map(|i| {
                let t = i as f32 * TAU / ELLIPSE_SEGMENTS as f32;
                let x = 16.0 * t.sin().powi(3);
                let y = 13.0 * t.cos()
                    - 5.0 * (2.0 * t).cos()
                    - 2.0 * (3.0 * t).cos()
                    - (4.0 * t).cos();
                // The curve spans about 32 x 29 units with its centre 2.5 units above zero.
                (hx * x / 16.0, -hy * (y + 2.5) / 15.0)
            })
            .collect(),
        _ => (0..ELLIPSE_SEGMENTS)
            .map(|i| {
                let a = i as f32 * TAU / ELLIPSE_SEGMENTS as f32;
                (hx * a.cos(), hy * a.sin())
            })
            .collect(),
    }
}

/// Mask and guide colours: white lines on the dark halo, like the selection outline.
const GUIDE: [f32; 4] = [1.0, 1.0, 1.0, 0.7];
const SHADE: [f32; 4] = [1.0, 1.0, 1.0, 0.18];

/// Draws the canvas guides over `rect` (window pixels) of a `canvas` (project pixels).
pub(super) fn draw_guides(mesh: &mut Mesh, guides: CanvasGuides, rect: [f32; 4], ratio: f32) {
    if !guides.any() {
        return;
    }
    let [rx, ry, rw, rh] = rect;
    let width = ratio.round().max(1.0);
    let halo = super::HALO;
    let at = |fx: f32, fy: f32| (rx + fx * rw, ry + fy * rh);
    let mut lines: Vec<(Point, Point)> = Vec::new();
    if guides.thirds {
        for f in [1.0 / 3.0, 2.0 / 3.0] {
            lines.push((at(f, 0.0), at(f, 1.0)));
            lines.push((at(0.0, f), at(1.0, f)));
        }
    }
    if guides.center {
        lines.push((at(0.5, 0.0), at(0.5, 1.0)));
        lines.push((at(0.0, 0.5), at(1.0, 0.5)));
    }
    if guides.safe_areas {
        for margin in [0.035, 0.05] {
            let corners = [
                at(margin, margin),
                at(1.0 - margin, margin),
                at(1.0 - margin, 1.0 - margin),
                at(margin, 1.0 - margin),
            ];
            for i in 0..4 {
                lines.push((corners[i], corners[(i + 1) % 4]));
            }
        }
    }
    for &(a, b) in &lines {
        mesh.line(a, b, width + 2.0 * ratio, halo);
    }
    for &(a, b) in &lines {
        mesh.line(a, b, width, GUIDE);
    }
    if guides.social_ui {
        // A top bar, a caption band at the bottom and a column of buttons on the right: generic
        // shapes, no product's look.
        mesh.rect(at(0.0, 0.0), at(1.0, 0.08), SHADE);
        mesh.rect(at(0.0, 0.85), at(1.0, 1.0), SHADE);
        mesh.rect(at(0.04, 0.78), at(0.62, 0.81), SHADE);
        let radius = 0.045 * rw.min(rh * 9.0 / 16.0);
        for i in 0..5 {
            let centre = at(0.9, 0.5 + i as f32 * 0.075);
            mesh.disc(centre, radius, SHADE);
        }
    }
}

/// Draws the mask outline and handles.
pub(super) fn draw_mask(mesh: &mut Mesh, mask: &LayoutMask, ratio: f32) {
    let halo = (super::OUTLINE_WIDTH + 2.0 * super::HALO_WIDTH) * ratio;
    for (width, colour) in [
        (halo, super::HALO),
        (super::OUTLINE_WIDTH * ratio, super::WHITE),
    ] {
        for line in &mask.outline {
            for pair in line.windows(2) {
                mesh.line(pair[0], pair[1], width, colour);
            }
        }
        mesh.line(mask.center, mask.rotate, width, colour);
    }
    let disc = |mesh: &mut Mesh, at: Point, radius: f32| {
        mesh.disc(at, (radius + super::HALO_WIDTH) * ratio, super::HALO);
        mesh.disc(at, radius * ratio, super::WHITE);
    };
    disc(mesh, mask.center, 5.0);
    disc(mesh, mask.rotate, super::ROTATE_RADIUS);
    for handle in [mask.width, mask.height].into_iter().flatten() {
        mesh.square(
            handle,
            (super::CORNER_SIZE + 2.0 * super::HALO_WIDTH) * ratio,
            super::HALO,
        );
        mesh.square(handle, super::CORNER_SIZE * ratio, super::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outlines_are_closed_shapes_around_the_centre() {
        for shape in ["circle", "rectangle", "heart", "star"] {
            let points = shape_outline(shape, (0.5, 0.25), 0.3);
            assert!(points.len() >= 8, "{shape}");
            for (x, y) in &points {
                assert!(x.abs() <= 0.51 && y.abs() <= 0.3, "{shape}: {x}, {y}");
            }
        }
    }

    #[test]
    fn guides_draw_nothing_when_off_and_something_when_on() {
        let mut mesh = Mesh(Vec::new());
        draw_guides(
            &mut mesh,
            CanvasGuides::default(),
            [0.0, 0.0, 100.0, 50.0],
            1.0,
        );
        assert!(mesh.0.is_empty());
        for guides in [
            CanvasGuides {
                safe_areas: true,
                ..Default::default()
            },
            CanvasGuides {
                thirds: true,
                ..Default::default()
            },
            CanvasGuides {
                center: true,
                ..Default::default()
            },
            CanvasGuides {
                social_ui: true,
                ..Default::default()
            },
        ] {
            let mut mesh = Mesh(Vec::new());
            draw_guides(&mut mesh, guides, [0.0, 0.0, 100.0, 50.0], 1.0);
            assert!(!mesh.0.is_empty(), "{guides:?}");
        }
    }
}
