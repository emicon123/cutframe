//! Keyframe evaluation, easing and keyframe edits (design `effects.md` §4.3, task 0520).
//!
//! [`Animated::at`] is the single evaluation point: the render plan, the mixer, the inspector
//! (`evaluate_clip`) and the commands all call it, so preview, export and UI agree.
//!
//! - No keyframes: `value`. Before the first keyframe its value, after the last its value.
//! - Between `k[i]` and `k[i + 1]`: `s = (local - t_i) / (t_{i+1} - t_i)` in `f64` from the integer
//!   flicks, `e = k[i].easing.ease(s)`, the result `lerp(v_i, v_{i+1}, e)` ([`Interpolate`]).
//! - At a keyframe time the result is that keyframe's value exactly (`lerp(a, b, 0) == a`).
//!
//! Every property kind that may be animated implements [`Interpolate`]; a new animated property
//! (effect parameters in 0540, masks in 0560) only needs that impl and a line in
//! [`Clip::visit_animated`], with no change to evaluation, retiming or the keyframe commands.

use crate::command::PropertyKey;
use crate::model::{Clip, Rgba8};
use crate::props::{
    Animated, AudioProps, CropInsets, Easing, Keyframe, MAX_SCALE, MAX_VOLUME, MIN_CROP_VISIBLE,
    MIN_SCALE, Vec2, VisualProps,
};
use crate::time::Time;

/// A value that can be blended between two keyframes.
pub trait Interpolate: Clone + PartialEq {
    /// `a` at `e = 0`, `b` at `e = 1`; `e` may leave `0..=1` for overshooting curves. Must return
    /// `a` exactly at `e = 0`.
    fn lerp(a: &Self, b: &Self, e: f64) -> Self;
}

/// `a (1 - e) + b e` in `f64`: exactly `a` at 0 and exactly `b` at 1 for finite values.
fn mix(a: f32, b: f32, e: f64) -> f32 {
    (f64::from(a) * (1.0 - e) + f64::from(b) * e) as f32
}

impl Interpolate for f32 {
    /// Rotation lerps raw degrees, so 0 to 720 spins twice.
    fn lerp(a: &Self, b: &Self, e: f64) -> Self {
        mix(*a, *b, e)
    }
}

impl Interpolate for Vec2 {
    /// Per component (no spatial curves, design §1 non-goals).
    fn lerp(a: &Self, b: &Self, e: f64) -> Self {
        Vec2 {
            x: mix(a.x, b.x, e),
            y: mix(a.y, b.y, e),
        }
    }
}

impl Interpolate for CropInsets {
    fn lerp(a: &Self, b: &Self, e: f64) -> Self {
        CropInsets {
            left: mix(a.left, b.left, e),
            top: mix(a.top, b.top, e),
            right: mix(a.right, b.right, e),
            bottom: mix(a.bottom, b.bottom, e),
        }
    }
}

impl Interpolate for Rgba8 {
    /// Per channel (straight alpha, sRGB values), rounded and clamped to `0..=255`.
    fn lerp(a: &Self, b: &Self, e: f64) -> Self {
        let channel = |x: u8, y: u8| {
            (f64::from(x) * (1.0 - e) + f64::from(y) * e)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Rgba8 {
            r: channel(a.r, b.r),
            g: channel(a.g, b.g),
            b: channel(a.b, b.b),
            a: channel(a.a, b.a),
        }
    }
}

// ---- Easing ------------------------------------------------------------------------------------

/// Allowed range of a custom Bézier's `y1` and `y2`.
pub const BEZIER_Y_MIN: f32 = -1.0;
/// See [`BEZIER_Y_MIN`].
pub const BEZIER_Y_MAX: f32 = 2.0;

/// One coordinate of the cubic Bézier with end points 0 and 1 and control values `p1`, `p2`.
fn bezier(p1: f64, p2: f64, u: f64) -> f64 {
    let v = 1.0 - u;
    3.0 * v * v * u * p1 + 3.0 * v * u * u * p2 + u * u * u
}

/// Its derivative in `u`.
fn bezier_slope(p1: f64, p2: f64, u: f64) -> f64 {
    let v = 1.0 - u;
    3.0 * v * v * p1 + 6.0 * v * u * (p2 - p1) + 3.0 * u * u * (1.0 - p2)
}

/// The curve parameter `u` with `x(u) = s` for `x1`, `x2` in `0..=1` (x is then monotonic): eight
/// Newton steps, with bisection as the fallback. Pure `f64`, so every machine gets the same `u`.
fn solve_x(x1: f64, x2: f64, s: f64) -> f64 {
    const EPSILON: f64 = 1e-9;
    let mut u = s;
    for _ in 0..8 {
        let error = bezier(x1, x2, u) - s;
        if error.abs() < EPSILON {
            return u;
        }
        let slope = bezier_slope(x1, x2, u);
        if slope.abs() < 1e-6 {
            break;
        }
        u -= error / slope;
        if !(0.0..=1.0).contains(&u) {
            break;
        }
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    u = s;
    for _ in 0..64 {
        let x = bezier(x1, x2, u);
        if (x - s).abs() < EPSILON {
            break;
        }
        if x < s {
            lo = u;
        } else {
            hi = u;
        }
        u = 0.5 * (lo + hi);
    }
    u
}

impl Easing {
    /// The control points `(x1, y1, x2, y2)` of the curves that are cubic Béziers; `None` for
    /// `Linear` and `Hold`.
    pub fn control_points(self) -> Option<[f64; 4]> {
        match self {
            Easing::Linear | Easing::Hold => None,
            Easing::EaseIn => Some([0.42, 0.0, 1.0, 1.0]),
            Easing::EaseOut => Some([0.0, 0.0, 0.58, 1.0]),
            Easing::EaseInOut => Some([0.42, 0.0, 0.58, 1.0]),
            Easing::Bezier { x1, y1, x2, y2 } => {
                Some([f64::from(x1), f64::from(y1), f64::from(x2), f64::from(y2)])
            }
        }
    }

    /// The eased progress for the time fraction `s` (clamped into `0..=1`): 0 at 0 and 1 at 1
    /// for every curve except `Hold`, which stays 0 until the next keyframe takes over.
    pub fn ease(self, s: f64) -> f64 {
        let s = s.clamp(0.0, 1.0);
        match self {
            Easing::Linear => s,
            Easing::Hold => 0.0,
            _ => {
                let [x1, y1, x2, y2] = self.control_points().expect("a Bézier curve");
                if s == 0.0 || s == 1.0 {
                    return s;
                }
                bezier(y1, y2, solve_x(x1, x2, s))
            }
        }
    }

    /// Whether a custom curve's points are finite and in range (`x` in `0..=1`, `y` in
    /// `-1..=2`). The named curves are always valid.
    pub fn is_valid(self) -> bool {
        match self {
            Easing::Bezier { x1, y1, x2, y2 } => {
                let y = BEZIER_Y_MIN..=BEZIER_Y_MAX;
                (0.0..=1.0).contains(&x1)
                    && (0.0..=1.0).contains(&x2)
                    && y.contains(&y1)
                    && y.contains(&y2)
            }
            _ => true,
        }
    }

    /// The two curves that together run exactly like this one when a keyframe is inserted at the
    /// time fraction `s` (in `0 < s < 1`) of its segment: de Casteljau subdivision of the Bézier,
    /// each half renormalised to the unit square. `Linear` and `Hold` split into themselves. A
    /// half whose value does not change (a flat piece of the curve) becomes `Linear`. A piece of
    /// a custom curve can need control points outside the valid ranges (x outside 0..=1 when the
    /// curve's speed in x changes sharply, y beyond -1..=2 when its value barely changes); those
    /// are clamped, so such halves only approximate the original. Trims and splits still keep
    /// the values at the cut exactly ([`Animated::window`] sets them).
    pub fn split(self, s: f64) -> (Easing, Easing) {
        let Some([x1, y1, x2, y2]) = self.control_points() else {
            return (self, self);
        };
        let u = solve_x(x1, x2, s);
        let lerp = |a: (f64, f64), b: (f64, f64)| (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
        let (p0, p1, p2, p3) = ((0.0, 0.0), (x1, y1), (x2, y2), (1.0, 1.0));
        let (p01, p12, p23) = (lerp(p0, p1), lerp(p1, p2), lerp(p2, p3));
        let (p012, p123) = (lerp(p01, p12), lerp(p12, p23));
        let mid = lerp(p012, p123);
        let curve = |a: (f64, f64), b: (f64, f64), from: (f64, f64), to: (f64, f64)| {
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            if dx.abs() < 1e-12 || dy.abs() < 1e-9 {
                return Easing::Linear;
            }
            let x = |p: (f64, f64)| (((p.0 - from.0) / dx) as f32).clamp(0.0, 1.0);
            let y =
                |p: (f64, f64)| (((p.1 - from.1) / dy) as f32).clamp(BEZIER_Y_MIN, BEZIER_Y_MAX);
            Easing::Bezier {
                x1: x(a),
                y1: y(a),
                x2: x(b),
                y2: y(b),
            }
        };
        (curve(p01, p012, p0, mid), curve(p123, p23, mid, p3))
    }
}

// ---- Evaluation and keyframe edits -------------------------------------------------------------

impl<T: Interpolate> Animated<T> {
    /// The value at `local` (offset from the clip start). Pure; see the module docs.
    pub fn at(&self, local: Time) -> T {
        let keys = &self.keyframes;
        let next = keys.partition_point(|k| k.time <= local);
        if keys.is_empty() {
            return self.value.clone();
        }
        if next == 0 {
            return keys[0].value.clone();
        }
        if next == keys.len() {
            return keys[next - 1].value.clone();
        }
        let (a, b) = (&keys[next - 1], &keys[next]);
        let span = (b.time - a.time).flicks() as f64;
        let s = (local - a.time).flicks() as f64 / span;
        T::lerp(&a.value, &b.value, a.easing.ease(s))
    }

    /// Whether the property has keyframes (is animated).
    pub fn is_animated(&self) -> bool {
        !self.keyframes.is_empty()
    }

    /// The easing of the segment that contains `local` (`k[i].time <= local < k[i + 1].time`);
    /// `None` before the first and from the last keyframe on, where the value is constant.
    pub fn easing_at(&self, local: Time) -> Option<Easing> {
        let next = self.keyframes.partition_point(|k| k.time <= local);
        (next > 0 && next < self.keyframes.len()).then(|| self.keyframes[next - 1].easing)
    }

    /// The first keyframe time after `local`, if any.
    pub fn next_key_after(&self, local: Time) -> Option<Time> {
        let next = self.keyframes.partition_point(|k| k.time <= local);
        self.keyframes.get(next).map(|k| k.time)
    }

    /// Index of the keyframe at exactly `time`.
    pub fn key_index(&self, time: Time) -> Option<usize> {
        self.keyframes.binary_search_by_key(&time, |k| k.time).ok()
    }

    /// Sets the property at `local`: the static `value` when there are no keyframes, otherwise the
    /// keyframe at `local` (created with the easing of the segment it lands in, or `Linear`).
    pub fn set_at(&mut self, local: Time, value: T) {
        if self.keyframes.is_empty() {
            self.value = value;
            return;
        }
        match self.keyframes.binary_search_by_key(&local, |k| k.time) {
            Ok(i) => self.keyframes[i].value = value,
            Err(i) => {
                let easing = i
                    .checked_sub(1)
                    .map_or(Easing::Linear, |p| self.keyframes[p].easing);
                self.keyframes.insert(
                    i,
                    Keyframe {
                        time: local,
                        value,
                        easing,
                    },
                );
            }
        }
    }

    /// Adds a keyframe at `local` with the value evaluated there (the static value for the first
    /// keyframe). Does nothing if one is there already.
    pub fn add_key(&mut self, local: Time) {
        if self.key_index(local).is_none() {
            let value = self.at(local);
            if self.keyframes.is_empty() {
                self.keyframes.push(Keyframe {
                    time: local,
                    value,
                    easing: Easing::Linear,
                });
            } else {
                self.set_at(local, value);
            }
        }
    }

    /// Removes the keyframe at `time`; `false` if there is none. Removing the last keyframe makes
    /// its value the static value, so nothing jumps.
    pub fn remove_key(&mut self, time: Time) -> bool {
        let Some(i) = self.key_index(time) else {
            return false;
        };
        let removed = self.keyframes.remove(i);
        if self.keyframes.is_empty() {
            self.value = removed.value;
        }
        true
    }

    /// Drops every keyframe; the static value becomes the value at `local`.
    pub fn clear(&mut self, local: Time) {
        if self.is_animated() {
            self.value = self.at(local);
            self.keyframes.clear();
        }
    }

    /// Inserts a keyframe at `time` that changes nothing: the value evaluated there, and the
    /// segment's curve split in two ([`Easing::split`]). Before the first or after the last
    /// keyframe it holds that edge value. Does nothing without keyframes or with one at `time`.
    pub fn cut_at(&mut self, time: Time) {
        if self.keyframes.is_empty() || self.key_index(time).is_some() {
            return;
        }
        let value = self.at(time);
        let i = self.keyframes.partition_point(|k| k.time < time);
        let mut easing = Easing::Linear;
        if i > 0 && i < self.keyframes.len() {
            let (a, b) = (self.keyframes[i - 1].time, self.keyframes[i].time);
            let s = (time - a).flicks() as f64 / (b - a).flicks() as f64;
            let (left, right) = self.keyframes[i - 1].easing.split(s);
            self.keyframes[i - 1].easing = left;
            easing = right;
        }
        self.keyframes.insert(
            i,
            Keyframe {
                time,
                value,
                easing,
            },
        );
    }

    /// Keeps the part `from..=to` of the animation and makes `from` the new 0 (a trim or a split,
    /// design §4.3): where keyframes are dropped on a side, a keyframe is first inserted at that
    /// edge ([`Animated::cut_at`]), so the animation inside the window is unchanged.
    pub fn window(&mut self, from: Time, to: Time) {
        if self.keyframes.is_empty() {
            return;
        }
        // Both edge values come from the original curves: the second cut evaluates a curve the
        // first one split, whose f32 control points are only close to the original.
        let edges = [(from, self.at(from)), (to, self.at(to))];
        if self.keyframes.first().is_some_and(|k| k.time < from) {
            self.cut_at(from);
        }
        if self.keyframes.last().is_some_and(|k| k.time > to) {
            self.cut_at(to);
        }
        for (time, value) in edges {
            if let Some(i) = self.key_index(time) {
                self.keyframes[i].value = value;
            }
        }
        for key in &mut self.keyframes {
            key.time = key.time - from;
        }
        let length = to - from;
        self.keyframes
            .retain(|k| Time::ZERO <= k.time && k.time <= length);
    }

    /// Scales the keyframe offsets by `new / old` (a speed change, design §4.3), rounded to the
    /// nearest flick, so they stay on the same content. Keyframes that would share a time keep
    /// the first.
    pub fn scale_times(&mut self, old: Time, new: Time) {
        if old <= Time::ZERO || old == new {
            return;
        }
        let (old, new) = (i128::from(old.flicks()), i128::from(new.flicks()));
        for key in &mut self.keyframes {
            let scaled = (i128::from(key.time.flicks()) * new * 2 + old) / (old * 2);
            key.time = Time(i64::try_from(scaled.clamp(0, new)).unwrap_or(i64::MAX));
        }
        self.keyframes.dedup_by_key(|k| k.time);
    }

    /// Moves every keyframe to `map` of its offset (a speed curve, design
    /// `compound-group-speed-curves.md` §3.3). `map` is non-decreasing; keyframes that would share
    /// a time keep the first, as in [`Animated::scale_times`].
    pub fn map_times(&mut self, map: impl Fn(Time) -> Time) {
        for key in &mut self.keyframes {
            key.time = map(key.time);
        }
        self.keyframes.dedup_by_key(|k| k.time);
    }

    /// The value at `local` as a constant (a freeze frame keeps the look of its moment).
    pub fn held_at(&self, local: Time) -> Self {
        Animated::constant(self.at(local))
    }
}

/// Something done to every animated property of a clip, whatever its value type
/// ([`Clip::visit_animated`]).
pub trait AnimatedVisitor {
    fn visit<T: Interpolate>(&mut self, animated: &mut Animated<T>);
}

/// Mutable access to one animated property, whatever its value type.
#[derive(Debug)]
pub enum AnimatedMut<'a> {
    Scalar(&'a mut Animated<f32>),
    Point(&'a mut Animated<Vec2>),
    Insets(&'a mut Animated<CropInsets>),
    /// An effect parameter (task 0540).
    Param(&'a mut Animated<crate::effects::ParamValue>),
}

impl AnimatedMut<'_> {
    /// Runs `visitor` on the property.
    pub fn visit(self, visitor: &mut impl AnimatedVisitor) {
        match self {
            AnimatedMut::Scalar(a) => visitor.visit(a),
            AnimatedMut::Point(a) => visitor.visit(a),
            AnimatedMut::Insets(a) => visitor.visit(a),
            AnimatedMut::Param(a) => visitor.visit(a),
        }
    }

    /// The keyframe times.
    pub fn key_times(&self) -> Vec<Time> {
        fn times<T>(a: &Animated<T>) -> Vec<Time> {
            a.keyframes.iter().map(|k| k.time).collect()
        }
        match self {
            AnimatedMut::Scalar(a) => times(a),
            AnimatedMut::Point(a) => times(a),
            AnimatedMut::Insets(a) => times(a),
            AnimatedMut::Param(a) => times(a),
        }
    }
}

/// Runs `f` on an [`AnimatedMut`]'s inner `&mut Animated<T>`, whatever `T` is.
macro_rules! with_animated {
    ($animated:expr, $a:ident => $body:expr) => {
        match $animated {
            $crate::animation::AnimatedMut::Scalar($a) => $body,
            $crate::animation::AnimatedMut::Point($a) => $body,
            $crate::animation::AnimatedMut::Insets($a) => $body,
            $crate::animation::AnimatedMut::Param($a) => $body,
        }
    };
}
pub(crate) use with_animated;

impl Clip {
    /// Runs `visitor` on every animated property of the clip (visual, then audio).
    pub fn visit_animated(&mut self, visitor: &mut impl AnimatedVisitor) {
        if let Some(visual) = &mut self.visual {
            visitor.visit(&mut visual.position);
            visitor.visit(&mut visual.scale);
            visitor.visit(&mut visual.rotation);
            visitor.visit(&mut visual.opacity);
            visitor.visit(&mut visual.crop);
        }
        if let Some(audio) = &mut self.audio {
            visitor.visit(&mut audio.volume);
        }
        for effect in &mut self.effects {
            visitor.visit(&mut effect.mix);
            for param in effect.params.values_mut() {
                visitor.visit(param);
            }
        }
    }

    /// Replaces every animated property by its value at `local`, without keyframes (a freeze
    /// frame keeps the look of the moment it freezes).
    pub fn hold_animation(&mut self, local: Time) {
        struct Hold(Time);
        impl AnimatedVisitor for Hold {
            fn visit<T: Interpolate>(&mut self, a: &mut Animated<T>) {
                *a = a.held_at(self.0);
            }
        }
        self.visit_animated(&mut Hold(local));
    }

    /// The animatable property `key` of this clip; `None` when the clip lacks it or it is not
    /// animatable (`flip`, `fit`, fades, `preservePitch`).
    pub fn animated_mut(&mut self, key: PropertyKey) -> Option<AnimatedMut<'_>> {
        match key {
            PropertyKey::Position => Some(AnimatedMut::Point(&mut self.visual.as_mut()?.position)),
            PropertyKey::Scale => Some(AnimatedMut::Point(&mut self.visual.as_mut()?.scale)),
            PropertyKey::Rotation => Some(AnimatedMut::Scalar(&mut self.visual.as_mut()?.rotation)),
            PropertyKey::Opacity => Some(AnimatedMut::Scalar(&mut self.visual.as_mut()?.opacity)),
            PropertyKey::Crop => Some(AnimatedMut::Insets(&mut self.visual.as_mut()?.crop)),
            PropertyKey::Volume => Some(AnimatedMut::Scalar(&mut self.audio.as_mut()?.volume)),
            PropertyKey::Flip
            | PropertyKey::Fit
            | PropertyKey::Blend
            | PropertyKey::FrameInterpolation
            | PropertyKey::MotionBlur
            | PropertyKey::VideoDenoise
            | PropertyKey::FadeIn
            | PropertyKey::FadeOut
            | PropertyKey::PreservePitch
            | PropertyKey::Pan
            | PropertyKey::Channels
            | PropertyKey::FadeInCurve
            | PropertyKey::FadeOutCurve
            | PropertyKey::Denoise
            | PropertyKey::Pitch
            | PropertyKey::Enhance
            | PropertyKey::Equalizer
            | PropertyKey::Compressor
            | PropertyKey::VoiceEffect => None,
        }
    }
}

// ---- Consumer values ---------------------------------------------------------------------------

/// A clip's visual properties evaluated at one time and clamped into their ranges (overshooting
/// curves can leave them): what the render plan draws and what the inspector shows
/// (`evaluate_clip`).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct VisualValues {
    pub position: Vec2,
    pub scale: Vec2,
    pub rotation: f32,
    pub opacity: f32,
    pub crop: CropInsets,
}

/// A scale factor with its magnitude clamped into `MIN_SCALE..=MAX_SCALE`, sign kept.
pub(crate) fn clamp_scale(s: f32) -> f32 {
    s.abs().clamp(MIN_SCALE, MAX_SCALE).copysign(s)
}

/// Insets clamped to `>= 0` with at least `MIN_CROP_VISIBLE` left visible on each axis.
fn clamp_crop(c: CropInsets) -> CropInsets {
    let pair = |a: f32, b: f32| {
        let (a, b) = (a.max(0.0), b.max(0.0));
        let room = 1.0 - MIN_CROP_VISIBLE;
        if a + b > room {
            let k = room / (a + b);
            (a * k, b * k)
        } else {
            (a, b)
        }
    };
    let (left, right) = pair(c.left, c.right);
    let (top, bottom) = pair(c.top, c.bottom);
    CropInsets {
        left,
        top,
        right,
        bottom,
    }
}

impl VisualProps {
    /// The properties at `local`, clamped: opacity to `0..=1`, scale magnitudes to
    /// `MIN_SCALE..=MAX_SCALE` (sign kept), crop insets to `>= 0` leaving `MIN_CROP_VISIBLE`.
    pub fn values_at(&self, local: Time) -> VisualValues {
        let scale = self.scale.at(local);
        VisualValues {
            position: self.position.at(local),
            scale: Vec2 {
                x: clamp_scale(scale.x),
                y: clamp_scale(scale.y),
            },
            rotation: self.rotation.at(local),
            opacity: self.opacity.at(local).clamp(0.0, 1.0),
            crop: clamp_crop(self.crop.at(local)),
        }
    }
}

impl AudioProps {
    /// The volume at `local`, clamped to `0..=MAX_VOLUME`.
    pub fn volume_at(&self, local: Time) -> f32 {
        self.volume.at(local).clamp(0.0, MAX_VOLUME)
    }
}

#[cfg(test)]
mod tests;
