//! The classical region tracker (ADR-0013 amendment 2026-12-16, design `region-tracking.md` §5):
//! zero-mean normalised cross-correlation (NCC) template matching on a grey pyramid, with
//! constant-velocity prediction, an adaptive template guarded by the first (anchor) template, a
//! predicted scale search and an explicit lost state. The pyramid levels and the templates follow
//! the size of the box, so an object may come closer and grow many times over (task 0776). Pure,
//! deterministic, single-threaded; no model and no dependency beyond `app-core`.
//!
//! Coordinates: [`Region`] is in picture fractions (x right, y down; sizes are fractions of the
//! width and height), like [`app_core::tracking::RegionSample`]. Internally a pyramid level `l`
//! measures in pixels of the picture halved `l` times; pixel `i` covers `[i, i + 1)`.

use app_core::Time;
use app_core::Vec2;
use app_core::tracking::{
    RegionSample, RegionTrack, STORED_CENTER_TOLERANCE, STORED_SIZE_TOLERANCE,
};

use crate::VisionError;

/// Most pyramid levels above the picture.
const MAX_LEVEL: usize = 5;
/// Refinement search radius at the finer levels, pixels.
const REFINE_RADIUS: i32 = 2;
/// The scale search tries `-SCALE_STEPS..=SCALE_STEPS` steps around the predicted size.
const SCALE_STEPS: i32 = 2;
/// The templates are resampled once the box differs from their size by this factor.
const REFIT_RATIO: f32 = 1.15;
/// Where the box sticks out of the picture, this share of it inside the edge is left out of the
/// matching too, so the object can still move outwards.
const EDGE_SLACK: f32 = 0.1;
/// Largest box side, in picture sides.
const MAX_BOX: f32 = 3.0;
/// Longest side of the anchor template, pixels.
const ANCHOR_MAX: usize = 64;
/// Weight of the anchor's score in the scale search.
const ANCHOR_VOTE: f32 = 0.5;
/// Share of the newest measurement in the smoothed growth rate.
const RATE_GAIN: f32 = 0.3;

/// An 8-bit grey picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GreyImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl GreyImage {
    /// A picture that is grey already, rows without gaps.
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Result<Self, VisionError> {
        if data.len() != width as usize * height as usize || data.is_empty() {
            return Err(VisionError::InvalidImage);
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    /// BT.601 luma of a packed RGB picture.
    pub fn from_rgb(rgb: &[u8], width: u32, height: u32) -> Result<Self, VisionError> {
        let n = width as usize * height as usize;
        if rgb.len() != n * 3 || n == 0 {
            return Err(VisionError::InvalidImage);
        }
        let data = rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| {
                let y = 299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2]);
                ((y + 500) / 1000) as u8
            })
            .collect();
        Ok(Self {
            width,
            height,
            data,
        })
    }
}

/// A box in picture fractions (the `RegionSample` convention).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    pub center: Vec2,
    pub size: Vec2,
}

/// Tuning of [`RegionTracker`] (design §5.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionTrackerOptions {
    /// Template long side (px) at the coarse level.
    pub template_max: u32,
    /// Coarse search radius in template sizes.
    pub search: f32,
    /// NCC below this is a miss.
    pub lost_score: f32,
    /// NCC of the first template below this is a miss (drift guard).
    pub anchor_score: f32,
    /// NCC at or above this blends the patch into the template.
    pub update_score: f32,
    pub update_rate: f32,
    /// Misses in a row bridged before the run is `Lost` (0.5 s at 30 per second).
    pub max_misses: u32,
    /// Step of the scale search at the finest level: `exp(k * s)` times the predicted size, `k` in
    /// `-2..=2`.
    pub scale_step: f32,
    /// Least box side at full resolution, pixels.
    pub min_side_px: u32,
    /// Least grey standard deviation of the first box.
    pub min_spread: f32,
}

impl Default for RegionTrackerOptions {
    fn default() -> Self {
        Self {
            template_max: 32,
            search: 1.0,
            lost_score: 0.55,
            anchor_score: 0.35,
            update_score: 0.8,
            update_rate: 0.15,
            max_misses: 15,
            scale_step: 0.04,
            min_side_px: 12,
            min_spread: 6.0,
        }
    }
}

/// Why a box cannot be tracked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StartError {
    /// A side of the box is under `min_side_px`, or the box is not inside the picture.
    #[error("the box is too small")]
    TooSmall,
    /// The box has almost no texture.
    #[error("the box has no detail")]
    NoDetail,
}

/// The outcome of one [`RegionTracker::step`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// The region in this frame and its NCC score.
    Found { region: Region, score: f32 },
    /// Not found in this frame; the run goes on (bridged).
    Missed,
    /// Lost: too many misses in a row, or the object left the picture. Stop this direction.
    Lost,
}

/// One float plane of the pyramid.
#[derive(Debug, Clone)]
pub(crate) struct Plane {
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) data: Vec<f32>,
}

impl Plane {
    fn at(&self, x: usize, y: usize) -> f32 {
        self.data[y * self.w + x]
    }

    /// Bilinear sample at continuous coordinates (pixel centres at `i + 0.5`), clamped.
    pub(crate) fn sample(&self, x: f32, y: f32) -> f32 {
        let fx = (x - 0.5).clamp(0.0, (self.w - 1) as f32);
        let fy = (y - 0.5).clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
        let top = self.at(x0, y0) * (1.0 - ax) + self.at(x1, y0) * ax;
        let bottom = self.at(x0, y1) * (1.0 - ax) + self.at(x1, y1) * ax;
        top * (1.0 - ay) + bottom * ay
    }

    /// The 2x2 box-averaged half.
    fn half(&self) -> Plane {
        let (w, h) = ((self.w / 2).max(1), (self.h / 2).max(1));
        let mut data = Vec::with_capacity(w * h);
        for y in 0..h {
            let (y0, y1) = ((2 * y).min(self.h - 1), (2 * y + 1).min(self.h - 1));
            for x in 0..w {
                let (x0, x1) = ((2 * x).min(self.w - 1), (2 * x + 1).min(self.w - 1));
                data.push(
                    (self.at(x0, y0) + self.at(x1, y0) + self.at(x0, y1) + self.at(x1, y1)) * 0.25,
                );
            }
        }
        Plane { w, h, data }
    }
}

pub(crate) fn pyramid(frame: &GreyImage, levels: usize) -> Vec<Plane> {
    let mut planes = vec![Plane {
        w: frame.width as usize,
        h: frame.height as usize,
        data: frame.data.iter().map(|&v| f32::from(v)).collect(),
    }];
    for _ in 0..levels {
        let next = planes[planes.len() - 1].half();
        planes.push(next);
    }
    planes
}

/// A template patch (raw grey values) of `w x h`.
#[derive(Debug, Clone)]
struct Patch {
    w: usize,
    h: usize,
    data: Vec<f32>,
}

impl Patch {
    /// The `w x h` patch of `plane` centred on `(cx, cy)` (level pixels), bilinear.
    fn cut(plane: &Plane, (cx, cy): (f32, f32), w: usize, h: usize) -> Self {
        let (x0, y0) = (cx - w as f32 / 2.0, cy - h as f32 / 2.0);
        let mut data = Vec::with_capacity(w * h);
        for j in 0..h {
            for i in 0..w {
                data.push(plane.sample(x0 + i as f32 + 0.5, y0 + j as f32 + 0.5));
            }
        }
        Self { w, h, data }
    }

    /// The part of `plane` under a box of `size` centred on `center` (level pixels), resampled to
    /// `w x h`: compares a box of any size with a template of a fixed size.
    fn sampled(plane: &Plane, center: (f32, f32), size: (f32, f32), w: usize, h: usize) -> Self {
        // Columns once for all rows: left and right pixel and the weight of the right one
        // (bilinear and clamped, like `Plane::sample`).
        let axis = |center: f32, size: f32, n: usize, limit: usize| -> Vec<(usize, usize, f32)> {
            let cell = size / n as f32;
            (0..n)
                .map(|i| {
                    let at = center - size / 2.0 + (i as f32 + 0.5) * cell;
                    let at = (at - 0.5).clamp(0.0, (limit - 1) as f32);
                    let low = at as usize;
                    (low, (low + 1).min(limit - 1), at - low as f32)
                })
                .collect()
        };
        let columns = axis(center.0, size.0, w, plane.w);
        let mut data = Vec::with_capacity(w * h);
        for (y0, y1, ay) in axis(center.1, size.1, h, plane.h) {
            let top = &plane.data[y0 * plane.w..(y0 + 1) * plane.w];
            let bottom = &plane.data[y1 * plane.w..(y1 + 1) * plane.w];
            data.extend(columns.iter().map(|&(x0, x1, ax)| {
                let a = top[x0] * (1.0 - ax) + top[x1] * ax;
                let b = bottom[x0] * (1.0 - ax) + bottom[x1] * ax;
                a * (1.0 - ay) + b * ay
            }));
        }
        Self { w, h, data }
    }

    /// The 2x2 box-averaged half.
    fn half(&self) -> Self {
        let half = Plane {
            w: self.w,
            h: self.h,
            data: self.data.clone(),
        }
        .half();
        Self {
            w: half.w,
            h: half.h,
            data: half.data,
        }
    }

    /// The columns `x0..x1` and rows `y0..y1`.
    fn part(&self, (x0, x1): (usize, usize), (y0, y1): (usize, usize)) -> Self {
        let data = (y0..y1)
            .flat_map(|y| &self.data[y * self.w + x0..y * self.w + x1])
            .copied()
            .collect();
        Self {
            w: x1 - x0,
            h: y1 - y0,
            data,
        }
    }

    /// NCC of two patches of the same size.
    fn ncc(&self, other: &Patch) -> f32 {
        let (a, b) = (self.prepared(), other.prepared());
        let dot: f32 = a.data.iter().zip(&b.data).map(|(a, b)| a * b).sum();
        let denominator = (a.energy * b.energy).sqrt();
        if denominator > 1e-6 {
            (f64::from(dot) / denominator) as f32
        } else {
            0.0
        }
    }

    /// This patch resampled to `w x h` (bilinear about its centre).
    fn resized(&self, w: usize, h: usize) -> Self {
        if (w, h) == (self.w, self.h) {
            return self.clone();
        }
        let plane = Plane {
            w: self.w,
            h: self.h,
            data: self.data.clone(),
        };
        let (pw, ph) = (self.w as f32, self.h as f32);
        Self::sampled(&plane, (pw / 2.0, ph / 2.0), (pw, ph), w, h)
    }

    /// Zero-mean values and their sum of squares, for NCC.
    fn prepared(&self) -> Prepared {
        let n = self.data.len().max(1) as f32;
        let mean = self.data.iter().sum::<f32>() / n;
        let data: Vec<f32> = self.data.iter().map(|v| v - mean).collect();
        let energy = data.iter().map(|v| f64::from(v * v)).sum();
        Prepared {
            w: self.w,
            h: self.h,
            data,
            energy,
        }
    }

    fn std_dev(&self) -> f32 {
        let n = self.data.len().max(1) as f32;
        let mean = self.data.iter().sum::<f32>() / n;
        (self
            .data
            .iter()
            .map(|v| (v - mean) * (v - mean))
            .sum::<f32>()
            / n)
            .sqrt()
    }
}

#[derive(Debug, Clone)]
struct Prepared {
    w: usize,
    h: usize,
    data: Vec<f32>,
    energy: f64,
}

/// The cells `a..b` of `n` across a box side (`center`, `size`) whose centres lie `slack` cells
/// inside `0..limit`; at least two cells while the box touches the picture.
fn visible_cells(center: f32, size: f32, n: usize, limit: f32, slack: f32) -> (usize, usize) {
    let cell = size / n as f32;
    let start = center - size / 2.0;
    let (mut a, mut b) = (0.0, n as f32);
    if start < 0.0 {
        a = (-start / cell - 0.5).ceil().max(0.0) + slack;
    }
    if start + size > limit {
        b = ((limit - start) / cell + 0.5).floor().min(n as f32) - slack;
    }
    let a = (a.max(0.0) as usize).min(n.saturating_sub(2));
    let b = (b.max(0.0) as usize).clamp((a + 2).min(n), n);
    (a, b)
}

/// NCC of `t` with the picture under a box of `size` centred on `center` (pixels of `plane`),
/// resampled to the template and over the part inside the picture only.
fn box_ncc(plane: &Plane, center: (f32, f32), size: (f32, f32), t: &Patch) -> f32 {
    let xs = visible_cells(center.0, size.0, t.w, plane.w as f32, 0.0);
    let ys = visible_cells(center.1, size.1, t.h, plane.h as f32, 0.0);
    let patch = Patch::sampled(plane, center, size, t.w, t.h);
    if (xs, ys) == ((0, t.w), (0, t.h)) {
        patch.ncc(t)
    } else {
        patch.part(xs, ys).ncc(&t.part(xs, ys))
    }
}

/// The part of a template that is matched, and where the box centre lies in it (pixels from its
/// top-left corner; outside the part when most of the box is hidden on one side).
struct Template {
    patch: Prepared,
    center: (f32, f32),
}

/// The clamped x range, the clamped y range and the scores, row-major (see [`ncc_grid`]).
type Scores = ((i32, i32), (i32, i32), Vec<f32>);

/// NCC scores of `t` with its top-left at every `(x, y)` in `xs x ys` (clamped so the template
/// stays inside `plane`). Returns the clamped ranges and the scores, row-major.
fn ncc_grid(
    plane: &Plane,
    t: &Prepared,
    (x0, x1): (i32, i32),
    (y0, y1): (i32, i32),
) -> Option<Scores> {
    let max_x = plane.w as i32 - t.w as i32;
    let max_y = plane.h as i32 - t.h as i32;
    if max_x < 0 || max_y < 0 {
        return None;
    }
    let (x0, x1) = (x0.clamp(0, max_x), x1.clamp(0, max_x));
    let (y0, y1) = (y0.clamp(0, max_y), y1.clamp(0, max_y));
    if x1 < x0 || y1 < y0 {
        return None;
    }
    // Integral images of the window (f64: squared sums of 8-bit values overflow f32 precision).
    let (wx, wy) = (x0 as usize, y0 as usize);
    let ww = (x1 - x0) as usize + t.w;
    let wh = (y1 - y0) as usize + t.h;
    let stride = ww + 1;
    let mut sum = vec![0f64; stride * (wh + 1)];
    let mut sq = vec![0f64; stride * (wh + 1)];
    for j in 0..wh {
        let mut row = 0f64;
        let mut row_sq = 0f64;
        let line = &plane.data[(wy + j) * plane.w + wx..(wy + j) * plane.w + wx + ww];
        for (i, &v) in line.iter().enumerate() {
            let v = f64::from(v);
            row += v;
            row_sq += v * v;
            sum[(j + 1) * stride + i + 1] = sum[j * stride + i + 1] + row;
            sq[(j + 1) * stride + i + 1] = sq[j * stride + i + 1] + row_sq;
        }
    }
    let rect = |table: &[f64], x: usize, y: usize| {
        table[(y + t.h) * stride + x + t.w]
            - table[y * stride + x + t.w]
            - table[(y + t.h) * stride + x]
            + table[y * stride + x]
    };
    let n = (t.w * t.h) as f64;
    let mut scores = Vec::with_capacity(((x1 - x0 + 1) * (y1 - y0 + 1)) as usize);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (lx, ly) = ((x - x0) as usize, (y - y0) as usize);
            let s = rect(&sum, lx, ly);
            let var = rect(&sq, lx, ly) - s * s / n;
            let mut dot = 0f32;
            for row in 0..t.h {
                let start = (y as usize + row) * plane.w + x as usize;
                let image = &plane.data[start..start + t.w];
                let tmpl = &t.data[row * t.w..(row + 1) * t.w];
                dot += image.iter().zip(tmpl).map(|(a, b)| a * b).sum::<f32>();
            }
            let denominator = (t.energy * var.max(0.0)).sqrt();
            scores.push(if denominator > 1e-6 {
                (f64::from(dot) / denominator) as f32
            } else {
                0.0
            });
        }
    }
    Some(((x0, x1), (y0, y1), scores))
}

/// The best entry of a score grid: (x, y, score), first on ties.
fn best(((x0, x1), (y0, _), scores): &((i32, i32), (i32, i32), Vec<f32>)) -> (i32, i32, f32) {
    let w = (x1 - x0 + 1) as usize;
    let (index, score) = scores
        .iter()
        .enumerate()
        .fold(
            (0, f32::NEG_INFINITY),
            |acc, (i, &s)| {
                if s > acc.1 { (i, s) } else { acc }
            },
        );
    (x0 + (index % w) as i32, y0 + (index / w) as i32, score)
}

/// Sub-pixel offset of a parabola through three scores, in `-0.5..=0.5`.
fn parabola(left: f32, mid: f32, right: f32) -> f32 {
    let denominator = left - 2.0 * mid + right;
    if denominator >= -1e-6 {
        return 0.0;
    }
    (0.5 * (left - right) / denominator).clamp(-0.5, 0.5)
}

/// Follows one region through consecutive frames (one tracker per time direction).
#[derive(Debug, Clone)]
pub struct RegionTracker {
    options: RegionTrackerOptions,
    /// Coarse level of the search, for the current box size.
    level: usize,
    /// The finest level matched (`max(0, level - 2)`).
    fine: usize,
    /// Picture size at level 0.
    size: (usize, usize),
    /// Templates per level `fine..=level` (index `l - fine`), resampled by [`Self::refit`] when the
    /// box outgrows them.
    templates: Vec<Patch>,
    /// The first template and its halves, never updated.
    anchors: Vec<Patch>,
    /// Box at level 0, pixels: the last found centre and the current size.
    center: (f32, f32),
    box_size: (f32, f32),
    /// Displacements (level-0 pixels) of the last found frames, newest last, at most 3.
    moves: Vec<(f32, f32)>,
    /// The prediction during misses, and the velocity it moves by.
    predicted: (f32, f32),
    velocity: (f32, f32),
    /// Smoothed growth of the box per frame (natural logarithm).
    rate: f32,
    misses: u32,
}

impl RegionTracker {
    /// Starts at `region` of `frame`.
    pub fn new(
        frame: &GreyImage,
        region: Region,
        options: RegionTrackerOptions,
    ) -> Result<Self, StartError> {
        let (w, h) = (frame.width as usize, frame.height as usize);
        let box_size = (region.size.x * w as f32, region.size.y * h as f32);
        let center = (region.center.x * w as f32, region.center.y * h as f32);
        let finite = box_size.0.is_finite()
            && box_size.1.is_finite()
            && center.0.is_finite()
            && center.1.is_finite();
        let min = options.min_side_px as f32;
        if !finite || box_size.0 < min || box_size.1 < min || w == 0 || h == 0 {
            return Err(StartError::TooSmall);
        }
        if box_size.0 > w as f32 || box_size.1 > h as f32 {
            return Err(StartError::TooSmall);
        }
        let level = Self::level_for(box_size, options.template_max);
        let fine = level.saturating_sub(2);
        let planes = pyramid(frame, level);
        let templates: Vec<Patch> = (fine..=level)
            .map(|l| Self::cut_at(&planes[l], center, box_size, l))
            .collect();
        let full = Self::cut_at(&planes[0], center, box_size, 0);
        if full.std_dev() < options.min_spread {
            return Err(StartError::NoDetail);
        }
        let mut anchors = vec![templates[0].clone()];
        while let Some(last) = anchors.last()
            && last.w.min(last.h) >= 12
        {
            anchors.push(last.half());
        }
        // The largest one kept is at most `ANCHOR_MAX` long.
        while anchors.len() > 1 && anchors[0].w.max(anchors[0].h) > ANCHOR_MAX {
            anchors.remove(0);
        }
        Ok(Self {
            options,
            level,
            fine,
            size: (w, h),
            anchors,
            templates,
            center,
            box_size,
            moves: Vec::new(),
            predicted: center,
            velocity: (0.0, 0.0),
            rate: 0.0,
            misses: 0,
        })
    }

    /// The coarse level for a box: the first where its long side fits `template_max`.
    fn level_for(box_size: (f32, f32), template_max: u32) -> usize {
        let long = box_size.0.max(box_size.1);
        (0..MAX_LEVEL)
            .find(|&l| long / (1 << l) as f32 <= template_max as f32)
            .unwrap_or(MAX_LEVEL)
    }

    /// Moves the levels and resamples the templates to the current box size once it differs
    /// enough. A new template starts from the stored one nearest in size; the detail a closer
    /// object shows comes in through [`Self::update`].
    fn refit(&mut self) {
        let long = |p: &Patch| p.w.max(p.h) as f32;
        let ratio = {
            let (w, h) = Self::level_size(self.box_size, self.fine);
            w.max(h) as f32 / long(&self.templates[0])
        };
        if (1.0 / REFIT_RATIO..=REFIT_RATIO).contains(&ratio) {
            return;
        }
        let level = Self::level_for(self.box_size, self.options.template_max);
        let fine = level.saturating_sub(2);
        let distance = |p: &Patch, side: f32| (long(p) / side).ln().abs();
        let templates = (fine..=level)
            .filter_map(|l| {
                let (w, h) = Self::level_size(self.box_size, l);
                let side = w.max(h) as f32;
                self.templates
                    .iter()
                    .min_by(|a, b| distance(a, side).total_cmp(&distance(b, side)))
                    .map(|p| p.resized(w, h))
            })
            .collect();
        (self.level, self.fine, self.templates) = (level, fine, templates);
    }

    /// Size of the box at level `l`, at least 4 x 4 pixels.
    fn level_size(box_size: (f32, f32), l: usize) -> (usize, usize) {
        let k = (1 << l) as f32;
        (
            ((box_size.0 / k).round() as usize).max(4),
            ((box_size.1 / k).round() as usize).max(4),
        )
    }

    fn cut_at(plane: &Plane, center: (f32, f32), box_size: (f32, f32), l: usize) -> Patch {
        let k = (1 << l) as f32;
        let (tw, th) = Self::level_size(box_size, l);
        Patch::cut(plane, (center.0 / k, center.1 / k), tw, th)
    }

    /// The template of level `l` for a box expected at `center` (level 0): resampled to
    /// `box_size` and cut to the part inside the picture.
    fn template(&self, l: usize, center: (f32, f32), box_size: (f32, f32)) -> Template {
        let (tw, th) = Self::level_size(box_size, l);
        let k = (1 << l) as f32;
        let slack = |n: usize| (n as f32 * EDGE_SLACK).ceil();
        let (w, h) = (self.size.0 as f32 / k, self.size.1 as f32 / k);
        let xs = visible_cells(center.0 / k, tw as f32, tw, w, slack(tw));
        let ys = visible_cells(center.1 / k, th as f32, th, h, slack(th));
        let whole = self.templates[l - self.fine].resized(tw, th);
        Template {
            patch: whole.part(xs, ys).prepared(),
            center: (tw as f32 / 2.0 - xs.0 as f32, th as f32 / 2.0 - ys.0 as f32),
        }
    }

    /// The region in the next frame of the run.
    pub fn step(&mut self, frame: &GreyImage) -> Step {
        if (frame.width as usize, frame.height as usize) != self.size {
            return Step::Lost;
        }
        let prediction = if self.misses == 0 {
            let n = self.moves.len().max(1) as f32;
            let v = self
                .moves
                .iter()
                .fold((0.0, 0.0), |a, m| (a.0 + m.0 / n, a.1 + m.1 / n));
            self.velocity = v;
            (self.center.0 + v.0, self.center.1 + v.1)
        } else {
            (
                self.predicted.0 + self.velocity.0,
                self.predicted.1 + self.velocity.1,
            )
        };
        if self.outside(prediction) {
            return Step::Lost;
        }
        let planes = pyramid(frame, self.level);
        match self.search(&planes, prediction) {
            Some((center, scale, score))
                if score >= self.needed_score(center, prediction) && !self.outside(center) =>
            {
                let size = (self.box_size.0 * scale, self.box_size.1 * scale);
                if self.anchor_score(&planes, center, size) < self.options.anchor_score {
                    return self.miss(prediction);
                }
                let movement = (center.0 - self.center.0, center.1 - self.center.1);
                self.moves.push(movement);
                if self.moves.len() > 3 {
                    self.moves.remove(0);
                }
                self.center = center;
                self.box_size = size;
                self.rate += RATE_GAIN * (scale.ln() - self.rate);
                self.misses = 0;
                if score >= self.options.update_score {
                    self.update(&planes);
                }
                self.refit();
                let (w, h) = (self.size.0 as f32, self.size.1 as f32);
                Step::Found {
                    region: Region {
                        center: Vec2 {
                            x: center.0 / w,
                            y: center.1 / h,
                        },
                        size: Vec2 {
                            x: size.0 / w,
                            y: size.1 / h,
                        },
                    },
                    score,
                }
            }
            _ => self.miss(prediction),
        }
    }

    /// The least score that counts as found at `center`: `lost_score` at the prediction, rising
    /// to `update_score` one box away from it. A weak match far off is usually the background
    /// while the object is hidden, and following it would lose the object for good.
    fn needed_score(&self, center: (f32, f32), prediction: (f32, f32)) -> f32 {
        let RegionTrackerOptions {
            lost_score,
            update_score,
            ..
        } = self.options;
        let far = (center.0 - prediction.0).hypot(center.1 - prediction.1);
        let share = (far / self.box_size.0.max(self.box_size.1)).min(1.0);
        lost_score + (update_score - lost_score) * share
    }

    fn miss(&mut self, prediction: (f32, f32)) -> Step {
        self.misses += 1;
        self.predicted = prediction;
        self.velocity = (self.velocity.0 * 0.5, self.velocity.1 * 0.5);
        self.rate *= 0.5;
        self.moves.clear();
        if self.misses >= self.options.max_misses {
            Step::Lost
        } else {
            Step::Missed
        }
    }

    /// More than half the box (at `center`, level 0) lies outside the picture, and it does not
    /// fill half the picture either (an object right in front of the camera).
    fn outside(&self, center: (f32, f32)) -> bool {
        let (bw, bh) = self.box_size;
        let overlap = |c: f32, s: f32, limit: f32| {
            ((c + s / 2.0).min(limit) - (c - s / 2.0).max(0.0)).max(0.0) / s
        };
        let inside =
            overlap(center.0, bw, self.size.0 as f32) * overlap(center.1, bh, self.size.1 as f32);
        let picture = self.size.0 as f32 * self.size.1 as f32;
        inside < 0.5 && inside * bw * bh < 0.5 * picture
    }

    /// Coarse search, refinement down to the finest level, the scale search and the sub-pixel
    /// fit: (centre at level 0, scale, score).
    fn search(&self, planes: &[Plane], prediction: (f32, f32)) -> Option<((f32, f32), f32, f32)> {
        let options = &self.options;
        let l = self.level;
        let k = (1 << l) as f32;
        // The size the box should have by now; the templates are matched at that size.
        let growth = self.rate.exp();
        let box_size = (self.box_size.0 * growth, self.box_size.1 * growth);
        let t = self.template(l, prediction, box_size);
        let radius_factor = (options.search * (1.0 + 0.5 * self.misses as f32)).min(3.0);
        let long = box_size.0.max(box_size.1) / k;
        let radius = (radius_factor * long).ceil() as i32;
        let top_left = |c: (f32, f32), k: f32, t: &Template| {
            (
                (c.0 / k - t.center.0).round() as i32,
                (c.1 / k - t.center.1).round() as i32,
            )
        };
        let (px, py) = top_left(prediction, k, &t);
        let grid = ncc_grid(
            &planes[l],
            &t.patch,
            (px - radius, px + radius),
            (py - radius, py + radius),
        )?;
        let (mut x, mut y, mut score) = best(&grid);
        // Centre at level 0 of a top-left at level `l`.
        let centre_of = |x: f32, y: f32, l: usize, t: &Template| {
            let k = (1 << l) as f32;
            ((x + t.center.0) * k, (y + t.center.1) * k)
        };
        let mut center = centre_of(x as f32, y as f32, l, &t);
        let mut last_grid = grid;
        for l in (self.fine..self.level).rev() {
            let k = (1 << l) as f32;
            let t = self.template(l, center, box_size);
            let (cx, cy) = top_left(center, k, &t);
            let r = REFINE_RADIUS;
            let grid = ncc_grid(&planes[l], &t.patch, (cx - r, cx + r), (cy - r, cy + r))?;
            (x, y, score) = best(&grid);
            center = centre_of(x as f32, y as f32, l, &t);
            last_grid = grid;
        }
        // Sub-pixel position from the scores around the best one.
        let ((gx0, gx1), (gy0, gy1), scores) = &last_grid;
        let gw = (gx1 - gx0 + 1) as usize;
        let at = |xx: i32, yy: i32| {
            (xx >= *gx0 && xx <= *gx1 && yy >= *gy0 && yy <= *gy1)
                .then(|| scores[(yy - gy0) as usize * gw + (xx - gx0) as usize])
        };
        let k = (1 << self.fine) as f32;
        let dx = match (at(x - 1, y), at(x + 1, y)) {
            (Some(a), Some(b)) => parabola(a, score, b),
            _ => 0.0,
        };
        let dy = match (at(x, y - 1), at(x, y + 1)) {
            (Some(a), Some(b)) => parabola(a, score, b),
            _ => 0.0,
        };
        let center = (center.0 + dx * k, center.1 + dy * k);
        let (scale, scaled) = self.scale(planes, center, box_size);
        // The box stops growing at `MAX_BOX` pictures: nothing more can be seen of the object.
        let most = (MAX_BOX * self.size.0 as f32 / self.box_size.0)
            .min(MAX_BOX * self.size.1 as f32 / self.box_size.1);
        Some((center, (growth * scale).min(most), score.max(scaled)))
    }

    /// The scale of the box at `center` relative to `box_size`, and its NCC. The picture under
    /// boxes of `exp(k * scale_step)` times the size is resampled to the template (no rounding to
    /// whole pixels, so a small box is measured as well as a large one); a parabola through the
    /// best score and its neighbours gives the step. The anchor votes too: the adaptive template
    /// learns whatever size error the box already has, the anchor does not.
    fn scale(&self, planes: &[Plane], center: (f32, f32), box_size: (f32, f32)) -> (f32, f32) {
        let step = self.options.scale_step;
        let k = (1 << self.fine) as f32;
        let at = (center.0 / k, center.1 / k);
        let template = &self.templates[0];
        let sized = |i: i32| {
            let s = (i as f32 * step).exp();
            (box_size.0 * s, box_size.1 * s)
        };
        let scores: Vec<(f32, f32)> = (-SCALE_STEPS..=SCALE_STEPS)
            .map(|i| {
                let size = sized(i);
                let own = box_ncc(&planes[self.fine], at, (size.0 / k, size.1 / k), template);
                (
                    own,
                    own + ANCHOR_VOTE * self.anchor_at(planes, center, size),
                )
            })
            .collect();
        let best = (0..scores.len())
            .max_by(|&a, &b| scores[a].1.total_cmp(&scores[b].1))
            .unwrap_or(SCALE_STEPS as usize);
        let offset = if best == 0 || best + 1 == scores.len() {
            0.0
        } else {
            parabola(scores[best - 1].1, scores[best].1, scores[best + 1].1)
        };
        let steps = best as f32 - SCALE_STEPS as f32 + offset;
        ((steps * step).exp(), scores[best].0)
    }

    /// NCC of the anchor with the picture under a box of `size` at `center` (level 0), at the
    /// anchor's own resolution: a grown box is compared by what the first one could show.
    fn anchor_at(&self, planes: &[Plane], center: (f32, f32), size: (f32, f32)) -> f32 {
        let long = size.0.max(size.1);
        let side = |p: &Patch| p.w.max(p.h) as f32;
        let Some(anchor) = self
            .anchors
            .iter()
            .find(|p| side(p) <= long * REFIT_RATIO)
            .or(self.anchors.last())
        else {
            return 0.0;
        };
        let mut l = 0;
        while l + 1 < planes.len() && long / (2 << l) as f32 >= side(anchor) {
            l += 1;
        }
        let k = (1 << l) as f32;
        box_ncc(
            &planes[l],
            (center.0 / k, center.1 / k),
            (size.0 / k, size.1 / k),
            anchor,
        )
    }

    /// The drift guard: the best anchor score within one anchor pixel of `center`.
    fn anchor_score(&self, planes: &[Plane], center: (f32, f32), size: (f32, f32)) -> f32 {
        let pixel = size.0.max(size.1) / self.anchors[0].w.max(self.anchors[0].h) as f32;
        let mut best = f32::NEG_INFINITY;
        for (dx, dy) in [(0.0, 0.0), (-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
            let at = (center.0 + dx * pixel, center.1 + dy * pixel);
            best = best.max(self.anchor_at(planes, at, size));
        }
        best
    }

    /// Blends the picture under the current box into every template, where it is inside the
    /// picture.
    fn update(&mut self, planes: &[Plane]) {
        let rate = self.options.update_rate;
        for l in self.fine..=self.level {
            let k = (1 << l) as f32;
            let center = (self.center.0 / k, self.center.1 / k);
            let size = (self.box_size.0 / k, self.box_size.1 / k);
            let stored = &mut self.templates[l - self.fine];
            let patch = Patch::sampled(&planes[l], center, size, stored.w, stored.h);
            let plane = &planes[l];
            let (x0, x1) = visible_cells(center.0, size.0, stored.w, plane.w as f32, 0.0);
            let (y0, y1) = visible_cells(center.1, size.1, stored.h, plane.h as f32, 0.0);
            for y in y0..y1 {
                let row = y * stored.w + x0..y * stored.w + x1;
                for (t, p) in stored.data[row.clone()].iter_mut().zip(&patch.data[row]) {
                    *t = (1.0 - rate) * *t + rate * p;
                }
            }
        }
    }
}

/// Merges the backward run (newest first), the start box and the forward run into one track on
/// the uniform grid of `step`: grid points without a sample inside the run are filled by linear
/// interpolation, centres smoothed with a centred 3-sample mean, sizes with a 9-sample mean,
/// then thinned with [`RegionTrack::thinned`]. Samples off the grid are ignored.
pub fn finish_region_track(
    start: (Time, Region),
    backward: &[(Time, Region)],
    forward: &[(Time, Region)],
    step: Time,
) -> RegionTrack {
    let g = step.flicks().max(1);
    let origin = start.0.flicks();
    // Grid index relative to the start → region.
    let mut known: Vec<(i64, Region)> = backward
        .iter()
        .chain(std::iter::once(&start))
        .chain(forward)
        .filter(|(t, _)| (t.flicks() - origin).rem_euclid(g) == 0)
        .map(|(t, r)| ((t.flicks() - origin) / g, *r))
        .collect();
    known.sort_by_key(|(k, _)| *k);
    known.dedup_by_key(|(k, _)| *k);
    let (first, last) = (known[0].0, known[known.len() - 1].0);
    let mut dense: Vec<Region> = Vec::with_capacity((last - first + 1) as usize);
    let mut next = 0;
    for k in first..=last {
        while known[next].0 < k {
            next += 1;
        }
        if known[next].0 == k {
            dense.push(known[next].1);
        } else {
            let (ka, a) = known[next - 1];
            let (kb, b) = known[next];
            let e = (k - ka) as f32 / (kb - ka) as f32;
            let lerp = |x: Vec2, y: Vec2| Vec2 {
                x: x.x + (y.x - x.x) * e,
                y: x.y + (y.y - x.y) * e,
            };
            dense.push(Region {
                center: lerp(a.center, b.center),
                size: lerp(a.size, b.size),
            });
        }
    }
    let mean = |i: usize, radius: usize, f: &dyn Fn(&Region) -> Vec2| {
        let (a, b) = (i.saturating_sub(radius), (i + radius).min(dense.len() - 1));
        let n = (b - a + 1) as f32;
        let sum = dense[a..=b].iter().fold(Vec2 { x: 0.0, y: 0.0 }, |s, r| {
            let v = f(r);
            Vec2 {
                x: s.x + v.x,
                y: s.y + v.y,
            }
        });
        Vec2 {
            x: sum.x / n,
            y: sum.y / n,
        }
    };
    let samples = (0..dense.len())
        .map(|i| RegionSample {
            time: Time::from_flicks(origin + (first + i as i64) * g),
            center: mean(i, 1, &|r| r.center),
            size: mean(i, 4, &|r| r.size),
        })
        .collect();
    RegionTrack { samples }.thinned(STORED_CENTER_TOLERANCE, STORED_SIZE_TOLERANCE)
}

#[cfg(test)]
mod tests;
