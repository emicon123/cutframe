//! The classical region tracker (ADR-0013 amendment 2026-12-16, design `region-tracking.md` §5):
//! zero-mean normalised cross-correlation (NCC) template matching on a grey pyramid, with
//! constant-velocity prediction, an adaptive template guarded by the first (anchor) template, a
//! three-step scale search and an explicit lost state. Pure, deterministic, single-threaded; no
//! model and no dependency beyond `app-core`.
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
const MAX_LEVEL: usize = 4;
/// Refinement search radius at the finer levels, pixels.
const REFINE_RADIUS: i32 = 2;

/// An 8-bit grey picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GreyImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl GreyImage {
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
    /// Scales tried at the finest level: `1 - s`, `1`, `1 + s`.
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
        let (sx, sy) = (self.w as f32 / w as f32, self.h as f32 / h as f32);
        let mut data = Vec::with_capacity(w * h);
        for j in 0..h {
            for i in 0..w {
                data.push(plane.sample((i as f32 + 0.5) * sx, (j as f32 + 0.5) * sy));
            }
        }
        Self { w, h, data }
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
    /// Coarse level of the search.
    level: usize,
    /// The finest level matched (`max(0, level - 2)`).
    fine: usize,
    /// Picture size at level 0.
    size: (usize, usize),
    /// Templates per level `fine..=level` at the start box's size (index `l - fine`).
    templates: Vec<Patch>,
    /// The first template at the finest level, never updated.
    anchor: Patch,
    /// Box at level 0, pixels: the last found centre and the current size.
    center: (f32, f32),
    box_size: (f32, f32),
    /// Displacements (level-0 pixels) of the last found frames, newest last, at most 3.
    moves: Vec<(f32, f32)>,
    /// The prediction during misses, and the velocity it moves by.
    predicted: (f32, f32),
    velocity: (f32, f32),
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
        let long = box_size.0.max(box_size.1);
        let mut level = 0;
        while level < MAX_LEVEL && long / (1 << level) as f32 > options.template_max as f32 {
            level += 1;
        }
        let fine = level.saturating_sub(2);
        let planes = pyramid(frame, level);
        let templates: Vec<Patch> = (fine..=level)
            .map(|l| Self::cut_at(&planes[l], center, box_size, l))
            .collect();
        let full = Self::cut_at(&planes[0], center, box_size, 0);
        if full.std_dev() < options.min_spread {
            return Err(StartError::NoDetail);
        }
        Ok(Self {
            options,
            level,
            fine,
            size: (w, h),
            anchor: templates[0].clone(),
            templates,
            center,
            box_size,
            moves: Vec::new(),
            predicted: center,
            velocity: (0.0, 0.0),
            misses: 0,
        })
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

    /// The template of level `l` at the current box size.
    fn template(&self, l: usize, box_size: (f32, f32)) -> Prepared {
        let (tw, th) = Self::level_size(box_size, l);
        self.templates[l - self.fine].resized(tw, th).prepared()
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
                if score >= self.options.lost_score && !self.outside(center) =>
            {
                let size = (self.box_size.0 * scale, self.box_size.1 * scale);
                if self.anchor_score(&planes[self.fine], center, size) < self.options.anchor_score {
                    return self.miss(prediction);
                }
                let movement = (center.0 - self.center.0, center.1 - self.center.1);
                self.moves.push(movement);
                if self.moves.len() > 3 {
                    self.moves.remove(0);
                }
                self.center = center;
                self.box_size = size;
                self.misses = 0;
                if score >= self.options.update_score {
                    self.update(&planes);
                }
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

    fn miss(&mut self, prediction: (f32, f32)) -> Step {
        self.misses += 1;
        self.predicted = prediction;
        self.velocity = (self.velocity.0 * 0.5, self.velocity.1 * 0.5);
        self.moves.clear();
        if self.misses >= self.options.max_misses {
            Step::Lost
        } else {
            Step::Missed
        }
    }

    /// More than half the box (at `center`, level 0) lies outside the picture.
    fn outside(&self, center: (f32, f32)) -> bool {
        let (bw, bh) = self.box_size;
        let overlap = |c: f32, s: f32, limit: f32| {
            ((c + s / 2.0).min(limit) - (c - s / 2.0).max(0.0)).max(0.0) / s
        };
        let inside =
            overlap(center.0, bw, self.size.0 as f32) * overlap(center.1, bh, self.size.1 as f32);
        inside < 0.5
    }

    /// Coarse search, refinement down to the finest level, the scale search and the sub-pixel
    /// fit: (centre at level 0, scale, score).
    fn search(&self, planes: &[Plane], prediction: (f32, f32)) -> Option<((f32, f32), f32, f32)> {
        let options = &self.options;
        let l = self.level;
        let k = (1 << l) as f32;
        let t = self.template(l, self.box_size);
        let radius_factor = (options.search * (1.0 + 0.5 * self.misses as f32)).min(3.0);
        let radius = (radius_factor * t.w.max(t.h) as f32).ceil() as i32;
        let top_left = |c: (f32, f32), k: f32, t: &Prepared| {
            (
                (c.0 / k - t.w as f32 / 2.0).round() as i32,
                (c.1 / k - t.h as f32 / 2.0).round() as i32,
            )
        };
        let (px, py) = top_left(prediction, k, &t);
        let grid = ncc_grid(
            &planes[l],
            &t,
            (px - radius, px + radius),
            (py - radius, py + radius),
        )?;
        let (mut x, mut y, mut score) = best(&grid);
        // Centre at level 0 of a top-left at level `l`.
        let centre_of = |x: f32, y: f32, l: usize, t: &Prepared| {
            let k = (1 << l) as f32;
            ((x + t.w as f32 / 2.0) * k, (y + t.h as f32 / 2.0) * k)
        };
        let mut center = centre_of(x as f32, y as f32, l, &t);
        let mut last_grid = grid;
        let mut last_t = t;
        for l in (self.fine..self.level).rev() {
            let k = (1 << l) as f32;
            let t = self.template(l, self.box_size);
            let (cx, cy) = top_left(center, k, &t);
            let r = REFINE_RADIUS;
            let grid = ncc_grid(&planes[l], &t, (cx - r, cx + r), (cy - r, cy + r))?;
            (x, y, score) = best(&grid);
            center = centre_of(x as f32, y as f32, l, &t);
            last_grid = grid;
            last_t = t;
        }
        // Scale search at the finest level, about the found centre: the scores of the template
        // scaled by 1 - s and 1 + s (best within one pixel), then a parabola through the three
        // scores gives the scale (at most half a step per frame; jitter is smoothed later).
        let fine = self.fine;
        let mut side_scores = [None, None];
        for (slot, s) in [1.0 - options.scale_step, 1.0 + options.scale_step]
            .into_iter()
            .enumerate()
        {
            let size = (self.box_size.0 * s, self.box_size.1 * s);
            let ts = self.template(fine, size);
            if (ts.w, ts.h) == (last_t.w, last_t.h) {
                continue;
            }
            let k = (1 << fine) as f32;
            let (cx, cy) = top_left(center, k, &ts);
            side_scores[slot] = ncc_grid(&planes[fine], &ts, (cx - 1, cx + 1), (cy - 1, cy + 1))
                .map(|grid| best(&grid).2);
        }
        let scale = match side_scores {
            [Some(smaller), Some(larger)] if smaller.max(larger) > score - 0.05 => {
                1.0 + options.scale_step * parabola(smaller, score, larger)
            }
            _ => 1.0,
        };
        // Sub-pixel position from the scores around the best one.
        let ((gx0, gx1), (gy0, gy1), scores) = &last_grid;
        let gw = (gx1 - gx0 + 1) as usize;
        let at = |xx: i32, yy: i32| {
            (xx >= *gx0 && xx <= *gx1 && yy >= *gy0 && yy <= *gy1)
                .then(|| scores[(yy - gy0) as usize * gw + (xx - gx0) as usize])
        };
        let k = (1 << fine) as f32;
        let dx = match (at(x - 1, y), at(x + 1, y)) {
            (Some(a), Some(b)) => parabola(a, score, b),
            _ => 0.0,
        };
        let dy = match (at(x, y - 1), at(x, y + 1)) {
            (Some(a), Some(b)) => parabola(a, score, b),
            _ => 0.0,
        };
        let center = (center.0 + dx * k, center.1 + dy * k);
        Some((center, scale, score))
    }

    /// NCC of the anchor template (at `size`) at `center` on the finest level.
    fn anchor_score(&self, plane: &Plane, center: (f32, f32), size: (f32, f32)) -> f32 {
        let (tw, th) = Self::level_size(size, self.fine);
        let anchor = self.anchor.resized(tw, th).prepared();
        let k = (1 << self.fine) as f32;
        let x = (center.0 / k - tw as f32 / 2.0).round() as i32;
        let y = (center.1 / k - th as f32 / 2.0).round() as i32;
        // The best within one pixel (the found centre is sub-pixel).
        ncc_grid(plane, &anchor, (x - 1, x + 1), (y - 1, y + 1)).map_or(0.0, |grid| best(&grid).2)
    }

    /// Blends the patch at the current box into every template.
    fn update(&mut self, planes: &[Plane]) {
        let rate = self.options.update_rate;
        for l in self.fine..=self.level {
            let stored = &self.templates[l - self.fine];
            let patch =
                Self::cut_at(&planes[l], self.center, self.box_size, l).resized(stored.w, stored.h);
            let stored = &mut self.templates[l - self.fine];
            for (t, p) in stored.data.iter_mut().zip(&patch.data) {
                *t = (1.0 - rate) * *t + rate * p;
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
