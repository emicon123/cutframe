//! Copying and pasting clip attributes (F2.96; design `timeline-productivity.md` §3.3).
//!
//! The attribute clipboard itself lives in the shell session, next to the clip clipboard: it is not
//! part of the project and not a history entry. One [`ApplyClipAttributes`] command per target clip
//! is wrapped in a [`super::Batch`] so a paste is one undo step.

use serde::{Deserialize, Serialize};

use super::markers::clip_mut;
use super::{Command, CommandError, HistoryLabel};
use crate::model::{Clip, ClipId, Project};
use crate::props::{Animated, AudioProps, VisualProps};
use crate::time::Time;

/// The props one clip can give to another: everything except its place, source and markers. What
/// belongs to the footage (stabilisation, cutout subject) stays the target's own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ClipAttributes {
    /// Present when the copied clip draws (video and text tracks).
    pub visual: Option<VisualProps>,
    /// Present when the copied clip makes sound.
    pub audio: Option<AudioProps>,
}

impl ClipAttributes {
    /// The attributes of `clip`.
    pub fn of(clip: &Clip) -> Self {
        Self {
            visual: clip.visual.clone(),
            audio: clip.audio.clone(),
        }
    }

    /// The attributes fitted into `clip`: only the props the target can hold, keyframes inside its
    /// length, fades short enough. Fails if a value is out of range for the target's length.
    pub fn fitted_to(&self, clip: &Clip) -> Result<Self, CommandError> {
        let duration = clip.duration;
        // Keyframes past the end are cut there, keeping the animation inside the target.
        fn fit<T: crate::animation::Interpolate>(animated: &mut Animated<T>, duration: Time) {
            animated.window(Time::ZERO, duration);
        }
        let visual = self
            .visual
            .clone()
            .filter(|_| clip.visual.is_some())
            .map(|mut visual| {
                fit(&mut visual.position, duration);
                fit(&mut visual.scale, duration);
                fit(&mut visual.rotation, duration);
                fit(&mut visual.opacity, duration);
                fit(&mut visual.crop, duration);
                // Belongs to the footage, like the noise profile: the target keeps its own.
                visual.stabilize = clip.visual.as_ref().and_then(|own| own.stabilize);
                // Likewise: an object cutout names a region of the footage.
                visual.cutout = clip.cutout().cloned().unwrap_or_default();
                visual
            });
        let audio = self
            .audio
            .clone()
            .filter(|_| clip.audio.is_some())
            .map(|mut audio| {
                fit(&mut audio.volume, duration);
                audio.fade_in = audio.fade_in.min(duration);
                audio.fade_out = audio.fade_out.min(duration - audio.fade_in);
                // The noise profile describes the recording, not a choice: a clip that was
                // measured keeps its own.
                if let Some(own) = clip.audio.as_ref()
                    && !own.fx.noise_profile.is_empty()
                {
                    audio.fx.noise_profile = own.fx.noise_profile.clone();
                }
                audio
            });
        let error = |property| {
            CommandError::InvalidResult(crate::validate::ValidationError::PropertyRange {
                clip: clip.id,
                property,
            })
        };
        if let Some(visual) = &visual {
            visual.check(duration).map_err(error)?;
        }
        if let Some(audio) = &audio {
            audio.check(duration).map_err(error)?;
        }
        Ok(Self { visual, audio })
    }
}

/// Replaces one clip's visual and audio props (`pasteAttributes`).
#[derive(Debug)]
pub struct ApplyClipAttributes {
    clip: ClipId,
    attributes: ClipAttributes,
    previous: Option<(Option<VisualProps>, Option<AudioProps>)>,
}

impl ApplyClipAttributes {
    pub fn new(clip: ClipId, attributes: ClipAttributes) -> Self {
        Self {
            clip,
            attributes,
            previous: None,
        }
    }
}

impl Command for ApplyClipAttributes {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::PasteAttributes
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let target = clip_mut(project, self.clip)?;
        let fitted = self.attributes.fitted_to(target)?;
        let previous = (
            std::mem::replace(&mut target.visual, fitted.visual),
            std::mem::replace(&mut target.audio, fitted.audio),
        );
        self.previous = Some(previous);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let (Some((visual, audio)), Ok(clip)) =
            (self.previous.take(), clip_mut(project, self.clip))
        {
            clip.visual = visual;
            clip.audio = audio;
        }
    }
}

#[cfg(test)]
mod tests;
