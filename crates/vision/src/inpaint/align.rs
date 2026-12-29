//! Registration of whole pictures for object removal (design `object-removal.md` §4.1): the
//! homography that lays one frame over another, found coarse to fine with Gauss-Newton steps on
//! grey values. Pixels under the object do not count, and pixels that do not fit (other moving
//! things) count little.
//!
//! **Coordinates** (all of `inpaint`): both axes in picture widths, (0, 0) the picture centre, y down.

use crate::GreyImage;

/// A rectangle in centred picture coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }

    pub fn grown(&self, by: f64) -> Self {
        Self {
            x0: self.x0 - by,
            y0: self.y0 - by,
            x1: self.x1 + by,
            y1: self.y1 + by,
        }
    }

    pub fn union(&self, other: &Self) -> Self {
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    pub fn width(&self) -> f64 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }

    pub fn area(&self) -> f64 {
        self.width().max(0.0) * self.height().max(0.0)
    }

    /// The box around the image of this rectangle.
    pub fn mapped(&self, h: &Homography) -> Self {
        let corners = [
            h.apply(self.x0, self.y0),
            h.apply(self.x1, self.y0),
            h.apply(self.x1, self.y1),
            h.apply(self.x0, self.y1),
        ];
        let point = |(x, y): (f64, f64)| Self {
            x0: x,
            y0: y,
            x1: x,
            y1: y,
        };
        corners[1..]
            .iter()
            .fold(point(corners[0]), |all, &c| all.union(&point(c)))
    }
}

/// A plane-to-plane map, row by row; the last entry is 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Homography(pub [f64; 9]);

impl Homography {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.0;
        let w = m[6] * x + m[7] * y + m[8];
        (
            (m[0] * x + m[1] * y + m[2]) / w,
            (m[3] * x + m[4] * y + m[5]) / w,
        )
    }

    /// `None` when it squeezes the plane flat.
    pub fn inverse(&self) -> Option<Self> {
        let m = &self.0;
        let c = [
            m[4] * m[8] - m[5] * m[7],
            m[2] * m[7] - m[1] * m[8],
            m[1] * m[5] - m[2] * m[4],
            m[5] * m[6] - m[3] * m[8],
            m[0] * m[8] - m[2] * m[6],
            m[2] * m[3] - m[0] * m[5],
            m[3] * m[7] - m[4] * m[6],
            m[1] * m[6] - m[0] * m[7],
            m[0] * m[4] - m[1] * m[3],
        ];
        let det = m[0] * c[0] + m[1] * c[3] + m[2] * c[6];
        (det.abs() > 1e-9 && c[8].abs() > 1e-9).then(|| Self(c.map(|v| v / c[8])))
    }

    /// How much longer lengths get at the picture centre (geometric mean of both axes).
    pub fn scale(&self) -> f64 {
        let m = &self.0;
        (m[0] * m[4] - m[1] * m[3]).abs().sqrt()
    }
}

/// One size of a picture, with slopes per pixel.
#[derive(Debug)]
struct Level {
    width: usize,
    height: usize,
    data: Vec<f32>,
    slope_x: Vec<f32>,
    slope_y: Vec<f32>,
}

impl Level {
    fn new(width: usize, height: usize, data: Vec<f32>) -> Self {
        let mut slope_x = vec![0.0; data.len()];
        let mut slope_y = vec![0.0; data.len()];
        for y in 0..height {
            let (up, down) = (y.saturating_sub(1) * width, (y + 1).min(height - 1) * width);
            let row = y * width;
            for x in 0..width {
                let (left, right) = (x.saturating_sub(1), (x + 1).min(width - 1));
                slope_x[row + x] = (data[row + right] - data[row + left]) * 0.5;
                slope_y[row + x] = (data[down + x] - data[up + x]) * 0.5;
            }
        }
        Self {
            width,
            height,
            data,
            slope_x,
            slope_y,
        }
    }

    /// Half the size, 2x2 means.
    fn half(&self) -> Self {
        let (w, h) = (self.width / 2, self.height / 2);
        let mut data = Vec::with_capacity(w * h);
        for y in 0..h {
            let (a, b) = (2 * y * self.width, (2 * y + 1) * self.width);
            for x in 0..w {
                let sum = self.data[a + 2 * x]
                    + self.data[a + 2 * x + 1]
                    + self.data[b + 2 * x]
                    + self.data[b + 2 * x + 1];
                data.push(sum * 0.25);
            }
        }
        Self::new(w, h, data)
    }

    /// Value and slopes at a place in pixels; `None` outside.
    fn sample(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        let (fx, fy) = (x.floor(), y.floor());
        if !(fx >= 0.0
            && fy >= 0.0
            && fx + 1.0 < self.width as f32
            && fy + 1.0 < self.height as f32)
        {
            return None;
        }
        let at = fy as usize * self.width + fx as usize;
        let (ax, ay) = (x - fx, y - fy);
        let weights = [
            (1.0 - ax) * (1.0 - ay),
            ax * (1.0 - ay),
            (1.0 - ax) * ay,
            ax * ay,
        ];
        let places = [at, at + 1, at + self.width, at + self.width + 1];
        Some([&self.data, &self.slope_x, &self.slope_y].map(|plane| {
            weights
                .iter()
                .zip(places)
                .map(|(w, p)| w * plane[p])
                .sum::<f32>()
        }))
    }
}

/// A grey picture in several sizes, the largest first.
#[derive(Debug)]
pub struct Pyramid {
    levels: Vec<Level>,
    /// Height in picture widths.
    aspect: f64,
}

/// The smallest level's short side is at least this.
const MIN_SIDE: usize = 24;

impl Pyramid {
    pub fn new(picture: &GreyImage) -> Self {
        let (w, h) = (picture.width as usize, picture.height as usize);
        let data = picture.data.iter().map(|&v| f32::from(v)).collect();
        let mut levels = vec![Level::new(w, h, data)];
        while let Some(last) = levels.last()
            && last.width.min(last.height) >= 2 * MIN_SIDE
        {
            let next = last.half();
            levels.push(next);
        }
        Self {
            levels,
            aspect: h as f64 / w as f64,
        }
    }

    /// The whole picture.
    pub fn bounds(&self) -> Rect {
        Rect {
            x0: -0.5,
            y0: -0.5 * self.aspect,
            x1: 0.5,
            y1: 0.5 * self.aspect,
        }
    }
}

/// How one picture lies over another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    /// Places of the picture to places of the reference.
    pub map: Homography,
    /// Reference grey × `gain` + `bias` (0..255) = the picture's grey.
    pub gain: f32,
    pub bias: f32,
}

/// Unknowns: eight of the homography, gain and bias.
const N: usize = 10;
/// Samples per level.
const SAMPLES: usize = 20_000;
/// Least part of the picture that must lie on the reference.
const MIN_OVERLAP: f64 = 0.35;
/// Least correlation of the grey values that fit.
const MIN_CORRELATION: f64 = 0.8;

/// Lays `picture` over `reference`, starting from `start`. The rectangles cover the object in each of
/// them. `None` when they do not show the same scene.
pub fn align(
    reference: &Pyramid,
    reference_mask: Option<&Rect>,
    picture: &Pyramid,
    mask: Option<&Rect>,
    start: &Fit,
) -> Option<Fit> {
    let mut fit = *start;
    let count = reference.levels.len().min(picture.levels.len());
    for index in (0..count).rev() {
        // The small pictures cannot tell a turn from a shift.
        let free = match index {
            i if i + 1 == count && count > 1 => 2,
            i if i >= 2 => 6,
            _ => 8,
        };
        let rounds = if index == 0 { 6 } else { 10 };
        for _ in 0..rounds {
            let system = Equations::gather(
                &reference.levels[index],
                reference_mask,
                &picture.levels[index],
                mask,
                &fit,
            )?;
            let step = system.solve(free)?;
            for (value, d) in fit.map.0.iter_mut().zip(&step[..8]) {
                *value += d;
            }
            fit.gain = (fit.gain + step[8] as f32).clamp(0.3, 3.0);
            fit.bias += step[9] as f32;
            let small = if index == 0 { 0.01 } else { 0.05 } / picture.levels[index].width as f64;
            if step[..8].iter().all(|d| d.abs() < small) {
                break;
            }
        }
    }
    let last = Equations::gather(
        &reference.levels[0],
        reference_mask,
        &picture.levels[0],
        mask,
        &fit,
    )?;
    (last.overlap >= MIN_OVERLAP && last.correlation >= MIN_CORRELATION).then_some(fit)
}

struct Equations {
    a: [[f64; N]; N],
    b: [f64; N],
    overlap: f64,
    /// Of the values that fit.
    correlation: f64,
}

impl Equations {
    fn gather(
        reference: &Level,
        reference_mask: Option<&Rect>,
        picture: &Level,
        mask: Option<&Rect>,
        fit: &Fit,
    ) -> Option<Self> {
        let (w, h) = (picture.width, picture.height);
        let stride = ((w * h) as f64 / SAMPLES as f64).sqrt().ceil().max(1.0) as usize;
        let size = w as f64;
        let ref_size = reference.width as f64;
        let ref_middle = (ref_size / 2.0, reference.height as f64 / 2.0);
        let m = &fit.map.0;
        // Place, divisor, place in the reference, its value and slopes, and the misfit.
        struct Sample {
            x: f64,
            y: f64,
            w: f64,
            u: f64,
            v: f64,
            reference: f32,
            slope: (f32, f32),
            value: f32,
            error: f32,
        }
        let mut samples = Vec::with_capacity(w * h / (stride * stride) + w);
        let mut asked = 0usize;
        for py in (stride / 2..h).step_by(stride) {
            let y = (py as f64 + 0.5 - h as f64 / 2.0) / size;
            for px in (stride / 2..w).step_by(stride) {
                let x = (px as f64 + 0.5) / size - 0.5;
                if mask.is_some_and(|r| r.contains(x, y)) {
                    continue;
                }
                asked += 1;
                let div = m[6] * x + m[7] * y + m[8];
                if div < 0.1 {
                    continue;
                }
                let u = (m[0] * x + m[1] * y + m[2]) / div;
                let v = (m[3] * x + m[4] * y + m[5]) / div;
                if reference_mask.is_some_and(|r| r.contains(u, v)) {
                    continue;
                }
                let at = (
                    (u * ref_size + ref_middle.0 - 0.5) as f32,
                    (v * ref_size + ref_middle.1 - 0.5) as f32,
                );
                let Some([r, sx, sy]) = reference.sample(at.0, at.1) else {
                    continue;
                };
                let value = picture.data[py * w + px];
                samples.push(Sample {
                    x,
                    y,
                    w: div,
                    u,
                    v,
                    reference: r,
                    slope: (sx, sy),
                    value,
                    error: value - (fit.gain * r + fit.bias),
                });
            }
        }
        if samples.len() < 4 * N {
            return None;
        }
        let mut errors: Vec<f32> = samples.iter().map(|s| s.error.abs()).collect();
        let middle = errors.len() / 2;
        let median = *errors.select_nth_unstable_by(middle, f32::total_cmp).1;
        let spread = (2.0 * median).max(3.0);

        let mut a = [[0.0; N]; N];
        let mut b = [0.0; N];
        let mut sums = [0.0f64; 6];
        for s in &samples {
            let e = s.error / spread;
            let weight = f64::from(1.0 / ((1.0 + e * e) * (1.0 + e * e)));
            let gain = f64::from(fit.gain) * ref_size / s.w;
            let (gx, gy) = (gain * f64::from(s.slope.0), gain * f64::from(s.slope.1));
            let both = gx * s.u + gy * s.v;
            let row = [
                gx * s.x,
                gx * s.y,
                gx,
                gy * s.x,
                gy * s.y,
                gy,
                -both * s.x,
                -both * s.y,
                f64::from(s.reference),
                1.0,
            ];
            for i in 0..N {
                for j in i..N {
                    a[i][j] += weight * row[i] * row[j];
                }
                b[i] += weight * row[i] * f64::from(s.error);
            }
            let (p, q) = (f64::from(s.reference), f64::from(s.value));
            for (sum, v) in sums.iter_mut().zip([1.0, p, q, p * p, q * q, p * q]) {
                *sum += weight * v;
            }
        }
        for i in 0..N {
            for j in 0..i {
                a[i][j] = a[j][i];
            }
        }
        let [n, p, q, pp, qq, pq] = sums;
        let (vp, vq) = (pp / n - (p / n) * (p / n), qq / n - (q / n) * (q / n));
        // Two plain pictures match.
        let correlation = if vp < 4.0 && vq < 4.0 {
            1.0
        } else {
            (pq / n - p * q / (n * n)) / (vp * vq).max(1e-9).sqrt()
        };
        // How much of the picture fits, so a good match of a small part does not pass.
        let fitting = n / samples.len() as f64;
        Some(Self {
            a,
            b,
            overlap: samples.len() as f64 / asked.max(1) as f64,
            correlation: if fitting < 0.3 { 0.0 } else { correlation },
        })
    }

    /// The step of the first `free` unknowns of the homography, gain and bias; the rest stay.
    fn solve(&self, free: usize) -> Option<[f64; N]> {
        // Order: shift first, then the linear part, then the perspective.
        const ORDER: [usize; 8] = [2, 5, 0, 1, 3, 4, 6, 7];
        let mut used: Vec<usize> = ORDER[..free].to_vec();
        used.extend([8, 9]);
        let n = used.len();
        let mut m = vec![vec![0.0; n + 1]; n];
        for (r, &i) in used.iter().enumerate() {
            for (c, &j) in used.iter().enumerate() {
                m[r][c] = self.a[i][j];
            }
            // A little stiffness where the picture says nothing.
            m[r][r] = m[r][r] * 1.001 + 1e-3;
            m[r][n] = self.b[i];
        }
        for col in 0..n {
            let pivot = (col..n).max_by(|&a, &b| m[a][col].abs().total_cmp(&m[b][col].abs()))?;
            if m[pivot][col].abs() < 1e-12 {
                return None;
            }
            m.swap(col, pivot);
            let (above, below) = m.split_at_mut(col + 1);
            let lead = &above[col];
            for row in below {
                let f = row[col] / lead[col];
                for (v, l) in row[col..].iter_mut().zip(&lead[col..]) {
                    *v -= f * l;
                }
            }
        }
        let mut x = vec![0.0; n];
        for r in (0..n).rev() {
            let rest: f64 = (r + 1..n).map(|c| m[r][c] * x[c]).sum();
            x[r] = (m[r][n] - rest) / m[r][r];
        }
        let mut step = [0.0; N];
        for (value, &i) in x.iter().zip(&used) {
            step[i] = *value;
        }
        step.iter().all(|v| v.is_finite()).then_some(step)
    }
}
