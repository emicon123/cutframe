//! Speed curves (F2.95, design `compound-group-speed-curves.md` §3): speed that changes linearly
//! over timeline time, with source time as its exact integer integral, plus the presets and the
//! points the UI edits. [`crate::Clip`] applies a curve; nothing else maps time.

use serde::{Deserialize, Serialize};

use crate::time::{MAX_IPC_FLICKS, Speed, Time, saturate};

/// One point of a [`SpeedCurve`]: the speed at curve time `at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SpeedPoint {
    pub at: Time,
    /// `10..=1000` percent ([`SpeedCurve::MAX_SPEED`]).
    pub speed: Speed,
}

/// Speed over timeline time, linear between points; before the first and after the last point the
/// end speed holds. A clip shows a window of it: splits and trims move `offset`, never the points,
/// so the halves of a split map every moment exactly as the whole clip did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SpeedCurve {
    /// `2..=16` points, `at` strictly increasing from 0.
    pub points: Vec<SpeedPoint>,
    /// Curve time shown at the clip's start (moves with splits and start trims; may be negative).
    pub offset: Time,
}

impl SpeedCurve {
    pub const MIN_POINTS: usize = 2;
    pub const MAX_POINTS: usize = 16;
    /// Highest speed of a point, in percent (10x); the lowest is [`Speed::MIN`].
    pub const MAX_SPEED: u16 = 1000;

    /// Whether the points and the offset are within the documented limits.
    pub fn is_valid(&self) -> bool {
        (Self::MIN_POINTS..=Self::MAX_POINTS).contains(&self.points.len())
            && self.points[0].at == Time::ZERO
            && self.points.windows(2).all(|w| w[0].at < w[1].at)
            && self
                .points
                .iter()
                .all(|p| p.at.flicks() <= MAX_IPC_FLICKS && p.speed.percent() <= Self::MAX_SPEED)
            && self.offset.flicks().unsigned_abs() <= MAX_IPC_FLICKS.unsigned_abs()
    }

    /// The curve through `points` over a clip of `duration`, `offset` 0. `None` when the clip is
    /// too short to keep the points apart (or the points are not [`curve_points_valid`]).
    pub fn build(points: &[CurvePoint], duration: Time) -> Option<Self> {
        let full = i128::from(CurvePoint::FULL);
        let curve = Self {
            points: points
                .iter()
                .map(|p| SpeedPoint {
                    at: Time(saturate(
                        (i128::from(p.x) * i128::from(duration.flicks()) * 2 + full) / (2 * full),
                    )),
                    speed: p.speed,
                })
                .collect(),
            offset: Time::ZERO,
        };
        curve.is_valid().then_some(curve)
    }

    /// The segment that holds curve time `u` (`0 <= u`), as its index; the last point's index
    /// past the end.
    fn segment(&self, u: i64) -> usize {
        self.points
            .iter()
            .rposition(|p| p.at.flicks() <= u)
            .unwrap_or(0)
    }

    /// Source time played from curve time 0 to `u`: the integral of the speed, floored once from
    /// an exact rational. Monotone; negative before 0. With `h` a segment's length, `w` the way
    /// into it and `p` percent: `floor((A h + 2 h p0 w + (p1 - p0) w^2) / (200 h))`, where `A` is
    /// the sum of `(p0 + p1) h` over the segments before. Every term stays below 2^120.
    pub fn source_at(&self, u: Time) -> Time {
        let p = |i: usize| i128::from(self.points[i].speed.percent());
        let at = |i: usize| i128::from(self.points[i].at.flicks());
        let t = i128::from(u.flicks());
        if t < 0 {
            return Time(saturate((p(0) * t).div_euclid(100)));
        }
        let i = self.segment(u.flicks());
        let before: i128 = (0..i)
            .map(|j| (p(j) + p(j + 1)) * (at(j + 1) - at(j)))
            .sum();
        let w = t - at(i);
        Time(saturate(if i + 1 == self.points.len() {
            (before + 2 * p(i) * w).div_euclid(200)
        } else {
            let h = at(i + 1) - at(i);
            (before * h + 2 * h * p(i) * w + (p(i + 1) - p(i)) * w * w).div_euclid(200 * h)
        }))
    }

    /// Source time played from the start of the window to `o` after it: `K(o)` in the design.
    pub fn advance(&self, o: Time) -> Time {
        let u = Time(self.offset.flicks().saturating_add(o.flicks()));
        self.source_at(u) - self.source_at(self.offset)
    }

    /// The speed at curve time `u`, 1 = normal. For pacing and filters only: time is mapped by
    /// [`SpeedCurve::source_at`].
    pub fn factor_at(&self, u: Time) -> f64 {
        let first = f64::from(self.points[0].speed.percent()) / 100.0;
        if u <= Time::ZERO {
            return first;
        }
        let i = self.segment(u.flicks());
        let a = self.points[i];
        let from = f64::from(a.speed.percent()) / 100.0;
        let Some(b) = self.points.get(i + 1) else {
            return from;
        };
        let to = f64::from(b.speed.percent()) / 100.0;
        from + (to - from) * (u - a.at).flicks() as f64 / (b.at - a.at).flicks() as f64
    }

    /// [`SpeedCurve::factor_at`] as the nearest whole percent.
    pub fn speed_at(&self, u: Time) -> Speed {
        let percent = (self.factor_at(u) * 100.0).round();
        Speed::new(percent as u16).unwrap_or_default()
    }

    /// The lowest speed of the curve.
    pub fn min_speed(&self) -> Speed {
        self.points
            .iter()
            .map(|p| p.speed)
            .min()
            .unwrap_or_default()
    }

    /// The visible window of a clip of `duration` as editable points: the speeds at both edges
    /// and the points between them, without those closer than 1 % to a neighbour. A curve no
    /// split or trim touched gives back the points it was built from.
    pub fn window_points(&self, duration: Time) -> Vec<CurvePoint> {
        let full = i128::from(CurvePoint::FULL);
        let edge = |x: u16, o: Time| CurvePoint {
            x,
            speed: self.speed_at(self.offset + o),
        };
        let mut points = vec![edge(0, Time::ZERO)];
        for p in &self.points {
            let o = p.at - self.offset;
            if o <= Time::ZERO || o >= duration {
                continue;
            }
            let d = i128::from(duration.flicks());
            let x = (i128::from(o.flicks()) * full * 2 + d) / (2 * d);
            let x = u16::try_from(x).unwrap_or(CurvePoint::FULL);
            let last = points[points.len() - 1].x;
            if x >= last + CurvePoint::MIN_STEP && x + CurvePoint::MIN_STEP <= CurvePoint::FULL {
                points.push(CurvePoint { x, speed: p.speed });
            }
        }
        points.truncate(Self::MAX_POINTS - 1);
        points.push(edge(CurvePoint::FULL, duration));
        points
    }
}

/// A point of a curve as the user edits it: a position in the clip and the speed there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CurvePoint {
    /// Position in the clip, `0..=10_000` (start to end).
    pub x: u16,
    /// Percent, `10..=1000`.
    pub speed: Speed,
}

impl CurvePoint {
    /// `x` of the clip's end.
    pub const FULL: u16 = 10_000;
    /// Smallest distance of neighbouring points (1 % of the clip).
    pub const MIN_STEP: u16 = 100;
}

/// Whether `points` can be a curve: `2..=16` points from `x` 0 to 10 000 in steps of at least 100,
/// speeds up to 1000 %.
pub fn curve_points_valid(points: &[CurvePoint]) -> bool {
    (SpeedCurve::MIN_POINTS..=SpeedCurve::MAX_POINTS).contains(&points.len())
        && points[0].x == 0
        && points[points.len() - 1].x == CurvePoint::FULL
        && points
            .windows(2)
            .all(|w| w[0].x < w[1].x && w[1].x - w[0].x >= CurvePoint::MIN_STEP)
        && points
            .iter()
            .all(|p| p.speed.percent() <= SpeedCurve::MAX_SPEED)
}

/// The built-in curve shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum SpeedCurvePreset {
    Montage,
    Hero,
    Bullet,
    JumpCut,
    FlashIn,
    FlashOut,
}

impl SpeedCurvePreset {
    pub const ALL: [SpeedCurvePreset; 6] = [
        SpeedCurvePreset::Montage,
        SpeedCurvePreset::Hero,
        SpeedCurvePreset::Bullet,
        SpeedCurvePreset::JumpCut,
        SpeedCurvePreset::FlashIn,
        SpeedCurvePreset::FlashOut,
    ];

    /// The preset's shape.
    pub fn points(self) -> Vec<CurvePoint> {
        let shape: &[(u16, u16)] = match self {
            Self::Montage => &[(0, 80), (2500, 350), (5000, 60), (7500, 350), (10_000, 80)],
            Self::Hero => &[
                (0, 300),
                (3500, 300),
                (4500, 40),
                (6500, 40),
                (7500, 300),
                (10_000, 300),
            ],
            Self::Bullet => &[
                (0, 350),
                (4000, 350),
                (4500, 25),
                (5500, 25),
                (6000, 350),
                (10_000, 350),
            ],
            Self::JumpCut => &[
                (0, 100),
                (4600, 100),
                (5000, 600),
                (5400, 100),
                (10_000, 100),
            ],
            Self::FlashIn => &[(0, 500), (3000, 300), (6000, 100), (10_000, 100)],
            Self::FlashOut => &[(0, 100), (4000, 100), (7000, 300), (10_000, 500)],
        };
        shape
            .iter()
            .map(|&(x, percent)| CurvePoint {
                x,
                speed: Speed::new(percent).expect("preset speeds are in range"),
            })
            .collect()
    }
}

/// The curve a user picks: a preset, or points of their own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SpeedCurveChoice {
    Preset {
        preset: SpeedCurvePreset,
    },
    /// `2..=16` points; the first `x` is 0, the last 10 000, steps at least 100.
    Custom {
        points: Vec<CurvePoint>,
    },
}

impl SpeedCurveChoice {
    /// The points of the choice (not checked: [`curve_points_valid`]).
    pub fn points(&self) -> Vec<CurvePoint> {
        match self {
            Self::Preset { preset } => preset.points(),
            Self::Custom { points } => points.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
