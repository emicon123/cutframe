//! Setting clip properties from the inspector (design `timeline-editing.md` §4.10,
//! `clip-speed-audio.md` §3.4).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Command, CommandError, HistoryLabel};
use crate::model::{Clip, ClipId, Project};
use crate::props::{AudioProps, CropInsets, FitMode, Flip, Vec2, VisualProps};
use crate::time::Time;

/// One property and its new value. Animatable properties set `Animated.value`; tier 1 writes no
/// keyframes (task 0520 defines "set at playhead" when keyframes exist).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "property", content = "value", rename_all = "camelCase")]
pub enum PropertyValue {
    /// Offset of the clip's centre from the canvas centre, in canvas widths and heights.
    Position(Vec2),
    /// `MIN_SCALE <= |s| <= MAX_SCALE` (0.01..=100) on each axis; negative mirrors.
    Scale(Vec2),
    /// Degrees, clockwise, finite.
    Rotation(f32),
    /// 0..=1.
    Opacity(f32),
    /// Each inset >= 0, left + right < 1, top + bottom < 1.
    Crop(CropInsets),
    Flip(Flip),
    Fit(FitMode),
    /// Linear gain, 0..=4.
    Volume(f32),
    /// Fade-in length, >= 0; clamped per clip to its duration minus its fade-out.
    FadeIn(Time),
    /// Fade-out length, >= 0; clamped per clip to its duration minus its fade-in.
    FadeOut(Time),
    /// Keep the pitch at speeds other than 1x.
    PreservePitch(bool),
}

/// Names a property, e.g. for resetting it (task 0350). Exported to TypeScript as
/// `ClipPropertyKey`: `PropertyKey` is a built-in TypeScript type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
    Volume,
    FadeIn,
    FadeOut,
    PreservePitch,
}

impl PropertyValue {
    pub fn key(&self) -> PropertyKey {
        match self {
            PropertyValue::Position(_) => PropertyKey::Position,
            PropertyValue::Scale(_) => PropertyKey::Scale,
            PropertyValue::Rotation(_) => PropertyKey::Rotation,
            PropertyValue::Opacity(_) => PropertyKey::Opacity,
            PropertyValue::Crop(_) => PropertyKey::Crop,
            PropertyValue::Flip(_) => PropertyKey::Flip,
            PropertyValue::Fit(_) => PropertyKey::Fit,
            PropertyValue::Volume(_) => PropertyKey::Volume,
            PropertyValue::FadeIn(_) => PropertyKey::FadeIn,
            PropertyValue::FadeOut(_) => PropertyKey::FadeOut,
            PropertyValue::PreservePitch(_) => PropertyKey::PreservePitch,
        }
    }

    /// `visual` with this value set; `None` if it is not a visual property.
    fn set_visual(self, visual: &VisualProps) -> Option<VisualProps> {
        let mut v = visual.clone();
        match self {
            PropertyValue::Position(p) => v.position.value = p,
            PropertyValue::Scale(s) => v.scale.value = s,
            PropertyValue::Rotation(r) => v.rotation.value = r,
            PropertyValue::Opacity(o) => v.opacity.value = o,
            PropertyValue::Crop(c) => v.crop.value = c,
            PropertyValue::Flip(f) => v.flip = f,
            PropertyValue::Fit(f) => v.fit = f,
            _ => return None,
        }
        Some(v)
    }

    /// `audio` of a clip of `duration` with this value set (fades clamped to the room the other
    /// fade leaves); `None` if it is not an audio property.
    fn set_audio(self, audio: &AudioProps, duration: Time) -> Option<AudioProps> {
        let mut a = audio.clone();
        match self {
            PropertyValue::Volume(v) => a.volume.value = v,
            PropertyValue::FadeIn(f) => a.fade_in = f.min(duration - a.fade_out),
            PropertyValue::FadeOut(f) => a.fade_out = f.min(duration - a.fade_in),
            PropertyValue::PreservePitch(p) => a.preserve_pitch = p,
            _ => return None,
        }
        Some(a)
    }
}

/// Sets one property on every listed clip that has it (`setClipProperty`, an ADR-0006 gesture
/// for sliders; design `timeline-editing.md` §4.10).
///
/// Visual properties apply to clips with `visual` (video and text tracks), audio properties to
/// clips with `audio`; the others are skipped. No link expansion: props are per clip. Fades are
/// clamped per clip to `0..=duration - the other fade`, so a drag stops at the limit.
///
/// Fails, changing nothing, with [`CommandError::NothingToEdit`] (no clips),
/// [`CommandError::ClipNotFound`], [`CommandError::PropertyNotApplicable`] (no listed clip has the
/// property), [`CommandError::TrackLocked`] (a clip that has it is on a locked track) and
/// [`CommandError::InvalidValue`] (a non-finite or out-of-range value, a negative fade). A value
/// every clip already has changes nothing ([`SetClipProperty::changes`]).
#[derive(Debug)]
pub struct SetClipProperty {
    clips: Vec<ClipId>,
    value: PropertyValue,
    /// The props before `apply` of every changed clip.
    previous: Vec<Props>,
}

/// A clip's props, by clip id.
#[derive(Debug)]
struct Props {
    clip: ClipId,
    visual: Option<VisualProps>,
    audio: Option<AudioProps>,
}

impl SetClipProperty {
    pub fn new(clips: Vec<ClipId>, value: PropertyValue) -> Self {
        Self {
            clips,
            value,
            previous: Vec::new(),
        }
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(!self.updates(project)?.is_empty())
    }

    /// The new props of every clip whose props change.
    fn updates(&self, project: &Project) -> Result<Vec<Props>, CommandError> {
        if matches!(self.value, PropertyValue::FadeIn(f) | PropertyValue::FadeOut(f) if f < Time::ZERO)
        {
            return Err(CommandError::InvalidValue);
        }
        updates(project, &self.clips, |clip| self.updated(clip))
    }

    /// `clip`'s props with the value set and range-checked; `None` if it lacks the property.
    fn updated(&self, clip: &Clip) -> Result<Option<Props>, CommandError> {
        let mut props = Props {
            clip: clip.id,
            visual: clip.visual.clone(),
            audio: clip.audio.clone(),
        };
        if let Some(visual) = clip.visual.as_ref().and_then(|v| self.value.set_visual(v)) {
            visual
                .check(clip.duration)
                .map_err(|_| CommandError::InvalidValue)?;
            props.visual = Some(visual);
        } else if let Some(audio) = clip
            .audio
            .as_ref()
            .and_then(|a| self.value.set_audio(a, clip.duration))
        {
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
/// fit) and all audio ones (volume, fades, preserve pitch), to [`VisualProps::default`] and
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
const ALL_KEYS: [PropertyKey; 11] = [
    PropertyKey::Position,
    PropertyKey::Scale,
    PropertyKey::Rotation,
    PropertyKey::Opacity,
    PropertyKey::Crop,
    PropertyKey::Flip,
    PropertyKey::Fit,
    PropertyKey::Volume,
    PropertyKey::FadeIn,
    PropertyKey::FadeOut,
    PropertyKey::PreservePitch,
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
        PropertyKey::Volume
        | PropertyKey::FadeIn
        | PropertyKey::FadeOut
        | PropertyKey::PreservePitch => return false,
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
        PropertyKey::Position
        | PropertyKey::Scale
        | PropertyKey::Rotation
        | PropertyKey::Opacity
        | PropertyKey::Crop
        | PropertyKey::Flip
        | PropertyKey::Fit => return false,
    }
    true
}

/// The new props of every listed clip (each id once) whose props change, from `updated`
/// (`None`: the clip lacks the property). Fails with `NothingToEdit` for no clips,
/// `ClipNotFound`, `TrackLocked` for a clip that has the property on a locked track, and
/// `PropertyNotApplicable` when no clip has it.
fn updates(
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
        if update.visual != clip.visual || update.audio != clip.audio {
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
fn swap_props(project: &mut Project, props: Vec<Props>) -> Vec<Props> {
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
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
