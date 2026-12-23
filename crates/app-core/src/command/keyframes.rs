//! Keyframe commands (F2.53-F2.60; design `effects.md` §2, §4.4, task 0520).
//!
//! They name what is animated with an [`AnimTarget`] and work on any animated property through
//! [`Clip::animated_mut`], so adding an animated property (effect parameters in 0540, masks in
//! 0560) adds an `AnimTarget` variant and nothing else here. Every command is one history entry;
//! [`MoveKeyframes`] and [`SetVolumeKeyframe`] are also ADR-0006 gestures (absolute values from
//! the gesture's base).

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::properties::{Props, swap_props};
use super::{Command, CommandError, HistoryLabel, PropertyKey, keyframe_time};
use crate::animation::{AnimatedMut, with_animated};
use crate::effects::{EffectInstanceId, ParamValue};
use crate::model::{Clip, ClipFields, ClipId, Project};
use crate::props::{Animated, Easing, MAX_VOLUME};
use crate::time::Time;

/// What is animated on a clip.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AnimTarget {
    /// A clip property: `position`, `scale`, `rotation`, `opacity`, `crop` or `volume`; the other
    /// keys fail with [`CommandError::PropertyNotApplicable`].
    Clip { property: PropertyKey },
    /// A parameter of the effect instance `effect` on the clip; `param: "mix"` is the instance's
    /// intensity (task 0540 §H). A parameter that is not animatable is the handler's check (it
    /// knows the manifest); here a missing instance or parameter is `PropertyNotApplicable`.
    #[serde(rename_all = "camelCase")]
    Effect {
        effect: EffectInstanceId,
        param: String,
    },
}

/// The `param` name of an instance's intensity in [`AnimTarget::Effect`].
pub const MIX_PARAM: &str = "mix";

impl Clip {
    /// The animated value `target` names; `None` when the clip lacks it.
    pub fn animated_target_mut(&mut self, target: &AnimTarget) -> Option<AnimatedMut<'_>> {
        match target {
            AnimTarget::Clip { property } => self.animated_mut(*property),
            AnimTarget::Effect { effect, param } => {
                let instance = self.effects.iter_mut().find(|e| e.id == *effect)?;
                if param == MIX_PARAM {
                    Some(AnimatedMut::Scalar(&mut instance.mix))
                } else {
                    instance.params.get_mut(param).map(AnimatedMut::Param)
                }
            }
        }
    }
}

/// One animated property of one clip.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AnimRef {
    pub clip: ClipId,
    pub target: AnimTarget,
}

/// One keyframe: of `target` on `clip`, at the clip-local `time`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct KeyframeRef {
    pub clip: ClipId,
    pub target: AnimTarget,
    /// Offset from the clip start, as in the keyframe list.
    pub time: Time,
}

/// Working copies of the clips a keyframe edit changes.
struct Edit<'a> {
    project: &'a Project,
    clips: Vec<Clip>,
    index: HashMap<ClipId, usize>,
}

impl<'a> Edit<'a> {
    fn new(project: &'a Project) -> Self {
        Self {
            project,
            clips: Vec::new(),
            index: HashMap::new(),
        }
    }

    /// The working copy of clip `id`. Fails with `ClipNotFound` and, for a clip on a locked
    /// track, `TrackLocked`.
    fn clip(&mut self, id: ClipId) -> Result<&mut Clip, CommandError> {
        if let Some(&i) = self.index.get(&id) {
            return Ok(&mut self.clips[i]);
        }
        let (track, clip) = self
            .project
            .clip(id)
            .ok_or(CommandError::ClipNotFound(id))?;
        let track = &self.project.tracks[track];
        if track.locked {
            return Err(CommandError::TrackLocked(track.id));
        }
        self.index.insert(id, self.clips.len());
        self.clips.push(clip.clone());
        Ok(self.clips.last_mut().expect("just pushed"))
    }

    /// The props of every clip that changed, range-checked.
    fn finish(self) -> Result<Vec<Props>, CommandError> {
        let mut changed = Vec::new();
        for clip in self.clips {
            let (_, original) = self.project.clip(clip.id).expect("copied from the project");
            if let Some(visual) = &clip.visual {
                visual
                    .check(clip.duration)
                    .map_err(|_| CommandError::InvalidValue)?;
            }
            if let Some(audio) = &clip.audio {
                audio
                    .check(clip.duration)
                    .map_err(|_| CommandError::InvalidValue)?;
            }
            if clip.visual != original.visual
                || clip.audio != original.audio
                || clip.effects != original.effects
            {
                let clip = ClipFields::from(clip);
                changed.push(Props {
                    clip: clip.id,
                    visual: clip.visual,
                    audio: clip.audio,
                    effects: clip.effects,
                });
            }
        }
        Ok(changed)
    }
}

/// Fails with `NothingToEdit` for an empty list.
fn not_empty<T>(items: &[T]) -> Result<(), CommandError> {
    if items.is_empty() {
        Err(CommandError::NothingToEdit)
    } else {
        Ok(())
    }
}

/// `items` without repeats, in their first order.
fn unique<T: Clone + Eq + std::hash::Hash>(items: &[T]) -> Vec<T> {
    let mut seen = HashSet::new();
    items
        .iter()
        .filter(|i| seen.insert((*i).clone()))
        .cloned()
        .collect()
}

/// The animated value `target` names on `clip`, or `PropertyNotApplicable`.
fn target_mut<'a>(
    clip: &'a mut Clip,
    target: &AnimTarget,
) -> Result<AnimatedMut<'a>, CommandError> {
    clip.animated_target_mut(target)
        .ok_or(CommandError::PropertyNotApplicable)
}

/// `KeyframeNotFound` for `target` on `clip` at `time`.
fn not_found(clip: ClipId, target: &AnimTarget, time: Time) -> CommandError {
    CommandError::KeyframeNotFound {
        clip,
        target: target.clone(),
        time,
    }
}

macro_rules! props_command {
    ($name:ident, $label:ident) => {
        impl Command for $name {
            fn label(&self) -> HistoryLabel {
                HistoryLabel::$label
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

        impl $name {
            /// Whether applying to `project` would change anything. Fails as `apply` would.
            pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
                Ok(!self.updates(project)?.is_empty())
            }
        }
    };
}

/// The keyframe diamond (`toggleKeyframe`): per target, removes the keyframe at the playhead or
/// adds one there with the value evaluated there (the first keyframe takes the static value, so
/// the property turns animated without a jump). `at` is a timeline time, quantised to its
/// project frame ([`keyframe_time`]). Removing the last keyframe makes its value the static
/// value.
///
/// Fails, changing nothing, with `NothingToEdit` (no targets), `ClipNotFound`, `TrackLocked`,
/// `PropertyNotApplicable` (not animatable, or the clip lacks it) and `KeyframeOutOfRange` (`at`
/// outside a target's clip).
#[derive(Debug)]
pub struct ToggleKeyframe {
    targets: Vec<AnimRef>,
    at: Time,
    /// Values of effect parameters that are not stored yet (at their default), by instance and
    /// name: the handler takes them from the manifest (`apply` stays catalogue-free).
    defaults: Vec<(EffectInstanceId, String, ParamValue)>,
    previous: Vec<Props>,
}

impl ToggleKeyframe {
    pub fn new(targets: Vec<AnimRef>, at: Time) -> Self {
        Self {
            targets,
            at,
            defaults: Vec::new(),
            previous: Vec::new(),
        }
    }

    /// Effect parameters at their default (not stored) start from these values.
    pub fn with_defaults(mut self, defaults: Vec<(EffectInstanceId, String, ParamValue)>) -> Self {
        self.defaults = defaults;
        self
    }

    fn updates(&self, project: &Project) -> Result<Vec<Props>, CommandError> {
        not_empty(&self.targets)?;
        let rate = project.settings.frame_rate;
        let mut edit = Edit::new(project);
        for target in unique(&self.targets) {
            let clip = edit.clip(target.clip)?;
            let local =
                keyframe_time(clip, self.at, rate).ok_or(CommandError::KeyframeOutOfRange)?;
            if let AnimTarget::Effect { effect, param } = &target.target
                && let Some(instance) = clip.effects.iter_mut().find(|e| e.id == *effect)
                && param != MIX_PARAM
                && !instance.params.contains_key(param)
                && let Some((_, _, value)) = self
                    .defaults
                    .iter()
                    .find(|(id, name, _)| id == effect && name == param)
            {
                instance
                    .params
                    .insert(param.clone(), Animated::constant(value.clone()));
            }
            let animated = target_mut(clip, &target.target)?;
            with_animated!(animated, a => {
                if !a.remove_key(local) {
                    a.add_key(local);
                }
            });
        }
        edit.finish()
    }
}

props_command!(ToggleKeyframe, ToggleKeyframe);

/// Drags keyframes in time (`moveKeyframes`, an ADR-0006 gesture): every listed keyframe moves by
/// `offset` (from the gesture's base), rounded to whole project frames. Per clip the offset is
/// clamped so that its moved keyframes stay inside `0..=duration`.
///
/// Fails, changing nothing, with `NothingToEdit`, `ClipNotFound`, `TrackLocked`,
/// `PropertyNotApplicable`, `KeyframeNotFound` and `KeyframeCollision` (a moved keyframe would
/// land on a keyframe of the same property that does not move; the UI keeps the last valid
/// state).
#[derive(Debug)]
pub struct MoveKeyframes {
    keys: Vec<KeyframeRef>,
    offset: Time,
    previous: Vec<Props>,
}

impl MoveKeyframes {
    pub fn new(keys: Vec<KeyframeRef>, offset: Time) -> Self {
        Self {
            keys,
            offset,
            previous: Vec::new(),
        }
    }

    fn updates(&self, project: &Project) -> Result<Vec<Props>, CommandError> {
        not_empty(&self.keys)?;
        let frame = project.settings.frame_rate.frame_duration().flicks();
        // The nearest whole number of frames, halves away from zero.
        let (t, half) = (self.offset.flicks(), frame / 2);
        let frames = if t >= 0 {
            t.saturating_add(half) / frame
        } else {
            t.saturating_sub(half) / frame
        };
        let offset = Time(frames.saturating_mul(frame));
        // Clip -> target -> times, in a fixed order.
        let mut groups: BTreeMap<ClipId, BTreeMap<AnimTarget, Vec<Time>>> = BTreeMap::new();
        for key in unique(&self.keys) {
            groups
                .entry(key.clip)
                .or_default()
                .entry(key.target.clone())
                .or_default()
                .push(key.time);
        }
        let mut edit = Edit::new(project);
        for (id, targets) in groups {
            let clip = edit.clip(id)?;
            let duration = clip.duration;
            let times = targets.values().flatten();
            let lo = times.clone().map(|t| -t.flicks()).max().unwrap_or(0);
            let hi = times.map(|t| (duration - *t).flicks()).min().unwrap_or(0);
            let d = Time(offset.flicks().clamp(lo.min(0), hi.max(0)));
            for (target, times) in targets {
                let animated = target_mut(clip, &target)?;
                with_animated!(animated, a => {
                    let mut moved = Vec::with_capacity(times.len());
                    for &time in &times {
                        let index = a.key_index(time).ok_or_else(|| not_found(id, &target, time))?;
                        moved.push(a.keyframes.remove(index));
                    }
                    for mut key in moved {
                        key.time = key.time + d;
                        match a.keyframes.binary_search_by_key(&key.time, |k| k.time) {
                            Ok(_) => return Err(CommandError::KeyframeCollision),
                            Err(i) => a.keyframes.insert(i, key),
                        }
                    }
                });
            }
        }
        edit.finish()
    }
}

props_command!(MoveKeyframes, MoveKeyframes);

/// Drags one volume keyframe on the clip's volume line (`setVolumeKeyframe`, F2.80, an ADR-0006
/// gesture; design `audio-basics.md` §3.4): the keyframe at clip-local `key` moves to clip-local
/// `time` and takes `value`, keeping its easing. `time` is rounded to the nearest project frame of
/// the timeline (`clip.start + time` on the frame grid) and clamped into `0..=clip.duration`;
/// `value` must be finite in `0..=MAX_VOLUME`. The keyframe list stays sorted.
///
/// Fails, changing nothing, with `ClipNotFound`, `TrackLocked`, `PropertyNotApplicable` (the clip
/// has no sound), `KeyframeNotFound` (no volume keyframe at `key`), `InvalidValue` and
/// `KeyframeCollision` (another volume keyframe sits at the rounded time; the UI keeps the last
/// valid state). History label: [`HistoryLabel::MoveKeyframes`].
#[derive(Debug)]
pub struct SetVolumeKeyframe {
    clip: ClipId,
    key: Time,
    time: Time,
    value: f32,
    previous: Vec<Props>,
}

impl SetVolumeKeyframe {
    pub fn new(clip: ClipId, key: Time, time: Time, value: f32) -> Self {
        Self {
            clip,
            key,
            time,
            value,
            previous: Vec::new(),
        }
    }

    fn updates(&self, project: &Project) -> Result<Vec<Props>, CommandError> {
        if !(0.0..=MAX_VOLUME).contains(&self.value) {
            return Err(CommandError::InvalidValue);
        }
        let frame = project.settings.frame_rate.frame_duration().flicks();
        let mut edit = Edit::new(project);
        let clip = edit.clip(self.clip)?;
        let (start, duration) = (clip.start, clip.duration);
        // The nearest frame of the timeline, halves up, then back to clip-local time.
        let absolute = start.flicks().saturating_add(self.time.flicks());
        let snapped = absolute.saturating_add(frame / 2).div_euclid(frame) * frame;
        let local = Time(snapped.saturating_sub(start.flicks())).clamp(Time::ZERO, duration);
        let target = AnimTarget::Clip {
            property: PropertyKey::Volume,
        };
        let volume = &mut clip
            .audio
            .as_mut()
            .ok_or(CommandError::PropertyNotApplicable)?
            .volume;
        let index = volume
            .key_index(self.key)
            .ok_or_else(|| not_found(self.clip, &target, self.key))?;
        let mut keyframe = volume.keyframes.remove(index);
        keyframe.time = local;
        keyframe.value = self.value;
        match volume.keyframes.binary_search_by_key(&local, |k| k.time) {
            Ok(_) => return Err(CommandError::KeyframeCollision),
            Err(i) => volume.keyframes.insert(i, keyframe),
        }
        edit.finish()
    }
}

props_command!(SetVolumeKeyframe, MoveKeyframes);

/// Sets the easing of keyframes (`setKeyframeEasing`): the curve from each keyframe to the next.
///
/// Fails, changing nothing, with `NothingToEdit`, `ClipNotFound`, `TrackLocked`,
/// `PropertyNotApplicable`, `KeyframeNotFound` and `InvalidValue` (a custom Bézier with `x1` or
/// `x2` outside `0..=1` or `y1`, `y2` outside `-1..=2` or not finite).
#[derive(Debug)]
pub struct SetKeyframeEasing {
    keys: Vec<KeyframeRef>,
    easing: Easing,
    previous: Vec<Props>,
}

impl SetKeyframeEasing {
    pub fn new(keys: Vec<KeyframeRef>, easing: Easing) -> Self {
        Self {
            keys,
            easing,
            previous: Vec::new(),
        }
    }

    fn updates(&self, project: &Project) -> Result<Vec<Props>, CommandError> {
        not_empty(&self.keys)?;
        if !self.easing.is_valid() {
            return Err(CommandError::InvalidValue);
        }
        let mut edit = Edit::new(project);
        for key in unique(&self.keys) {
            let animated = target_mut(edit.clip(key.clip)?, &key.target)?;
            with_animated!(animated, a => {
                let index = a
                    .key_index(key.time)
                    .ok_or_else(|| not_found(key.clip, &key.target, key.time))?;
                a.keyframes[index].easing = self.easing;
            });
        }
        edit.finish()
    }
}

props_command!(SetKeyframeEasing, SetKeyframeEasing);

/// Deletes keyframes (`removeKeyframes`). When a property loses its last keyframe, the static
/// value becomes the value of the earliest removed keyframe of it.
///
/// Fails, changing nothing, with `NothingToEdit`, `ClipNotFound`, `TrackLocked`,
/// `PropertyNotApplicable` and `KeyframeNotFound`.
#[derive(Debug)]
pub struct RemoveKeyframes {
    keys: Vec<KeyframeRef>,
    previous: Vec<Props>,
}

impl RemoveKeyframes {
    pub fn new(keys: Vec<KeyframeRef>) -> Self {
        Self {
            keys,
            previous: Vec::new(),
        }
    }

    fn updates(&self, project: &Project) -> Result<Vec<Props>, CommandError> {
        not_empty(&self.keys)?;
        let mut keys = unique(&self.keys);
        // Latest first, so the earliest is removed last and becomes the static value.
        keys.sort_by_key(|k| std::cmp::Reverse(k.time));
        let mut edit = Edit::new(project);
        for key in keys {
            let animated = target_mut(edit.clip(key.clip)?, &key.target)?;
            with_animated!(animated, a => {
                if !a.remove_key(key.time) {
                    return Err(not_found(key.clip, &key.target, key.time));
                }
            });
        }
        edit.finish()
    }
}

props_command!(RemoveKeyframes, RemoveKeyframes);

/// "Remove animation" (`clearAnimation`): drops every keyframe of the targets; each static value
/// becomes the value at the timeline time `at` (quantised to its frame, clamped into the clip),
/// so the picture at the playhead does not change. Targets without keyframes are unchanged.
///
/// Fails, changing nothing, with `NothingToEdit`, `ClipNotFound`, `TrackLocked` and
/// `PropertyNotApplicable`.
#[derive(Debug)]
pub struct ClearAnimation {
    targets: Vec<AnimRef>,
    at: Time,
    previous: Vec<Props>,
}

impl ClearAnimation {
    pub fn new(targets: Vec<AnimRef>, at: Time) -> Self {
        Self {
            targets,
            at,
            previous: Vec::new(),
        }
    }

    fn updates(&self, project: &Project) -> Result<Vec<Props>, CommandError> {
        not_empty(&self.targets)?;
        let rate = project.settings.frame_rate;
        let mut edit = Edit::new(project);
        for target in unique(&self.targets) {
            let clip = edit.clip(target.clip)?;
            let at = self.at.clamp(clip.start, clip.end());
            let local = keyframe_time(clip, at, rate).unwrap_or(Time::ZERO);
            let animated = target_mut(clip, &target.target)?;
            with_animated!(animated, a => a.clear(local));
        }
        edit.finish()
    }
}

props_command!(ClearAnimation, ClearAnimation);

#[cfg(test)]
mod tests;
