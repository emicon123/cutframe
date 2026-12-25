//! Curve parameters (F3.26; design `curves-hsl.md` §3): the control points a `curve` parameter
//! stores, what a valid list is, and the one evaluation the engine bakes into its tables.
//!
//! Points live in the unit square. An empty list is the neutral curve, which is also the default
//! of every curve parameter. Between points the curve is a monotone cubic (PCHIP): it goes through
//! every point and never leaves the range of the two points around it, so a curve cannot overshoot
//! and two points make a straight line. `ui/src/features/looks/curve.ts` draws the same function;
//! `tests/fixtures/curve-samples.json` holds both to it.

use serde::{Deserialize, Serialize};

use crate::props::Vec2;

/// Most control points of one curve.
pub const MAX_CURVE_POINTS: usize = 16;
/// Smallest distance in `x` between neighbouring points.
pub const MIN_CURVE_STEP: f32 = 0.01;
/// Slack of the [`MIN_CURVE_STEP`] check for values that went through JSON and `f32`.
const STEP_SLACK: f32 = 1e-4;

/// What a curve maps, which decides its neutral shape and how its ends behave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum CurveDomain {
    /// Input level to output level. Neutral: the diagonal. Flat beyond the first and last point.
    Tone,
    /// Hue (0 = red, 1/3 = green, 2/3 = blue) to an amount, 0.5 = no change. Cyclic.
    Hue,
    /// Brightness (display luma) to an amount, 0.5 = no change. Flat beyond the ends.
    Luma,
}

impl CurveDomain {
    /// The manifest keyword.
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Tone => "tone",
            Self::Hue => "hue",
            Self::Luma => "luma",
        }
    }

    /// The fewest points of a curve that is not neutral.
    fn min_points(self) -> usize {
        match self {
            Self::Tone | Self::Luma => 2,
            Self::Hue => 1,
        }
    }

    /// The neutral curve's value at `x`.
    fn neutral(self, x: f32) -> f32 {
        match self {
            Self::Tone => x,
            Self::Hue | Self::Luma => 0.5,
        }
    }
}

/// `Ok` when `points` is a curve of `domain`: empty, or sorted points inside the unit square at
/// least [`MIN_CURVE_STEP`] apart (around the wrap too for a hue curve).
pub fn check(domain: CurveDomain, points: &[Vec2]) -> Result<(), String> {
    if points.is_empty() {
        return Ok(());
    }
    let least = domain.min_points();
    if points.len() < least || points.len() > MAX_CURVE_POINTS {
        return Err(format!(
            "expected no points or {least} to {MAX_CURVE_POINTS} of them, got {}",
            points.len()
        ));
    }
    let unit = 0.0..=1.0;
    if !points
        .iter()
        .all(|p| unit.contains(&p.x) && unit.contains(&p.y))
    {
        return Err("expected points with x and y between 0 and 1".to_owned());
    }
    let step = MIN_CURVE_STEP - STEP_SLACK;
    let apart = points.windows(2).all(|w| w[1].x - w[0].x >= step);
    let wraps =
        domain != CurveDomain::Hue || points[0].x + 1.0 - points[points.len() - 1].x >= step;
    if apart && wraps {
        Ok(())
    } else {
        Err(format!(
            "expected points sorted by x, at least {MIN_CURVE_STEP} apart"
        ))
    }
}

/// `count` (at least 2) values of a valid curve at `x` = 0 ..= 1, evenly spaced, as the change the
/// shader applies: output minus input for [`CurveDomain::Tone`], -1 ..= 1 for the others. All 0
/// for the neutral curve.
pub fn table(domain: CurveDomain, points: &[Vec2], count: usize) -> Vec<f32> {
    let curve = Pchip::new(domain, points);
    let last = (count.max(2) - 1) as f32;
    (0..count)
        .map(|i| {
            let x = i as f32 / last;
            let change = curve.at(x) - domain.neutral(x);
            match domain {
                CurveDomain::Tone => change,
                CurveDomain::Hue | CurveDomain::Luma => change * 2.0,
            }
        })
        .collect()
}

/// The value of a valid curve at `x`, 0 ..= 1.
pub fn sample(domain: CurveDomain, points: &[Vec2], x: f32) -> f32 {
    Pchip::new(domain, points).at(x)
}

/// The knots of a curve with their slopes. A cyclic curve carries a copy of its last point before
/// 0 and of its first point after 1, so every `x` lies between two knots.
struct Pchip {
    domain: CurveDomain,
    knots: Vec<Vec2>,
    slopes: Vec<f32>,
}

impl Pchip {
    fn new(domain: CurveDomain, points: &[Vec2]) -> Self {
        let mut knots = points.to_vec();
        let slopes = match points {
            [] => Vec::new(),
            [first, .., last] if domain == CurveDomain::Hue => {
                let n = points.len();
                let shifted = |p: &Vec2, by: f32| Vec2 {
                    x: p.x + by,
                    y: p.y,
                };
                knots.insert(0, shifted(last, -1.0));
                knots.push(shifted(first, 1.0));
                // The slope at the wrap needs one more neighbour on each side.
                let mut around = vec![shifted(&points[n - 2], -1.0)];
                around.extend_from_slice(&knots);
                around.push(shifted(&points[1], 1.0));
                let slopes = slopes(&around);
                slopes[1..slopes.len() - 1].to_vec()
            }
            _ => slopes(&knots),
        };
        Self {
            domain,
            knots,
            slopes,
        }
    }

    fn at(&self, x: f32) -> f32 {
        let (Some(first), Some(last)) = (self.knots.first(), self.knots.last()) else {
            return self.domain.neutral(x);
        };
        if x <= first.x {
            return first.y;
        }
        if x >= last.x {
            return last.y;
        }
        let i = self.knots.partition_point(|p| p.x <= x) - 1;
        let (a, b) = (self.knots[i], self.knots[i + 1]);
        let h = b.x - a.x;
        let t = (x - a.x) / h;
        let u = 1.0 - t;
        let y = a.y * (1.0 + 2.0 * t) * u * u
            + b.y * (3.0 - 2.0 * t) * t * t
            + h * t * u * (self.slopes[i] * u - self.slopes[i + 1] * t);
        y.clamp(a.y.min(b.y), a.y.max(b.y))
    }
}

/// The PCHIP slopes of `p`: the weighted harmonic mean of the two secants at inner points (0 at a
/// local extreme), the limited three-point formula at the ends.
fn slopes(p: &[Vec2]) -> Vec<f32> {
    let n = p.len();
    if n < 2 {
        return vec![0.0; n];
    }
    let h: Vec<f32> = p.windows(2).map(|w| w[1].x - w[0].x).collect();
    let d: Vec<f32> = p
        .windows(2)
        .zip(&h)
        .map(|(w, h)| (w[1].y - w[0].y) / h)
        .collect();
    if n == 2 {
        return vec![d[0]; 2];
    }
    let end = |h0: f32, h1: f32, d0: f32, d1: f32| {
        let slope = ((2.0 * h0 + h1) * d0 - h0 * d1) / (h0 + h1);
        if slope * d0 <= 0.0 {
            0.0
        } else if d0 * d1 <= 0.0 && slope.abs() > 3.0 * d0.abs() {
            3.0 * d0
        } else {
            slope
        }
    };
    let mut slopes = vec![end(h[0], h[1], d[0], d[1])];
    for i in 1..n - 1 {
        let (d0, d1) = (d[i - 1], d[i]);
        slopes.push(if d0 * d1 <= 0.0 {
            0.0
        } else {
            let w0 = 2.0 * h[i] + h[i - 1];
            let w1 = h[i] + 2.0 * h[i - 1];
            (w0 + w1) / (w0 / d0 + w1 / d1)
        });
    }
    slopes.push(end(h[n - 2], h[n - 3], d[n - 2], d[n - 3]));
    slopes
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde::Deserialize;

    use super::*;

    fn points(list: &[(f32, f32)]) -> Vec<Vec2> {
        list.iter().map(|&(x, y)| Vec2 { x, y }).collect()
    }

    const DOMAINS: [CurveDomain; 3] = [CurveDomain::Tone, CurveDomain::Hue, CurveDomain::Luma];

    #[test]
    fn a_neutral_curve_changes_nothing() {
        for domain in DOMAINS {
            assert!(check(domain, &[]).is_ok());
            assert!(table(domain, &[], 256).iter().all(|&v| v == 0.0));
        }
        let diagonal = points(&[(0.0, 0.0), (1.0, 1.0)]);
        let table = table(CurveDomain::Tone, &diagonal, 256);
        assert!(table.iter().all(|v| v.abs() < 1e-6));
    }

    #[test]
    fn a_curve_is_flat_beyond_its_ends_and_a_hue_curve_wraps() {
        let lifted = points(&[(0.2, 0.1), (0.8, 0.9)]);
        assert_eq!(sample(CurveDomain::Tone, &lifted, 0.0), 0.1);
        assert_eq!(sample(CurveDomain::Tone, &lifted, 1.0), 0.9);
        let hue = points(&[(0.1, 0.9), (0.5, 0.5), (0.9, 0.3)]);
        let at = |x| sample(CurveDomain::Hue, &hue, x);
        assert!((at(0.0) - at(1.0)).abs() < 1e-5);
        assert!((at(0.0) - 0.6).abs() < 0.02, "halfway over the wrap");
        let one = points(&[(0.3, 0.8)]);
        assert_eq!(sample(CurveDomain::Hue, &one, 0.9), 0.8);
        assert!((table(CurveDomain::Hue, &one, 4)[2] - 0.6).abs() < 1e-6);
    }

    #[test]
    fn invalid_lists_are_refused() {
        let tone = CurveDomain::Tone;
        assert!(check(tone, &points(&[(0.5, 0.5)])).is_err(), "one point");
        assert!(check(tone, &points(&[(0.0, 0.0), (1.0, 1.1)])).is_err());
        assert!(check(tone, &points(&[(0.0, 0.0), (f32::NAN, 1.0)])).is_err());
        assert!(check(tone, &points(&[(0.6, 0.0), (0.4, 1.0)])).is_err());
        assert!(check(tone, &points(&[(0.5, 0.0), (0.505, 1.0)])).is_err());
        assert!(check(tone, &points(&[(0.5, 0.0), (0.51, 1.0)])).is_ok());
        let many: Vec<_> = (0..17).map(|i| (i as f32 / 16.0, 0.5)).collect();
        assert!(check(tone, &points(&many)).is_err(), "17 points");
        let wrapped = points(&[(0.0, 0.5), (1.0, 0.5)]);
        assert!(check(CurveDomain::Hue, &wrapped).is_err(), "same hue");
        assert!(check(CurveDomain::Luma, &wrapped).is_ok());
    }

    #[derive(Deserialize)]
    struct Case {
        domain: CurveDomain,
        points: Vec<Vec2>,
        samples: Vec<f32>,
    }

    /// The samples `curve.ts` is tested against are this function's.
    #[test]
    fn the_shared_samples_hold() {
        let text = include_str!("../../tests/fixtures/curve-samples.json");
        let cases: Vec<Case> = serde_json::from_str(text).expect("the fixture parses");
        assert!(cases.len() >= 6);
        for case in cases {
            check(case.domain, &case.points).expect("a valid curve");
            let last = (case.samples.len() - 1) as f32;
            for (i, expected) in case.samples.iter().enumerate() {
                let y = sample(case.domain, &case.points, i as f32 / last);
                assert!(
                    (y - expected).abs() < 1e-4,
                    "{:?} {:?} at {i}/{last}: {y}, expected {expected}",
                    case.domain,
                    case.points
                );
            }
        }
    }

    fn any_curve() -> impl Strategy<Value = Vec<Vec2>> {
        proptest::collection::btree_map(0u32..=99, 0.0f32..=1.0, 2..=MAX_CURVE_POINTS).prop_map(
            |map| {
                map.into_iter()
                    .map(|(x, y)| Vec2 {
                        x: x as f32 / 100.0,
                        y,
                    })
                    .collect()
            },
        )
    }

    proptest! {
        /// Through every point, inside the unit square, and monotone wherever the points are.
        #[test]
        fn curves_never_overshoot(points in any_curve(), which in 0usize..3) {
            let domain = DOMAINS[which];
            prop_assert!(check(domain, &points).is_ok());
            for p in &points {
                prop_assert!((sample(domain, &points, p.x) - p.y).abs() < 1e-3);
            }
            for pair in points.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let mut before = a.y;
                for i in 1..=8 {
                    let y = sample(domain, &points, a.x + (b.x - a.x) * i as f32 / 8.0);
                    prop_assert!((0.0..=1.0).contains(&y));
                    prop_assert!((y - before) * (b.y - a.y) >= -1e-4);
                    before = y;
                }
            }
        }
    }
}
