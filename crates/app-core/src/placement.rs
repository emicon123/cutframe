//! Where a clip's picture lies on the canvas (design `region-tracking.md` §3.3, moved here from
//! `engine::render::plan`): crop, fit, flip, scale, rotation and position as the render graph
//! applies them (`render-graph.md` §4.1). The render graph, the preview overlay and the follow
//! command (`tracking::follow`) call these functions, so what is drawn and where a follower goes
//! cannot disagree.
//!
//! 1. **Crop.** The insets cut fractions of the display-oriented source; the visible part is
//!    `w x (1 - left - right)` by `h x (1 - top - bottom)`.
//! 2. **Fit.** That visible part is sized into the canvas (`fit` contain, `fill` cover,
//!    `stretch`) and centred: the layer's base size `(bw, bh)`.
//! 3. **Transform** about the layer's centre, as `position + R · S · F · local`: flip `F` mirrors
//!    first, then the non-uniform scale `S`, then `R` rotates clockwise by `rotation` degrees,
//!    then the centre moves to the canvas centre plus `position` (canvas widths and heights).

use crate::animation::VisualValues;
use crate::effects::EffectCatalog;
use crate::frame_fx::{FrameFx, FrameSampling, frame_sampling, source_frame};
use crate::media::{MediaAsset, MediaKind};
use crate::model::{Clip, ClipSource, Project};
use crate::motion::{StabilizeMap, stabilize_map, stabilize_map_between};
use crate::props::{CropInsets, FitMode, Flip, Vec2, VisualProps};
use crate::time::{Speed, Time};

/// A 2x3 affine matrix from the unit quad (`u`, `v` in `0..=1`, `(0, 0)` top left, `v` down) to
/// canvas pixels: `x = rows[0][0] u + rows[0][1] v + rows[0][2]`, and `y` likewise from `rows[1]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine2 {
    pub rows: [[f32; 3]; 2],
}

impl Affine2 {
    /// Maps the unit quad onto the axis-aligned rectangle at `(x, y)` with size `(w, h)`.
    pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            rows: [[w, 0.0, x], [0.0, h, y]],
        }
    }

    /// The affine map that undoes this one; the identity for a degenerate map.
    pub fn inverse(&self) -> Self {
        let [[a, b, c], [d, e, f]] = self.rows.map(|row| row.map(f64::from));
        let determinant = a * e - b * d;
        if determinant.abs() < 1e-12 {
            return Self::rect(0.0, 0.0, 1.0, 1.0);
        }
        let entry = |v: f64| (v / determinant) as f32;
        Self {
            rows: [
                [entry(e), entry(-b), entry(b * f - e * c)],
                [entry(-d), entry(a), entry(d * c - a * f)],
            ],
        }
    }

    /// The canvas point of unit-quad point `(u, v)`.
    pub fn apply(&self, (u, v): (f32, f32)) -> (f32, f32) {
        let [x, y] = self.rows;
        (x[0] * u + x[1] * v + x[2], y[0] * u + y[1] * v + y[2])
    }
}

/// Where a clip's upright source picture lies on the canvas at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourcePlacement {
    /// Unit quad of the visible (cropped) picture → canvas pixels (`LayerPlan.transform`).
    pub transform: Affine2,
    /// The crop insets at that moment (`LayerPlan.crop`).
    pub crop: CropInsets,
    /// How a stabilised clip shows its source (`LayerPlan.stabilize`): between the source and the
    /// crop.
    pub stabilize: Option<StabilizeMap>,
}

impl SourcePlacement {
    /// Canvas pixels of the source point `uv` (0..1 over the whole upright source, before
    /// stabilisation and crop):
    /// `transform((u - left) / (1 - left - right), (v - top) / (1 - top - bottom))`.
    pub fn canvas_point(&self, uv: (f32, f32)) -> (f32, f32) {
        let (u, v) = self
            .stabilize
            .map_or(uv, |map| map.to_source.inverse().apply(uv));
        let crop = self.crop;
        let (kw, kh) = (
            (1.0 - crop.left - crop.right).max(1e-6),
            (1.0 - crop.top - crop.bottom).max(1e-6),
        );
        self.transform
            .apply(((u - crop.left) / kw, (v - crop.top) / kh))
    }
}

/// The placement the render graph gives `clip` at timeline time `t` (a media video/image clip or
/// a freeze frame; `t` may be in a transition handle, like the render plan): crop, fit into the
/// project canvas, flip, scale, rotation and position, with the clip's in/out animations from
/// `catalog`. `None` for clips without a source picture (colour, text, shape, adjustment, audio),
/// media not in the project, or media without a video stream.
pub fn source_placement(
    project: &Project,
    clip: &Clip,
    t: Time,
    catalog: &EffectCatalog,
) -> Option<SourcePlacement> {
    let size = source_size(project, clip)?;
    let values = visual_values(clip, t, catalog);
    let canvas = (project.settings.width, project.settings.height);
    Some(SourcePlacement {
        stabilize: stabilize_at(project, clip, t),
        ..place_source(clip, &values, size, canvas)
    })
}

/// How the project frame starting at `t` shows a stabilised clip's source: [`stabilize_map`] at the
/// media time the render graph samples.
pub fn stabilize_at(project: &Project, clip: &Clip, t: Time) -> Option<StabilizeMap> {
    clip.visual.as_ref()?.stabilize?;
    let asset = project.media_asset(clip.source.media()?)?;
    let frame = project.settings.frame_rate.frame_duration();
    let sampling = video_sampling(asset, clip, t, frame, clip.speed_at(t))?;
    stabilize_map_of(project, clip, sampling)
}

/// [`stabilize_map`] of the picture `sampling` makes.
pub fn stabilize_map_of(
    project: &Project,
    clip: &Clip,
    sampling: FrameSampling,
) -> Option<StabilizeMap> {
    if sampling.work.interpolates() {
        stabilize_map_between(project, clip, sampling.time)
    } else {
        stabilize_map(project, clip, sampling.time)
    }
}

/// What the project frame starting at `t` and lasting `frame` takes from the video `asset` of
/// `clip` (media or freeze frame): the media time and the frame effects. `speed` is how fast the
/// source moves, which inside a compound is not only the clip's own. `None` when the clip shows no
/// media.
pub fn video_sampling(
    asset: &MediaAsset,
    clip: &Clip,
    t: Time,
    frame: Time,
    speed: Speed,
) -> Option<FrameSampling> {
    let video = asset.info.video.as_ref();
    let still = matches!(clip.source, ClipSource::Freeze { .. });
    let length = if still {
        None
    } else {
        media_length(asset, clip)
    };
    let centre = clip.handle_sample_time(t, frame, length)?;
    let mut fx = clip.visual.as_ref().map(|v| v.frame_fx).unwrap_or_default();
    if still {
        // Nothing moves, but its noise can go.
        fx = FrameFx {
            denoise: fx.denoise,
            ..FrameFx::default()
        };
    }
    let video = video.filter(|_| asset.kind == MediaKind::Video && !asset.info.animated);
    Some(match video {
        Some(video) => frame_sampling(&fx, centre, speed, frame, source_frame(video)),
        None => FrameSampling::plain(centre),
    })
}

/// The length [`Clip::handle_sample_time`] clamps a video clip's handle to: the media's duration,
/// or the clip's own source range when the duration is unknown (only that is known to exist, as
/// in the timeline's handle band).
pub fn media_length(asset: &MediaAsset, clip: &Clip) -> Option<Time> {
    asset.info.duration.or_else(|| clip.source_end())
}

/// The display size of `clip`'s source picture, as the render graph uses it: media video and
/// image clips and freeze frames whose media is in the project and has a video stream. A compound
/// is as large as the canvas.
pub fn source_size(project: &Project, clip: &Clip) -> Option<(u32, u32)> {
    let media = match &clip.source {
        ClipSource::Media { media, .. } | ClipSource::Freeze { media, .. } => *media,
        ClipSource::Compound { .. } => {
            return Some((project.settings.width, project.settings.height));
        }
        _ => return None,
    };
    let asset = project.media_asset(media)?;
    if asset.kind == MediaKind::Audio {
        return None;
    }
    asset.info.video.as_ref().map(|info| info.display_size())
}

/// The placement of a source picture of display size `size` with the evaluated `values` (the
/// render graph's media and freeze layers), without its stabilisation.
pub fn place_source(
    clip: &Clip,
    values: &VisualValues,
    size: (u32, u32),
    canvas: (u32, u32),
) -> SourcePlacement {
    let defaults = VisualProps::default();
    let visual = clip.visual.as_ref().unwrap_or(&defaults);
    let crop = values.crop;
    let visible = visible_size(size, crop);
    let transform = place(
        visible,
        canvas,
        visual.fit,
        values.scale,
        values.rotation,
        values.position,
        visual.flip,
    );
    SourcePlacement {
        transform,
        crop,
        stabilize: None,
    }
}

/// The visible (cropped) part of a `size` picture.
pub fn visible_size(size: (u32, u32), crop: CropInsets) -> (f64, f64) {
    (
        f64::from(size.0) * f64::from(1.0 - crop.left - crop.right),
        f64::from(size.1) * f64::from(1.0 - crop.top - crop.bottom),
    )
}

/// The clip's visual properties at `t` with its animations applied. In a transition handle
/// (`t` outside the clip) the properties are evaluated at the clip's edge
/// ([`Clip::handle_local_time`]) and animations do not run (design `effects.md` §4.5).
pub fn visual_values(clip: &Clip, t: Time, catalog: &EffectCatalog) -> VisualValues {
    let defaults = VisualProps::default();
    let visual = clip.visual.as_ref().unwrap_or(&defaults);
    let local = clip.handle_local_time(t);
    let mut values = visual.values_at(local);
    if t >= clip.start && t < clip.end() {
        clip.animations
            .values_at(clip.duration, local, catalog)
            .apply(&mut values);
    }
    values
}

/// The unit quad of a picture whose visible part is `visible` (only its aspect matters, except
/// for `stretch`), placed on the canvas as `position + R · S · F · local` about the centre of its
/// `fit` rectangle (module docs).
pub fn place(
    visible: (f64, f64),
    canvas: (u32, u32),
    fit: FitMode,
    scale: Vec2,
    rotation: f32,
    position: Vec2,
    flip: Flip,
) -> Affine2 {
    let (cw, ch) = (f64::from(canvas.0), f64::from(canvas.1));
    let (w, h) = fit_size(visible, (cw, ch), fit);
    place_box((w, h), (scale, rotation), position, flip, canvas)
}

/// The unit quad of a `(w, h)` base rectangle (canvas pixels) centred on the canvas, placed as
/// `position + R · S · F · local` (module docs).
pub fn place_box(
    (w, h): (f64, f64),
    (scale, rotation): (Vec2, f32),
    position: Vec2,
    flip: Flip,
    canvas: (u32, u32),
) -> Affine2 {
    let (cw, ch) = (f64::from(canvas.0), f64::from(canvas.1));
    let mirror = |flipped: bool| if flipped { -1.0 } else { 1.0 };
    // The local edge vectors after F, then S: the unit quad's u edge along x, its v edge along y.
    let ax = w * f64::from(scale.x) * mirror(flip.horizontal);
    let ay = h * f64::from(scale.y) * mirror(flip.vertical);
    let (sin, cos) = sin_cos_degrees(rotation);
    let cx = cw / 2.0 + f64::from(position.x) * cw;
    let cy = ch / 2.0 + f64::from(position.y) * ch;
    // P(u, v) = C + R (ax (u - 1/2), ay (v - 1/2)) with R = [cos -sin; sin cos]: clockwise on a
    // canvas whose y axis points down.
    let (a, b) = (cos * ax, 0.0 - sin * ay);
    let (c, d) = (sin * ax, cos * ay);
    // `+ 0.0` turns -0.0 into 0.0, so equal placements print alike in snapshots.
    let entry = |v: f64| (v + 0.0) as f32;
    Affine2 {
        rows: [
            [entry(a), entry(b), entry(cx - (a + b) / 2.0)],
            [entry(c), entry(d), entry(cy - (c + d) / 2.0)],
        ],
    }
}

/// The size a `visible`-sized picture gets in a `canvas`-sized frame under `fit`.
pub fn fit_size(visible: (f64, f64), canvas: (f64, f64), fit: FitMode) -> (f64, f64) {
    let ((sw, sh), (cw, ch)) = (visible, canvas);
    if fit == FitMode::Stretch || sw <= 0.0 || sh <= 0.0 {
        return (cw, ch);
    }
    let (sx, sy) = (cw / sw, ch / sh);
    let s = if fit == FitMode::Fit {
        sx.min(sy)
    } else {
        sx.max(sy)
    };
    (sw * s, sh * s)
}

/// `(sin, cos)` of `degrees`, exact for multiples of 90 so quarter turns stay axis-aligned.
pub fn sin_cos_degrees(degrees: f32) -> (f64, f64) {
    let turn = f64::from(degrees).rem_euclid(360.0);
    if turn == 0.0 {
        (0.0, 1.0)
    } else if turn == 90.0 {
        (1.0, 0.0)
    } else if turn == 180.0 {
        (0.0, -1.0)
    } else if turn == 270.0 {
        (-1.0, 0.0)
    } else {
        turn.to_radians().sin_cos()
    }
}

#[cfg(test)]
mod tests;
