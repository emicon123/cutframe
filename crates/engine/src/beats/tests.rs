//! Onsets of made-up music, and the beats the tracker finds in them.

use std::f32::consts::TAU;

use app_core::beats::detect_beats;

use super::*;

const RATE: f32 = SPEECH_SAMPLE_RATE as f32;

/// White noise in -1..1, the same on every run.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1 << 23) as f32 - 1.0
    }
}

/// Adds `sound(seconds since it started)` for `length` seconds from `at`.
fn add(out: &mut [f32], at: f32, length: f32, mut sound: impl FnMut(f32) -> f32) {
    let first = (at * RATE).ceil() as usize;
    for (i, sample) in out.iter_mut().enumerate().skip(first) {
        let t = i as f32 / RATE - at;
        if t > length {
            break;
        }
        *sample += sound(t);
    }
}

fn kick(out: &mut [f32], at: f32) {
    // 120 Hz falling to 50 Hz.
    add(out, at, 0.3, |t| {
        let phase = 50.0 * t + 70.0 * 0.03 * (1.0 - (-t / 0.03).exp());
        0.7 * (-t / 0.09).exp() * (TAU * phase).sin()
    });
}

fn snare(out: &mut [f32], at: f32, noise: &mut Noise) {
    add(out, at, 0.2, |t| 0.4 * (-t / 0.05).exp() * noise.next());
}

fn hat(out: &mut [f32], at: f32, noise: &mut Noise) {
    let mut last = 0.0;
    add(out, at, 0.05, |t| {
        let now = noise.next();
        let high = now - last;
        last = now;
        0.1 * (-t / 0.015).exp() * high
    });
}

/// `seconds` of a pop beat: kick on 1 and 3, snare on 2 and 4, hats on the eighths, a held chord
/// that changes every bar and off-beat bass notes. The first beat is at `first`.
fn pop(bpm: f32, first: f32, seconds: f32) -> (Vec<f32>, Vec<f32>) {
    let mut noise = Noise(7);
    let mut out = vec![0.0; (seconds * RATE) as usize];
    let beat = 60.0 / bpm;
    let mut beats = Vec::new();
    for i in 0.. {
        let at = first + beat * i as f32;
        if at >= seconds {
            break;
        }
        beats.push(at);
        if i % 2 == 0 {
            kick(&mut out, at);
        } else {
            snare(&mut out, at, &mut noise);
        }
        hat(&mut out, at, &mut noise);
        hat(&mut out, at + beat / 2.0, &mut noise);
        let root = [110.0, 87.3, 130.8, 98.0][i / 4 % 4];
        add(&mut out, at + beat / 2.0, beat * 0.4, |t| {
            0.15 * (TAU * root / 2.0 * t).sin() * (t / 0.01).min(1.0)
        });
        if i % 4 == 0 {
            add(&mut out, at, beat * 4.0, |t| {
                let chord = [2.0, 2.5, 3.0].map(|r| (TAU * root * r * t).sin());
                0.05 * chord.iter().sum::<f32>() * (t / 0.05).min(1.0)
            });
        }
    }
    for sample in &mut out {
        *sample = (*sample + 0.002 * noise.next()).clamp(-1.0, 1.0);
    }
    (out, beats)
}

fn onsets(samples: &[f32], block: usize) -> Vec<f32> {
    let mut meter = OnsetMeter::new();
    samples.chunks(block).for_each(|b| meter.push(b));
    meter.finish()
}

fn seconds(t: app_core::Time) -> f32 {
    t.as_seconds_f64() as f32
}

#[test]
fn there_is_one_value_per_10_ms_whatever_the_blocks() {
    let (samples, _) = pop(120.0, 0.0, 2.005);
    let whole = onsets(&samples, samples.len());
    assert_eq!(whole.len(), 201);
    assert_eq!(onsets(&samples, 333), whole);
    assert!(onsets(&[], 1).is_empty());
}

#[test]
fn an_onset_is_where_the_sound_starts() {
    for at in [0.5, 0.5037, 0.5071] {
        let mut samples = vec![0.0; 16_000];
        kick(&mut samples, at);
        let strength = onsets(&samples, 1_000);
        let peak = (0..strength.len()).max_by(|&a, &b| strength[a].total_cmp(&strength[b]));
        let off = peak.unwrap() as f32 / 100.0 - at;
        assert!(off.abs() <= 0.010, "kick at {at}: {off}");
    }
}

/// The accuracy the feature promises: within one frame, here of 60 fps video (16.7 ms).
#[test]
fn the_beats_of_a_120_bpm_track_are_within_one_frame() {
    for (bpm, first) in [
        (120.0, 0.0),
        (120.0, 0.237),
        (96.0, 0.4),
        (128.0, 0.1),
        (145.0, 0.3),
    ] {
        let (samples, beats) = pop(bpm, first, 40.0);
        let found: Vec<f32> = detect_beats(&onsets(&samples, 1_600))
            .into_iter()
            .map(seconds)
            .collect();
        for beat in beats.iter().filter(|&&b| (1.0..39.0).contains(&b)) {
            let off = found.iter().map(|f| (f - beat).abs()).fold(1.0, f32::min);
            assert!(off < 1.0 / 60.0, "{bpm} BPM: beat {beat} is {off} s off");
        }
        assert!(found.len() <= beats.len(), "{bpm} BPM: no beats in between");
    }
}

#[test]
fn noise_has_no_beat() {
    let mut noise = Noise(3);
    let samples: Vec<f32> = (0..30 * 16_000).map(|_| 0.3 * noise.next()).collect();
    assert_eq!(detect_beats(&onsets(&samples, 1_600)), []);
}
