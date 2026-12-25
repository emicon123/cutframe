//! `AddFaceBlurs` (F3.39, design `face-tracking.md` §3.3): one tracked `privacy-blur` per face.

use super::{Stacks, check_settings, stacks, swap};
use crate::command::{Command, CommandError, HistoryLabel};
use crate::effects::{
    EffectInstance, EffectInstanceId, EffectRef, EffectSettings, ParamValue, derive_instance_id,
};
use crate::media::MediaKind;
use crate::model::{Clip, ClipId, ClipSource, Project};
use crate::props::{Animated, Keyframe};
use crate::time::FrameRate;
use crate::tracking::{
    KeyframeOptions, MAX_BLURRED_REGIONS, RegionTrack, TrackedRegion, TrackedRegionId,
    TrackedRegionKind, region_keyframes,
};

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
///
/// [`AddFaceBlurs::for_regions`] blurs stored regions instead (task 0775: the chosen faces, or a
/// tracked object). Such an instance remembers its region, and blurring the same region of the
/// clip again rewrites that instance instead of stacking a second one.
#[derive(Debug)]
pub struct AddFaceBlurs {
    clip: ClipId,
    effect: EffectRef,
    settings: EffectSettings,
    tracks: Vec<Followed>,
    seed: EffectInstanceId,
    label: HistoryLabel,
    previous: Stacks,
}

/// One region to blur.
#[derive(Debug)]
struct Followed {
    track: RegionTrack,
    options: KeyframeOptions,
    /// The stored region it comes from.
    region: Option<TrackedRegionId>,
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
            tracks: tracks
                .into_iter()
                .map(|track| Followed {
                    track,
                    options,
                    region: None,
                })
                .collect(),
            seed: EffectInstanceId::new(),
            label: HistoryLabel::BlurFaces,
            previous: Vec::new(),
        }
    }

    /// Blurs stored regions of the clip's media, keyed as their kind asks at the project's `rate`.
    /// History `BlurFaces` when all are faces, else `BlurTrackedObject`. More than
    /// [`MAX_BLURRED_REGIONS`] fail with `InvalidValue`.
    pub fn for_regions(
        clip: ClipId,
        effect: EffectRef,
        settings: EffectSettings,
        regions: &[&TrackedRegion],
        rate: FrameRate,
    ) -> Self {
        let faces = regions.iter().all(|r| r.kind == TrackedRegionKind::Face);
        Self {
            clip,
            effect,
            settings,
            tracks: regions
                .iter()
                .map(|region| Followed {
                    track: region.track.clone(),
                    options: region.kind.keyframe_options(rate),
                    region: Some(region.id),
                })
                .collect(),
            seed: EffectInstanceId::new(),
            label: if faces {
                HistoryLabel::BlurFaces
            } else {
                HistoryLabel::BlurTrackedObject
            },
            previous: Vec::new(),
        }
    }

    fn instance_id(&self, index: usize) -> EffectInstanceId {
        let seed = EffectInstanceId(uuid::Uuid::from_u128(
            self.seed.0.as_u128() ^ (index as u128 + 1),
        ));
        derive_instance_id(self.clip, seed)
    }

    /// Ids of the instances `apply` adds (or rewrites), in track order (for the report). Empty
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
            || self
                .tracks
                .iter()
                .any(|f| f.options.step <= crate::time::Time::ZERO || !f.track.check())
            || self.tracks.iter().filter(|f| f.region.is_some()).count() > MAX_BLURRED_REGIONS
        {
            return Err(CommandError::InvalidValue);
        }
        check_settings(project, &self.settings)?;
        let instances: Vec<EffectInstance> = self
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(index, followed)| {
                let keys = region_keyframes(clip, &followed.track, &followed.options)?;
                // The clip's blur of the same region is rewritten, not doubled.
                let existing = clip.effects.iter().find(|e| {
                    e.effect.id == self.effect.id
                        && e.region.is_some()
                        && e.region == followed.region
                });
                let mut instance = EffectInstance::new(
                    self.instance_id(index),
                    self.effect.clone(),
                    &self.settings,
                );
                if let Some(existing) = existing {
                    // What the settings do not name (feather, shape) stays as the user left it.
                    instance.id = existing.id;
                    for (name, value) in &existing.params {
                        instance
                            .params
                            .entry(name.clone())
                            .or_insert_with(|| value.clone());
                    }
                }
                instance.region = followed.region;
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
            for instance in &added {
                match effects.iter_mut().find(|e| e.id == instance.id) {
                    Some(existing) => *existing = instance.clone(),
                    None => effects.push(instance.clone()),
                }
            }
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
