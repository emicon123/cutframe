//! Keyframe-ready clip properties (design `timeline-editing.md` §3.6).
//!
//! Every animatable property is stored as [`Animated<T>`] (schema v3 on). Evaluation, easing and
//! keyframe edits live in [`crate::animation`] (design `effects.md` §4.3, task 0520).

use serde::{Deserialize, Serialize};

use crate::audio_fx::{AudioFx, FadeCurve};
use crate::cutout::CutoutSubject;
use crate::frame_fx::FrameFx;
use crate::time::Time;

/// Highest linear audio gain (+12 dB).
pub const MAX_VOLUME: f32 = 4.0;
/// Highest track and master volume, linear (+12 dB): the clip volume range reused (design
/// `audio-basics.md` §3.1).
pub const MAX_TRACK_VOLUME: f32 = MAX_VOLUME;
/// Largest absolute scale factor on either axis (10,000 %).
pub const MAX_SCALE: f32 = 100.0;
/// Smallest absolute scale factor on either axis (1 %). A negative factor mirrors the picture.
pub const MIN_SCALE: f32 = 0.01;
/// The smallest part of the source, per axis, that a crop edge edit leaves visible (1 %): the
/// `SetClipProperty` crop edge variants clamp to it. The invariant itself only needs `< 1`.
pub const MIN_CROP_VISIBLE: f32 = 0.01;

/// A property value that may be animated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Animated<T> {
    /// The value when there are no keyframes.
    pub value: T,
    /// Sorted by `time`, unique times, each within `0..=clip.duration`. Omitted from JSON when
    /// empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keyframes: Vec<Keyframe<T>>,
}

impl<T> Animated<T> {
    /// A value without keyframes.
    pub const fn constant(value: T) -> Self {
        Self {
            value,
            keyframes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Keyframe<T> {
    /// Offset from the clip's start, in flicks.
    pub time: Time,
    pub value: T,
    /// Interpolation from this keyframe to the next one.
    pub easing: Easing,
}

/// How a keyframe's value runs into the next keyframe's. Externally tagged: the unit variants are
/// plain strings (`"easeIn"`), `Bezier` is `{ "bezier": { "x1": .. } }` (schema v8).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum Easing {
    Linear,
    /// CSS `ease-in`: cubic Bézier (0.42, 0, 1, 1).
    EaseIn,
    /// CSS `ease-out`: cubic Bézier (0, 0, 0.58, 1).
    EaseOut,
    /// CSS `ease-in-out`: cubic Bézier (0.42, 0, 0.58, 1).
    EaseInOut,
    /// Keeps this keyframe's value until the next keyframe, then jumps.
    Hold,
    /// A custom timing curve from (0, 0) to (1, 1), as CSS `cubic-bezier(x1, y1, x2, y2)`:
    /// `x1`, `x2` in `0..=1` (time stays monotonic), `y1`, `y2` in `-1..=2` (overshoot allowed;
    /// consumers clamp the evaluated value).
    Bezier {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Vec2 = Vec2 { x: 0.0, y: 0.0 };
    pub const ONE: Vec2 = Vec2 { x: 1.0, y: 1.0 };
}

/// Insets as fractions of the display-oriented source.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CropInsets {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Flip {
    pub horizontal: bool,
    pub vertical: bool,
}

/// How a clip's picture is sized into the canvas before scale is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum FitMode {
    /// Contain: the whole picture is visible.
    #[default]
    Fit,
    /// Cover: the canvas is filled, the picture may be cut.
    Fill,
    /// Both axes scaled to the canvas, ignoring the aspect.
    Stretch,
}

/// How a layer's colour combines with the layers below it (design `compositing.md` §1, F2.63).
/// The separable modes of W3C Compositing Level 1, plus `add` (linear dodge).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum BlendMode {
    #[default]
    Normal,
    Darken,
    Multiply,
    ColorBurn,
    Lighten,
    Screen,
    ColorDodge,
    Add,
    Overlay,
    SoftLight,
    HardLight,
    Difference,
    Exclusion,
}

impl BlendMode {
    /// Every mode, in menu order.
    pub const ALL: [BlendMode; 13] = [
        BlendMode::Normal,
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::ColorBurn,
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::ColorDodge,
        BlendMode::Add,
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::HardLight,
        BlendMode::Difference,
        BlendMode::Exclusion,
    ];

    pub fn is_normal(&self) -> bool {
        *self == BlendMode::Normal
    }
}

/// Visual properties of a clip that draws (everything on video and text tracks).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct VisualProps {
    /// Offset of the clip's centre from the canvas centre, in canvas widths (x) and canvas heights
    /// (y, down). (0, 0) is centred.
    pub position: Animated<Vec2>,
    /// Multiplier of the fitted size along the layer's own axes; (1, 1) = as placed by `fit`.
    /// `MIN_SCALE <= |s| <= MAX_SCALE` (0.01..=100) on each axis; a negative factor mirrors.
    pub scale: Animated<Vec2>,
    /// Degrees, clockwise. Unbounded.
    pub rotation: Animated<f32>,
    /// 0..=1.
    pub opacity: Animated<f32>,
    /// Each inset >= 0, left + right < 1, top + bottom < 1. Ignored for colour and text clips.
    pub crop: Animated<CropInsets>,
    pub flip: Flip,
    pub fit: FitMode,
    /// Not animatable. Omitted from JSON when normal (schema v12).
    #[serde(default, skip_serializing_if = "BlendMode::is_normal")]
    pub blend: BlendMode,
    /// Steadies a shaky video (F3.34, schema v23, design `motion-analysis.md` §6). Not animatable.
    /// Video media and freeze frames only. Omitted from JSON when off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stabilize: Option<crate::motion::Stabilize>,
    /// Interpolated frames, motion blur and noise reduction (F3.35-F3.37, F3.42, schema v24,
    /// design `retime-image-processing.md`). Not animatable. Omitted from JSON when nothing is
    /// set.
    #[serde(default, skip_serializing_if = "FrameFx::is_default")]
    pub frame_fx: FrameFx,
    /// The objects taken out of the video, ids of [`crate::model::Project::object_removals`] (F4.03,
    /// schema v25, design `object-removal.md` §5). An id may name nothing. Omitted from JSON when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removals: Vec<crate::removal::ObjectRemovalId>,
    /// What the clip's matte shows, for the effects that read one (F4.01, F4.02, schema v26, design
    /// `local-cutout.md`). Not animatable. Omitted from JSON for people.
    #[serde(default, skip_serializing_if = "CutoutSubject::is_people")]
    pub cutout: CutoutSubject,
    /// The enhanced version shown in place of the video's own picture, one of
    /// [`crate::model::Project::upscales`] (F4.05, schema v28, design `video-upscaling.md` §5). It may
    /// name nothing. Omitted from JSON when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upscale: Option<crate::upscale::UpscaleId>,
}

impl Default for VisualProps {
    fn default() -> Self {
        Self {
            position: Animated::constant(Vec2::ZERO),
            scale: Animated::constant(Vec2::ONE),
            rotation: Animated::constant(0.0),
            opacity: Animated::constant(1.0),
            crop: Animated::constant(CropInsets::default()),
            flip: Flip::default(),
            fit: FitMode::Fit,
            blend: BlendMode::Normal,
            stabilize: None,
            frame_fx: FrameFx::default(),
            removals: Vec::new(),
            cutout: CutoutSubject::default(),
            upscale: None,
        }
    }
}

/// Audio properties of a clip that makes sound.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AudioProps {
    /// Linear gain, 0..=4 (+12 dB); 1 = unchanged.
    pub volume: Animated<f32>,
    /// Lengths of the fades, each >= 0, sum <= clip duration. Not animatable.
    pub fade_in: Time,
    pub fade_out: Time,
    /// With a speed other than 1x: keep the pitch (time-stretch) or play faster and higher like
    /// tape (resample). Default true. Not animatable (F1.80).
    pub preserve_pitch: bool,
    /// Balance, -1 (left) ..= 1 (right), 0 = centre (F2.83, schema v16). Not animatable. Absent
    /// in older files (= 0). See [`AudioProps::pan_gains`].
    #[serde(default)]
    pub pan: f32,
    /// Which channels of the voice's stereo PCM play (F2.83, schema v17, design `audio-polish.md`
    /// §3). Applied before volume, fade and pan. Not animatable. Absent in older files (= stereo).
    #[serde(default)]
    pub channels: ChannelMode,
    /// The shapes of the fades (F3.22, schema v21). Not animatable. Omitted from JSON when linear.
    #[serde(default, skip_serializing_if = "FadeCurve::is_linear")]
    pub fade_in_curve: FadeCurve,
    #[serde(default, skip_serializing_if = "FadeCurve::is_linear")]
    pub fade_out_curve: FadeCurve,
    /// The clip's audio effects (design `pro-audio.md` §3, schema v21). Not animatable. Omitted
    /// from JSON when nothing is set.
    #[serde(default, skip_serializing_if = "AudioFx::is_default")]
    pub fx: AudioFx,
}

/// Which channels of a voice's stereo PCM play (design `audio-polish.md` §3, F2.83). Applied
/// before volume, fade and pan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ChannelMode {
    /// Both channels as they are.
    #[default]
    Stereo,
    /// The left channel on both sides.
    Left,
    /// The right channel on both sides.
    Right,
    /// `(L + R) / 2` on both sides: unity for a centred source, never louder than the louder side.
    Mono,
    /// Left and right exchanged.
    Swap,
}

impl ChannelMode {
    /// Maps one stereo frame `(l, r)`. `Stereo` is the identity.
    pub fn map(self, l: f32, r: f32) -> (f32, f32) {
        match self {
            ChannelMode::Stereo => (l, r),
            ChannelMode::Left => (l, l),
            ChannelMode::Right => (r, r),
            ChannelMode::Mono => {
                let m = (l + r) * 0.5;
                (m, m)
            }
            ChannelMode::Swap => (r, l),
        }
    }
}

impl Default for AudioProps {
    fn default() -> Self {
        Self {
            volume: Animated::constant(1.0),
            fade_in: Time::ZERO,
            fade_out: Time::ZERO,
            preserve_pitch: true,
            pan: 0.0,
            channels: ChannelMode::Stereo,
            fade_in_curve: FadeCurve::Linear,
            fade_out_curve: FadeCurve::Linear,
            fx: AudioFx::default(),
        }
    }
}

/// Whether `volume` is a valid track or master volume: finite and in `0..=MAX_TRACK_VOLUME`.
pub fn track_volume_valid(volume: f32) -> bool {
    (0.0..=MAX_TRACK_VOLUME).contains(&volume)
}

/// Why a property is out of range ([`VisualProps::check`], [`AudioProps::check`]).
pub type PropertyName = &'static str;

/// Checks the keyframe list shape and every value (the `value` and each keyframe's) with `ok`.
pub(crate) fn check_animated<T>(
    animated: &Animated<T>,
    duration: Time,
    name: PropertyName,
    ok: impl Fn(&T) -> bool,
) -> Result<(), PropertyName> {
    if !ok(&animated.value) {
        return Err(name);
    }
    let mut previous: Option<Time> = None;
    for keyframe in &animated.keyframes {
        let in_clip = keyframe.time >= Time::ZERO && keyframe.time <= duration;
        if !in_clip
            || previous.is_some_and(|p| p >= keyframe.time)
            || !ok(&keyframe.value)
            || !keyframe.easing.is_valid()
        {
            return Err(name);
        }
        previous = Some(keyframe.time);
    }
    Ok(())
}

impl VisualProps {
    /// Checks the property ranges for a clip of `duration`; returns the name of the first property
    /// out of range.
    pub fn check(&self, duration: Time) -> Result<(), PropertyName> {
        let finite = |v: &Vec2| v.x.is_finite() && v.y.is_finite();
        let scale = |s: f32| s.is_finite() && (MIN_SCALE..=MAX_SCALE).contains(&s.abs());
        check_animated(&self.position, duration, "position", finite)?;
        check_animated(&self.scale, duration, "scale", |v| scale(v.x) && scale(v.y))?;
        check_animated(&self.rotation, duration, "rotation", |r| r.is_finite())?;
        check_animated(&self.opacity, duration, "opacity", |o| {
            (0.0..=1.0).contains(o)
        })?;
        check_animated(&self.crop, duration, "crop", |c| {
            let insets = [c.left, c.top, c.right, c.bottom];
            insets.iter().all(|i| i.is_finite() && *i >= 0.0)
                && c.left + c.right < 1.0
                && c.top + c.bottom < 1.0
        })?;
        if self.stabilize.is_some_and(|s| !s.check()) {
            return Err("stabilize");
        }
        self.frame_fx.check()
    }
}

impl AudioProps {
    /// Checks the property ranges for a clip of `duration`; returns the name of the first property
    /// out of range.
    pub fn check(&self, duration: Time) -> Result<(), PropertyName> {
        check_animated(&self.volume, duration, "volume", |v| {
            (0.0..=MAX_VOLUME).contains(v)
        })?;
        let fades_ok = self.fade_in >= Time::ZERO
            && self.fade_out >= Time::ZERO
            && self
                .fade_in
                .flicks()
                .checked_add(self.fade_out.flicks())
                .is_some_and(|sum| sum <= duration.flicks());
        if !fades_ok {
            return Err("fades");
        }
        if !(-1.0..=1.0).contains(&self.pan) {
            return Err("pan");
        }
        self.fx.check()
    }

    /// The (left, right) gains of [`AudioProps::pan`]: an equal-power balance normalised to unity
    /// at the centre and never above unity (design `audio-basics.md`, Decisions). With
    /// `θ = (pan + 1) π/4`: `left = min(1, √2 cos θ)`, `right = min(1, √2 sin θ)`. The near side
    /// stays at 1, the far side follows the sine curve to 0. Both are in `0..=1`.
    pub fn pan_gains(&self) -> (f32, f32) {
        pan_gains(self.pan)
    }
}

/// [`AudioProps::pan_gains`] of any balance (a track's too).
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let pan = pan.clamp(-1.0, 1.0);
    let theta = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
    let gain = |g: f32| (std::f32::consts::SQRT_2 * g).clamp(0.0, 1.0);
    // The near side's formula is >= 1, so it is exactly 1 (no rounding just below unity);
    // the centre is exactly unity on both sides, so an unpanned clip mixes bit for bit as
    // before pan existed.
    if pan == 0.0 {
        (1.0, 1.0)
    } else if pan < 0.0 {
        (1.0, gain(theta.sin()))
    } else {
        (gain(theta.cos()), 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_in_range() {
        let duration = Time::from_seconds(1);
        assert_eq!(VisualProps::default().check(duration), Ok(()));
        assert_eq!(AudioProps::default().check(duration), Ok(()));
    }

    #[test]
    fn empty_keyframes_are_omitted_and_written_ones_load() {
        let json = serde_json::to_value(Animated::constant(0.25_f32)).unwrap();
        assert_eq!(json, serde_json::json!({ "value": 0.25 }));
        let loaded: Animated<Vec2> = serde_json::from_value(serde_json::json!({
            "value": { "x": 0.0, "y": 0.0 },
            "keyframes": [
                { "time": 0, "value": { "x": 0.1, "y": 0.0 }, "easing": "easeInOut" },
                { "time": 705600000, "value": { "x": 0.2, "y": 0.0 }, "easing": "hold" }
            ]
        }))
        .unwrap();
        assert_eq!(loaded.keyframes.len(), 2);
        assert_eq!(loaded.keyframes[0].easing, Easing::EaseInOut);
    }

    #[test]
    fn ranges_are_checked() {
        let d = Time::from_seconds(1);
        let with = |edit: fn(&mut VisualProps)| {
            let mut props = VisualProps::default();
            edit(&mut props);
            props.check(d)
        };
        assert_eq!(with(|p| p.opacity.value = 1.5), Err("opacity"));
        assert_eq!(with(|p| p.opacity.value = f32::NAN), Err("opacity"));
        assert_eq!(with(|p| p.scale.value.x = 0.0), Err("scale"));
        assert_eq!(with(|p| p.scale.value.x = 0.009), Err("scale"));
        assert_eq!(with(|p| p.scale.value.x = -0.01), Ok(()));
        assert_eq!(with(|p| p.scale.value.y = -101.0), Err("scale"));
        assert_eq!(with(|p| p.scale.value.y = -100.0), Ok(()));
        assert_eq!(with(|p| p.rotation.value = f32::INFINITY), Err("rotation"));
        assert_eq!(with(|p| p.rotation.value = 7200.0), Ok(()));
        assert_eq!(with(|p| p.position.value.x = f32::NAN), Err("position"));
        assert_eq!(
            with(|p| {
                p.crop.value.left = 0.5;
                p.crop.value.right = 0.5;
            }),
            Err("crop")
        );
        assert_eq!(with(|p| p.crop.value.top = -0.1), Err("crop"));
        assert_eq!(with(|p| p.crop.value.top = 0.9), Ok(()));

        let mut audio = AudioProps::default();
        audio.volume.value = 4.5;
        assert_eq!(audio.check(d), Err("volume"));
        let audio = AudioProps {
            fade_in: Time(d.flicks() / 2),
            fade_out: Time(d.flicks() / 2 + 1),
            ..AudioProps::default()
        };
        assert_eq!(audio.check(d), Err("fades"));
    }

    #[test]
    fn channel_modes_map_a_stereo_frame() {
        let (l, r) = (1.0, 0.5);
        assert_eq!(ChannelMode::Stereo.map(l, r), (1.0, 0.5));
        assert_eq!(ChannelMode::Left.map(l, r), (1.0, 1.0));
        assert_eq!(ChannelMode::Right.map(l, r), (0.5, 0.5));
        assert_eq!(ChannelMode::Mono.map(l, r), (0.75, 0.75));
        assert_eq!(ChannelMode::Swap.map(l, r), (0.5, 1.0));
        // Mono never exceeds the louder side: a full-scale centred source stays at unity.
        assert_eq!(ChannelMode::Mono.map(1.0, 1.0), (1.0, 1.0));
        assert_eq!(ChannelMode::default(), ChannelMode::Stereo);
        assert_eq!(
            serde_json::to_value(ChannelMode::Swap).unwrap(),
            serde_json::json!("swap")
        );
    }

    #[test]
    fn keyframes_must_be_sorted_unique_and_inside_the_clip() {
        let d = Time::from_seconds(1);
        let key = |t: i64| Keyframe {
            time: Time(t),
            value: 0.5_f32,
            easing: Easing::Linear,
        };
        let mut props = VisualProps::default();
        props.opacity.keyframes = vec![key(0), key(d.flicks())];
        assert_eq!(props.check(d), Ok(()));
        props.opacity.keyframes = vec![key(5), key(5)];
        assert_eq!(props.check(d), Err("opacity"));
        props.opacity.keyframes = vec![key(d.flicks() + 1)];
        assert_eq!(props.check(d), Err("opacity"));
        props.opacity.keyframes = vec![Keyframe {
            value: 2.0,
            ..key(0)
        }];
        assert_eq!(props.check(d), Err("opacity"));
    }
}
