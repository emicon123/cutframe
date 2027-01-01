//! Mixer strips, measured noise profiles and measured clip levels (design `pro-audio.md` §3.4).

use std::collections::HashMap;

use super::properties::{Props, swap_props, updates};
use super::{Command, CommandError, HistoryLabel};
use crate::audio_fx::{NOISE_BANDS, TrackAudio};
use crate::model::{Clip, ClipId, Project, TrackId};
use crate::props::{AudioProps, MAX_VOLUME};

/// Sets a track's pan, equaliser, compressor and ducking (`setTrackAudio`, F3.24, an ADR-0006
/// gesture). A mix control like the volume: it works on locked tracks and the main track. Fails
/// with [`CommandError::InvalidValue`] (out of range) and [`CommandError::TrackNotFound`]. The
/// current settings change nothing ([`SetTrackAudio::changes`]).
#[derive(Debug)]
pub struct SetTrackAudio {
    track: TrackId,
    audio: TrackAudio,
    previous: Option<TrackAudio>,
}

impl SetTrackAudio {
    pub fn new(track: TrackId, audio: TrackAudio) -> Self {
        Self {
            track,
            audio,
            previous: None,
        }
    }

    fn target(&self, project: &Project) -> Result<usize, CommandError> {
        self.audio.check().map_err(|_| CommandError::InvalidValue)?;
        project
            .track_index(self.track)
            .ok_or(CommandError::TrackNotFound(self.track))
    }

    /// Whether applying would change `project`. Fails as `apply` does.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        let index = self.target(project)?;
        Ok(project.tracks[index].audio != self.audio)
    }
}

impl Command for SetTrackAudio {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetTrackAudio
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let index = self.target(project)?;
        self.previous = Some(std::mem::replace(
            &mut project.tracks[index].audio,
            self.audio,
        ));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let (Some(previous), Some(index)) =
            (self.previous.take(), project.track_index(self.track))
        {
            project.tracks[index].audio = previous;
        }
    }
}

/// `clip`'s props with `edit` applied to its sound and range-checked; `None` without sound.
fn with_audio(
    clip: &Clip,
    edit: impl FnOnce(&mut AudioProps),
) -> Result<Option<Props>, CommandError> {
    let Some(mut audio) = clip.audio.clone() else {
        return Ok(None);
    };
    edit(&mut audio);
    audio
        .check(clip.duration)
        .map_err(|_| CommandError::InvalidValue)?;
    Ok(Some(Props {
        clip: clip.id,
        visual: clip.visual.clone(),
        audio: Some(audio),
        effects: clip.effects.clone(),
    }))
}

/// Gives clips their measured noise profiles and turns noise reduction on (F3.14). A clip whose
/// noise reduction is on already keeps its amount, unless [`ReduceNoise::replacing`]. Fails as [`super::SetClipProperty`] does.
#[derive(Debug)]
pub struct ReduceNoise {
    profiles: HashMap<ClipId, Vec<f32>>,
    amount: f32,
    replace: bool,
    previous: Vec<Props>,
}

impl ReduceNoise {
    pub fn new(profiles: HashMap<ClipId, Vec<f32>>, amount: f32) -> Self {
        Self {
            profiles,
            amount,
            replace: false,
            previous: Vec::new(),
        }
    }

    /// Also gives the amount to clips whose noise reduction is on already.
    pub fn replacing(self) -> Self {
        Self {
            replace: true,
            ..self
        }
    }
}

impl Command for ReduceNoise {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::ReduceNoise
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        if self.profiles.values().any(|p| p.len() != NOISE_BANDS) {
            return Err(CommandError::InvalidValue);
        }
        let clips: Vec<ClipId> = self.profiles.keys().copied().collect();
        let updates = updates(project, &clips, |clip| {
            with_audio(clip, |audio| {
                audio.fx.noise_profile = self.profiles[&clip.id].clone();
                if self.replace || audio.fx.denoise == 0.0 {
                    audio.fx.denoise = self.amount;
                }
            })
        })?;
        self.previous = swap_props(project, updates);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        swap_props(project, std::mem::take(&mut self.previous));
    }
}

/// Multiplies the volumes of clips, keyframes included, by one factor per clip, so each lands at
/// a measured loudness (F3.13). Volumes stop at the top of their range. Fails as
/// [`super::SetClipProperty`] does.
#[derive(Debug)]
pub struct ScaleClipVolumes {
    factors: HashMap<ClipId, f32>,
    previous: Vec<Props>,
}

impl ScaleClipVolumes {
    pub fn new(factors: HashMap<ClipId, f32>) -> Self {
        Self {
            factors,
            previous: Vec::new(),
        }
    }
}

impl Command for ScaleClipVolumes {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::NormalizeLoudness
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        if self.factors.values().any(|f| !f.is_finite() || *f < 0.0) {
            return Err(CommandError::InvalidValue);
        }
        let clips: Vec<ClipId> = self.factors.keys().copied().collect();
        let updates = updates(project, &clips, |clip| {
            let factor = self.factors[&clip.id];
            with_audio(clip, |audio| {
                let volume = &mut audio.volume;
                let values = volume.keyframes.iter_mut().map(|k| &mut k.value);
                for value in values.chain([&mut volume.value]) {
                    *value = (*value * factor).min(MAX_VOLUME);
                }
            })
        })?;
        self.previous = swap_props(project, updates);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        swap_props(project, std::mem::take(&mut self.previous));
    }
}

#[cfg(test)]
mod tests;
