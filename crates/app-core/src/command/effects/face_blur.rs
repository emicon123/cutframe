//! `AddFaceBlurs` (F3.39, design `face-tracking.md` §3.3): one tracked `privacy-blur` per face.

use super::{Stacks, check_settings, stacks, swap};
use crate::command::{Command, CommandError, HistoryLabel};
use crate::effects::{
    EffectInstance, EffectInstanceId, EffectRef, EffectSettings, ParamValue, derive_instance_id,
};
use crate::media::MediaKind;
use crate::model::{Clip, ClipId, ClipSource, Project};
use crate::props::{Animated, Keyframe};
use crate::tracking::{KeyframeOptions, RegionTrack, region_keyframes};

/// Package id of the region blur the face tracks drive.
pub const PRIVACY_BLUR: &str = "privacy-blur";
/// Its parameters [`AddFaceBlurs`] keyframes; the shell checks the installed manifest has them.
pub const PRIVACY_BLUR_CENTER: &str = "center";
pub const PRIVACY_BLUR_WIDTH: &str = "width";
pub const PRIVACY_BLUR_HEIGHT: &str = "height";

/// Adds one `privacy-blur` instance per face track to `clip` (`startFaceBlur`, F3.39): appended
/// to the stack in track order, keyframes from [`region_keyframes`] evaluated against the clip as
/// it is at `apply` time. Tracks never visible inside the clip are skipped; if none is left the
/// command fails with `NothingToEdit` (the job reports 0 faces instead of applying). Instance ids
/// derive from a seed fixed in [`AddFaceBlurs::new`] and the track index, so redo recreates them.
#[derive(Debug)]
pub struct AddFaceBlurs {
    clip: ClipId,
    effect: EffectRef,
    settings: EffectSettings,
    tracks: Vec<RegionTrack>,
    options: KeyframeOptions,
    seed: EffectInstanceId,
    label: HistoryLabel,
    previous: Stacks,
}

impl AddFaceBlurs {
    pub fn new(
        clip: ClipId,
        effect: EffectRef,
        settings: EffectSettings,
        tracks: Vec<RegionTrack>,
        options: KeyframeOptions,
    ) -> Self {
        Self {
            clip,
            effect,
            settings,
            tracks,
            options,
            seed: EffectInstanceId::new(),
            label: HistoryLabel::BlurFaces,
            previous: Vec::new(),
        }
    }

    /// The same edit under another history label (`BlurTrackedObject` for a stored region).
    pub fn with_label(mut self, label: HistoryLabel) -> Self {
        self.label = label;
        self
    }

    fn instance_id(&self, index: usize) -> EffectInstanceId {
        let seed = EffectInstanceId(uuid::Uuid::from_u128(
            self.seed.0.as_u128() ^ (index as u128 + 1),
        ));
        derive_instance_id(self.clip, seed)
    }

    /// Ids of the instances `apply` adds to `project`, in stack order (for the report). Empty
    /// when `apply` would fail.
    pub fn instance_ids(&self, project: &Project) -> Vec<EffectInstanceId> {
        self.instances(project)
            .map(|list| list.into_iter().map(|i| i.id).collect())
            .unwrap_or_default()
    }

    /// The clip, checked: a media video/image or freeze clip that holds effects.
    fn target<'a>(&self, project: &'a Project) -> Result<&'a Clip, CommandError> {
        let (_, clip) = project
            .clip(self.clip)
            .ok_or(CommandError::ClipNotFound(self.clip))?;
        let suitable = clip.visual.is_some()
            && match clip.source {
                ClipSource::Media { media, .. } => project
                    .media_asset(media)
                    .is_some_and(|m| matches!(m.kind, MediaKind::Video | MediaKind::Image)),
                ClipSource::Freeze { .. } => true,
                _ => false,
            };
        if suitable {
            Ok(clip)
        } else {
            Err(CommandError::InvalidValue)
        }
    }

    fn instances(&self, project: &Project) -> Result<Vec<EffectInstance>, CommandError> {
        let clip = self.target(project)?;
        if self.effect.version == 0
            || self.effect.id.as_str() != PRIVACY_BLUR
            || self.options.step <= crate::time::Time::ZERO
            || !self.tracks.iter().all(RegionTrack::check)
        {
            return Err(CommandError::InvalidValue);
        }
        check_settings(project, &self.settings)?;
        let instances: Vec<EffectInstance> = self
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(index, track)| {
                let keys = region_keyframes(clip, track, &self.options)?;
                let mut instance = EffectInstance::new(
                    self.instance_id(index),
                    self.effect.clone(),
                    &self.settings,
                );
                let number = |a: Animated<f32>| map(a, ParamValue::Number);
                instance.params.insert(
                    PRIVACY_BLUR_CENTER.to_owned(),
                    map(keys.center, ParamValue::Point),
                );
                instance
                    .params
                    .insert(PRIVACY_BLUR_WIDTH.to_owned(), number(keys.width));
                instance
                    .params
                    .insert(PRIVACY_BLUR_HEIGHT.to_owned(), number(keys.height));
                instance.mix = keys.visible;
                Some(instance)
            })
            .collect();
        if instances.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        Ok(instances)
    }

    fn updates(&self, project: &Project) -> Result<Stacks, CommandError> {
        let added = self.instances(project)?;
        stacks(project, [self.clip], |clip| {
            let mut effects = clip.effects.clone();
            effects.extend(added.iter().cloned());
            Ok(Some(effects))
        })
    }
}

/// `a` with every value mapped by `f` (keyframe times and easings kept).
pub(super) fn map<T, U>(a: Animated<T>, f: impl Fn(T) -> U) -> Animated<U> {
    Animated {
        value: f(a.value),
        keyframes: a
            .keyframes
            .into_iter()
            .map(|k| Keyframe {
                time: k.time,
                value: f(k.value),
                easing: k.easing,
            })
            .collect(),
    }
}

impl Command for AddFaceBlurs {
    fn label(&self) -> HistoryLabel {
        self.label
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let updates = self.updates(project)?;
        self.previous = swap(project, updates);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        swap(project, std::mem::take(&mut self.previous));
    }
}

#[cfg(test)]
mod tests;
