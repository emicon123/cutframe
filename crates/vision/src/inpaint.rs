//! Taking an object out of a video (F4.03, design `object-removal.md`, ADR-0016): the object's place is
//! filled with the background that other frames show there, and with background made up from its
//! surroundings where no frame does. Classical, no model.
//!
//! Three passes over the same frames, so that nothing but a few pictures is held in memory:
//!
//! 1. [`Planner`]: small grey frames; how the camera moved and which frames show what.
//! 2. [`Stages`]: the full frames it asks for; the scenes without the object.
//! 3. [`Remover::fill`]: every frame; the stage moved to where the camera is, in this frame's light.

mod align;
mod plate;
mod synth;

pub use align::Rect;
pub use plate::{Planner, Scene, Stage, Stages, batches};

use align::{Fit, Homography};

/// The work was stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("cancelled")]
pub struct Cancelled;

/// One plane of a [`Picture`], rows without gaps.
#[derive(Debug, Clone, Copy)]
pub struct Plane<'a> {
    pub width: usize,
    pub height: usize,
    /// Picture pixels per sample along both axes: 1, or 2 for 4:2:0 colour.
    pub step: usize,
    pub data: &'a [u16],
}

/// A frame as the file stores it: Y'CbCr 4:2:0, or R'G'B' in any order.
#[derive(Debug, Clone, Copy)]
pub struct Picture<'a> {
    pub width: usize,
    pub height: usize,
    /// The largest value a sample can have.
    pub max: u16,
    /// All planes carry brightness.
    pub rgb: bool,
    pub planes: [Plane<'a>; 3],
}

impl Plane<'_> {
    fn cubic(&self, x: f32, y: f32) -> Option<f32> {
        // Half a sample outside is still the picture's edge.
        let inside = |v: f32, n: usize| v >= -0.5 && v <= n as f32 - 0.5;
        if !inside(x, self.width) || !inside(y, self.height) {
            return None;
        }
        cubic(self.width, self.height, x, y, |at| {
            Some(f32::from(self.data[at]))
        })
    }
}

/// Catmull-Rom at a place in samples; `None` when the nearest sample is unknown. Unknown samples
/// around it are left out.
fn cubic(
    width: usize,
    height: usize,
    x: f32,
    y: f32,
    value: impl Fn(usize) -> Option<f32>,
) -> Option<f32> {
    let clamp = |v: f32, n: usize| (v.max(0.0) as usize).min(n - 1);
    if !(x > -1.0 && y > -1.0 && x < width as f32 && y < height as f32) {
        return None;
    }
    let nearest = value(clamp(y.round(), height) * width + clamp(x.round(), width))?;
    let weights = |t: f32| {
        let (t2, t3) = (t * t, t * t * t);
        [
            0.5 * (-t3 + 2.0 * t2 - t),
            0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
            0.5 * (-3.0 * t3 + 4.0 * t2 + t),
            0.5 * (t3 - t2),
        ]
    };
    let (fx, fy) = (x.floor(), y.floor());
    let (wx, wy) = (weights(x - fx), weights(y - fy));
    let mut sum = 0.0;
    for (j, wy) in wy.iter().enumerate() {
        let row = clamp(fy + j as f32 - 1.0, height) * width;
        for (i, wx) in wx.iter().enumerate() {
            let v = value(row + clamp(fx + i as f32 - 1.0, width)).unwrap_or(nearest);
            sum += wx * wy * v;
        }
    }
    Some(sum)
}

/// A part of a frame in pixels; even, so that it holds whole 4:2:0 samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileRect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// The new pixels of a [`TileRect`], planes like the picture's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    pub planes: [Vec<u16>; 3],
}

/// Side of the squares on which the light is compared, in picture pixels, at least.
const LIGHT_CELL: usize = 8;
/// Squares per axis, at most.
const LIGHT_GRID: usize = 48;

/// The third pass.
#[derive(Debug)]
pub struct Remover {
    /// In time order.
    pub stages: Vec<Stage>,
}

impl Remover {
    /// The first and last frame it fills.
    pub fn span(&self) -> Option<(usize, usize)> {
        let first = self.stages.first()?.scene.first();
        Some((first, self.stages.last()?.scene.last()))
    }

    /// The part of the replaced pixels that no frame showed, 0..=1, in the frames it fills.
    pub fn made_up(&self) -> f32 {
        let frames = |stage: &Stage| (stage.scene.last() - stage.scene.first() + 1) as f32;
        let all: f32 = self.stages.iter().map(frames).sum();
        let made = self.stages.iter().map(|s| s.made_up * frames(s));
        made.sum::<f32>() / all.max(1.0)
    }

    /// Frame `index` without the object, inside `tile`. `object` covers the object in pixels
    /// (`x0, y0, x1, y1`); over `soft` pixels around it the made picture fades into the real one.
    pub fn fill(
        &self,
        index: usize,
        picture: &Picture,
        tile: TileRect,
        object: [f32; 4],
        soft: f32,
    ) -> Tile {
        let mut out: [Vec<u16>; 3] = picture.planes.map(|plane| {
            let (x, y) = (tile.x / plane.step, tile.y / plane.step);
            let (w, h) = (tile.width / plane.step, tile.height / plane.step);
            (y..y + h)
                .flat_map(|y| &plane.data[y * plane.width + x..][..w])
                .copied()
                .collect()
        });
        let shown: Vec<(&Stage, Fit, f32)> = self
            .stages
            .iter()
            .filter_map(|stage| {
                let (fit, weight) = stage.scene.at(index)?;
                Some((stage, fit, weight))
            })
            .collect();
        let made: Vec<([Vec<Option<f32>>; 3], f32)> = shown
            .iter()
            .map(|(stage, fit, weight)| {
                let map = nudge(stage, fit, picture, tile, object);
                let mut planes = [0, 1, 2].map(|n| warp(stage, n, &map, picture, tile));
                for (n, made) in planes.iter_mut().enumerate() {
                    relight(made, picture, n, tile, object);
                }
                (planes, *weight)
            })
            .collect();
        for (n, out) in out.iter_mut().enumerate() {
            let step = picture.planes[n].step;
            let width = tile.width / step;
            for (at, value) in out.iter_mut().enumerate() {
                let away = distance(tile, step, at % width, at / width, object);
                let cover = 1.0 - smoothstep(away / soft.max(1e-3));
                if cover <= 0.0 {
                    continue;
                }
                // The scene that fades in lies over the one before it.
                let mut filled: Option<f32> = None;
                for (planes, weight) in &made {
                    if let Some(new) = planes[n][at] {
                        filled = Some(filled.map_or(new, |old| old + (new - old) * weight));
                    }
                }
                if let Some(filled) = filled {
                    let real = f32::from(*value);
                    *value = (real + (filled - real) * cover)
                        .clamp(0.0, f32::from(picture.max))
                        .round() as u16;
                }
            }
        }
        Tile { planes: out }
    }
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How far a sample of the tile is outside the object, in picture pixels (0 inside).
fn distance(tile: TileRect, step: usize, x: usize, y: usize, object: [f32; 4]) -> f32 {
    let px = tile.x as f32 + (x as f32 + 0.5) * step as f32;
    let py = tile.y as f32 + (y as f32 + 0.5) * step as f32;
    let dx = (object[0] - px).max(px - object[2]).max(0.0);
    let dy = (object[1] - py).max(py - object[3]).max(0.0);
    dx.hypot(dy)
}

/// Centred coordinates of a sample of the tile.
fn centred(picture: &Picture, tile: TileRect, step: usize, x: usize, y: usize) -> (f64, f64) {
    let size = picture.width as f64;
    (
        (tile.x as f64 + (x as f64 + 0.5) * step as f64) / size - 0.5,
        (tile.y as f64 + (y as f64 + 0.5) * step as f64 - picture.height as f64 / 2.0) / size,
    )
}

/// The stage as the camera sees it in this frame.
fn warp(
    stage: &Stage,
    n: usize,
    map: &Homography,
    picture: &Picture,
    tile: TileRect,
) -> Vec<Option<f32>> {
    let step = picture.planes[n].step;
    let (w, h) = (tile.width / step, tile.height / step);
    (0..w * h)
        .map(|at| {
            let (x, y) = centred(picture, tile, step, at % w, at / w);
            let (u, v) = map.apply(x, y);
            stage.sample(n, u, v)
        })
        .collect()
}

/// The fit, shifted so that the stage meets the real picture around the object: things nearer or
/// farther than the rest of the scene move differently.
fn nudge(
    stage: &Stage,
    fit: &Fit,
    picture: &Picture,
    tile: TileRect,
    object: [f32; 4],
) -> Homography {
    const ROUNDS: usize = 6;
    /// Pixels, for a picture 1000 wide.
    const MOST: f64 = 6.0;
    let plane = &picture.planes[0];
    let size = picture.width as f64;
    let ring: Vec<(usize, usize)> = {
        let area = tile.width * tile.height;
        let stride = ((area as f64 / 8000.0).sqrt().ceil() as usize).max(1);
        (1..tile.height.saturating_sub(1))
            .step_by(stride)
            .flat_map(|y| {
                (1..tile.width.saturating_sub(1))
                    .step_by(stride)
                    .map(move |x| (x, y))
            })
            .filter(|&(x, y)| distance(tile, 1, x, y, object) > 0.0)
            .collect()
    };
    let map = fit.map;
    let mut shift = (0.0f64, 0.0f64);
    let place = |shift: (f64, f64), x: usize, y: usize| {
        let (cx, cy) = centred(picture, tile, 1, x, y);
        map.apply(cx + shift.0 / size, cy + shift.1 / size)
    };
    let scale = f32::from(picture.max) / 255.0;
    for _ in 0..ROUNDS {
        let mut samples = Vec::with_capacity(ring.len());
        for &(x, y) in &ring {
            let sample = |dx: f64, dy: f64| {
                let (u, v) = place((shift.0 + dx, shift.1 + dy), x, y);
                stage.sample(0, u, v)
            };
            let (Some(middle), Some(l), Some(r), Some(t), Some(b)) = (
                sample(0.0, 0.0),
                sample(-1.0, 0.0),
                sample(1.0, 0.0),
                sample(0.0, -1.0),
                sample(0.0, 1.0),
            ) else {
                continue;
            };
            let real = f32::from(plane.data[(tile.y + y) * plane.width + tile.x + x]);
            samples.push((
                f64::from((real - middle) / scale),
                f64::from((r - l) / (2.0 * scale)),
                f64::from((b - t) / (2.0 * scale)),
            ));
        }
        if samples.len() < 50 {
            return map;
        }
        // The light may differ.
        let mut errors: Vec<f64> = samples.iter().map(|s| s.0).collect();
        let half = errors.len() / 2;
        let light = *errors.select_nth_unstable_by(half, f64::total_cmp).1;
        // Stiff, so that a plain surface does not slide.
        let n = samples.len() as f64;
        let mut a = [2.0 * n, 0.0, 2.0 * n];
        let mut b = [-2.0 * n * shift.0, -2.0 * n * shift.1];
        for (error, gx, gy) in samples {
            let e = error - light;
            let weight = 1.0 / (1.0 + (e / 8.0) * (e / 8.0)).powi(2);
            a[0] += weight * gx * gx;
            a[1] += weight * gx * gy;
            a[2] += weight * gy * gy;
            b[0] += weight * gx * e;
            b[1] += weight * gy * e;
        }
        let det = a[0] * a[2] - a[1] * a[1];
        let step = (
            (a[2] * b[0] - a[1] * b[1]) / det,
            (a[0] * b[1] - a[1] * b[0]) / det,
        );
        shift = (shift.0 + step.0, shift.1 + step.1);
        if step.0.hypot(step.1) < 0.01 {
            break;
        }
    }
    if shift.0.hypot(shift.1) > MOST * size / 1000.0 {
        return map;
    }
    // map ∘ shift
    let (dx, dy) = (shift.0 / size, shift.1 / size);
    let m = map.0;
    let mut moved = m;
    for row in 0..3 {
        moved[3 * row + 2] += m[3 * row] * dx + m[3 * row + 1] * dy;
    }
    let last = moved[8];
    Homography(moved.map(|v| v / last))
}

/// Adds what the real picture around the object differs from the stage, spread smoothly inwards
/// (a membrane, after Pérez et al. 2003): the light, a shadow's edge, the camera's exposure.
fn relight(
    made: &mut [Option<f32>],
    picture: &Picture,
    n: usize,
    tile: TileRect,
    object: [f32; 4],
) {
    let plane = &picture.planes[n];
    let step = plane.step;
    let (w, h) = (tile.width / step, tile.height / step);
    let cell = (tile.width.max(tile.height) / LIGHT_GRID).max(LIGHT_CELL) / step;
    let (gw, gh) = (w.div_ceil(cell), h.div_ceil(cell));
    let mut sums = vec![(0.0f32, 0.0f32); gw * gh];
    let real = |x: usize, y: usize| {
        f32::from(plane.data[(tile.y / step + y) * plane.width + tile.x / step + x])
    };
    let mut errors = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if let Some(value) = made[y * w + x]
                && distance(tile, step, x, y, object) > 0.0
            {
                errors.push((y / cell * gw + x / cell, real(x, y) - value));
            }
        }
    }
    if errors.is_empty() {
        return;
    }
    let half = errors.len() / 2;
    let middle = errors
        .select_nth_unstable_by(half, |a, b| a.1.total_cmp(&b.1))
        .1
        .1;
    // Something that passes by is not light.
    let spread = 12.0 * f32::from(picture.max) / 255.0;
    for (at, error) in errors {
        let e = (error - middle) / spread;
        let weight = 1.0 / ((1.0 + e * e) * (1.0 + e * e));
        sums[at].0 += weight * error;
        sums[at].1 += weight;
    }
    let least = 0.15 * (cell * cell) as f32;
    let known: Vec<bool> = sums.iter().map(|s| s.1 >= least).collect();
    let mut grid: Vec<f32> = sums
        .iter()
        .zip(&known)
        .map(|(s, known)| if *known { s.0 / s.1 } else { middle })
        .collect();
    // Laplace's equation inside, by relaxation.
    for _ in 0..3 * gw.max(gh) {
        for y in 0..gh {
            for x in 0..gw {
                let at = y * gw + x;
                if known[at] {
                    continue;
                }
                let mean = (grid[at - usize::from(x > 0)]
                    + grid[at + usize::from(x + 1 < gw)]
                    + grid[at - if y > 0 { gw } else { 0 }]
                    + grid[at + if y + 1 < gh { gw } else { 0 }])
                    / 4.0;
                grid[at] += 1.7 * (mean - grid[at]);
            }
        }
    }
    for y in 0..h {
        for x in 0..w {
            if let Some(value) = &mut made[y * w + x] {
                let gx = ((x as f32 + 0.5) / cell as f32 - 0.5).clamp(0.0, gw as f32 - 1.0);
                let gy = ((y as f32 + 0.5) / cell as f32 - 0.5).clamp(0.0, gh as f32 - 1.0);
                let (x0, y0) = (gx as usize, gy as usize);
                let (x1, y1) = ((x0 + 1).min(gw - 1), (y0 + 1).min(gh - 1));
                let (ax, ay) = (gx - x0 as f32, gy - y0 as f32);
                let top = grid[y0 * gw + x0] * (1.0 - ax) + grid[y0 * gw + x1] * ax;
                let low = grid[y1 * gw + x0] * (1.0 - ax) + grid[y1 * gw + x1] * ax;
                *value += top * (1.0 - ay) + low * ay;
            }
        }
    }
}

#[cfg(test)]
mod tests;
