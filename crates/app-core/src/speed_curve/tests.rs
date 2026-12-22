//! The integral, against constant speeds and a big-integer reference, and the point rules
//! (design `compound-group-speed-curves.md` §9).

use proptest::prelude::*;

use super::*;

/// A non-negative integer of any size, base 2^32, lowest digit first: a reference that cannot
/// overflow.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Big(Vec<u32>);

impl Big {
    fn new(mut v: u128) -> Self {
        let mut digits = Vec::new();
        while v > 0 {
            digits.push(v as u32);
            v >>= 32;
        }
        Self(digits)
    }

    fn mul(&self, other: &Self) -> Self {
        let mut out = vec![0u32; self.0.len() + other.0.len() + 1];
        for (i, &a) in self.0.iter().enumerate() {
            let mut carry = 0u64;
            for (j, &b) in other.0.iter().enumerate() {
                let v = u64::from(a) * u64::from(b) + u64::from(out[i + j]) + carry;
                out[i + j] = v as u32;
                carry = v >> 32;
            }
            out[i + other.0.len()] = carry as u32;
        }
        Self(out).trimmed()
    }

    fn add(&self, other: &Self) -> Self {
        let digit = |b: &Self, i: usize| u64::from(b.0.get(i).copied().unwrap_or(0));
        let mut out = Vec::new();
        let mut carry = 0u64;
        for i in 0..self.0.len().max(other.0.len()) + 1 {
            let v = digit(self, i) + digit(other, i) + carry;
            out.push(v as u32);
            carry = v >> 32;
        }
        Self(out).trimmed()
    }

    fn trimmed(mut self) -> Self {
        while self.0.last() == Some(&0) {
            self.0.pop();
        }
        self
    }

    fn at_most(&self, other: &Self) -> bool {
        self.0.len() < other.0.len()
            || self.0.len() == other.0.len() && self.0.iter().rev().le(other.0.iter().rev())
    }
}

/// Whether `s` is `floor` of the integral up to `u >= 0`, computed with [`Big`] in a form with no
/// subtraction: `N = Σ (p0 + p1) h_j x h + p0 w (2h - w) + p1 w^2` over `200 h`.
fn is_floor(curve: &SpeedCurve, u: i64, s: i64) -> bool {
    let big = |v: i64| Big::new(u128::try_from(v).expect("not negative"));
    let percent = |i: usize| i64::from(curve.points[i].speed.percent());
    let at = |i: usize| curve.points[i].at.flicks();
    let last = curve.points.len() - 1;
    let i = (0..=last).rev().find(|&i| at(i) <= u).expect("u >= 0");
    let mut area = big(0);
    for j in 0..i {
        area = area.add(&big(percent(j) + percent(j + 1)).mul(&big(at(j + 1) - at(j))));
    }
    let w = u - at(i);
    let (h, to) = if i == last {
        ((w + 1).max(1), percent(i))
    } else {
        (at(i + 1) - at(i), percent(i + 1))
    };
    let n = area
        .mul(&big(h))
        .add(&big(percent(i)).mul(&big(w)).mul(&big(2 * h - w)))
        .add(&big(to).mul(&big(w)).mul(&big(w)));
    let unit = big(200).mul(&big(h));
    big(s).mul(&unit).at_most(&n) && !big(s + 1).mul(&unit).at_most(&n)
}

fn curve(points: &[(i64, u16)], offset: i64) -> SpeedCurve {
    SpeedCurve {
        points: points
            .iter()
            .map(|&(at, percent)| SpeedPoint {
                at: Time(at),
                speed: Speed::new(percent).unwrap(),
            })
            .collect(),
        offset: Time(offset),
    }
}

/// A valid curve with segments up to `longest` flicks.
fn any_curve(longest: i64) -> impl Strategy<Value = SpeedCurve> {
    (
        10..=1000u16,
        prop::collection::vec((1..=longest, 10..=1000u16), 1..16),
    )
        .prop_map(|(first, rest)| {
            let mut at = 0;
            let mut points = vec![(0, first)];
            for (step, percent) in rest {
                at += step;
                points.push((at, percent));
            }
            curve(&points, 0)
        })
}

#[test]
fn a_ramp_integrates_to_its_area() {
    // 100 % to 300 % over 1000: the source played is 2000, half way 750 (mean 150 %).
    let c = curve(&[(0, 100), (1000, 300)], 0);
    assert_eq!(c.source_at(Time(1000)), Time(2000));
    assert_eq!(c.source_at(Time(500)), Time(750));
    assert_eq!(c.source_at(Time(1100)), Time(2300), "the end speed holds");
    assert_eq!(c.source_at(Time(-10)), Time(-10), "the first speed holds");
    assert_eq!(c.speed_at(Time(500)), Speed::new(200).unwrap());
    assert_eq!(c.speed_at(Time(-5)), Speed::NORMAL);
    assert_eq!(c.speed_at(Time(5000)), Speed::new(300).unwrap());
}

#[test]
fn limits_are_checked() {
    assert!(curve(&[(0, 10), (1, 1000)], -5).is_valid());
    for bad in [
        curve(&[(0, 100)], 0),
        curve(&[(1, 100), (2, 100)], 0),
        curve(&[(0, 100), (5, 100), (5, 200)], 0),
        curve(&[(0, 100), (5, 1001)], 0),
        curve(&[(0, 100), (MAX_IPC_FLICKS + 1, 100)], 0),
        curve(&[(0, 100), (5, 100)], -MAX_IPC_FLICKS - 1),
        curve(&(0..17).map(|i| (i, 100)).collect::<Vec<_>>(), 0),
    ] {
        assert!(!bad.is_valid(), "{bad:?}");
    }
    let points = |xs: &[u16]| -> Vec<CurvePoint> {
        xs.iter()
            .map(|&x| CurvePoint {
                x,
                speed: Speed::NORMAL,
            })
            .collect()
    };
    assert!(curve_points_valid(&points(&[0, 100, 9_900, 10_000])));
    for bad in [
        &[][..],
        &[0],
        &[0, 9_999],
        &[1, 10_000],
        &[0, 99, 10_000],
        &[0, 5_000, 4_000, 10_000],
    ] {
        assert!(!curve_points_valid(&points(bad)), "{bad:?}");
    }
}

#[test]
fn presets_are_valid_curves() {
    for preset in SpeedCurvePreset::ALL {
        let points = preset.points();
        assert!(curve_points_valid(&points), "{preset:?}");
        let duration = Time(crate::FLICKS_PER_SECOND);
        let built = SpeedCurve::build(&points, duration).unwrap();
        assert_eq!(built.window_points(duration), points, "{preset:?}");
    }
}

#[test]
fn a_window_shows_its_edge_speeds_and_the_points_inside() {
    // 100 % to 300 % to 100 % over 0..1000..2000; the window 500..1504.
    let c = curve(&[(0, 100), (1000, 300), (2000, 100)], 500);
    let points = c.window_points(Time(1004));
    let view: Vec<(u16, u16)> = points.iter().map(|p| (p.x, p.speed.percent())).collect();
    assert_eq!(view, [(0, 200), (4980, 300), (10_000, 199)]);
    // A point within 1 % of the edge is dropped.
    let c = curve(&[(0, 100), (1000, 300), (2000, 100)], 995);
    assert_eq!(c.window_points(Time(1000)).len(), 2);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Times up to the largest allowed (2^53 flicks): the integral is the exact floor.
    #[test]
    fn the_integral_matches_a_big_integer_reference(
        c in any_curve(MAX_IPC_FLICKS / 16),
        f in 0.0..1.25f64,
    ) {
        prop_assert!(c.is_valid());
        let end = c.points.last().unwrap().at.flicks();
        for u in [(end as f64 * f) as i64, 0, 1, end - 1, end, end + 1] {
            let s = c.source_at(Time(u)).flicks();
            prop_assert!(is_floor(&c, u, s), "u {u}, s {s}, {c:?}");
        }
    }

    #[test]
    fn the_integral_is_monotone_and_within_the_speed_limits(
        c in any_curve(100_000),
        mut us in prop::collection::vec(-50_000..2_000_000i64, 2..20),
    ) {
        us.sort_unstable();
        for w in us.windows(2) {
            let step = (c.source_at(Time(w[1])) - c.source_at(Time(w[0]))).flicks();
            let len = w[1] - w[0];
            prop_assert!(step >= len / 10 - 1 && step <= len * 10 + 1, "{step} over {len}");
        }
    }

    /// Equal points: the curve is that constant speed, at any time.
    #[test]
    fn equal_points_are_a_constant_speed(
        percent in 10..=1000u16,
        steps in prop::collection::vec(1..MAX_IPC_FLICKS / 16, 1..16),
        f in -0.25..1.25f64,
    ) {
        let mut at = 0;
        let mut points = vec![(0, percent)];
        for step in steps {
            at += step;
            points.push((at, percent));
        }
        let c = curve(&points, 0);
        let u = Time((at as f64 * f) as i64);
        prop_assert_eq!(c.source_at(u), Speed::new(percent).unwrap().source_floor(u));
    }
}
