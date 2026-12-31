//! `AttachTrackedRegion` (design `region-tracking.md` §3.4, §3.5): keys an effect's point (and,
//! for `privacy-blur`, `mask` and `body-reshape`, its size) to a stored tracked region of the same
//! clip.

use super::face_blur::map;
use super::{
    EffectInstanceRef, PRIVACY_BLUR, PRIVACY_BLUR_CENTER, PRIVACY_BLUR_HEIGHT, PRIVACY_BLUR_WIDTH,
    Stacks, stacks, swap,
};
use crate::command::{Command, CommandError, HistoryLabel};
use crate::effects::{EffectManifest, ParamType, ParamValue};
use crate::model::Project;
use crate::props::Animated;
use crate::tracking::{TrackedRegionId, region_keyframes};

/// The mask package's id (`effects/mask`).
pub const MASK: &str = "mask";
/// The package that reshapes a body (`effects/body-reshape`).
pub const BODY_RESHAPE: &str = "body-reshape";
/// Width and height range of both (their manifests), input heights.
const MASK_SIZE_RANGE: (f32, f32) = (0.01, 4.0);

/// Which parameters of an instance follow a region (design §3.4 table).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachParams {
    /// `privacy-blur`: `center`, `width`, `height` (picture fractions) and `mix`.
    PrivacyBlur,
    /// `mask` and `body-reshape`: `center`; `width = w × aspect`, `height = h` (input heights).
    Mask,
    /// Any other package: its first `point` parameter only.
    Point(String),
}

impl AttachParams {
    /// What follows for `manifest`'s instances; `None` for a package without a `point` param.
    pub fn for_effect(manifest: &EffectManifest) -> Option<Self> {
        match manifest.id.as_str() {
            PRIVACY_BLUR => Some(Self::PrivacyBlur),
            MASK | BODY_RESHAPE => Some(Self::Mask),
            _ => manifest
                .params
                .iter()
                .find(|p| matches!(p.kind, ParamType::Point { .. }))
                .map(|p| Self::Point(p.id.clone())),
        }
    }
}

/// Keys the parameters [`AttachParams`] names on `instance` to `region` (history `FollowObject`),
/// replacing their keys. Keyframes from [`region_keyframes`] with
/// [`crate::tracking::TrackedRegionKind::keyframe_options`] at the project's frame rate. Errors: `ClipNotFound`, `EffectNotFound`, `TrackLocked`,
/// `InvalidValue` (the instance's package does not match `params`, a region of another media or
/// never inside the clip).
#[derive(Debug)]
pub struct AttachTrackedRegion {
    instance: EffectInstanceRef,
    region: TrackedRegionId,
    params: AttachParams,
    previous: Stacks,
}

impl AttachTrackedRegion {
    pub fn new(instance: EffectInstanceRef, region: TrackedRegionId, params: AttachParams) -> Self {
        Self {
            instance,
            region,
            params,
            previous: Vec::new(),
        }
    }

    fn updates(&self, project: &Project) -> Result<Stacks, CommandError> {
        let target = self.instance;
        let (_, clip) = project
            .clip(target.clip)
            .ok_or(CommandError::ClipNotFound(target.clip))?;
        let region = project
            .regions_of_clip(clip)
            .find(|r| r.id == self.region)
            .ok_or(CommandError::InvalidValue)?;
        let rate = project.settings.frame_rate;
        let mut options = region.kind.keyframe_options(rate);
        // The media's display aspect (the mask measures in input heights).
        let aspect = clip
            .source
            .media()
            .and_then(|m| project.media_asset(m))
            .and_then(|a| a.info.video.as_ref())
            .map(|v| v.display_size())
            .map_or(1.0, |(w, h)| w as f32 / h.max(1) as f32);
        if self.params == AttachParams::Mask {
            // Clamped into the mask's range after the aspect is applied.
            options.size_range = (f32::MIN_POSITIVE, f32::MAX);
        }
        let keys =
            region_keyframes(clip, &region.track, &options).ok_or(CommandError::InvalidValue)?;
        stacks(project, [target.clip], |clip| {
            let mut effects = clip.effects.clone();
            let instance = effects
                .iter_mut()
                .find(|e| e.id == target.effect)
                .ok_or(CommandError::EffectNotFound(target.effect))?;
            let id = instance.effect.id.as_str();
            let number = |a: Animated<f32>| map(a, ParamValue::Number);
            let center = map(keys.center.clone(), ParamValue::Point);
            match &self.params {
                AttachParams::PrivacyBlur if id == PRIVACY_BLUR => {
                    let params = &mut instance.params;
                    params.insert(PRIVACY_BLUR_CENTER.to_owned(), center);
                    params.insert(PRIVACY_BLUR_WIDTH.to_owned(), number(keys.width.clone()));
                    params.insert(PRIVACY_BLUR_HEIGHT.to_owned(), number(keys.height.clone()));
                    instance.mix = keys.visible.clone();
                    instance.region = Some(self.region);
                }
                AttachParams::Mask if id == MASK || id == BODY_RESHAPE => {
                    let width = map(keys.width.clone(), |w| {
                        ParamValue::Number((w * aspect).clamp(MASK_SIZE_RANGE.0, MASK_SIZE_RANGE.1))
                    });
                    let params = &mut instance.params;
                    params.insert("center".to_owned(), center);
                    params.insert("width".to_owned(), width);
                    let height = map(keys.height.clone(), |h| {
                        ParamValue::Number(h.clamp(MASK_SIZE_RANGE.0, MASK_SIZE_RANGE.1))
                    });
                    params.insert("height".to_owned(), height);
                }
                AttachParams::Point(param) if ![PRIVACY_BLUR, MASK, BODY_RESHAPE].contains(&id) => {
                    instance.params.insert(param.clone(), center);
                }
                _ => return Err(CommandError::InvalidValue),
            }
            Ok(Some(effects))
        })
    }
}

impl Command for AttachTrackedRegion {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::FollowObject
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
