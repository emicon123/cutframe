//! Measuring one clip alone (design `pro-audio.md` §4.4): the volume that brings it to a loudness, and its background noise, to learn what noise reduction takes away.

use std::sync::atomic::{AtomicBool, Ordering};

use app_core::model::ClipId;
use app_core::props::MAX_VOLUME;
use app_core::{Animated, AudioFx, AudioProps, Project, Time, TrackAudio};

use super::fx::NoiseMeter;
use super::loudness::{Cancelled, Normalized, normalize_with};
use super::mix::{MIX_CHUNK_FRAMES, PcmProvider, mix_block};
use super::reader::AudioSources;
use super::{sample_offset, samples_before};

/// `project` with nothing but `clip`, at 0, on a neutral track and at master volume 1, without fades
/// and transitions. The master limiter stays as it is. `None` for a clip without sound.
fn solo(project: &Project, clip: ClipId) -> Option<Project> {
    let track = project
        .tracks
        .iter()
        .position(|t| t.clips.iter().any(|c| c.id == clip))?;
    let mut project = project.clone();
    project.master_volume = 1.0;
    project.tracks.swap(0, track);
    project.tracks.truncate(1);
    let track = &mut project.tracks[0];
    project.main_track = track.id;
    track.muted = false;
    track.volume = 1.0;
    track.audio = TrackAudio::default();
    track.clips.retain(|c| c.id == clip);
    let clip = &mut track.clips[0];
    clip.start = Time::ZERO;
    clip.transition = None;
    let audio = clip.audio.as_mut()?;
    audio.fade_in = Time::ZERO;
    audio.fade_out = Time::ZERO;
    Some(project)
}

/// The factor for the volume of `clip` (keyframes included) that brings it to `target` LUFS, played
/// alone with its volume and effects through the master limiter, without fades, track and master
/// volume. No volume goes above [`MAX_VOLUME`]. `None`: no sound, or nothing above the −70 LUFS
/// gate. `progress(done, total)` in samples of all renders it may take.
pub fn normalize_clip(
    project: &Project,
    clip: ClipId,
    target: f32,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<Option<f32>, Cancelled> {
    let sources = &mut AudioSources::new();
    let found = normalize_clip_with(project, clip, target, sources, progress, cancel)?;
    Ok(found.map(|found| found.master_volume))
}

fn normalize_clip_with(
    project: &Project,
    clip: ClipId,
    target: f32,
    sources: &mut dyn PcmProvider,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<Option<Normalized>, Cancelled> {
    let Some(solo) = solo(project, clip) else {
        return Ok(None);
    };
    let Some(audio) = &solo.tracks[0].clips[0].audio else {
        return Ok(None);
    };
    let volume = &audio.volume;
    let loudest = if volume.keyframes.is_empty() {
        volume.value
    } else {
        volume.keyframes.iter().map(|k| k.value).fold(0.0, f32::max)
    };
    if loudest <= 0.0 {
        return Ok(None);
    }
    // Between the clip and the limiter there are only gains, so the master volume stands in for
    // the clip's.
    let max = MAX_VOLUME / loudest;
    normalize_with(&solo, target, max, sources, progress, cancel)
}

/// The noise profile of `clip`'s sound before its volume and effects
/// ([`AudioFx::noise_profile`]). `None`: no sound, or no quieter passage to learn from.
/// `progress(done, total)` in samples.
pub fn clip_noise(
    project: &Project,
    clip: ClipId,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<Option<Vec<f32>>, Cancelled> {
    clip_noise_with(project, clip, &mut AudioSources::dry(), progress, cancel)
}

fn clip_noise_with(
    project: &Project,
    clip: ClipId,
    sources: &mut dyn PcmProvider,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<Option<Vec<f32>>, Cancelled> {
    let Some(mut solo) = solo(project, clip) else {
        return Ok(None);
    };
    if let Some(audio) = &mut solo.tracks[0].clips[0].audio {
        *audio = AudioProps {
            volume: Animated::constant(1.0),
            pan: 0.0,
            fx: AudioFx::default(),
            ..audio.clone()
        };
    }
    let rate = solo.settings.sample_rate;
    let total = u64::try_from(samples_before(solo.duration(), rate)).unwrap_or(0);
    let mut meter = NoiseMeter::new(rate);
    let mut block = vec![0.0f32; 2 * MIX_CHUNK_FRAMES];
    let mut done = 0u64;
    while done < total {
        if cancel.load(Ordering::Relaxed) {
            return Err(Cancelled);
        }
        let frames = (total - done).min(MIX_CHUNK_FRAMES as u64) as usize;
        let start = sample_offset(done as i64, rate);
        let out = &mut block[..2 * frames];
        mix_block(&solo, start, frames, rate, sources, out, None);
        meter.add(out);
        done += frames as u64;
        progress(done, total);
    }
    Ok(meter.profile())
}

#[cfg(test)]
mod tests;
