//! Audio effects of the mixer (design `pro-audio.md` §4, task 0730): the chains of clips
//! ([`app_core::AudioFx`]), the strips of tracks ([`app_core::TrackAudio`]) and ducking, all in one
//! [`FxRack`] per [`super::PcmProvider`]. [`super::mix_block`] takes the rack from its provider, so playback,
//! export and loudness measurement run the same effects; a provider without a rack
//! ([`super::AudioSources::dry`]) mixes without them.
//!
//! **State and jumps.** Filters, envelopes and delay lines remember what came before. Each chain
//! notes the timeline time it expects next; any other time (a seek, a loop, a scrub) starts it
//! anew. Where one clip ends exactly where the next begins, the next takes over the previous
//! one's filters and envelopes, so a cut in a talking head is not heard.
//!
//! **Look-ahead.** Noise reduction and pitch change need sound from after the moment they play.
//! [`ClipChain`] reads that far ahead in the clip, as [`super::MasterBus`] does for the limiter:
//! nothing is delayed, and nothing else needs to know.
//!
//! Threading: owned by the provider, used on the feeder or export thread. Building or changing a
//! chain may allocate (like opening a reader); running one does not
//! (`tests/audio_fx_alloc.rs`). The output callback never sees any of this.

pub mod biquad;
pub mod denoise;
pub mod dynamics;
pub mod pitch;
pub mod voice;

use std::collections::HashMap;

use app_core::model::{ClipId, TrackId};
use app_core::{AudioFx, Time, TrackAudio};

use self::biquad::EqStage;
use self::denoise::Denoiser;
use self::dynamics::{CompressorStage, Ducker, EnhanceStage};
use self::pitch::PitchShifter;
use self::voice::VoiceStage;
use super::mix::MIX_CHUNK_FRAMES;
use super::sample_offset;

pub use self::denoise::NoiseMeter;

/// Chains unused for this many blocks are dropped (about 3 s of playback).
const IDLE_BLOCKS: u64 = 512;

/// Whether `time` is where a chain that expects `next` continues, to half a sample.
fn continues(next: Option<Time>, time: Time, rate: u32) -> bool {
    next.is_some_and(|next| {
        2 * (next - time).flicks().abs() < sample_offset(1, rate).flicks().max(1)
    })
}

/// The stages that work on the sound as it comes, without look-ahead.
#[derive(Debug)]
struct Inline {
    enhance: Option<EnhanceStage>,
    equalizer: EqStage,
    compressor: Option<CompressorStage>,
    voice: VoiceStage,
}

impl Inline {
    fn new(rate: u32) -> Self {
        Self {
            enhance: None,
            equalizer: EqStage::new(rate),
            compressor: None,
            voice: VoiceStage::new(rate),
        }
    }

    fn set(&mut self, fx: &AudioFx, rate: u32) {
        if fx.enhance > 0.0 {
            self.enhance
                .get_or_insert_with(|| EnhanceStage::new(rate))
                .set(fx.enhance);
        } else {
            self.enhance = None;
        }
        self.equalizer.set(&fx.equalizer);
        set_compressor(&mut self.compressor, fx.compressor, rate);
        self.voice.set(fx.voice);
    }

    fn reset(&mut self) {
        if let Some(enhance) = &mut self.enhance {
            enhance.reset();
        }
        self.equalizer.reset();
        if let Some(compressor) = &mut self.compressor {
            compressor.reset();
        }
        self.voice.reset();
    }

    fn process(&mut self, pcm: &mut [f32]) {
        if let Some(enhance) = &mut self.enhance {
            enhance.process(pcm);
        }
        self.equalizer.process(pcm);
        if let Some(compressor) = &mut self.compressor {
            compressor.process(pcm);
        }
        self.voice.process(pcm);
    }
}

fn set_compressor(
    stage: &mut Option<CompressorStage>,
    settings: Option<app_core::Compressor>,
    rate: u32,
) {
    match (settings, stage.as_mut()) {
        (Some(settings), Some(stage)) => stage.set(settings),
        (Some(settings), None) => *stage = Some(CompressorStage::new(settings, rate)),
        (None, _) => *stage = None,
    }
}

/// The effects of one clip.
#[derive(Debug)]
pub struct ClipChain {
    rate: u32,
    settings: AudioFx,
    denoiser: Option<Denoiser>,
    pitch: Option<PitchShifter>,
    inline: Inline,
    /// Timeline time of the next frame to come out.
    next: Option<Time>,
    used_block: u64,
}

impl ClipChain {
    fn new(rate: u32) -> Self {
        Self {
            rate,
            settings: AudioFx::default(),
            denoiser: None,
            pitch: None,
            inline: Inline::new(rate),
            next: None,
            used_block: 0,
        }
    }

    fn set(&mut self, fx: &AudioFx) {
        if self.settings == *fx {
            return;
        }
        let rate = self.rate;
        let latency = self.latency();
        if fx.denoises() {
            self.denoiser
                .get_or_insert_with(|| Denoiser::new(rate))
                .set(fx.denoise, &fx.noise_profile);
        } else {
            self.denoiser = None;
        }
        let semitones = fx.pitch_shift();
        if semitones != 0.0 {
            self.pitch
                .get_or_insert_with(|| PitchShifter::new(rate))
                .set(semitones);
        } else {
            self.pitch = None;
        }
        self.inline.set(fx, rate);
        self.settings.clone_from(fx);
        if self.latency() != latency {
            self.next = None; // The look-ahead changed: read it again.
        }
    }

    /// How many frames the chain reads ahead.
    pub fn latency(&self) -> usize {
        let denoiser = self.denoiser.as_ref().map(|_| Denoiser::latency(self.rate));
        let pitch = self
            .pitch
            .as_ref()
            .map(|_| PitchShifter::latency(self.rate));
        denoiser.unwrap_or(0) + pitch.unwrap_or(0)
    }

    fn look_ahead_stages(&mut self, pcm: &mut [f32]) {
        if let Some(denoiser) = &mut self.denoiser {
            denoiser.process(pcm);
        }
        if let Some(pitch) = &mut self.pitch {
            pitch.process(pcm);
        }
    }

    /// Writes the chain's output for `[time, time + out.len() / 2 frames)` into `out`. `read`
    /// fills its slice with the clip's sound from a timeline time on (silence past its end) and
    /// says whether there was any. Returns whether the clip sounds.
    fn run(
        &mut self,
        time: Time,
        out: &mut [f32],
        read: &mut dyn FnMut(Time, &mut [f32]) -> bool,
    ) -> bool {
        let rate = self.rate;
        let latency = self.latency();
        if self.next != Some(time) {
            if let Some(denoiser) = &mut self.denoiser {
                denoiser.reset();
            }
            if let Some(pitch) = &mut self.pitch {
                pitch.reset();
            }
            let mut scratch = [0.0f32; 2 * MIX_CHUNK_FRAMES];
            let mut done = 0;
            while done < latency {
                let n = (latency - done).min(MIX_CHUNK_FRAMES);
                let pcm = &mut scratch[..2 * n];
                read(time + sample_offset(done as i64, rate), pcm);
                self.look_ahead_stages(pcm);
                done += n;
            }
        }
        let sounds = read(time + sample_offset(latency as i64, rate), out);
        self.look_ahead_stages(out);
        self.inline.process(out);
        self.next = Some(time + sample_offset((out.len() / 2) as i64, rate));
        // Past the clip's end only the look-ahead still sounds.
        sounds || latency > 0
    }
}

/// The equaliser, compressor and ducking of one track.
#[derive(Debug)]
struct Strip {
    equalizer: EqStage,
    compressor: Option<CompressorStage>,
    ducker: Option<Ducker>,
    next: Option<Time>,
    used_block: u64,
}

/// The effect state of everything one [`super::PcmProvider`] plays. Compounds have a provider, and
/// so a rack, of their own.
#[derive(Debug, Default)]
pub struct FxRack {
    rate: u32,
    clips: HashMap<ClipId, ClipChain>,
    tracks: HashMap<TrackId, Strip>,
    block: u64,
}

impl FxRack {
    pub fn new() -> Self {
        Self::default()
    }

    /// Chains and strips alive (tests).
    pub fn len(&self) -> usize {
        self.clips.len() + self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// A mix at `rate` begins.
    pub fn begin_block(&mut self, rate: u32) {
        if self.rate != rate {
            self.rate = rate;
            self.clips.clear();
            self.tracks.clear();
        }
        self.block += 1;
        if self.block.is_multiple_of(IDLE_BLOCKS / 2) {
            let oldest = self.block.saturating_sub(IDLE_BLOCKS);
            self.clips.retain(|_, c| c.used_block >= oldest);
            self.tracks.retain(|_, t| t.used_block >= oldest);
        }
    }

    /// Runs the chain of `clip` for timeline `[time, ..)`; see [`ClipChain::run`]. `previous` is
    /// the clip that ends where this one starts, if any.
    pub fn run_clip(
        &mut self,
        clip: ClipId,
        fx: &AudioFx,
        previous: Option<ClipId>,
        time: Time,
        out: &mut [f32],
        read: &mut dyn FnMut(Time, &mut [f32]) -> bool,
    ) -> bool {
        let rate = self.rate;
        let expected = self.clips.get(&clip).and_then(|c| c.next);
        let mut taken = None;
        if !continues(expected, time, rate)
            && let Some(before) = previous.and_then(|p| self.clips.get_mut(&p))
            && continues(before.next, time, rate)
        {
            before.next = None;
            taken = Some(std::mem::replace(&mut before.inline, Inline::new(rate)));
        }
        let chain = self
            .clips
            .entry(clip)
            .or_insert_with(|| ClipChain::new(rate));
        chain.used_block = self.block;
        let continued = continues(chain.next, time, rate);
        // Rounding at rates that do not divide the flick must not look like a jump.
        chain.next = continued.then_some(time);
        if let Some(inline) = taken {
            chain.inline = inline;
            chain.inline.set(fx, rate);
        } else if !continued {
            chain.inline.reset();
        }
        chain.set(fx);
        chain.run(time, out, read)
    }

    /// Runs the strip of `track` on `pcm`, its mix of `[time, ..)` before volume and pan. `side`
    /// is the mix of the tracks whose speech turns this one down.
    pub fn run_track(
        &mut self,
        track: TrackId,
        settings: &TrackAudio,
        time: Time,
        side: &[f32],
        pcm: &mut [f32],
    ) {
        let rate = self.rate;
        let strip = self.tracks.entry(track).or_insert_with(|| Strip {
            equalizer: EqStage::new(rate),
            compressor: None,
            ducker: None,
            next: None,
            used_block: 0,
        });
        strip.used_block = self.block;
        strip.equalizer.set(&settings.equalizer);
        set_compressor(&mut strip.compressor, settings.compressor, rate);
        match (settings.duck(), strip.ducker.as_mut()) {
            (Some(duck), Some(ducker)) => ducker.set(duck),
            (Some(duck), None) => strip.ducker = Some(Ducker::new(duck, rate)),
            (None, _) => strip.ducker = None,
        }
        if !continues(strip.next, time, rate) {
            strip.equalizer.reset();
            if let Some(compressor) = &mut strip.compressor {
                compressor.reset();
            }
            if let Some(ducker) = &mut strip.ducker {
                ducker.reset();
            }
        }
        strip.equalizer.process(pcm);
        if let Some(compressor) = &mut strip.compressor {
            compressor.process(pcm);
        }
        if let Some(ducker) = &mut strip.ducker {
            ducker.process(side, pcm);
        }
        strip.next = Some(time + sample_offset((pcm.len() / 2) as i64, rate));
    }
}

/// Whether a track's strip has anything to run (its pan is part of the mix).
pub fn strip_runs(settings: &TrackAudio) -> bool {
    !settings.equalizer.is_neutral() || settings.compressor.is_some() || settings.duck().is_some()
}

#[cfg(test)]
mod tests;
