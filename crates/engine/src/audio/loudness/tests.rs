//! The loudness meter against the EBU reference cases that can be synthesised (audio-polish.md
//! §9): EBU Tech 3341 (2023) Table 1 cases 1-5, 9, 12 and 15-19, EBU Tech 3342 (2023) Table 1
//! cases 1-4. Levels and durations as published; the tone is 1000 Hz stereo, in phase.

use std::sync::atomic::AtomicBool;

use app_core::{Clip, MediaAsset, Project, Time};

use super::*;
use crate::audio::mix::tests::{audio_asset, audio_clip};
use crate::audio::mix::{PcmProvider, Voice};

const SR: u32 = 48_000;

/// `(seconds, dBFS)` segments of a 1 kHz stereo tone, continuous in phase.
fn tones(segments: &[(f64, f64)]) -> Vec<f32> {
    let mut out = Vec::new();
    let mut k = 0u64;
    for &(seconds, dbfs) in segments {
        let amplitude = 10f64.powf(dbfs / 20.0);
        let frames = (seconds * f64::from(SR)).round() as u64;
        for _ in 0..frames {
            let v = (amplitude
                * (2.0 * std::f64::consts::PI * 1_000.0 * k as f64 / f64::from(SR)).sin())
                as f32;
            out.extend([v, v]);
            k += 1;
        }
    }
    out
}

fn measure(stereo: &[f32]) -> LoudnessMeter {
    let mut meter = LoudnessMeter::new(SR);
    // In feeder-sized blocks.
    for block in stereo.chunks(2 * 256) {
        meter.add(block);
    }
    meter
}

fn assert_close(value: Option<f32>, expected: f32, tolerance: f32, what: &str) {
    let value = value.unwrap_or_else(|| panic!("{what}: no value"));
    assert!(
        (value - expected).abs() <= tolerance,
        "{what}: {value:.2} vs {expected:.1} ±{tolerance}"
    );
}

#[test]
fn tech_3341_cases_1_and_2_steady_tones() {
    for (dbfs, expected) in [(-23.0, -23.0), (-33.0, -33.0)] {
        let meter = measure(&tones(&[(20.0, dbfs)]));
        let live = meter.live();
        assert_close(live.momentary, expected, 0.1, "M");
        assert_close(live.short_term, expected, 0.1, "S");
        assert_close(live.integrated, expected, 0.1, "I");
        assert_close(
            meter.measurement().integrated,
            expected,
            0.1,
            "measurement I",
        );
    }
}

#[test]
fn tech_3341_cases_3_to_5_gating() {
    for (case, segments) in [
        (3, vec![(10.0, -36.0), (60.0, -23.0), (10.0, -36.0)]),
        (
            4,
            vec![
                (10.0, -72.0),
                (10.0, -36.0),
                (60.0, -23.0),
                (10.0, -36.0),
                (10.0, -72.0),
            ],
        ),
        (5, vec![(20.0, -26.0), (20.1, -20.0), (20.0, -26.0)]),
    ] {
        let meter = measure(&tones(&segments));
        assert_close(
            meter.measurement().integrated,
            -23.0,
            0.1,
            &format!("case {case}"),
        );
    }
}

/// Case 9: S constant after 3 s; case 12: M constant after 1 s (read every 100 ms).
#[test]
fn tech_3341_cases_9_and_12_window_lengths() {
    for (case, segments, settle, short_term) in [
        (9, [(1.34, -20.0), (1.66, -30.0)], 3.0, true),
        (12, [(0.18, -20.0), (0.22, -30.0)], 1.0, false),
    ] {
        let repeats = if short_term { 5 } else { 25 };
        let signal: Vec<f32> = (0..repeats).flat_map(|_| tones(&segments)).collect();
        let mut meter = LoudnessMeter::new(SR);
        let step = 2 * SR as usize / 10;
        for (i, block) in signal.chunks(step).enumerate() {
            meter.add(block);
            let t = (i + 1) as f64 * 0.1;
            if t >= settle + 0.05 {
                let live = meter.live();
                let value = if short_term {
                    live.short_term
                } else {
                    live.momentary
                };
                assert_close(value, -23.0, 0.1, &format!("case {case} at {t:.1} s"));
            }
        }
    }
}

/// Cases 15-19: true peak within +0.2 / −0.4 dB.
#[test]
fn tech_3341_cases_15_to_19_true_peak() {
    for (case, divisor, amplitude, phase_deg, expected) in [
        (15, 4.0, 0.5, 0.0, -6.0),
        (16, 4.0, 0.5, 45.0, -6.0),
        (17, 6.0, 0.5, 60.0, -6.0),
        (18, 8.0, 0.5, 67.5, -6.0),
        (19, 4.0, 1.41, 45.0, 3.0),
    ] {
        let phase = f64::to_radians(phase_deg);
        let frames = SR as usize;
        let fade = SR as usize / 100;
        let signal: Vec<f32> = (0..frames)
            .flat_map(|k| {
                let taper = (k.min(frames - 1 - k) as f64 / fade as f64).min(1.0);
                let v = (taper
                    * amplitude
                    * (2.0 * std::f64::consts::PI * k as f64 / divisor + phase).sin())
                    as f32;
                [v, v]
            })
            .collect();
        let peak = measure(&signal).measurement().true_peak.unwrap();
        assert!(
            (expected - 0.4..=expected + 0.2).contains(&peak),
            "case {case}: {peak:.2} dBTP vs {expected}"
        );
    }
}

/// EBU Tech 3342 Table 1 cases 1-4: LRA within ±1 LU.
#[test]
fn tech_3342_cases_1_to_4_loudness_range() {
    for (case, levels, expected) in [
        (1, vec![-20.0, -30.0], 10.0),
        (2, vec![-20.0, -15.0], 5.0),
        (3, vec![-40.0, -20.0], 20.0),
        (4, vec![-50.0, -35.0, -20.0, -35.0, -50.0], 15.0),
    ] {
        let segments: Vec<(f64, f64)> = levels.iter().map(|&l| (20.0, l)).collect();
        let meter = measure(&tones(&segments));
        assert_close(
            meter.measurement().range,
            expected,
            1.0,
            &format!("LRA case {case}"),
        );
    }
}

#[test]
fn silence_has_no_values_and_maxima_are_tracked() {
    let meter = measure(&vec![0.0; 2 * SR as usize * 4]);
    assert_eq!(meter.live(), LiveLoudness::default());
    assert_eq!(meter.measurement(), LoudnessMeasurement::default());

    let mut meter = measure(&tones(&[(4.0, -30.0), (4.0, -20.0), (4.0, -30.0)]));
    let m = meter.measurement();
    assert_close(m.max_momentary, -20.0, 0.1, "max M");
    assert_close(m.max_short_term, -20.0, 0.1, "max S");
    meter.reset();
    assert_eq!(meter.measurement(), LoudnessMeasurement::default());
}

#[test]
fn a_reading_every_100_ms() {
    let mut meter = LoudnessMeter::new(SR);
    let block = vec![0.1f32; 2 * 256];
    let mut readings = 0;
    for _ in 0..(SR as usize / 256) {
        readings += usize::from(meter.add(&block));
    }
    // 187 blocks of 256 = 47,872 frames: 9 whole 100 ms steps.
    assert_eq!(readings, 9);
}

#[test]
fn suggested_master_volumes() {
    assert_eq!(suggested_master_volume(1.0, None), None);
    assert_eq!(suggested_master_volume(1.0, Some(-14.5)), None, "on target");
    assert_eq!(suggested_master_volume(1.0, Some(-13.2)), None, "on target");
    let quieter = suggested_master_volume(1.0, Some(-20.0)).unwrap();
    assert!((quieter - 1.995).abs() < 0.01, "{quieter}");
    assert_eq!(
        suggested_master_volume(1.0, Some(-40.0)),
        Some(4.0),
        "clamped"
    );
    let louder = suggested_master_volume(0.5, Some(-8.0)).unwrap();
    assert!((louder - 0.5 * 10f32.powf(-0.3)).abs() < 1e-4, "{louder}");
}

/// A 1 kHz sine at −23 dBFS for every voice.
struct Tone;

impl PcmProvider for Tone {
    fn read(&mut self, voice: &Voice<'_>, out: &mut [f32]) -> bool {
        let k0 = crate::audio::samples_before(voice.source_time, voice.sample_rate);
        let amplitude = 10f64.powf(-23.0 / 20.0);
        for (i, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let k = (k0 + i as i64) as f64;
            let v = (amplitude
                * (2.0 * std::f64::consts::PI * 1_000.0 * k / f64::from(voice.sample_rate)).sin())
                as f32;
            *frame = [v, v];
        }
        true
    }
}

#[test]
fn the_whole_timeline_is_measured_through_the_master_stage() {
    let asset: MediaAsset = audio_asset(60);
    let clip: Clip = audio_clip(asset.id, Time::ZERO, Time::from_seconds(20), Time::ZERO);
    let mut project = Project::new("loudness");
    project.media.push(asset);
    project.tracks[1].clips = vec![clip];
    let cancel = AtomicBool::new(false);
    let mut last = (0, 0);
    let measured = measure_with(
        &project,
        SR,
        &mut Tone,
        &mut |done, total| last = (done, total),
        &cancel,
    )
    .unwrap();
    assert_close(measured.integrated, -23.0, 0.1, "I");
    assert_eq!(last, (20 * u64::from(SR), 20 * u64::from(SR)));
    assert!(measured.range.unwrap() < 0.5);

    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        measure_with(&project, SR, &mut Tone, &mut |_, _| {}, &cancel),
        Err(Cancelled)
    );
}

fn seconds(media: app_core::MediaId, start: i64, duration: i64) -> Clip {
    let duration = Time::from_seconds(duration);
    audio_clip(media, Time::from_seconds(start), duration, Time::ZERO)
}

/// A voice-like tone: 1 kHz in bursts with rare peaks four times as loud, so the limiter works.
pub(in crate::audio) struct Peaky;

impl PcmProvider for Peaky {
    fn read(&mut self, voice: &Voice<'_>, out: &mut [f32]) -> bool {
        let start = crate::audio::samples_before(voice.source_time, voice.sample_rate);
        for (i, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let k = start + i as i64;
            let phase = 2.0 * std::f64::consts::PI * 1_000.0 * k as f64 / f64::from(SR);
            let amplitude = if k % 24_000 < 480 { 0.4 } else { 0.1 };
            *frame = [(amplitude * phase.sin()) as f32; 2];
        }
        true
    }
}

fn normalized(project: &Project, target: f32) -> Option<Normalized> {
    let cancel = AtomicBool::new(false);
    let max = MAX_SUGGESTED_MASTER;
    normalize_with(project, target, max, &mut Peaky, &mut |_, _| {}, &cancel).unwrap()
}

#[test]
fn a_timeline_lands_on_every_target_through_the_limiter() {
    let asset = audio_asset(60);
    let mut project = Project::new("normalise");
    project.tracks[1].clips = vec![seconds(asset.id, 0, 10)];
    project.media = vec![asset];
    for limiter in [true, false] {
        project.master_limiter = limiter;
        for target in [-14.0, -16.0, -23.0] {
            let found = normalized(&project, target).expect("a loudness");
            assert_close(Some(found.integrated), target, 0.5, "reported");
            // What an export of the project with that volume measures.
            let mut applied = project.clone();
            applied.master_volume = found.master_volume;
            let cancel = AtomicBool::new(false);
            let export = measure_with(&applied, SR, &mut Peaky, &mut |_, _| {}, &cancel).unwrap();
            assert_close(export.integrated, target, 1.0, "export");
        }
    }
}

#[test]
fn an_unreachable_target_gives_the_loudest_and_silence_nothing() {
    let asset = audio_asset(60);
    let mut project = Project::new("quiet");
    assert_eq!(normalized(&project, -14.0), None, "empty");
    let mut clip = seconds(asset.id, 0, 5);
    clip.audio.as_mut().unwrap().volume.value = 0.01;
    project.tracks[1].clips = vec![clip];
    project.media = vec![asset];
    let found = normalized(&project, -14.0).expect("a loudness");
    assert_eq!(found.master_volume, MAX_SUGGESTED_MASTER);
    assert!(found.integrated < -30.0, "{found:?}");
    // A muted master starts from unity.
    project.master_volume = 0.0;
    assert_eq!(normalized(&project, -14.0), Some(found));
}
