use std::f32::consts::TAU;

use super::*;

/// A repeatable stream of numbers in -1..1.
struct Random(u32);

impl Random {
    fn next(&mut self) -> f32 {
        // xorshift32
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// Something like speech: buzzing and hissing syllables of random pitch, length and loudness.
fn talk(seconds: usize, seed: u32) -> Vec<f32> {
    let mut random = Random(seed);
    let mut wave = Vec::with_capacity(seconds * RATE);
    while wave.len() < seconds * RATE {
        let length = (RATE as f32 * (0.14 + 0.08 * random.next())) as usize;
        let (pitch, colour) = (
            140.0 + 50.0 * random.next(),
            1_500.0 + 1_000.0 * random.next(),
        );
        let (level, hiss) = (0.5 + 0.5 * random.next(), random.next() > 0.3);
        for i in 0..length {
            let at = i as f32 / RATE as f32;
            let shape = (TAU * 0.5 * i as f32 / length as f32).sin() * level;
            let voice = (TAU * pitch * at).sin().signum() * (0.6 + 0.4 * (TAU * colour * at).sin());
            wave.push(shape * if hiss { random.next() } else { voice });
        }
        let pause = (RATE as f32 * 0.1 * (1.0 + random.next())) as usize;
        wave.extend(std::iter::repeat_n(0.0, pause));
    }
    wave.truncate(seconds * RATE);
    wave
}

fn sound(wave: &[f32]) -> SyncSound {
    let peak = wave.iter().fold(1e-6f32, |peak, s| peak.max(s.abs()));
    let quantised = wave.iter().map(|s| (s / peak * 16_000.0) as i16);
    SyncSound::new(quantised.collect())
}

/// What a camera across the room hears: echo, noise as loud as `noise` times the voice, a dull
/// microphone.
fn from_afar(wave: &[f32], noise: f32) -> Vec<f32> {
    let mut random = Random(99);
    let power = (wave.iter().map(|s| s * s).sum::<f32>() / wave.len() as f32).sqrt();
    let mut before = 0.0;
    let mut out = Vec::with_capacity(wave.len());
    for i in 0..wave.len() {
        let echo = |ms: usize| i.checked_sub(ms * RATE / 1_000).map_or(0.0, |i| wave[i]);
        let heard = wave[i] + 0.6 * echo(23) + 0.5 * echo(41) + 0.4 * echo(97) + 0.3 * echo(180);
        // Evenly spread numbers have a deviation of 1 / √3.
        before = 0.4 * before + 0.6 * (heard + noise * power * 1.73 * random.next());
        out.push(before);
    }
    out
}

fn find(fixed: &[f32], moving: &[f32]) -> Option<SyncMatch> {
    find_offset(&sound(fixed), &sound(moving), &AtomicBool::new(false)).unwrap()
}

#[track_caller]
fn assert_offset(found: Option<SyncMatch>, seconds: f64) {
    let found = found.expect("a match");
    let off = (found.offset.as_seconds_f64() - seconds).abs();
    assert!(off < 0.001, "{found:?} is {off} s off {seconds}");
}

#[test]
fn a_recorder_that_ran_first_is_found_in_a_noisy_distant_camera() {
    let voice = talk(60, 1);
    let camera = from_afar(&voice[20 * RATE..50 * RATE], 1.0);
    // The recorder starts 12.345 s before the camera and stops after it.
    let recorder = &voice[(7.655 * RATE as f64) as usize..];
    assert_offset(find(&camera, recorder), -12.345);
    // The other way round the sign changes.
    assert_offset(find(recorder, &camera), 12.345);
}

#[test]
fn short_clips_and_short_overlaps_are_found() {
    let voice = talk(60, 2);
    let camera = from_afar(&voice, 0.5);
    let four_seconds = &voice[31 * RATE..35 * RATE];
    assert_offset(find(&camera, four_seconds), 31.0);
    // The recorder starts 5 s before the camera stops.
    assert_offset(find(&camera[..30 * RATE], &voice[25 * RATE..]), 25.0);
}

#[test]
fn unrelated_silent_and_very_short_sounds_do_not_match() {
    let voice = talk(60, 3);
    assert_eq!(find(&from_afar(&voice, 0.1), &talk(60, 4)), None);
    assert_eq!(find(&voice, &vec![0.0; 30 * RATE]), None);
    assert_eq!(find(&voice, &voice[10 * RATE..11 * RATE]), None);
    assert_eq!(find(&voice, &[]), None);
    let hum = |from: usize| -> Vec<f32> {
        // In `f64`: the rounding of `f32` would be a noise both have in common.
        let sample = |i| (std::f64::consts::TAU * 200.0 * i as f64 / RATE as f64).sin() as f32;
        (from..from + 20 * RATE).map(sample).collect()
    };
    assert_eq!(find(&hum(0), &hum(777)), None);
}

/// Every bar of the music resembles the others; only the waves tell which one it is.
#[test]
fn the_right_bar_of_steady_music_is_found() {
    let mut random = Random(5);
    let beat = RATE / 2;
    let mut music = vec![0.0f32; 60 * RATE];
    for start in (0..music.len()).step_by(beat) {
        let (level, note) = (0.8 + 0.2 * random.next(), 300.0 + 100.0 * random.next());
        for (i, out) in music[start..].iter_mut().take(beat).enumerate() {
            let at = i as f32 / RATE as f32;
            *out = level * (-at / 0.05).exp() * random.next()
                + 0.5 * (-at / 0.3).exp() * (TAU * note * at).sin();
        }
    }
    let camera = from_afar(&music[20 * RATE..50 * RATE], 0.3);
    assert_offset(find(&camera, &music[10 * RATE..]), -10.0);
}

/// A recorder whose clock is 100 ppm fast is 30 ms off at both ends of ten minutes, not 60 ms at
/// one of them.
#[test]
fn clocks_that_drift_apart_meet_in_the_middle() {
    let voice = talk(600, 6);
    let recorder: Vec<f32> = (0..(voice.len() as f64 / 1.0001) as usize)
        .map(|i| {
            let at = i as f64 * 1.0001;
            let (from, part) = (at as usize, at.fract() as f32);
            voice[from] * (1.0 - part) + voice.get(from + 1).map_or(0.0, |next| next * part)
        })
        .collect();
    let found = find(&from_afar(&voice, 0.3), &recorder);
    assert_offset(found, 0.03);
    let drift = found.unwrap().drift.as_seconds_f64();
    assert!((drift - 0.03).abs() < 0.001, "{drift}");
}

#[test]
fn a_cancelled_search_stops() {
    let voice = sound(&talk(10, 7));
    let found = find_offset(&voice, &voice, &AtomicBool::new(true));
    assert!(matches!(found, Err(Cancelled)));
}

#[test]
fn listening_halves_the_rate_whatever_the_blocks() {
    let project = Project::new("Empty");
    let none = SyncSound::listen(&project, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
    assert!(none.wave.is_empty());
    assert_eq!(crate::audio::mix::MIX_CHUNK_FRAMES % 2, 0);
}
