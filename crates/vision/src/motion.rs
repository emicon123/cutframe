//! The camera's motion between two frames (F3.34, design `motion-analysis.md` §5.3): corners of the
//! previous picture are followed with pyramidal Lucas-Kanade, RANSAC finds the shift, rotation and
//! scale most of them share, and least squares refines it. Deterministic, single-threaded, no
//! model.

use app_core::motion::MotionStep;

use crate::region::{GreyImage, Plane, pyramid};

/// Pyramid levels above the picture: at a long side of 640, a point may move about 60 pixels.
const LEVELS: usize = 3;
/// Half the side of the compared patches, pixels.
const RADIUS: usize = 7;
const PATCH: usize = 2 * RADIUS + 1;
const ITERATIONS: usize = 10;
/// The picture is searched in this many cells along its long side, one corner in each.
const CELLS: usize = 18;
/// Least minimum eigenvalue of a corner, per pixel (squared grey levels).
/// Low enough for soft footage: points that follow noise fail the way back or the vote.
const MIN_CORNER: f32 = 1.0;
/// A point that does not come back this close is not followed, pixels.
const MAX_RETURN: f32 = 0.5;
/// Points this close to the common motion belong to it, pixels.
const NEAR: f32 = 0.8;
const TRIALS: usize = 120;
/// Fewer points than this say nothing.
const MIN_INLIERS: usize = 12;
const MIN_SHARE: f32 = 0.4;
/// The points of the common motion spread over at least this part of both sides.
const MIN_SPREAD: f32 = 0.35;

type Point = (f32, f32);

/// `p` goes to `(a x - b y + dx, b x + a y + dy)`.
#[derive(Debug, Clone, Copy)]
struct Similarity {
    a: f32,
    b: f32,
    dx: f32,
    dy: f32,
}

impl Similarity {
    fn error(&self, (p, q): &(Point, Point)) -> f32 {
        let x = self.a * p.0 - self.b * p.1 + self.dx - q.0;
        let y = self.b * p.0 + self.a * p.1 + self.dy - q.1;
        x.hypot(y)
    }

    /// The least-squares fit; `None` when the points coincide.
    fn fit(pairs: &[(Point, Point)]) -> Option<Self> {
        let n = pairs.len() as f64;
        let mean = |f: &dyn Fn(&(Point, Point)) -> f32| {
            pairs.iter().map(|p| f64::from(f(p))).sum::<f64>() / n
        };
        let (px, py) = (mean(&|p| p.0.0), mean(&|p| p.0.1));
        let (qx, qy) = (mean(&|p| p.1.0), mean(&|p| p.1.1));
        let (mut dot, mut cross, mut size) = (0.0, 0.0, 0.0);
        for (p, q) in pairs {
            let (x, y) = (f64::from(p.0) - px, f64::from(p.1) - py);
            let (u, v) = (f64::from(q.0) - qx, f64::from(q.1) - qy);
            dot += x * u + y * v;
            cross += x * v - y * u;
            size += x * x + y * y;
        }
        if size < 1e-6 {
            return None;
        }
        let (a, b) = (dot / size, cross / size);
        Some(Self {
            a: a as f32,
            b: b as f32,
            dx: (qx - a * px + b * py) as f32,
            dy: (qy - b * px - a * py) as f32,
        })
    }
}

/// Measures the motion of the picture from frame to frame.
#[derive(Debug, Default)]
pub struct MotionEstimator {
    previous: Option<Vec<Plane>>,
}

impl MotionEstimator {
    pub fn new() -> Self {
        Self::default()
    }

    /// The motion from the frame before to `frame`; `None` for the first frame, and when too little of
    /// the picture moves as one to be sure.
    pub fn push(&mut self, frame: &GreyImage) -> Option<MotionStep> {
        let planes = pyramid(frame, LEVELS);
        let previous = self.previous.replace(planes)?;
        let planes = self.previous.as_ref()?;
        let (w, h) = (planes[0].w as f32, planes[0].h as f32);
        if (previous[0].w, previous[0].h) != (planes[0].w, planes[0].h) {
            return None;
        }
        let centred = |(x, y): Point| (x - w / 2.0, y - h / 2.0);
        let pairs: Vec<(Point, Point)> = corners(&previous[0])
            .into_iter()
            .filter_map(|p| {
                let q = follow(&previous, planes, p)?;
                let back = follow(planes, &previous, q)?;
                let returned = (back.0 - p.0).hypot(back.1 - p.1) <= MAX_RETURN;
                returned.then(|| (centred(p), centred(q)))
            })
            .collect();
        let shared = common_motion(&pairs, (w, h))?;
        Some(MotionStep {
            dx: shared.dx / h,
            dy: shared.dy / h,
            angle: shared.b.atan2(shared.a),
            ln_scale: shared.a.hypot(shared.b).ln(),
        })
    }
}

/// The best corner of every cell of the picture, if it has one.
fn corners(plane: &Plane) -> Vec<Point> {
    let margin = RADIUS + 1;
    if plane.w < 4 * margin || plane.h < 4 * margin {
        return Vec::new();
    }
    let cell = (plane.w.max(plane.h) / CELLS).max(8);
    let at = |x: usize, y: usize| plane.data[y * plane.w + x];
    let mut found = Vec::new();
    for top in (margin..plane.h - margin).step_by(cell) {
        for left in (margin..plane.w - margin).step_by(cell) {
            let mut best = (MIN_CORNER, None);
            // Every fourth pixel, a 9 x 9 window with every second gradient: enough to choose a cell's
            // corner.
            for y in (top..(top + cell).min(plane.h - margin)).step_by(4) {
                for x in (left..(left + cell).min(plane.w - margin)).step_by(4) {
                    let (mut xx, mut xy, mut yy) = (0.0f32, 0.0f32, 0.0f32);
                    for j in (y - 4..=y + 4).step_by(2) {
                        for i in (x - 4..=x + 4).step_by(2) {
                            let gx = (at(i + 1, j) - at(i - 1, j)) / 2.0;
                            let gy = (at(i, j + 1) - at(i, j - 1)) / 2.0;
                            xx += gx * gx;
                            xy += gx * gy;
                            yy += gy * gy;
                        }
                    }
                    let least = (xx + yy - ((xx - yy).powi(2) + 4.0 * xy * xy).sqrt()) / 50.0;
                    if least > best.0 {
                        best = (least, Some((x as f32 + 0.5, y as f32 + 0.5)));
                    }
                }
            }
            found.extend(best.1);
        }
    }
    found
}

/// Where the patch around `p` of `from` is in `to`.
fn follow(from: &[Plane], to: &[Plane], p: Point) -> Option<Point> {
    let mut shift = (0.0f32, 0.0f32);
    for level in (0..from.len()).rev() {
        let k = (1 << level) as f32;
        let centre = (p.0 / k, p.1 / k);
        shift = (shift.0 * 2.0, shift.1 * 2.0);
        let Some(patch) = Patch::cut(&from[level], centre) else {
            // Flat at this size: a finer level may hold on.
            if level == 0 {
                return None;
            }
            continue;
        };
        let mut seen = [0.0f32; PATCH * PATCH];
        for _ in 0..ITERATIONS {
            sample(
                &to[level],
                (centre.0 + shift.0, centre.1 + shift.1),
                &mut seen,
            );
            let (dx, dy) = patch.step(&seen);
            shift = (shift.0 + dx, shift.1 + dy);
            if dx.abs().max(dy.abs()) < 0.01 {
                break;
            }
        }
    }
    let q = (p.0 + shift.0, p.1 + shift.1);
    let inside = |v: f32, side: usize| (0.0..side as f32).contains(&v);
    (inside(q.0, to[0].w) && inside(q.1, to[0].h)).then_some(q)
}

/// The values of the patch centred on `(cx, cy)`, bilinear, the border repeated.
fn sample(plane: &Plane, (cx, cy): Point, out: &mut [f32; PATCH * PATCH]) {
    let (x0, y0) = (cx - 0.5 - RADIUS as f32, cy - 0.5 - RADIUS as f32);
    let (ix, iy) = (x0.floor(), y0.floor());
    let (ax, ay) = (x0 - ix, y0 - iy);
    let inside = ix >= 0.0
        && iy >= 0.0
        && ix as usize + PATCH + 1 <= plane.w
        && iy as usize + PATCH + 1 <= plane.h;
    if !inside {
        for (j, row) in out.as_chunks_mut::<PATCH>().0.iter_mut().enumerate() {
            for (i, value) in row.iter_mut().enumerate() {
                *value = plane.sample(x0 + 0.5 + i as f32, y0 + 0.5 + j as f32);
            }
        }
        return;
    }
    let (ix, iy) = (ix as usize, iy as usize);
    let weights = [
        (1.0 - ax) * (1.0 - ay),
        ax * (1.0 - ay),
        (1.0 - ax) * ay,
        ax * ay,
    ];
    for (j, row) in out.as_chunks_mut::<PATCH>().0.iter_mut().enumerate() {
        let start = (iy + j) * plane.w + ix;
        let upper = &plane.data[start..=start + PATCH];
        let lower = &plane.data[start + plane.w..=start + plane.w + PATCH];
        for (i, value) in row.iter_mut().enumerate() {
            *value = weights[0] * upper[i]
                + weights[1] * upper[i + 1]
                + weights[2] * lower[i]
                + weights[3] * lower[i + 1];
        }
    }
}

/// A patch to look for, with its gradients.
struct Patch {
    values: [f32; PATCH * PATCH],
    gx: [f32; PATCH * PATCH],
    gy: [f32; PATCH * PATCH],
    /// The inverse of the gradient matrix: xx, xy, yy.
    inverse: (f32, f32, f32),
}

impl Patch {
    /// `None` when the patch has no corner to hold on to.
    fn cut(plane: &Plane, centre: Point) -> Option<Self> {
        let mut values = [0.0; PATCH * PATCH];
        sample(plane, centre, &mut values);
        let side = |dx: f32, dy: f32| {
            let mut out = [0.0; PATCH * PATCH];
            sample(plane, (centre.0 + dx, centre.1 + dy), &mut out);
            out
        };
        let half = |a: [f32; PATCH * PATCH], b: [f32; PATCH * PATCH]| {
            let mut out = a;
            for (out, b) in out.iter_mut().zip(b) {
                *out = (*out - b) / 2.0;
            }
            out
        };
        let gx = half(side(1.0, 0.0), side(-1.0, 0.0));
        let gy = half(side(0.0, 1.0), side(0.0, -1.0));
        let sum = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
        let (xx, xy, yy) = (sum(&gx, &gx), sum(&gx, &gy), sum(&gy, &gy));
        let determinant = xx * yy - xy * xy;
        if determinant < 1.0 {
            return None;
        }
        Some(Self {
            values,
            gx,
            gy,
            inverse: (yy / determinant, -xy / determinant, xx / determinant),
        })
    }

    /// The Gauss-Newton step towards the place where the picture looks like the patch.
    fn step(&self, seen: &[f32; PATCH * PATCH]) -> Point {
        // A change of brightness between the frames is not motion.
        let n = seen.len() as f32;
        let light = seen.iter().sum::<f32>() / n - self.values.iter().sum::<f32>() / n;
        let (mut bx, mut by) = (0.0f32, 0.0f32);
        for i in 0..seen.len() {
            let difference = seen[i] - self.values[i] - light;
            bx += self.gx[i] * difference;
            by += self.gy[i] * difference;
        }
        let (xx, xy, yy) = self.inverse;
        // At most a pixel or two per step, or a flat patch jumps away.
        let limit = |v: f32| v.clamp(-3.0, 3.0);
        (limit(-(xx * bx + xy * by)), limit(-(xy * bx + yy * by)))
    }
}

/// The motion most of `pairs` share in a picture of `size`, if enough do.
fn common_motion(pairs: &[(Point, Point)], size: (f32, f32)) -> Option<Similarity> {
    if pairs.len() < MIN_INLIERS {
        return None;
    }
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut random = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    let mut best: (usize, Option<Similarity>) = (0, None);
    for _ in 0..TRIALS {
        let (i, j) = (random(pairs.len()), random(pairs.len()));
        // Points close together give no angle.
        let apart = (pairs[i].0.0 - pairs[j].0.0).hypot(pairs[i].0.1 - pairs[j].0.1);
        if i == j || apart < size.1 / 8.0 {
            continue;
        }
        let Some(guess) = Similarity::fit(&[pairs[i], pairs[j]]) else {
            continue;
        };
        let near = pairs.iter().filter(|p| guess.error(p) < NEAR).count();
        if near > best.0 {
            best = (near, Some(guess));
        }
    }
    let mut motion = best.1?;
    let mut near: Vec<(Point, Point)> = Vec::new();
    for _ in 0..3 {
        near = pairs
            .iter()
            .copied()
            .filter(|p| motion.error(p) < NEAR)
            .collect();
        if near.len() < MIN_INLIERS || (near.len() as f32) < MIN_SHARE * pairs.len() as f32 {
            return None;
        }
        motion = Similarity::fit(&near)?;
    }
    let spread = |f: &dyn Fn(&Point) -> f32| {
        let values = near.iter().map(|(p, _)| f(p));
        let (low, high) = values.fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
        high - low
    };
    let wide = spread(&|p| p.0) >= MIN_SPREAD * size.0 && spread(&|p| p.1) >= MIN_SPREAD * size.1;
    wide.then_some(motion)
}

#[cfg(test)]
mod tests;
