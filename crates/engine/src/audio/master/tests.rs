//! The master stage (audio-polish.md §9 "engine"): the limiter never exceeds the ceiling on
//! true-peak test signals, is transparent below it, adds no offset, and gives the same samples
//! whatever the block size.

use app_core::{Clip, MediaAsset, Project, Time};

use super::*;
use crate::audio::limiter::CEILING_DB;
use crate::audio::mix::tests::{audio_asset, audio_clip};
use crate::audio::mix::{Voice, mix_block};
use crate::audio::samples_before;

/// A provider playing `f(sample index)` (stereo) for every voice: with the clip at 0 and
/// `source_in` 0, the sample index is the timeline sample.
struct Signal {
    rate: u32,
    f: Box<dyn Fn(i64) -> [f32; 2]>,
}

impl PcmProvider for Signal {
    fn read(&mut self, voice: &Voice<'_>, out: &mut [f32]) -> bool {
        let k0 = samples_before(voice.source_time, self.rate);
        for (i, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            *frame = (self.f)(k0 + i as i64);
        }
        true
    }
}

fn signal(rate: u32, f: impl Fn(i64) -> [f32; 2] + 'static) -> Signal {
    Signal {
        rate,
        f: Box::new(f),
    }
}

/// A project with one 60 s audio clip at 0.
fn project() -> Project {
    let asset: MediaAsset = audio_asset(60);
    let clip: Clip = audio_clip(asset.id, Time::ZERO, Time::from_seconds(60), Time::ZERO);
    let mut project = Project::new("master");
    project.media.push(asset);
    project.tracks[1].clips = vec![clip];
    project
}

/// Renders `frames` frames from `start` in calls of `block` frames.
fn render(
    bus: &mut MasterBus,
    project: &Project,
    sources: &mut dyn PcmProvider,
    start: Time,
    frames: usize,
    block: usize,
) -> Vec<f32> {
    let rate = bus.sample_rate();
    let mut out = vec![0.0f32; 2 * frames];
    let mut done = 0;
    while done < frames {
        let n = block.min(frames - done);
        let at = start + sample_offset(done as i64, rate);
        bus.render(
            project,
            at,
            n,
            sources,
            &mut out[2 * done..2 * (done + n)],
            None,
        );
        done += n;
    }
    out
}

/// The mix without the master stage (clamped), the reference for "transparent".
fn plain_mix(
    project: &Project,
    sources: &mut dyn PcmProvider,
    rate: u32,
    frames: usize,
) -> Vec<f32> {
    let mut out = vec![0.0f32; 2 * frames];
    let mut done = 0;
    while done < frames {
        let n = MIX_CHUNK_FRAMES.min(frames - done);
        mix_block(
            project,
            sample_offset(done as i64, rate),
            n,
            rate,
            sources,
            &mut out[2 * done..2 * (done + n)],
            None,
        );
        done += n;
    }
    out.iter_mut().for_each(|s| *s = s.clamp(-1.0, 1.0));
    out
}

/// The reference true-peak meter of the tests: 32x oversampling, a Kaiser-windowed sinc of 64
/// taps per phase (β = 8: within 0.001 dB up to 20 kHz at 44.1 kHz). Returns the largest
/// absolute value of both channels, linear. Only neighbourhoods with a sample above −7 dBFS are
/// interpolated (no intersample peak of these signals is 6 dB above its samples).
fn reference_true_peak(stereo: &[f32]) -> f32 {
    const PHASES: usize = 32;
    const TAPS: usize = 64;
    let n = PHASES * TAPS;
    let centre = (n as f64 - 1.0) / 2.0;
    let i0 = |x: f64| {
        let (mut sum, mut term, mut k) = (1.0f64, 1.0f64, 1.0f64);
        loop {
            term *= (x / (2.0 * k)) * (x / (2.0 * k));
            sum += term;
            if term < 1e-14 * sum {
                return sum;
            }
            k += 1.0;
        }
    };
    let mut phases = vec![[0.0f64; TAPS]; PHASES];
    for (p, phase) in phases.iter_mut().enumerate() {
        for (k, tap) in phase.iter_mut().enumerate() {
            let i = (PHASES * k + p) as f64;
            let x = (i - centre) / PHASES as f64;
            let sinc = if x == 0.0 {
                1.0
            } else {
                (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
            };
            let w = (i - centre) / (centre + 0.5);
            *tap = sinc * i0(8.0 * (1.0 - w * w).max(0.0).sqrt()) / i0(8.0);
        }
        let sum: f64 = phase.iter().sum();
        phase.iter_mut().for_each(|t| *t /= sum);
    }
    let frames = stereo.len() / 2;
    let mut peak = 0.0f64;
    for channel in 0..2 {
        let x: Vec<f64> = (0..frames)
            .map(|m| f64::from(stereo[2 * m + channel]))
            .collect();
        let loud = 10f64.powf(-7.0 / 20.0);
        for m in 0..frames {
            peak = peak.max(x[m].abs());
            let lo = m.saturating_sub(TAPS / 2);
            let hi = (m + TAPS / 2).min(frames);
            if !x[lo..hi].iter().any(|v| v.abs() >= loud) {
                continue;
            }
            for phase in &phases {
                // Tap k reads sample m − k (newest first).
                let value: f64 = phase
                    .iter()
                    .enumerate()
                    .map(|(k, c)| if k <= m { c * x[m - k] } else { 0.0 })
                    .sum();
                peak = peak.max(value.abs());
            }
        }
    }
    peak as f32
}

fn db(linear: f32) -> f32 {
    20.0 * linear.log10()
}

/// Deterministic noise in -1..1.
fn noise(seed: u64) -> impl Fn(i64) -> f32 {
    move |k| {
        let mut x = (k as u64)
            .wrapping_add(seed)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x ^= x >> 31;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 29;
        (x >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }
}

/// A named signal and the master volume it plays at.
type TestSignal = (&'static str, f32, Box<dyn Fn(i64) -> [f32; 2]>);

/// The test signals of audio-polish.md §9 at `rate`, with the master volume each needs.
fn test_signals(rate: u32) -> Vec<TestSignal> {
    let r = f64::from(rate);
    let sine = |freq: f64, amplitude: f64, phase: f64| {
        move |k: i64| {
            let v = (amplitude * (2.0 * std::f64::consts::PI * freq * k as f64 / r + phase).sin())
                as f32;
            [v, v]
        }
    };
    let mut signals: Vec<TestSignal> = vec![
        // (a) fs/4 at 45°: samples 3 dB under the true peak, +6 dBTP.
        (
            "quarter-rate sine +6 dBTP",
            1.0,
            Box::new(sine(r / 4.0, 2.0, std::f64::consts::FRAC_PI_4)),
        ),
        // (b) +1 +1 −1 −1: true peak √2.
        (
            "+1 +1 -1 -1",
            1.0,
            Box::new(|k: i64| {
                let v = if k.rem_euclid(4) < 2 { 1.0 } else { -1.0 };
                [v, v]
            }),
        ),
        // (d) full-scale square and sawtooth at 1 kHz.
        (
            "square 1 kHz",
            1.0,
            Box::new(move |k: i64| {
                let v = if (k as f64 * 1_000.0 / r).fract() < 0.5 {
                    1.0
                } else {
                    -1.0
                };
                [v, -v]
            }),
        ),
        (
            "sawtooth 1 kHz",
            1.0,
            Box::new(move |k: i64| {
                let v = (2.0 * (k as f64 * 1_000.0 / r).fract() - 1.0) as f32;
                [v, v]
            }),
        ),
        // (e) white noise at +12 dB, and pink (Paul Kellet's economy filter over white).
        (
            "white noise +12 dB",
            4.0,
            Box::new({
                let (l, r) = (noise(1), noise(2));
                move |k| [l(k), r(k)]
            }),
        ),
        (
            "pink noise +12 dB",
            4.0,
            Box::new({
                let white = noise(3);
                move |k: i64| {
                    // A 3-pole pink approximation, evaluated over the last 64 samples (pure in k).
                    let (mut b0, mut b1, mut b2) = (0.0f32, 0.0f32, 0.0f32);
                    let mut v = 0.0;
                    for j in (k - 64)..=k {
                        let w = white(j);
                        b0 = 0.99765 * b0 + w * 0.099_046;
                        b1 = 0.96300 * b1 + w * 0.296_516_4;
                        b2 = 0.57000 * b2 + w * 1.052_691_3;
                        v = (b0 + b1 + b2 + w * 0.1848) * 0.25;
                    }
                    [v, -v]
                }
            }),
        ),
        // (f) single-sample impulses every 100 ms and steps.
        (
            "impulses",
            1.0,
            Box::new(move |k: i64| {
                let v = if k.rem_euclid(rate as i64 / 10) == 7 {
                    3.0
                } else {
                    0.0
                };
                [v, v * 0.5]
            }),
        ),
        (
            "steps",
            1.0,
            Box::new(move |k: i64| {
                let v = if (k / (rate as i64 / 20)) % 2 == 1 {
                    2.0
                } else {
                    0.0
                };
                [v, -v]
            }),
        ),
    ];
    if rate <= 48_000 {
        // (c) 19.5 kHz at amplitude 2.
        signals.push(("19.5 kHz sine x2", 1.0, Box::new(sine(19_500.0, 2.0, 0.3))));
    }
    signals
}

#[test]
fn the_limiter_never_exceeds_the_ceiling_on_true_peak_test_signals() {
    let ceiling = 10f32.powf((CEILING_DB + 0.05) / 20.0);
    for rate in [44_100, 48_000, 96_000] {
        let frames = rate as usize / 2;
        for (name, master, f) in test_signals(rate) {
            let mut project = project();
            project.master_volume = master;
            let mut sources = Signal { rate, f };
            let mut bus = MasterBus::new(rate);
            let out = render(&mut bus, &project, &mut sources, Time::ZERO, frames, 1024);
            let peak = reference_true_peak(&out);
            assert!(
                peak <= ceiling,
                "{name} at {rate} Hz: true peak {:.3} dBTP",
                db(peak)
            );
            // The loudness meter's own (4x, BS.1770 Annex 2) true peak agrees within its
            // over-read tolerance (+0.2 dB, EBU Tech 3341): its filter reads pink noise about
            // 0.12 dB above the 32x reference.
            let mut meter = crate::audio::LoudnessMeter::new(rate);
            meter.add(&out);
            let measured = meter.measurement().true_peak.unwrap_or(f32::NEG_INFINITY);
            assert!(
                measured <= CEILING_DB + 0.2,
                "{name} at {rate} Hz: ebur128 {measured:.3} dBTP"
            );
            // Other block sizes give the very same samples.
            for block in [256, 1152] {
                let mut bus = MasterBus::new(rate);
                let other = render(&mut bus, &project, &mut sources, Time::ZERO, frames, block);
                assert!(other == out, "{name} at {rate} Hz in blocks of {block}");
            }
        }
    }
}

#[test]
fn below_the_threshold_the_output_is_the_mix_bit_for_bit() {
    let rate = 48_000;
    let amplitude = 10f64.powf(-1.3 / 20.0);
    let project = project();
    let f = move |k: i64| {
        let v =
            (amplitude * (2.0 * std::f64::consts::PI * 1_000.0 * k as f64 / 48_000.0).sin()) as f32;
        [v, -v * 0.5]
    };
    let frames = 24_000;
    let mut bus = MasterBus::new(rate);
    let out = render(
        &mut bus,
        &project,
        &mut signal(rate, f),
        Time::ZERO,
        frames,
        256,
    );
    let reference = plain_mix(&project, &mut signal(rate, f), rate, frames);
    assert!(out == reference, "gain exactly 1, aligned");
}

#[test]
fn a_sine_over_the_ceiling_is_held_at_the_threshold_without_distortion() {
    let rate = 48_000;
    let amplitude = 10f64.powf(2.0 / 20.0); // 3 dB over the −1 dBTP ceiling
    let project = project();
    let f = move |k: i64| {
        let v =
            (amplitude * (2.0 * std::f64::consts::PI * 1_000.0 * k as f64 / 48_000.0).sin()) as f32;
        [v, v]
    };
    let frames = 48_000;
    let mut bus = MasterBus::new(rate);
    let out = render(
        &mut bus,
        &project,
        &mut signal(rate, f),
        Time::ZERO,
        frames,
        256,
    );
    // Steady state after 200 ms: fit a 1 kHz sine and look at the rest.
    let left: Vec<f64> = out.as_chunks::<2>().0[9_600..]
        .iter()
        .map(|f| f64::from(f[0]))
        .collect();
    let w = 2.0 * std::f64::consts::PI * 1_000.0 / 48_000.0;
    let (mut ss, mut sc) = (0.0, 0.0);
    for (i, &v) in left.iter().enumerate() {
        let k = (i + 9_600) as f64;
        ss += v * (w * k).sin();
        sc += v * (w * k).cos();
    }
    let n = left.len() as f64;
    let (a, b) = (2.0 * ss / n, 2.0 * sc / n);
    let fitted = a.hypot(b);
    let threshold = 10f64.powf(f64::from(CEILING_DB - crate::audio::limiter::GUARD_DB) / 20.0);
    let gain_error_db = 20.0 * (fitted / threshold).log10();
    assert!(
        gain_error_db.abs() < 0.05,
        "steady-state gain off by {gain_error_db:.3} dB"
    );
    let residual: f64 = left
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let k = (i + 9_600) as f64;
            let e = v - (a * (w * k).sin() + b * (w * k).cos());
            e * e
        })
        .sum::<f64>()
        / n;
    let thd_n = 10.0 * (residual / (fitted * fitted / 2.0)).log10();
    assert!(thd_n <= -60.0, "THD+N {thd_n:.1} dB");
}

/// A click at frame 10,000: where it lands with the limiter on and off, at a run start, after a
/// seek and after a loop wrap.
#[test]
fn the_limiter_adds_no_offset() {
    let rate = 48_000;
    let click = 10_000i64;
    let f = move |k: i64| if k == click { [3.0, 0.4] } else { [0.0, 0.0] };
    for enabled in [true, false] {
        let mut project = project();
        project.master_limiter = enabled;
        let mut sources = signal(rate, f);
        let mut bus = MasterBus::new(rate);
        // A run from 0, then a seek to 9,000 frames, then a "loop wrap" back to 0.
        for start in [0i64, 9_000, 0] {
            let at = sample_offset(start, rate);
            let out = render(&mut bus, &project, &mut sources, at, 4_096, 256);
            let loudest = out
                .as_chunks::<2>()
                .0
                .iter()
                .enumerate()
                .max_by(|a, b| a.1[1].abs().total_cmp(&b.1[1].abs()))
                .map(|(i, _)| i as i64 + start)
                .unwrap();
            if start <= click && click < start + 4_096 {
                assert_eq!(loudest, click, "limiter {enabled}, run from {start}");
                // The quiet channel passes unchanged only when the limiter does nothing.
                let frame = out[2 * (click - start) as usize + 1];
                if enabled {
                    assert!(frame < 0.4);
                } else {
                    assert_eq!(frame, 0.4);
                }
            }
        }
    }
    // A timeline time between samples: the sample at or after it, as in the mixer.
    let at = sample_offset(click, rate) - Time(1);
    assert_eq!(samples_before(at, rate), click);
}

#[test]
fn a_jump_in_time_re_primes_and_a_toggle_keeps_the_alignment() {
    let rate = 48_000;
    let (l, r) = (noise(7), noise(8));
    let f = move |k: i64| [2.0 * l(k), 2.0 * r(k)];
    let mut project = project();
    let mut sources = signal(rate, f);
    // A run elsewhere first, then a jump: the same as a fresh bus.
    let mut bus = MasterBus::new(rate);
    render(&mut bus, &project, &mut sources, Time::ZERO, 2_048, 256);
    let at = Time::from_seconds(10);
    let jumped = render(&mut bus, &project, &mut sources, at, 4_096, 256);
    let fresh = render(
        &mut MasterBus::new(rate),
        &project,
        &mut sources,
        at,
        4_096,
        256,
    );
    assert!(jumped == fresh);
    // Toggling off mid-run: the next block is the plain mix at the same times.
    project.master_limiter = false;
    let next = at + sample_offset(4_096, rate);
    let off = render(&mut bus, &project, &mut sources, next, 1_024, 256);
    let mut plain = vec![0.0f32; 2 * 1_024];
    mix_block(&project, next, 1_024, rate, &mut sources, &mut plain, None);
    plain.iter_mut().for_each(|s| *s = s.clamp(-1.0, 1.0));
    assert!(off == plain);
}

#[test]
fn levels_report_the_limited_master_and_the_reduction() {
    let rate = 48_000;
    let mut project = project();
    project.master_volume = 4.0;
    let (l, r) = (noise(11), noise(12));
    let mut sources = signal(rate, move |k| [l(k), r(k)]);
    let mut bus = MasterBus::new(rate);
    let mut levels = MixLevels::SILENT;
    let mut out = vec![0.0f32; 2 * 256];
    for block in 0..40 {
        let at = sample_offset(block * 256, rate);
        bus.render(&project, at, 256, &mut sources, &mut out, Some(&mut levels));
    }
    let ceiling = 10f32.powf(CEILING_DB / 20.0);
    assert!(levels.master[0] <= ceiling && levels.master[0] > 0.5);
    assert!(levels.reduction > 6.0, "{}", levels.reduction);
    assert_eq!(levels.tracks().len(), 1);
    assert!(
        levels.tracks()[0].1 > 0.9,
        "the track peak is before the limiter"
    );

    project.master_limiter = false;
    let at = sample_offset(40 * 256, rate);
    bus.render(&project, at, 256, &mut sources, &mut out, Some(&mut levels));
    assert_eq!(levels.reduction, 0.0);
    assert!(levels.master[0] > 1.0, "above 1 only with the limiter off");
}

#[test]
fn scrub_grains_are_limited_in_place() {
    let rate = 48_000;
    let mut project = project();
    project.master_volume = 4.0;
    let mut pcm: Vec<f32> = (0..3_840)
        .flat_map(|k| {
            let v = if k == 100 { 1.0 } else { 0.1 };
            [v * 4.0, v * 4.0]
        })
        .collect();
    MasterBus::new(rate).limit_grain(&project, &mut pcm);
    let ceiling = 10f32.powf((CEILING_DB + 0.05) / 20.0);
    assert!(reference_true_peak(&pcm) <= ceiling);
    let loudest = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
        .max_by(|a, b| a.1[0].abs().total_cmp(&b.1[0].abs()))
        .map(|(i, _)| i)
        .unwrap();
    assert_eq!(loudest, 100, "the grain keeps its timing");
}

/// The performance budget of audio-polish.md §8: at most 0.15 ms per 256-frame block at 48 kHz.
/// Release builds only (`cargo test --release -p engine -- --ignored master_bus_speed`).
#[test]
#[ignore = "timing; run with --release"]
fn master_bus_speed() {
    let rate = 48_000;
    let project = project();
    let (l, r) = (noise(5), noise(6));
    let mut sources = signal(rate, move |k| [l(k), r(k)]);
    let mut bus = MasterBus::new(rate);
    let mut out = vec![0.0f32; 2 * 256];
    let started = std::time::Instant::now();
    for block in 0..10_000 {
        let at = sample_offset(block * 256, rate);
        bus.render(&project, at, 256, &mut sources, &mut out, None);
    }
    let per_block = started.elapsed() / 10_000;
    eprintln!("MasterBus::render: {per_block:?} per 256-frame block");
    assert!(per_block.as_secs_f64() < 0.15e-3);
}
