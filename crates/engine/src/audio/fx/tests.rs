//! The effects one by one, then inside the mixer.

use std::f64::consts::TAU;

use app_core::audio_fx::NOISE_BANDS;
use app_core::model::{Track, TrackKind};
use app_core::{
    AudioFx, Clip, Compressor, DuckSettings, Ducking, Equalizer, MediaId, Project, VoiceEffect,
    VoiceEffectKind,
};

use super::*;
use crate::audio::mix::tests::{audio_asset, audio_clip};
use crate::audio::mix::{PcmProvider, Voice, VoiceSource, mix_block};
use crate::audio::samples_before;

const SR: u32 = 48_000;

fn db(ratio: f64) -> f64 {
    20.0 * ratio.log10()
}

fn sine(frequency: f64, amplitude: f64, frames: usize, rate: u32) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let s = amplitude * (TAU * frequency * i as f64 / f64::from(rate)).sin();
            [s as f32; 2]
        })
        .collect()
}

/// White noise in `-amplitude..amplitude`, the channels independent.
fn noise(amplitude: f32, frames: usize, mut seed: u64) -> Vec<f32> {
    (0..2 * frames)
        .map(|_| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 40) as f32 / (1u64 << 23) as f32 - 1.0) * amplitude
        })
        .collect()
}

fn rms(pcm: &[f32]) -> f64 {
    let sum: f64 = pcm.iter().map(|&s| f64::from(s).powi(2)).sum();
    (sum / pcm.len() as f64).sqrt()
}

/// The amplitude of `frequency` in the left channel.
fn level_at(pcm: &[f32], frequency: f64, rate: u32) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    let frames = pcm.as_chunks::<2>().0;
    for (i, frame) in frames.iter().enumerate() {
        let phase = TAU * frequency * i as f64 / f64::from(rate);
        // A Hann window keeps other frequencies out.
        let w = 1.0 - (TAU * i as f64 / frames.len() as f64).cos();
        re += w * f64::from(frame[0]) * phase.cos();
        im += w * f64::from(frame[0]) * phase.sin();
    }
    2.0 * (re * re + im * im).sqrt() / frames.len() as f64
}

/// Plays `pcm` (timeline time 0 on) through the chain of one clip in blocks of `block` frames.
fn play(rack: &mut FxRack, fx: &AudioFx, pcm: &[f32], from: usize, block: usize) -> Vec<f32> {
    play_clip(rack, ClipId::NIL, None, fx, pcm, from, block)
}

fn play_clip(
    rack: &mut FxRack,
    clip: ClipId,
    previous: Option<ClipId>,
    fx: &AudioFx,
    pcm: &[f32],
    from: usize,
    block: usize,
) -> Vec<f32> {
    let frames = pcm.len() / 2;
    let mut out = vec![0.0; 2 * (frames - from)];
    for (i, chunk) in out.chunks_mut(2 * block).enumerate() {
        rack.begin_block(SR);
        let time = sample_offset((from + i * block) as i64, SR);
        rack.run_clip(clip, fx, previous, time, chunk, &mut |t, out| {
            let at = samples_before(t, SR) as usize;
            for (k, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                *frame = match pcm.get(2 * (at + k)..2 * (at + k) + 2) {
                    Some(s) => [s[0], s[1]],
                    None => [0.0; 2],
                };
            }
            at < frames
        });
    }
    out
}

#[test]
fn equaliser_bands_change_their_own_range() {
    let gain = |equalizer: Equalizer, frequency: f64| {
        let fx = AudioFx {
            equalizer,
            ..AudioFx::default()
        };
        let pcm = sine(frequency, 0.1, SR as usize, SR);
        let out = play(&mut FxRack::new(), &fx, &pcm, 0, 1_024);
        // Without the filter's start.
        db(rms(&out[9_600..]) / rms(&pcm[9_600..]))
    };
    let base = Equalizer::default();
    let cases = [
        (Equalizer { low: 6.0, ..base }, 30.0, 6.0),
        (Equalizer { low: 6.0, ..base }, 3_000.0, 0.0),
        (
            Equalizer {
                low_mid: -9.0,
                ..base
            },
            300.0,
            -9.0,
        ),
        (Equalizer { mid: 6.0, ..base }, 1_000.0, 6.0),
        (Equalizer { mid: 6.0, ..base }, 12_000.0, 0.0),
        (
            Equalizer {
                high_mid: 4.0,
                ..base
            },
            3_500.0,
            4.0,
        ),
        (Equalizer { high: -6.0, ..base }, 19_000.0, -6.0),
        (Equalizer { high: -6.0, ..base }, 300.0, 0.0),
        (
            Equalizer {
                low_cut: 100.0,
                ..base
            },
            100.0,
            -3.0,
        ),
        (
            Equalizer {
                low_cut: 100.0,
                ..base
            },
            2_000.0,
            0.0,
        ),
    ];
    for (equalizer, frequency, expected) in cases {
        let got = gain(equalizer, frequency);
        assert!(
            (got - expected).abs() < 0.5,
            "{equalizer:?} at {frequency} Hz: {got} dB"
        );
    }
}

#[test]
fn compressor_follows_its_curve_and_works_as_a_limiter() {
    let compress = |settings: Compressor, level_db: f64| {
        let fx = AudioFx {
            compressor: Some(settings),
            ..AudioFx::default()
        };
        // A square wave has a steady peak, so the detector's level is exact.
        let level = 10f64.powf(level_db / 20.0) as f32;
        let pcm: Vec<f32> = (0..2 * SR as usize)
            .map(|i| if i / 2 % 48 < 24 { level } else { -level })
            .collect();
        let out = play(&mut FxRack::new(), &fx, &pcm, 0, 1_024);
        db(rms(&out[out.len() / 2..]))
    };
    let settings = Compressor {
        threshold: -20.0,
        ratio: 4.0,
        makeup: 0.0,
        ..Compressor::default()
    };
    assert!((compress(settings, -40.0) + 40.0).abs() < 0.1, "below");
    // 12 dB above the threshold comes out 3 dB above it.
    assert!((compress(settings, -8.0) + 17.0).abs() < 0.2, "above");
    let louder = Compressor {
        makeup: 6.0,
        ..settings
    };
    assert!((compress(louder, -40.0) + 34.0).abs() < 0.1, "makeup");
    let limiter = Compressor {
        ratio: 20.0,
        ..settings
    };
    assert!(compress(limiter, 0.0) < -18.5, "limiter");
}

fn denoise(amount: f32, profile: Vec<f32>) -> AudioFx {
    AudioFx {
        denoise: amount,
        noise_profile: profile,
        ..AudioFx::default()
    }
}

/// With a profile far below the signal nothing is removed: the output is the input, in place.
#[test]
fn noise_reduction_reconstructs_what_is_not_noise() {
    let fx = denoise(1.0, vec![-200.0; NOISE_BANDS]);
    let pcm = noise(0.5, 20_000, 1);
    for block in [256, 1_000, 1_024] {
        let out = play(&mut FxRack::new(), &fx, &pcm, 0, block);
        let worst = out
            .iter()
            .zip(&pcm)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(worst < 1e-3, "blocks of {block}: {worst}");
    }
}

/// Half-second tones with half-second pauses, all under noise.
fn noisy_speech(seconds: usize) -> (Vec<f32>, Vec<f32>) {
    let frames = seconds * SR as usize;
    let mut clean = sine(500.0, 0.3, frames, SR);
    for (i, frame) in clean.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        if i / (SR as usize / 2) % 2 == 1 {
            *frame = [0.0; 2];
        }
    }
    let noise = noise(0.02, frames, 7);
    let noisy = clean.iter().zip(&noise).map(|(a, b)| a + b).collect();
    (clean, noisy)
}

#[test]
fn the_noise_profile_of_the_pauses_removes_the_noise_and_keeps_the_voice() {
    let (_, noisy) = noisy_speech(4);
    let mut meter = NoiseMeter::new(SR);
    meter.add(&noisy);
    let profile = meter.profile().expect("there are pauses");
    // White noise of 0.02 / sqrt(3) RMS over 24 kHz.
    let expected = db(0.02 / 3f64.sqrt()) - 10.0 * 24_000f64.log10();
    for level in &profile[4..NOISE_BANDS - 1] {
        assert!(
            (f64::from(*level) - expected).abs() < 2.0,
            "{level} dB/Hz instead of {expected}"
        );
    }
    let out = play(&mut FxRack::new(), &denoise(0.5, profile), &noisy, 0, 1_024);
    let half = SR as usize; // half a second, stereo
    let pause = 3 * half + half / 4..4 * half - half / 4;
    let tone = 2 * half + half / 4..3 * half - half / 4;
    let removed = db(rms(&out[pause.clone()]) / rms(&noisy[pause]));
    assert!(removed < -11.0, "noise in the pause: {removed} dB");
    let kept = db(level_at(&out[tone.clone()], 500.0, SR) / level_at(&noisy[tone], 500.0, SR));
    assert!(kept.abs() < 0.5, "tone: {kept} dB");
}

#[test]
fn sound_without_pauses_or_shorter_than_a_passage_has_no_profile() {
    let mut meter = NoiseMeter::new(SR);
    assert_eq!(meter.profile(), None);
    meter.add(&noise(0.2, 2_000, 1));
    assert_eq!(meter.profile(), None, "too short");
    meter.add(&noise(0.2, 3 * SR as usize, 1));
    assert_eq!(meter.profile(), None, "the same level all the time");
    let mut silent = NoiseMeter::new(SR);
    silent.add(&vec![0.0; 2 * SR as usize]);
    assert_eq!(silent.profile(), None, "digital silence");
}

fn pitched(semitones: f32) -> AudioFx {
    AudioFx {
        pitch: semitones,
        ..AudioFx::default()
    }
}

#[test]
fn pitch_moves_the_tone_and_keeps_level_and_length() {
    let pcm = sine(300.0, 0.3, SR as usize, SR);
    for semitones in [-12.0, -5.0, 3.0, 7.0, 12.0] {
        let out = play(&mut FxRack::new(), &pitched(semitones), &pcm, 0, 1_024);
        assert_eq!(out.len(), pcm.len());
        let middle = &out[SR as usize / 2..SR as usize * 3 / 2];
        let wanted = 300.0 * 2f64.powf(f64::from(semitones) / 12.0);
        let level = level_at(middle, wanted, SR);
        assert!(
            db(level / 0.3).abs() < 1.0,
            "{semitones}: {level} at {wanted} Hz"
        );
        let old = level_at(middle, 300.0, SR);
        assert!(old < 0.02, "{semitones}: {old} left at 300 Hz");
    }
}

/// A click-like burst stays where the picture has it.
#[test]
fn pitch_does_not_move_sounds_in_time() {
    let mut pcm = vec![0.0f32; 2 * SR as usize];
    let (at, len) = (24_000, 2_400);
    let burst = sine(400.0, 0.5, len, SR);
    pcm[2 * at..2 * (at + len)].copy_from_slice(&burst);
    let centre = |pcm: &[f32]| {
        let (mut energy, mut moment) = (0.0, 0.0);
        for (i, frame) in pcm.as_chunks::<2>().0.iter().enumerate() {
            let e = f64::from(frame[0]).powi(2);
            energy += e;
            moment += e * i as f64;
        }
        moment / energy
    };
    for semitones in [-8.0, -3.0, 4.0, 9.0] {
        let out = play(&mut FxRack::new(), &pitched(semitones), &pcm, 0, 512);
        let moved = (centre(&out) - centre(&pcm)) / 48.0;
        assert!(moved.abs() < 12.0, "{semitones}: {moved} ms");
    }
}

#[test]
fn voice_effects_change_the_sound_and_stay_in_bounds() {
    let pcm = sine(440.0, 0.5, SR as usize, SR);
    for kind in [
        VoiceEffectKind::Chipmunk,
        VoiceEffectKind::Monster,
        VoiceEffectKind::Robot,
        VoiceEffectKind::Telephone,
        VoiceEffectKind::Echo,
        VoiceEffectKind::Reverb,
    ] {
        for amount in [0.0, 0.5, 1.0] {
            let fx = AudioFx {
                voice: Some(VoiceEffect { kind, amount }),
                ..AudioFx::default()
            };
            let out = play(&mut FxRack::new(), &fx, &pcm, 0, 1_024);
            let change = db(rms(&out) / rms(&pcm));
            assert!(out.iter().all(|s| s.is_finite()));
            assert!(change.abs() < 6.0, "{kind:?} at {amount}: {change} dB");
            let difference: Vec<f32> = out.iter().zip(&pcm).map(|(a, b)| a - b).collect();
            let difference = rms(&difference) / rms(&pcm);
            if amount == 0.0 {
                assert!(difference < 1e-3, "{kind:?} at 0: {difference}");
            } else {
                assert!(difference > 0.05, "{kind:?} at {amount}: {difference}");
            }
        }
    }
}

#[test]
fn echo_and_reverb_ring_on_and_die_away() {
    let mut pcm = vec![0.0f32; 2 * 4 * SR as usize];
    let burst = sine(500.0, 0.5, 2_400, SR);
    pcm[..burst.len()].copy_from_slice(&burst);
    for kind in [VoiceEffectKind::Echo, VoiceEffectKind::Reverb] {
        let fx = AudioFx {
            voice: Some(VoiceEffect { kind, amount: 0.6 }),
            ..AudioFx::default()
        };
        let out = play(&mut FxRack::new(), &fx, &pcm, 0, 1_024);
        let second = SR as usize; // half a second, stereo
        assert!(
            rms(&out[second / 2..second * 3 / 2]) > 1e-3,
            "{kind:?} rings"
        );
        assert!(rms(&out[7 * second..]) < 1e-3, "{kind:?} dies away");
    }
}

/// Everything on: a seek into the middle ends up where uninterrupted playback is, and block sizes
/// do not matter.
#[test]
fn seeks_and_block_sizes_do_not_change_the_result() {
    let (_, noisy) = noisy_speech(3);
    let mut fx = denoise(0.4, vec![-90.0; NOISE_BANDS]);
    fx.equalizer.high = 3.0;
    fx.compressor = Some(Compressor::default());
    fx.enhance = 0.5;
    let whole = play(&mut FxRack::new(), &fx, &noisy, 0, 1_024);
    let small = play(&mut FxRack::new(), &fx, &noisy, 0, 256);
    assert_eq!(whole, small);
    let from = 40_000;
    let mut rack = FxRack::new();
    play(&mut rack, &fx, &noisy, 100_000, 1_024);
    let sought = play(&mut rack, &fx, &noisy, from, 1_024);
    // The envelopes have settled after 1 s.
    let settled = 2 * SR as usize;
    let difference: Vec<f32> = sought[settled..]
        .iter()
        .zip(&whole[2 * from + settled..])
        .map(|(a, b)| a - b)
        .collect();
    let difference = db(rms(&difference) / rms(&whole));
    assert!(difference < -40.0, "{difference} dB");
}

/// The amount changes the sound of a voice, not how loud it is.
#[test]
fn enhancement_keeps_the_level_of_speech() {
    // A voice's middle range at a usual level, -20 dBFS.
    let pcm = sine(700.0, 0.14, SR as usize, SR);
    let level = |enhance: f32| {
        let fx = AudioFx {
            enhance,
            ..AudioFx::default()
        };
        let out = play(&mut FxRack::new(), &fx, &pcm, 0, 1_024);
        db(rms(&out[SR as usize..]) / rms(&pcm[SR as usize..]))
    };
    for enhance in [0.25, 0.5, 0.75, 1.0] {
        assert!(
            level(enhance).abs() < 1.0,
            "{enhance}: {} dB",
            level(enhance)
        );
    }
}

/// A cut in the middle of a sentence is not heard: the second half goes on with the envelopes of
/// the first.
#[test]
fn a_clip_takes_over_the_state_of_the_one_before_it() {
    let pcm = sine(500.0, 0.5, SR as usize, SR);
    let fx = AudioFx {
        compressor: Some(Compressor {
            threshold: -30.0,
            ratio: 8.0,
            attack: 100.0,
            ..Compressor::default()
        }),
        ..AudioFx::default()
    };
    let cut = 24 * 1_024;
    let whole = play(&mut FxRack::new(), &fx, &pcm, 0, 1_024);
    let (a, b) = (ClipId::new(), ClipId::new());
    let mut rack = FxRack::new();
    play_clip(&mut rack, a, None, &fx, &pcm[..2 * cut], 0, 1_024);
    let second = play_clip(&mut rack, b, Some(a), &fx, &pcm, cut, 1_024);
    assert_eq!(second, whole[2 * cut..]);
}

#[test]
fn unused_chains_are_dropped() {
    let mut rack = FxRack::new();
    let pcm = sine(500.0, 0.5, 4_096, SR);
    play(&mut rack, &pitched(2.0), &pcm, 0, 1_024);
    assert_eq!(rack.len(), 1);
    for _ in 0..2 * IDLE_BLOCKS {
        rack.begin_block(SR);
    }
    assert!(rack.is_empty());
}

/// Every media plays its own PCM, from its start.
struct Files {
    rack: Option<Box<FxRack>>,
    files: Vec<(MediaId, Vec<f32>)>,
}

impl PcmProvider for Files {
    fn take_rack(&mut self) -> Option<Box<FxRack>> {
        self.rack.take()
    }

    fn put_rack(&mut self, rack: Box<FxRack>) {
        self.rack = Some(rack);
    }

    fn read(&mut self, voice: &Voice<'_>, out: &mut [f32]) -> bool {
        let VoiceSource::Media(asset) = voice.source else {
            return false;
        };
        let pcm = &self.files.iter().find(|f| f.0 == asset.id).unwrap().1;
        let at = 2 * samples_before(voice.source_time, SR) as usize;
        for (i, sample) in out.iter_mut().enumerate() {
            *sample = pcm.get(at + i).copied().unwrap_or(0.0);
        }
        true
    }
}

/// Music on "Audio 1" under a voice on a second track that speaks from 1 s to 2 s.
fn voice_over_music() -> (Project, Files) {
    let (music, voice) = (audio_asset(10), audio_asset(10));
    let whole = |media: MediaId, start: i64, seconds: i64| -> Clip {
        audio_clip(
            media,
            Time::from_seconds(start),
            Time::from_seconds(seconds),
            Time::ZERO,
        )
    };
    let mut project = Project::new("ducking");
    project.tracks[1].clips = vec![whole(music.id, 0, 5)];
    let mut second = Track::new(TrackKind::Audio, "Audio 2");
    second.clips = vec![whole(voice.id, 1, 1)];
    project.tracks.push(second);
    let files = vec![
        (music.id, sine(100.0, 0.2, 5 * SR as usize, SR)),
        (voice.id, sine(1_000.0, 0.2, SR as usize, SR)),
    ];
    project.media = vec![music, voice];
    let files = Files {
        rack: Some(Box::default()),
        files,
    };
    (project, files)
}

fn mix_from(project: &Project, files: &mut Files, from: f64, seconds: f64) -> Vec<f32> {
    let first = (from * f64::from(SR)) as i64;
    let mut out = vec![0.0; 2 * (seconds * f64::from(SR)) as usize];
    for (i, block) in out.chunks_mut(2 * 1_000).enumerate() {
        let start = sample_offset(first + 1_000 * i as i64, SR);
        mix_block(project, start, block.len() / 2, SR, files, block, None);
    }
    out
}

#[test]
fn music_goes_down_while_the_voice_speaks_and_comes_back() {
    let (mut project, mut files) = voice_over_music();
    let settings = DuckSettings {
        amount: 12.0,
        ..DuckSettings::default()
    };
    project.tracks[1].audio.ducking = Ducking::Duck(settings);
    let out = mix_from(&project, &mut files, 0.0, 5.0);
    let music = |from: f64, to: f64| {
        let at = |t: f64| 2 * (t * f64::from(SR)) as usize;
        db(level_at(&out[at(from)..at(to)], 100.0, SR) / 0.2)
    };
    assert!(music(0.2, 0.9).abs() < 0.1, "before");
    assert!((music(1.3, 1.9) + 12.0).abs() < 0.3, "{}", music(1.3, 1.9));
    assert!(music(3.4, 4.9).abs() < 0.3, "after: {}", music(3.4, 4.9));

    // Playback that starts inside the sentence starts turned down.
    files.rack = Some(Box::default());
    let inside = mix_from(&project, &mut files, 1.5, 0.2);
    let level = db(level_at(&inside, 100.0, SR) / 0.2);
    assert!((level + 12.0).abs() < 0.5, "{level}");

    // A track that is left out does not turn the music down; nor does a muted one.
    project.tracks[2].audio.ducking = Ducking::Ignore;
    let mut check = |project: &Project, what: &str| {
        files.rack = Some(Box::default());
        let out = mix_from(project, &mut files, 1.0, 1.0);
        let level = db(level_at(&out[SR as usize / 2..], 100.0, SR) / 0.2);
        assert!(level.abs() < 0.1, "{what}: {level}");
    };
    check(&project, "ignored");
    project.tracks[2].audio.ducking = Ducking::Trigger;
    project.tracks[2].muted = true;
    check(&project, "muted");
}

#[test]
fn a_track_strip_works_on_the_track_and_pan_moves_it() {
    let (mut project, mut files) = voice_over_music();
    project.tracks[2].muted = true;
    let plain = mix_from(&project, &mut files, 0.0, 1.0);
    let strip = &mut project.tracks[1].audio;
    strip.equalizer.low = 6.0;
    strip.pan = 1.0;
    let out = mix_from(&project, &mut files, 0.0, 1.0);
    let side = |pcm: &[f32], i: usize| -> Vec<f32> {
        pcm.as_chunks::<2>().0[4_800..]
            .iter()
            .map(|f| f[i])
            .collect()
    };
    assert!(side(&out, 0).iter().all(|&s| s == 0.0), "panned right");
    let gain = db(rms(&side(&out, 1)) / rms(&side(&plain, 1)));
    // 100 Hz is the middle of the shelf.
    assert!((gain - 3.0).abs() < 0.3, "{gain}");
}

/// The mixer feeds a clip's chain without gaps or repeats, up to the clip's last sample.
#[test]
fn a_chain_with_look_ahead_leaves_the_clip_in_place() {
    let (mut project, mut files) = voice_over_music();
    project.tracks[2].muted = true;
    project.tracks[1].clips[0].start = Time::from_seconds(1);
    project.tracks[1].clips[0].duration = Time::from_seconds(2);
    let plain = mix_from(&project, &mut files, 0.0, 4.0);
    let fx = &mut project.tracks[1].clips[0].audio.as_mut().unwrap().fx;
    *fx = denoise(1.0, vec![-200.0; NOISE_BANDS]);
    let out = mix_from(&project, &mut files, 0.0, 4.0);
    let worst = out
        .iter()
        .zip(&plain)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(worst < 1e-3, "{worst}");
}

#[test]
fn a_provider_without_a_rack_mixes_dry() {
    let (mut project, mut files) = voice_over_music();
    let plain = mix_from(&project, &mut files, 0.0, 2.0);
    let settings = Ducking::Duck(DuckSettings::default());
    project.tracks[1].audio.ducking = settings;
    project.tracks[2].clips[0].audio.as_mut().unwrap().fx = pitched(5.0);
    files.rack = None;
    assert_eq!(mix_from(&project, &mut files, 0.0, 2.0), plain);
}
