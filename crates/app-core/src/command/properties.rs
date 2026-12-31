//! Setting clip properties from the inspector (design `timeline-editing.md` §4.10,
//! `clip-speed-audio.md` §3.4).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Command, CommandError, HistoryLabel};
use crate::animation::Interpolate;
use crate::audio_fx::{Compressor, Equalizer, FadeCurve, VoiceEffect};
use crate::frame_fx::FrameInterpolation;
use crate::model::{Clip, ClipId, Project};
use crate::props::{
    Animated, AudioProps, BlendMode, ChannelMode, CropInsets, FitMode, Flip, MAX_SCALE,
    MIN_CROP_VISIBLE, MIN_SCALE, Vec2, VisualProps,
};
use crate::time::Time;

/// One property and its new value. On an animated property (one with keyframes) and with an `at`
/// ([`SetClipProperty::at`]) the value is written as the keyframe at `at` (design `effects.md`
/// §4.4); otherwise it sets the static `Animated.value`.
///
/// Whole-value variants (`Position`, `Scale`, `Crop`, `Flip`, ...) give every clip the same value.
/// Field variants (`PositionX`, `ScaleX`, `CropLeft`, `FlipHorizontal`, `RotateBy`, ...) change one
/// field of each clip's own current value and keep its other fields, so one inspector field can be
/// edited on a selection whose clips differ (timeline-editing §4.10, note of 2026-11-29).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "property", content = "value", rename_all = "camelCase")]
pub enum PropertyValue {
    /// Offset of the clip's centre from the canvas centre, in canvas widths and heights.
    Position(Vec2),
    /// Only the x of the position; each clip keeps its y. Finite.
    PositionX(f32),
    /// Only the y of the position; each clip keeps its x. Finite.
    PositionY(f32),
    /// `MIN_SCALE <= |s| <= MAX_SCALE` (0.01..=100) on each axis; negative mirrors.
    Scale(Vec2),
    /// Only the x scale (sign included); each clip keeps its y. Same range as `Scale`.
    ScaleX(f32),
    /// Only the y scale (sign included); each clip keeps its x. Same range as `Scale`.
    ScaleY(f32),
    /// The x scale (in `Scale`'s range), with each clip's y following so that the clip keeps its
    /// own y/x ratio (the aspect lock). The derived y is clamped into the scale range, sign kept.
    ScaleXKeepRatio(f32),
    /// The y scale, with each clip's x following its own x/y ratio; as `ScaleXKeepRatio`.
    ScaleYKeepRatio(f32),
    /// Degrees, clockwise, finite.
    Rotation(f32),
    /// Degrees added to each clip's own rotation (Rotate 90°). Relative to the state before the
    /// edit, also in a gesture (every update re-applies to the gesture's base). The result is
    /// wrapped by whole turns into `-360..=360` when it leaves that range (450° becomes 90°).
    RotateBy(f32),
    /// 0..=1.
    Opacity(f32),
    /// Each inset >= 0, left + right < 1, top + bottom < 1.
    Crop(CropInsets),
    /// Only the left inset; each clip keeps the others. Finite and >= 0, clamped per clip so that
    /// at least `MIN_CROP_VISIBLE` of the source stays visible next to that clip's right inset.
    CropLeft(f32),
    /// Only the top inset; as `CropLeft`, against each clip's bottom inset.
    CropTop(f32),
    /// Only the right inset; as `CropLeft`, against each clip's left inset.
    CropRight(f32),
    /// Only the bottom inset; as `CropLeft`, against each clip's top inset.
    CropBottom(f32),
    Flip(Flip),
    /// Only the horizontal flip; each clip keeps its vertical one.
    FlipHorizontal(bool),
    /// Only the vertical flip; each clip keeps its horizontal one.
    FlipVertical(bool),
    Fit(FitMode),
    /// How the clip combines with the layers below (F2.63). Not animatable.
    Blend(BlendMode),
    /// What fills the time between two source frames (F3.35, F3.36). Like the two below shown
    /// only by clips of video files, and not animatable: `at` is ignored.
    FrameInterpolation(FrameInterpolation),
    /// Motion blur, 0..=1 (F3.37).
    MotionBlur(f32),
    /// Noise reduction of the picture, 0..=1 (F3.42).
    VideoDenoise(f32),
    /// Linear gain, 0..=4.
    Volume(f32),
    /// Fade-in length, >= 0; clamped per clip to its duration minus its fade-out.
    FadeIn(Time),
    /// Fade-out length, >= 0; clamped per clip to its duration minus its fade-in.
    FadeOut(Time),
    /// Keep the pitch at speeds other than 1x.
    PreservePitch(bool),
    /// Balance, -1 (left) ..= 1 (right), 0 = centre (F2.83). Values outside are rejected, not
    /// clamped. Not animatable: `at` is ignored.
    Pan(f32),
    /// Which channels of the clip's stereo PCM play (F2.83, design `audio-polish.md` §3). Not
    /// animatable: `at` is ignored.
    Channels(ChannelMode),
    /// The shape of the fade-in (F3.22).
    FadeInCurve(FadeCurve),
    /// The shape of the fade-out (F3.22).
    FadeOutCurve(FadeCurve),
    /// Noise reduction, 0..=1 (F3.14). Heard once the clip has a noise profile
    /// ([`super::ReduceNoise`]). Like the other effects below not animatable: `at` is ignored.
    Denoise(f32),
    /// Semitones, -12..=12 (F3.17).
    Pitch(f32),
    /// Voice enhancement, 0..=1 (F3.15).
    Enhance(f32),
    /// All bands of the clip's equaliser (F3.18).
    Equalizer(Equalizer),
    /// The clip's compressor, `None` = off (F3.19).
    Compressor(Option<Compressor>),
    /// The clip's voice effect, `None` = off (F3.17).
    VoiceEffect(Option<VoiceEffect>),
}

/// Names a property, e.g. for resetting it (task 0350). Exported to TypeScript as
/// `ClipPropertyKey`: `PropertyKey` is a built-in TypeScript type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
// The container name does not change the JSON of a unit-variant enum.
#[serde(rename = "ClipPropertyKey", rename_all = "camelCase")]
pub enum PropertyKey {
    Position,
    Scale,
    Rotation,
    Opacity,
    Crop,
    Flip,
    Fit,
    Blend,
    FrameInterpolation,
    MotionBlur,
    VideoDenoise,
    Volume,
    FadeIn,
    FadeOut,
    PreservePitch,
    Pan,
    Channels,
    FadeInCurve,
    FadeOutCurve,
    Denoise,
    Pitch,
    Enhance,
    Equalizer,
    Compressor,
    VoiceEffect,
}

impl PropertyValue {
    pub fn key(&self) -> PropertyKey {
        match self {
            PropertyValue::Position(_)
            | PropertyValue::PositionX(_)
            | PropertyValue::PositionY(_) => PropertyKey::Position,
            PropertyValue::Scale(_)
            | PropertyValue::ScaleX(_)
            | PropertyValue::ScaleY(_)
            | PropertyValue::ScaleXKeepRatio(_)
            | PropertyValue::ScaleYKeepRatio(_) => PropertyKey::Scale,
            PropertyValue::Rotation(_) | PropertyValue::RotateBy(_) => PropertyKey::Rotation,
            PropertyValue::Opacity(_) => PropertyKey::Opacity,
            PropertyValue::Crop(_)
            | PropertyValue::CropLeft(_)
            | PropertyValue::CropTop(_)
            | PropertyValue::CropRight(_)
            | PropertyValue::CropBottom(_) => PropertyKey::Crop,
            PropertyValue::Flip(_)
            | PropertyValue::FlipHorizontal(_)
            | PropertyValue::FlipVertical(_) => PropertyKey::Flip,
            PropertyValue::Fit(_) => PropertyKey::Fit,
            PropertyValue::Blend(_) => PropertyKey::Blend,
            PropertyValue::FrameInterpolation(_) => PropertyKey::FrameInterpolation,
            PropertyValue::MotionBlur(_) => PropertyKey::MotionBlur,
            PropertyValue::VideoDenoise(_) => PropertyKey::VideoDenoise,
            PropertyValue::Volume(_) => PropertyKey::Volume,
            PropertyValue::FadeIn(_) => PropertyKey::FadeIn,
            PropertyValue::FadeOut(_) => PropertyKey::FadeOut,
            PropertyValue::PreservePitch(_) => PropertyKey::PreservePitch,
            PropertyValue::Pan(_) => PropertyKey::Pan,
            PropertyValue::Channels(_) => PropertyKey::Channels,
            PropertyValue::FadeInCurve(_) => PropertyKey::FadeInCurve,
            PropertyValue::FadeOutCurve(_) => PropertyKey::FadeOutCurve,
            PropertyValue::Denoise(_) => PropertyKey::Denoise,
            PropertyValue::Pitch(_) => PropertyKey::Pitch,
            PropertyValue::Enhance(_) => PropertyKey::Enhance,
            PropertyValue::Equalizer(_) => PropertyKey::Equalizer,
            PropertyValue::Compressor(_) => PropertyKey::Compressor,
            PropertyValue::VoiceEffect(_) => PropertyKey::VoiceEffect,
        }
    }

    /// Whether the value itself is acceptable before it meets a clip: fades and crop insets must
    /// not be negative (they are clamped from above only), crop insets must be finite.
    fn is_valid_input(self) -> bool {
        match self {
            PropertyValue::FadeIn(f) | PropertyValue::FadeOut(f) => f >= Time::ZERO,
            PropertyValue::CropLeft(i)
            | PropertyValue::CropTop(i)
            | PropertyValue::CropRight(i)
            | PropertyValue::CropBottom(i) => i.is_finite() && i >= 0.0,
            _ => true,
        }
    }

    /// `visual` with this value set (field variants on top of its current value), ignoring
    /// keyframes; `None` if it is not a visual property.
    fn set_visual_value(self, visual: &VisualProps) -> Option<VisualProps> {
        let mut v = visual.clone();
        let scale = &mut v.scale.value;
        let crop = &mut v.crop.value;
        match self {
            PropertyValue::Position(p) => v.position.value = p,
            PropertyValue::PositionX(x) => v.position.value.x = x,
            PropertyValue::PositionY(y) => v.position.value.y = y,
            PropertyValue::Scale(s) => *scale = s,
            PropertyValue::ScaleX(x) => scale.x = x,
            PropertyValue::ScaleY(y) => scale.y = y,
            PropertyValue::ScaleXKeepRatio(x) => {
                *scale = Vec2 {
                    x,
                    y: clamp_scale(x * (scale.y / scale.x)),
                }
            }
            PropertyValue::ScaleYKeepRatio(y) => {
                *scale = Vec2 {
                    x: clamp_scale(y * (scale.x / scale.y)),
                    y,
                }
            }
            PropertyValue::Rotation(r) => v.rotation.value = r,
            PropertyValue::RotateBy(d) => v.rotation.value = wrap_turns(v.rotation.value + d),
            PropertyValue::Opacity(o) => v.opacity.value = o,
            PropertyValue::Crop(c) => *crop = c,
            PropertyValue::CropLeft(i) => crop.left = crop_inset(i, crop.right),
            PropertyValue::CropTop(i) => crop.top = crop_inset(i, crop.bottom),
            PropertyValue::CropRight(i) => crop.right = crop_inset(i, crop.left),
            PropertyValue::CropBottom(i) => crop.bottom = crop_inset(i, crop.top),
            PropertyValue::Flip(f) => v.flip = f,
            PropertyValue::FlipHorizontal(h) => v.flip.horizontal = h,
            PropertyValue::FlipVertical(f) => v.flip.vertical = f,
            PropertyValue::Fit(f) => v.fit = f,
            PropertyValue::Blend(b) => v.blend = b,
            PropertyValue::FrameInterpolation(i) => v.frame_fx.interpolation = i,
            PropertyValue::MotionBlur(b) => v.frame_fx.motion_blur = b,
            PropertyValue::VideoDenoise(d) => v.frame_fx.denoise = d,
            PropertyValue::Volume(_)
            | PropertyValue::FadeIn(_)
            | PropertyValue::FadeOut(_)
            | PropertyValue::PreservePitch(_)
            | PropertyValue::Pan(_)
            | PropertyValue::Channels(_)
            | PropertyValue::FadeInCurve(_)
            | PropertyValue::FadeOutCurve(_)
            | PropertyValue::Denoise(_)
            | PropertyValue::Pitch(_)
            | PropertyValue::Enhance(_)
            | PropertyValue::Equalizer(_)
            | PropertyValue::Compressor(_)
            | PropertyValue::VoiceEffect(_) => return None,
        }
        Some(v)
    }

    /// `audio` of a clip of `duration` with this value set (fades clamped to the room the other
    /// fade leaves), ignoring keyframes; `None` if it is not an audio property.
    fn set_audio_value(self, audio: &AudioProps, duration: Time) -> Option<AudioProps> {
        let mut a = audio.clone();
        match self {
            PropertyValue::Volume(v) => a.volume.value = v,
            PropertyValue::FadeIn(f) => a.fade_in = f.min(duration - a.fade_out),
            PropertyValue::FadeOut(f) => a.fade_out = f.min(duration - a.fade_in),
            PropertyValue::PreservePitch(p) => a.preserve_pitch = p,
            PropertyValue::Pan(p) => a.pan = p,
            PropertyValue::Channels(c) => a.channels = c,
            PropertyValue::FadeInCurve(v) => a.fade_in_curve = v,
            PropertyValue::FadeOutCurve(v) => a.fade_out_curve = v,
            PropertyValue::Denoise(v) => a.fx.denoise = v,
            PropertyValue::Pitch(v) => a.fx.pitch = v,
            PropertyValue::Enhance(v) => a.fx.enhance = v,
            PropertyValue::Equalizer(v) => a.fx.equalizer = v,
            PropertyValue::Compressor(v) => a.fx.compressor = v,
            PropertyValue::VoiceEffect(v) => a.fx.voice = v,
            _ => return None,
        }
        Some(a)
    }

    /// `visual` with this value set at `local`: field variants change one field of the value
    /// evaluated there; an animated property gets the keyframe at `local` ([`Animated::set_at`]).
    fn set_visual(
        self,
        visual: &VisualProps,
        local: Local,
    ) -> Option<Result<VisualProps, CommandError>> {
        let evaluated = VisualProps {
            position: local.evaluated(&visual.position),
            scale: local.evaluated(&visual.scale),
            rotation: local.evaluated(&visual.rotation),
            opacity: local.evaluated(&visual.opacity),
            crop: local.evaluated(&visual.crop),
            flip: visual.flip,
            fit: visual.fit,
            blend: visual.blend,
            stabilize: visual.stabilize,
            frame_fx: visual.frame_fx,
            removals: visual.removals.clone(),
            cutout: visual.cutout.clone(),
            upscale: visual.upscale,
        };
        let changed = self.set_visual_value(&evaluated)?;
        let mut v = visual.clone();
        v.flip = changed.flip;
        v.fit = changed.fit;
        v.blend = changed.blend;
        v.frame_fx = changed.frame_fx;
        let written = local
            .write(&mut v.position, &evaluated.position, changed.position)
            .and_then(|()| local.write(&mut v.scale, &evaluated.scale, changed.scale))
            .and_then(|()| local.write(&mut v.rotation, &evaluated.rotation, changed.rotation))
            .and_then(|()| local.write(&mut v.opacity, &evaluated.opacity, changed.opacity))
            .and_then(|()| local.write(&mut v.crop, &evaluated.crop, changed.crop));
        Some(written.map(|()| v))
    }

    /// `audio` with this value set at `local`, as [`PropertyValue::set_visual`].
    fn set_audio(
        self,
        audio: &AudioProps,
        duration: Time,
        local: Local,
    ) -> Option<Result<AudioProps, CommandError>> {
        let evaluated = AudioProps {
            volume: local.evaluated(&audio.volume),
            ..audio.clone()
        };
        let changed = self.set_audio_value(&evaluated, duration)?;
        let mut a = AudioProps {
            volume: audio.volume.clone(),
            ..changed.clone()
        };
        let written = local.write(&mut a.volume, &evaluated.volume, changed.volume);
        Some(written.map(|()| a))
    }
}

/// Where a [`SetClipProperty`] writes on one clip.
#[derive(Debug, Clone, Copy)]
enum Local {
    /// No `at`: the static value.
    Static,
    /// The clip-local keyframe time of `at`.
    At(Time),
    /// `at` lies outside the clip: static properties are set, animated ones fail.
    Outside,
}

impl Local {
    /// `animated` reduced to its value at this time (no keyframes), for computing field edits.
    fn evaluated<T: Interpolate>(self, animated: &Animated<T>) -> Animated<T> {
        match self {
            Local::At(local) => Animated::constant(animated.at(local)),
            Local::Static | Local::Outside => Animated::constant(animated.value.clone()),
        }
    }

    /// Writes `changed`'s value into `animated` if it differs from `evaluated`'s: the static value,
    /// or the keyframe at this time when `animated` has keyframes.
    fn write<T: Interpolate>(
        self,
        animated: &mut Animated<T>,
        evaluated: &Animated<T>,
        changed: Animated<T>,
    ) -> Result<(), CommandError> {
        if changed.value == evaluated.value {
            return Ok(());
        }
        match self {
            Local::At(local) => animated.set_at(local, changed.value),
            Local::Outside if animated.is_animated() => {
                return Err(CommandError::KeyframeOutOfRange);
            }
            Local::Static | Local::Outside => animated.value = changed.value,
        }
        Ok(())
    }
}

/// The clip-local keyframe time for timeline time `at` (design §4.3): `at` quantised down to its
/// project frame (but not before the clip start), minus `clip.start`. `None` when `at` is outside
/// `clip.start..=clip.end()`.
pub fn keyframe_time(clip: &Clip, at: Time, rate: crate::time::FrameRate) -> Option<Time> {
    if at < clip.start || at > clip.end() {
        return None;
    }
    let snapped = Time::from_frames(at.to_frames(rate), rate).max(clip.start);
    Some(snapped - clip.start)
}

/// A scale factor with its magnitude clamped into `MIN_SCALE..=MAX_SCALE`, sign kept; NaN stays
/// NaN (and fails the range check).
fn clamp_scale(s: f32) -> f32 {
    s.abs().clamp(MIN_SCALE, MAX_SCALE).copysign(s)
}

/// `degrees` wrapped by whole turns into `-360..=360` when it is outside: 450 becomes 90, 720 a
/// full turn (360), -450 becomes -90. Like the inspector's Rotate 90°, which never shows more
/// than one turn.
fn wrap_turns(degrees: f32) -> f32 {
    if degrees.abs() <= 360.0 {
        return degrees;
    }
    let rest = degrees % 360.0;
    if rest == 0.0 {
        360.0_f32.copysign(degrees)
    } else {
        rest
    }
}

/// `inset` (finite, >= 0) clamped so that at least `MIN_CROP_VISIBLE` of the source stays visible
/// next to the `opposite` inset.
fn crop_inset(inset: f32, opposite: f32) -> f32 {
    inset.min((1.0 - opposite - MIN_CROP_VISIBLE).max(0.0))
}

/// Sets one property on every listed clip that has it (`setClipProperty`, an ADR-0006 gesture
/// for sliders; design `timeline-editing.md` §4.10).
///
/// Visual properties apply to clips with `visual` (video and text tracks), audio properties to
/// clips with `audio`; the others are skipped. No link expansion: props are per clip. Field
/// variants ([`PropertyValue::PositionX`], ...) change one field of each clip's own value, and
/// the result is range-checked per clip. Fades are clamped per clip to `0..=duration - the other
/// fade`, the crop edge variants per clip to leave `MIN_CROP_VISIBLE` next to the opposite inset,
/// so a drag stops at the limit. In a gesture every update applies to the gesture's base, so
/// [`PropertyValue::RotateBy`] stays relative to the rotation before the drag.
///
/// With [`SetClipProperty::at`] (the playhead, a timeline time) an animated property (one with
/// keyframes) gets the keyframe at [`keyframe_time`] written or created, field variants editing
/// the value evaluated there (design `effects.md` §4.4). Static properties and the non-animatable
/// ones (`flip`, `fit`, fades, `preservePitch`, `pan`, `channels`) ignore `at`. Without `at` the static value is set,
/// which an animated property does not show.
///
/// Fails, changing nothing, with [`CommandError::NothingToEdit`] (no clips),
/// [`CommandError::ClipNotFound`], [`CommandError::PropertyNotApplicable`] (no listed clip has the
/// property), [`CommandError::TrackLocked`] (a clip that has it is on a locked track) and
/// [`CommandError::InvalidValue`] (a non-finite or out-of-range value on any clip, a negative
/// fade or crop inset; the whole edit fails then) and [`CommandError::KeyframeOutOfRange`] (`at`
/// outside a clip whose property is animated). A value every clip already has changes nothing
/// ([`SetClipProperty::changes`]).
#[derive(Debug)]
pub struct SetClipProperty {
    clips: Vec<ClipId>,
    value: PropertyValue,
    at: Option<Time>,
    /// The props before `apply` of every changed clip.
    previous: Vec<Props>,
}

/// A clip's props, by clip id.
#[derive(Debug)]
pub(super) struct Props {
    pub(super) clip: ClipId,
    pub(super) visual: Option<VisualProps>,
    pub(super) audio: Option<AudioProps>,
    /// Effect instances: keyframes of effect parameters (task 0540) live here.
    pub(super) effects: Vec<crate::effects::EffectInstance>,
}

impl SetClipProperty {
    pub fn new(clips: Vec<ClipId>, value: PropertyValue) -> Self {
        Self {
            clips,
            value,
            at: None,
            previous: Vec::new(),
        }
    }

    /// Writes animated properties as keyframes at the timeline time `at` (the playhead).
    pub fn at(mut self, at: Option<Time>) -> Self {
        self.at = at;
        self
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(!self.updates(project)?.is_empty())
    }

    /// The new props of every clip whose props change.
    fn updates(&self, project: &Project) -> Result<Vec<Props>, CommandError> {
        if !self.value.is_valid_input() {
            return Err(CommandError::InvalidValue);
        }
        let rate = project.settings.frame_rate;
        updates(project, &self.clips, |clip| self.updated(clip, rate))
    }

    /// `clip`'s props with the value set and range-checked; `None` if it lacks the property.
    fn updated(
        &self,
        clip: &Clip,
        rate: crate::time::FrameRate,
    ) -> Result<Option<Props>, CommandError> {
        let local = match self.at {
            None => Local::Static,
            Some(at) => keyframe_time(clip, at, rate).map_or(Local::Outside, Local::At),
        };
        let mut props = Props {
            clip: clip.id,
            visual: clip.visual.clone(),
            audio: clip.audio.clone(),
            effects: clip.effects.clone(),
        };
        if let Some(visual) = clip
            .visual
            .as_ref()
            .and_then(|v| self.value.set_visual(v, local))
        {
            let visual = visual?;
            visual
                .check(clip.duration)
                .map_err(|_| CommandError::InvalidValue)?;
            props.visual = Some(visual);
        } else if let Some(audio) = clip
            .audio
            .as_ref()
            .and_then(|a| self.value.set_audio(a, clip.duration, local))
        {
            let audio = audio?;
            audio
                .check(clip.duration)
                .map_err(|_| CommandError::InvalidValue)?;
            props.audio = Some(audio);
        } else {
            return Ok(None);
        }
        Ok(Some(props))
    }
}

impl Command for SetClipProperty {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetClipProperty
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let updates = self.updates(project)?;
        self.previous = swap_props(project, updates);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        swap_props(project, std::mem::take(&mut self.previous));
    }
}

/// Puts properties back to their defaults on every listed clip that has them
/// (`resetClipProperties`, F1.84; design `timeline-editing.md` §4.11).
///
/// `None` resets every property: all visual ones (position, scale, rotation, opacity, crop, flip,
/// fit) and all audio ones (volume, fades, preserve pitch, pan, channels, effects), to [`VisualProps::default`] and
/// [`AudioProps::default`]. `Some(keys)` resets only those. An animated property is reset as a
/// whole: its value goes back to the default and its keyframes are dropped. Visual keys apply to
/// clips with `visual`, audio keys to clips with `audio`; no link expansion.
///
/// Fails, changing nothing, with [`CommandError::NothingToEdit`] (no clips, or an empty key
/// list), [`CommandError::ClipNotFound`], [`CommandError::PropertyNotApplicable`] (no listed clip
/// has any of the keys) and [`CommandError::TrackLocked`] (a clip that has one is on a locked
/// track). Clips already at the defaults change nothing ([`ResetClipProperties::changes`]).
#[derive(Debug)]
pub struct ResetClipProperties {
    clips: Vec<ClipId>,
    /// `None`: every property.
    properties: Option<Vec<PropertyKey>>,
    previous: Vec<Props>,
}

/// Every property key, for "reset all".
const ALL_KEYS: [PropertyKey; 25] = [
    PropertyKey::Position,
    PropertyKey::Scale,
    PropertyKey::Rotation,
    PropertyKey::Opacity,
    PropertyKey::Crop,
    PropertyKey::Flip,
    PropertyKey::Fit,
    PropertyKey::Blend,
    PropertyKey::FrameInterpolation,
    PropertyKey::MotionBlur,
    PropertyKey::VideoDenoise,
    PropertyKey::Volume,
    PropertyKey::FadeIn,
    PropertyKey::FadeOut,
    PropertyKey::PreservePitch,
    PropertyKey::Pan,
    PropertyKey::Channels,
    PropertyKey::FadeInCurve,
    PropertyKey::FadeOutCurve,
    PropertyKey::Denoise,
    PropertyKey::Pitch,
    PropertyKey::Enhance,
    PropertyKey::Equalizer,
    PropertyKey::Compressor,
    PropertyKey::VoiceEffect,
];

impl ResetClipProperties {
    pub fn new(clips: Vec<ClipId>, properties: Option<Vec<PropertyKey>>) -> Self {
        Self {
            clips,
            properties,
            previous: Vec::new(),
        }
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(!self.updates(project)?.is_empty())
    }

    fn keys(&self) -> &[PropertyKey] {
        self.properties.as_deref().unwrap_or(&ALL_KEYS)
    }

    fn updates(&self, project: &Project) -> Result<Vec<Props>, CommandError> {
        if self.keys().is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        updates(project, &self.clips, |clip| Ok(self.reset(clip)))
    }

    /// `clip`'s props with the keys reset; `None` if it has none of them.
    fn reset(&self, clip: &Clip) -> Option<Props> {
        let mut props = Props {
            clip: clip.id,
            visual: clip.visual.clone(),
            audio: clip.audio.clone(),
            effects: clip.effects.clone(),
        };
        let mut applicable = false;
        for &key in self.keys() {
            if let Some(visual) = props.visual.as_mut() {
                applicable |= reset_visual(visual, key);
            }
            if let Some(audio) = props.audio.as_mut() {
                applicable |= reset_audio(audio, key);
            }
        }
        applicable.then_some(props)
    }
}

impl Command for ResetClipProperties {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::ResetClipProperties
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let updates = self.updates(project)?;
        self.previous = swap_props(project, updates);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        swap_props(project, std::mem::take(&mut self.previous));
    }
}

/// Resets `key` of `visual` to its default; `false` if it is not a visual property.
fn reset_visual(visual: &mut VisualProps, key: PropertyKey) -> bool {
    let default = VisualProps::default();
    match key {
        PropertyKey::Position => visual.position = default.position,
        PropertyKey::Scale => visual.scale = default.scale,
        PropertyKey::Rotation => visual.rotation = default.rotation,
        PropertyKey::Opacity => visual.opacity = default.opacity,
        PropertyKey::Crop => visual.crop = default.crop,
        PropertyKey::Flip => visual.flip = default.flip,
        PropertyKey::Fit => visual.fit = default.fit,
        PropertyKey::Blend => visual.blend = default.blend,
        PropertyKey::FrameInterpolation => {
            visual.frame_fx.interpolation = default.frame_fx.interpolation;
        }
        PropertyKey::MotionBlur => visual.frame_fx.motion_blur = default.frame_fx.motion_blur,
        PropertyKey::VideoDenoise => visual.frame_fx.denoise = default.frame_fx.denoise,
        PropertyKey::Volume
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
        | PropertyKey::VoiceEffect => return false,
    }
    true
}

/// Resets `key` of `audio` to its default; `false` if it is not an audio property.
fn reset_audio(audio: &mut AudioProps, key: PropertyKey) -> bool {
    let default = AudioProps::default();
    match key {
        PropertyKey::Volume => audio.volume = default.volume,
        PropertyKey::FadeIn => audio.fade_in = default.fade_in,
        PropertyKey::FadeOut => audio.fade_out = default.fade_out,
        PropertyKey::PreservePitch => audio.preserve_pitch = default.preserve_pitch,
        PropertyKey::Pan => audio.pan = default.pan,
        PropertyKey::Channels => audio.channels = default.channels,
        PropertyKey::FadeInCurve => audio.fade_in_curve = default.fade_in_curve,
        PropertyKey::FadeOutCurve => audio.fade_out_curve = default.fade_out_curve,
        PropertyKey::Denoise => {
            audio.fx.denoise = default.fx.denoise;
            audio.fx.noise_profile = default.fx.noise_profile;
        }
        PropertyKey::Pitch => audio.fx.pitch = default.fx.pitch,
        PropertyKey::Enhance => audio.fx.enhance = default.fx.enhance,
        PropertyKey::Equalizer => audio.fx.equalizer = default.fx.equalizer,
        PropertyKey::Compressor => audio.fx.compressor = default.fx.compressor,
        PropertyKey::VoiceEffect => audio.fx.voice = default.fx.voice,
        PropertyKey::Position
        | PropertyKey::Scale
        | PropertyKey::Rotation
        | PropertyKey::Opacity
        | PropertyKey::Crop
        | PropertyKey::Flip
        | PropertyKey::Fit
        | PropertyKey::Blend
        | PropertyKey::FrameInterpolation
        | PropertyKey::MotionBlur
        | PropertyKey::VideoDenoise => return false,
    }
    true
}

/// The new props of every listed clip (each id once) whose props change, from `updated`
/// (`None`: the clip lacks the property). Fails with `NothingToEdit` for no clips,
/// `ClipNotFound`, `TrackLocked` for a clip that has the property on a locked track, and
/// `PropertyNotApplicable` when no clip has it.
pub(super) fn updates(
    project: &Project,
    clips: &[ClipId],
    updated: impl Fn(&Clip) -> Result<Option<Props>, CommandError>,
) -> Result<Vec<Props>, CommandError> {
    if clips.is_empty() {
        return Err(CommandError::NothingToEdit);
    }
    let mut seen = HashSet::new();
    let mut applicable = false;
    let mut updates = Vec::new();
    for &id in clips {
        if !seen.insert(id) {
            continue;
        }
        let (track, clip) = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
        let Some(update) = updated(clip)? else {
            continue;
        };
        applicable = true;
        let track = &project.tracks[track];
        if track.locked {
            return Err(CommandError::TrackLocked(track.id));
        }
        if update.visual != clip.visual
            || update.audio != clip.audio
            || update.effects != clip.effects
        {
            updates.push(update);
        }
    }
    if !applicable {
        return Err(CommandError::PropertyNotApplicable);
    }
    Ok(updates)
}

/// Swaps `props` into their clips; returns the props they replaced (for `revert`, which swaps
/// them back).
pub(super) fn swap_props(project: &mut Project, props: Vec<Props>) -> Vec<Props> {
    props
        .into_iter()
        .map(|update| {
            let clip = project
                .tracks
                .iter_mut()
                .flat_map(|t| t.clips.iter_mut())
                .find(|c| c.id == update.clip)
                .expect("listed clip exists");
            Props {
                clip: update.clip,
                visual: std::mem::replace(&mut clip.visual, update.visual),
                audio: std::mem::replace(&mut clip.audio, update.audio),
                effects: std::mem::replace(&mut clip.effects, update.effects),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
