//! The network on the CPU, written for clarity: what `shaders/upscale.wgsl` has to compute.

use super::{SCALE, UpscaleModel};

/// Enlarges a picture of `width x height` R'G'B' values (rows of `[r, g, b]`, 0 to 1). Convolutions see
/// zeros outside the picture. The result is not clamped.
pub fn upscale(
    model: &UpscaleModel,
    picture: &[[f32; 3]],
    (width, height): (usize, usize),
) -> Vec<[f32; 3]> {
    assert_eq!(picture.len(), width * height, "the size of the picture");
    // One plane per channel.
    let mut planes: Vec<Vec<f32>> = (0..3)
        .map(|c| picture.iter().map(|p| p[c].clamp(0.0, 1.0)).collect())
        .collect();
    for layer in model.layers() {
        planes = (0..layer.outputs)
            .map(|output| {
                let mut plane = vec![layer.bias[output]; width * height];
                for (input, values) in planes.iter().enumerate() {
                    let kernel = &layer.weights[(output * layer.inputs + input) * 9..][..9];
                    add_convolved(&mut plane, values, kernel, (width, height));
                }
                for value in &mut plane {
                    if *value < 0.0 {
                        *value *= layer.slopes[output];
                    }
                }
                plane
            })
            .collect();
    }
    let scale = SCALE as usize;
    let mut out = Vec::with_capacity(width * scale * height * scale);
    for y in 0..height * scale {
        for x in 0..width * scale {
            let from = y / scale * width + x / scale;
            let part = y % scale * scale + x % scale;
            out.push(std::array::from_fn(|c| {
                picture[from][c].clamp(0.0, 1.0) + planes[c * scale * scale + part][from]
            }));
        }
    }
    out
}

fn add_convolved(out: &mut [f32], values: &[f32], kernel: &[f32], (width, height): (usize, usize)) {
    for (n, weight) in kernel.iter().enumerate() {
        let (dx, dy) = ((n % 3) as isize - 1, (n / 3) as isize - 1);
        for y in 0..height {
            let Some(row) = y.checked_add_signed(dy).filter(|row| *row < height) else {
                continue;
            };
            for x in 0..width {
                if let Some(column) = x.checked_add_signed(dx).filter(|c| *c < width) {
                    out[y * width + x] += weight * values[row * width + column];
                }
            }
        }
    }
}

/// The detail filter after the network, one picture after another: what `shaders/upscale_detail.wgsl` has
/// to compute.
///
/// The result is a smooth enlargement of the input plus 0.7 of the detail the network adds to it. Detail is
/// without what the network adds on average around a place, and is averaged over time where the input does
/// not change.
#[derive(Debug, Default)]
pub struct Detail {
    /// The last picture and the detail shown with it.
    last: Option<[Vec<[f32; 3]>; 2]>,
}

impl Detail {
    pub fn next(
        &mut self,
        picture: &[[f32; 3]],
        enlarged: &[[f32; 3]],
        (width, height): (usize, usize),
    ) -> Vec<[f32; 3]> {
        const CELL: usize = 16;
        let clamped = |p: &[[f32; 3]]| -> Vec<[f32; 3]> {
            p.iter().map(|p| p.map(|v| v.clamp(0.0, 1.0))).collect()
        };
        let (picture, enlarged) = (clamped(picture), clamped(enlarged));
        // The change of every pixel.
        let changes: Option<Vec<f32>> = self.last.as_ref().map(|[last, _]| {
            let change = |(a, b): (&[f32; 3], &[f32; 3])| {
                (0..3).map(|c| (a[c] - b[c]).abs()).sum::<f32>() / 3.0
            };
            picture.iter().zip(last).map(change).collect()
        });
        let (across, down) = (width.div_ceil(CELL), height.div_ceil(CELL));
        let mut added = vec![[0.0f32; 3]; across * down];
        let mut changed_cells = 0;
        for (n, added) in added.iter_mut().enumerate() {
            let (x0, y0) = (n % across * CELL, n / across * CELL);
            let (x1, y1) = ((x0 + CELL).min(width), (y0 + CELL).min(height));
            let (mut change, count) = (0.0, ((x1 - x0) * (y1 - y0)) as f32);
            for (x, y) in (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))) {
                let at = y * width + x;
                change += changes.as_ref().map_or(0.0, |c| c[at]);
                for c in 0..3 {
                    let four = [(0, 0), (1, 0), (0, 1), (1, 1)]
                        .map(|(i, j)| enlarged[(2 * y + j) * 2 * width + 2 * x + i][c]);
                    added[c] += (four.iter().sum::<f32>() / 4.0 - picture[at][c]) / count;
                }
            }
            changed_cells += usize::from(change / count > 12.0 / 255.0);
        }
        let cut = 2 * changed_cells > added.len();

        let mut result = Vec::with_capacity(enlarged.len());
        let mut details = Vec::with_capacity(enlarged.len());
        for (x, y) in (0..2 * height).flat_map(|y| (0..2 * width).map(move |x| (x, y))) {
            let at = y * 2 * width + x;
            let keep = match &changes {
                Some(changes) if !cut => {
                    let around = |v: usize, end: usize| v.saturating_sub(2)..(v + 3).min(end);
                    let (rows, columns) = (around(y / 2, height), around(x / 2, width));
                    let count = (rows.len() * columns.len()) as f32;
                    let sum: f32 = rows
                        .map(|y| changes[y * width..][columns.clone()].iter().sum::<f32>())
                        .sum();
                    let t = ((sum / count * 255.0 - 1.0) / 5.0).clamp(0.0, 1.0);
                    0.9 * (1.0 - t * t * (3.0 - 2.0 * t))
                }
                _ => 0.0,
            };
            let mut detail = [0.0; 3];
            let mut value = [0.0; 3];
            for c in 0..3 {
                let base = cubic(&picture, (width, height), (x, y), c).clamp(0.0, 1.0);
                let place = |v: usize| (v as f32 + 0.5) / (2 * CELL) as f32 - 0.5;
                let low = linear(&added, (across, down), (place(x), place(y)), c);
                detail[c] = enlarged[at][c] - base - low;
                if let Some([_, last]) = &self.last {
                    detail[c] += (last[at][c] - detail[c]) * keep;
                }
                value[c] = (base + 0.7 * detail[c]).clamp(0.0, 1.0);
            }
            details.push(detail);
            result.push(value);
        }
        self.last = Some([picture, details]);
        result
    }
}

/// `values` of `size`, between four of them.
fn linear(values: &[[f32; 3]], size: (usize, usize), (x, y): (f32, f32), c: usize) -> f32 {
    let at = |x: f32, y: f32| {
        let x = x.clamp(0.0, (size.0 - 1) as f32) as usize;
        let y = y.clamp(0.0, (size.1 - 1) as f32) as usize;
        values[y * size.0 + x][c]
    };
    let (left, top) = (x.floor(), y.floor());
    let (u, v) = (x - left, y - top);
    (at(left, top) * (1.0 - u) + at(left + 1.0, top) * u) * (1.0 - v)
        + (at(left, top + 1.0) * (1.0 - u) + at(left + 1.0, top + 1.0) * u) * v
}

/// Pixel `(x, y)` of `picture` made twice as large with a cubic filter (a = -0.6).
fn cubic(
    picture: &[[f32; 3]],
    (width, height): (usize, usize),
    (x, y): (usize, usize),
    c: usize,
) -> f32 {
    let weight = |d: f32| {
        let d = d.abs();
        if d < 1.0 {
            (1.4 * d - 2.4) * d * d + 1.0
        } else if d < 2.0 {
            ((-0.6 * d + 3.0) * d - 4.8) * d + 2.4
        } else {
            0.0
        }
    };
    let place = |v: usize| (v as f32 + 0.5) / 2.0 - 0.5;
    let (px, py) = (place(x), place(y));
    let mut sum = 0.0;
    for j in py.floor() as i64 - 1..=py.floor() as i64 + 2 {
        for i in px.floor() as i64 - 1..=px.floor() as i64 + 2 {
            let row = j.clamp(0, height as i64 - 1) as usize;
            let column = i.clamp(0, width as i64 - 1) as usize;
            sum += weight(px - i as f32) * weight(py - j as f32) * picture[row * width + column][c];
        }
    }
    sum
}
