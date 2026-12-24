//! Measuring one clip alone (design `pro-audio.md` §4.4): its loudness, to bring clips to one
//! level, and its background noise, to learn what noise reduction takes away.

use std::sync::atomic::{AtomicBool, Ordering};

use app_core::model::ClipId;
use app_core::{Animated, AudioFx, AudioProps, Project, Time, TrackAudio};

use super::fx::NoiseMeter;
use super::loudness::{Cancelled, measure_with};
use super::mix::{MIX_CHUNK_FRAMES, PcmProvider, mix_block};
use super::reader::AudioSources;
use super::{sample_offset, samples_before};

/// `project` with nothing but `clip`, at 0, on a neutral track and master, without fades and
/// transitions. `None` for a clip without sound.
fn solo(project: &Project, clip: ClipId) -> Option<Project> {
    let track = project
        .tracks
        .iter()
        .position(|t| t.clips.iter().any(|c| c.id == clip))?;
    let mut project = project.clone();
    project.master_volume = 1.0;
    project.master_limiter = false;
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

/// The integrated loudness of `clip` as it plays, with its own volume and effects but without
/// fades, track and master, LUFS. `None`: no sound, or nothing above the −70 LUFS gate.
/// `progress(done, total)` in samples.
pub fn clip_loudness(
    project: &Project,
    clip: ClipId,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<Option<f32>, Cancelled> {
    clip_loudness_with(project, clip, &mut AudioSources::new(), progress, cancel)
}

fn clip_loudness_with(
    project: &Project,
    clip: ClipId,
    sources: &mut dyn PcmProvider,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<Option<f32>, Cancelled> {
    let Some(solo) = solo(project, clip) else {
        return Ok(None);
    };
    let rate = solo.settings.sample_rate;
    Ok(measure_with(&solo, rate, sources, progress, cancel)?.integrated)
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
