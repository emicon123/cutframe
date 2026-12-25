use std::f64::consts::TAU;

use app_core::{Clip, Compressor, Time};

use super::*;
use crate::audio::loudness::measure_with;
use crate::audio::loudness::tests::Peaky;
use crate::audio::mix::Voice;
use crate::audio::mix::tests::{audio_asset, audio_clip};

fn seconds(media: app_core::MediaId, start: i64, duration: i64) -> Clip {
    let duration = Time::from_seconds(duration);
    audio_clip(media, Time::from_seconds(start), duration, Time::ZERO)
}

/// Speech over hiss: a 440 Hz tone for every other second, quiet noise all the time.
struct Speech {
    rack: Option<Box<super::super::FxRack>>,
}

impl PcmProvider for Speech {
    fn take_rack(&mut self) -> Option<Box<super::super::FxRack>> {
        self.rack.take()
    }

    fn put_rack(&mut self, rack: Box<super::super::FxRack>) {
        self.rack = Some(rack);
    }

    fn read(&mut self, voice: &Voice<'_>, out: &mut [f32]) -> bool {
        let rate = voice.sample_rate;
        let start = samples_before(voice.source_time, rate);
        for (i, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let k = start + i as i64;
            let hash = (k as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let hash = (hash ^ (hash >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            let hiss = 0.004 * ((hash >> 40) as f64 / f64::from(1u32 << 23) - 1.0);
            let speaks = k / i64::from(rate) % 2 == 0;
            let tone = (TAU * 440.0 * k as f64 / f64::from(rate)).sin();
            *frame = [(hiss + if speaks { 0.2 * tone } else { 0.0 }) as f32; 2];
        }
        true
    }
}

fn speech() -> Speech {
    Speech {
        rack: Some(Box::default()),
    }
}

/// Two clips on a loud, muted track with a strip.
fn project() -> (Project, Clip, Clip) {
    let asset = audio_asset(60);
    let mut project = Project::new("clips");
    let (first, second) = (seconds(asset.id, 0, 8), seconds(asset.id, 8, 8));
    let track = &mut project.tracks[1];
    track.clips = vec![first.clone(), second.clone()];
    track.volume = 3.0;
    track.muted = true;
    track.audio.compressor = Some(Compressor::default());
    project.master_volume = 0.25;
    project.media = vec![asset];
    (project, first, second)
}

fn normalize(project: &Project, clip: &Clip, target: f32) -> Option<Normalized> {
    let cancel = AtomicBool::new(false);
    let progress = &mut |_, _| {};
    normalize_clip_with(project, clip.id, target, &mut speech(), progress, &cancel).unwrap()
}

/// The loudness of `clip` as it is.
fn loudness(project: &Project, clip: &Clip) -> Option<f32> {
    let solo = solo(project, clip.id)?;
    let cancel = AtomicBool::new(false);
    let rate = solo.settings.sample_rate;
    let measured = measure_with(&solo, rate, &mut speech(), &mut |_, _| {}, &cancel);
    measured.unwrap().integrated
}

fn noise(project: &Project, clip: &Clip) -> Option<Vec<f32>> {
    let cancel = AtomicBool::new(false);
    clip_noise_with(project, clip.id, &mut speech(), &mut |_, _| {}, &cancel).unwrap()
}

#[test]
fn a_clip_is_measured_with_its_own_volume_alone() {
    let (mut project, first, second) = project();
    let base = loudness(&project, &first).expect("a loudness");
    // The tone is -14 dBFS on both channels for half of the time (the gate drops the pauses).
    assert!((-18.0..=-13.0).contains(&base), "{base}");
    assert!((loudness(&project, &second).unwrap() - base).abs() < 0.2);
    let audio = project.tracks[1].clips[0].audio.as_mut().unwrap();
    audio.volume.value = 0.5;
    audio.fade_in = Time::from_seconds(4);
    let halved = loudness(&project, &first).unwrap();
    assert!((halved - base + 6.02).abs() < 0.2, "{halved} vs {base}");
    // Scaled by the factor, it lands on the target.
    let factor = normalize(&project, &first, -20.0).unwrap().master_volume;
    let audio = project.tracks[1].clips[0].audio.as_mut().unwrap();
    audio.volume.value *= factor;
    assert!((loudness(&project, &first).unwrap() + 20.0).abs() < 0.4);
}

/// The limiter takes level back from a clip turned up into it; the factor makes up for that.
#[test]
fn a_clip_reaches_the_target_behind_the_limiter() {
    let cancel = AtomicBool::new(false);
    let (mut project, first, _) = project();
    let mut factor = |limiter: bool| {
        project.master_limiter = limiter;
        let progress = &mut |_, _| {};
        let found = normalize_clip_with(&project, first.id, -9.5, &mut Peaky, progress, &cancel);
        let found = found.unwrap().expect("a loudness");
        assert!((found.integrated + 9.5).abs() <= 0.5, "{found:?}");
        // The clip with its new volume, measured as an export would play it.
        let mut solo = solo(&project, first.id).unwrap();
        solo.tracks[0].clips[0].audio.as_mut().unwrap().volume.value = found.master_volume;
        let rate = solo.settings.sample_rate;
        let played = measure_with(&solo, rate, &mut Peaky, progress, &cancel).unwrap();
        let played = played.integrated.unwrap();
        assert!((played + 9.5).abs() <= 0.5, "{played}");
        found.master_volume
    };
    let (limited, free) = (factor(true), factor(false));
    assert!(limited > 1.05 * free, "{limited} vs {free}");
}

#[test]
fn a_clip_is_not_turned_up_beyond_the_volume_range() {
    let (mut project, first, _) = project();
    let volume = &mut project.tracks[1].clips[0].audio.as_mut().unwrap().volume;
    volume.value = 0.01;
    // -40 dB below, 52 dB of room up to the largest volume.
    let found = normalize(&project, &first, -20.0).unwrap();
    assert!((found.integrated + 20.0).abs() <= 0.5, "{found:?}");
    project.tracks[1].clips[0]
        .audio
        .as_mut()
        .unwrap()
        .volume
        .value = 3.0;
    let found = normalize(&project, &first, -1.0).unwrap();
    assert!(found.master_volume <= MAX_VOLUME / 3.0 + 1e-6, "{found:?}");
}

#[test]
fn silence_and_unknown_clips_have_no_loudness() {
    let (mut project, first, second) = project();
    project.tracks[1].clips[0]
        .audio
        .as_mut()
        .unwrap()
        .volume
        .value = 0.0;
    assert_eq!(normalize(&project, &first, -14.0), None);
    project.tracks[1].clips[1].audio = None;
    assert_eq!(normalize(&project, &second, -14.0), None);
    assert_eq!(noise(&project, &second), None);
    project.tracks[1].clips.pop();
    assert_eq!(normalize(&project, &second, -14.0), None);
}

#[test]
fn the_noise_of_the_pauses_is_learned_whatever_the_volume() {
    let (mut project, first, _) = project();
    let profile = noise(&project, &first).expect("a profile");
    assert_eq!(profile.len(), app_core::audio_fx::NOISE_BANDS);
    let audio = project.tracks[1].clips[0].audio.as_mut().unwrap();
    audio.volume.value = 0.1;
    audio.pan = 1.0;
    audio.fx.denoise = 1.0;
    audio.fx.noise_profile = profile.clone();
    assert_eq!(noise(&project, &first), Some(profile));
}

#[test]
fn cancelling_stops_the_measurement() {
    let (project, first, _) = project();
    let cancel = AtomicBool::new(true);
    let progress = &mut |_, _| {};
    assert!(
        normalize_clip_with(&project, first.id, -14.0, &mut speech(), progress, &cancel).is_err()
    );
    assert!(clip_noise_with(&project, first.id, &mut speech(), progress, &cancel).is_err());
}
