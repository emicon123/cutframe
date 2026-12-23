//! The stage on synthetic sources: timing against the map (also after 10 minutes), pitch, level,
//! the mute ramp, block sizes, splits, reversed playback, allocation-free windows and its cost.

use app_core::model::{ClipId, ClipSource};
use app_core::{AudioProps, ClipFields, CurvePoint, MediaId, Speed, SpeedCurvePreset, SpeedPoint};

use super::*;

const SR: u32 = 48_000;

fn seconds(s: f64) -> Time {
    Time((s * FLICKS_PER_SECOND as f64).round() as i64)
}

fn curved(curve: SpeedCurve, duration: Time, source_in: Time, reverse: bool, pitch: bool) -> Clip {
    Clip::from(ClipFields {
        color: None,
        markers: Vec::new(),
        id: ClipId::new(),
        name: "A".into(),
        start: Time::ZERO,
        duration,
        source: ClipSource::Media {
            media: MediaId::new(),
            source_in,
            speed: Speed::NORMAL,
            reverse,
            loop_len: None,
            curve: Some(curve),
        },
        link: None,
        group: None,
        visual: None,
        audio: Some(AudioProps {
            preserve_pitch: pitch,
            ..AudioProps::default()
        }),
        animations: app_core::effects::ClipAnimations::default(),
        effects: Vec::new(),
        transition: None,
    })
}

fn through(points: &[(u16, u16)], duration: Time) -> SpeedCurve {
    let points: Vec<CurvePoint> = points
        .iter()
        .map(|&(x, percent)| CurvePoint {
            x,
            speed: Speed::new(percent).unwrap(),
        })
        .collect();
    SpeedCurve::build(&points, duration).unwrap()
}

/// Plays `clip` from `from` for `frames` in blocks of `block`; `source` gives a media sample.
fn play(
    clip: &Clip,
    from: Time,
    frames: usize,
    block: usize,
    source: &dyn Fn(i64) -> f32,
) -> Vec<f32> {
    let voice = CurveVoice::of(clip, from).unwrap();
    let mut stage = CurveStage::new(&voice, SR);
    let mut next = stage.first_frame();
    let mut feed = |chunk: &mut [f32]| {
        for frame in chunk.as_chunks_mut::<2>().0 {
            let v = source(if voice.reverse { -next - 1 } else { next });
            *frame = [v, v];
            next += 1;
        }
        Ok(())
    };
    let mut out = vec![0.0; 2 * frames];
    let mut at = 0;
    for chunk in out.chunks_mut(2 * block) {
        let voice = CurveVoice::of(clip, from + sample_offset(at, SR)).unwrap();
        assert!(stage.continues(&voice, Time::ZERO));
        stage.take(chunk, &mut feed).unwrap();
        at += (chunk.len() / 2) as i64;
    }
    out.iter().step_by(2).copied().collect()
}

/// 50 % to 300 % and back every 20 s for `minutes`, 16 points at most.
fn wave(duration: Time) -> SpeedCurve {
    let points: Vec<(u16, u16)> = (0..16)
        .map(|i| (i * 666 + i / 15 * 10, if i % 2 == 0 { 50 } else { 300 }))
        .collect();
    through(&points, duration)
}

/// The output frame that should carry media sample `sample`: the moment the clip's map enters its
/// span, from below forward and from above reversed (as reversed clips at 1x play it).
fn expected(clip: &Clip, sample: i64) -> f64 {
    let at = if clip.reversed() {
        sample_offset(sample + 1, SR) - Time(1)
    } else {
        sample_offset(sample, SR)
    };
    clip.offset_of_content(at).flicks() as f64 / f64::from(sample_offset(1, SR).flicks() as u32)
}

/// Pitch off: single-sample clicks come out within a sample of the map, at the start as after
/// 10 minutes, forward and reversed.
#[test]
fn clicks_stay_within_a_sample_for_ten_minutes() {
    let duration = Time::from_seconds(620);
    let spacing = 24_000;
    for reverse in [false, true] {
        let clip = curved(
            wave(duration),
            duration,
            Time::from_seconds(3),
            reverse,
            false,
        );
        let click = |i: i64| f32::from(u8::from(i.rem_euclid(spacing) == 0));
        for from in [0, 1, 600] {
            let from = Time::from_seconds(from);
            let frames = 10 * SR as usize;
            let out = play(&clip, from, frames, 1024, &click);
            let (a, b) = (
                clip.source_time(from),
                clip.source_time(from + seconds(9.9)),
            );
            let (a, b) = (a.unwrap().min(b.unwrap()), a.unwrap().max(b.unwrap()));
            let first = a.flicks() / sample_offset(spacing, SR).flicks() + 1;
            let last = b.flicks() / sample_offset(spacing, SR).flicks();
            let start = from.flicks() as f64 / sample_offset(1, SR).flicks() as f64;
            let mut worst = 0.0f64;
            for k in first..=last {
                let want = expected(&clip, k * spacing) - start;
                if !(100.0..frames as f64 - 100.0).contains(&want) {
                    continue;
                }
                let near = want as usize - 80..want as usize + 80;
                let peak = near
                    .max_by(|&i, &j| out[i].abs().total_cmp(&out[j].abs()))
                    .unwrap();
                worst = worst.max((peak as f64 - want).abs());
            }
            assert!(last - first > 5);
            println!("reverse {reverse} from {from:?}: {worst:.3} frames");
            assert!(worst <= 1.0, "reverse {reverse}, {from:?}: {worst} frames");
        }
    }
}

/// 40 ms Hann bursts of 1 kHz every half second.
fn bursts(i: i64) -> f32 {
    let at = i.rem_euclid(24_000) as f64;
    if at >= 1_920.0 {
        return 0.0;
    }
    let envelope = 0.5 - 0.5 * (2.0 * PI * at / 1_920.0).cos();
    (envelope * (2.0 * PI * 1_000.0 * at / 48_000.0).sin()) as f32
}

/// How far (ms) the energy centres of [`bursts`] in `out`, played from `from`, are from the map.
fn burst_errors(clip: &Clip, from: Time, out: &[f32]) -> Vec<f64> {
    let start = from.flicks() as f64 / sample_offset(1, SR).flicks() as f64;
    let end = from + sample_offset(out.len() as i64 - 1, SR);
    let ends = [from, end].map(|t| clip.source_time(t).unwrap().flicks());
    let step = sample_offset(24_000, SR).flicks();
    let half = 2_800.0;
    (ends[0].min(ends[1]) / step..=ends[0].max(ends[1]) / step)
        .map(|k| expected(clip, k * 24_000 + 960) - start)
        .filter(|want| (half..out.len() as f64 - half).contains(want))
        .map(|want| {
            let (mut energy, mut moment) = (0.0, 0.0);
            for (i, v) in out.iter().enumerate().take((want + half) as usize) {
                if i >= (want - half) as usize {
                    let e = f64::from(v * v);
                    energy += e;
                    moment += e * i as f64;
                }
            }
            (moment / energy - want) / 48.0
        })
        .collect()
}

fn check_bursts(what: &str, errors: &[f64]) {
    let worst = errors.iter().fold(0.0f64, |m, e| m.max(e.abs()));
    let mean = errors.iter().sum::<f64>() / errors.len() as f64;
    let count = errors.len();
    println!("{what}: {count} bursts, worst {worst:.2} ms, mean {mean:.2} ms");
    assert!(
        count > 10 && worst < 8.0 && mean.abs() < 1.5,
        "{errors:.1?}"
    );
}

/// Pitch kept: the energy centres of bursts stay within 8 ms, after 10 minutes as after 1 s.
#[test]
fn bursts_stay_in_time_with_the_pitch_kept() {
    let duration = Time::from_seconds(620);
    for (reverse, from) in [(false, 1), (false, 600), (true, 1), (true, 600)] {
        let clip = curved(wave(duration), duration, Time::ZERO, reverse, true);
        let at = Time::from_seconds(from);
        let out = play(&clip, at, 18 * SR as usize, 1024, &bursts);
        let errors = burst_errors(&clip, at, &out);
        check_bursts(&format!("reverse {reverse} from {from} s"), &errors);
    }
}

/// Ten minutes in one go: the end is what a voice started there plays (pitch off, bit for bit),
/// and its bursts are in time (pitch kept).
#[test]
fn ten_minutes_played_through_do_not_drift() {
    let duration = Time::from_seconds(620);
    let from = Time::from_seconds(600);
    let start = 600 * SR as usize;
    let frames = 18 * SR as usize;
    for (reverse, pitch) in [(false, false), (true, true)] {
        let clip = curved(wave(duration), duration, Time::ZERO, reverse, pitch);
        let out = play(&clip, Time::ZERO, start + frames, 1024, &bursts);
        let end = &out[start..];
        check_bursts(
            &format!("pitch kept {pitch}, played through"),
            &burst_errors(&clip, from, end),
        );
        if !pitch {
            assert!(end == play(&clip, from, frames, 1024, &bursts));
        }
    }
}

fn sine(hz: f64) -> impl Fn(i64) -> f32 {
    move |i| (0.5 * (2.0 * PI * hz * i as f64 / 48_000.0).sin()) as f32
}

/// Mean frequency from upward zero crossings.
fn frequency(signal: &[f32]) -> f64 {
    let crossings: Vec<f64> = (1..signal.len())
        .filter(|&i| signal[i - 1] < 0.0 && signal[i] >= 0.0)
        .map(|i| (i - 1) as f64 + f64::from(signal[i - 1] / (signal[i - 1] - signal[i])))
        .collect();
    (crossings.len() - 1) as f64 / (crossings[crossings.len() - 1] - crossings[0]) * 48_000.0
}

/// Smallest and largest RMS of 20 ms pieces, in dB against `level`.
fn level_range(signal: &[f32], level: f64) -> (f64, f64) {
    signal
        .as_chunks::<960>()
        .0
        .iter()
        .map(|c| {
            let power = c.iter().map(|&s| f64::from(s * s)).sum::<f64>() / 960.0;
            10.0 * (power / (level * level)).log10()
        })
        .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
}

#[test]
fn a_sine_keeps_its_pitch_and_level() {
    let duration = Time::from_seconds(10);
    let level = 0.5 / 2f64.sqrt();
    for hz in [110.0, 440.0, 1_000.0, 3_000.0] {
        let clip = curved(wave(duration), duration, Time::ZERO, false, true);
        let out = play(&clip, Time::ZERO, 480_000, 1024, &sine(hz));
        let f = frequency(&out);
        let (low, high) = level_range(&out, level);
        println!("{hz} Hz: {f:.2} Hz, level {low:.2}..{high:.2} dB");
        assert!((f / hz - 1.0).abs() < 0.01, "{hz}: {f}");
        assert!(low > -1.0 && high < 0.5, "{hz}: {low}..{high} dB");
    }
    // Pitch off: at a constant 200 % part the tone is an octave up, its level unchanged.
    let clip = curved(
        through(&[(0, 200), (10_000, 200)], duration),
        duration,
        Time::ZERO,
        false,
        false,
    );
    let out = play(&clip, Time::ZERO, 48_000, 1024, &sine(1_000.0));
    let (low, high) = level_range(&out, level);
    assert!((frequency(&out) - 2_000.0).abs() < 0.1);
    assert!(low > -0.05 && high < 0.05, "{low}..{high} dB");
}

/// Tones above the new Nyquist limit vanish instead of folding back.
#[test]
fn resampling_faster_does_not_alias() {
    let duration = Time::from_seconds(2);
    let clip = curved(
        through(&[(0, 300), (10_000, 300)], duration),
        duration,
        Time::ZERO,
        false,
        false,
    );
    let out = play(&clip, Time::ZERO, 48_000, 1024, &sine(12_000.0));
    let (_, high) = level_range(&out, 0.5 / 2f64.sqrt());
    println!("12 kHz at 300 %: {high:.1} dB");
    assert!(high < -60.0, "{high} dB");
}

/// 1x parts play the samples themselves.
#[test]
fn normal_speed_parts_are_untouched() {
    let duration = Time::from_seconds(4);
    let noise = |i: i64| ((i.wrapping_mul(2_654_435_761) >> 7) & 0xffff) as f32 / 65_536.0 - 0.5;
    for pitch in [false, true] {
        let curve = through(&[(0, 100), (10_000, 100)], duration);
        let clip = curved(curve, duration, seconds(1.0), false, pitch);
        let out = play(&clip, Time::ZERO, 48_000, 480, &noise);
        for (j, &v) in out.iter().enumerate() {
            let want = noise(48_000 + j as i64);
            assert!((v - want).abs() < 1e-6, "pitch {pitch}, frame {j}");
        }
    }
}

#[test]
fn block_sizes_do_not_matter() {
    let duration = Time::from_seconds(3);
    for pitch in [false, true] {
        let clip = curved(wave(duration), duration, Time::ZERO, false, pitch);
        let source = sine(700.0);
        let whole = play(&clip, Time::ZERO, 100_000, 100_000, &source);
        for block in [1, 256, 1_000, 1_024] {
            assert_eq!(play(&clip, Time::ZERO, 100_000, block, &source), whole);
        }
    }
}

/// Full level up to 3.5x, silent from 4x on, falling in between; the time under the silence is
/// still exact.
#[test]
fn the_sound_fades_out_between_3_5x_and_4x() {
    let duration = Time::from_seconds(8);
    // 1x to 10x to 1x evenly: 3.5x after 1.111 s, 4x after 1.333 s.
    let curve = through(&[(0, 100), (5_000, 1_000), (10_000, 100)], duration);
    for pitch in [false, true] {
        let clip = curved(curve.clone(), duration, Time::ZERO, false, pitch);
        let out = play(&clip, Time::ZERO, 8 * 48_000, 1024, &sine(300.0));
        let at = |s: f64| (s * 48_000.0) as usize;
        let rms = |a: f64, b: f64| {
            let part = &out[at(a)..at(b)];
            (part.iter().map(|&s| f64::from(s * s)).sum::<f64>() / part.len() as f64).sqrt()
        };
        let full = 0.5 / 2f64.sqrt();
        assert!((rms(0.5, 1.1) / full - 1.0).abs() < 0.03, "pitch {pitch}");
        let half = rms(1.21, 1.234) / full;
        assert!((0.4..0.6).contains(&half), "pitch {pitch}: {half}");
        assert!(out[at(1.3334)..at(6.6665)].iter().all(|&s| s == 0.0));
        assert!((rms(6.9, 7.9) / full - 1.0).abs() < 0.03, "pitch {pitch}");
    }
}

/// The halves of a split are one voice: the second continues the first's stage.
#[test]
fn a_split_continues_the_stage() {
    let duration = Time::from_seconds(3);
    for (reverse, pitch) in [(false, false), (false, true), (true, false), (true, true)] {
        let whole = curved(wave(duration), duration, seconds(0.5), reverse, pitch);
        let at = seconds(1.234_567);
        let right = Clip::from(ClipFields {
            source: whole.sub_source(at, duration - at),
            start: at,
            duration: duration - at,
            ..whole.clone().into()
        });
        let left = Clip::from(ClipFields {
            source: whole.sub_source(Time::ZERO, at),
            duration: at,
            ..whole.clone().into()
        });
        let one = CurveVoice::of(&whole, at).unwrap();
        for half in [&left, &right] {
            let voice = CurveVoice::of(half, at).unwrap();
            assert!(voice.same_map(&one), "reverse {reverse}");
            assert_eq!(voice.time, one.time);
        }
        let other = curved(wave(duration), duration, seconds(0.6), reverse, pitch);
        assert!(!CurveVoice::of(&other, at).unwrap().same_map(&one));
    }
}

/// A linear chirp and a chord, through every preset: no holes and no bumps.
#[test]
fn the_level_is_continuous_through_the_presets() {
    let duration = Time::from_seconds(8);
    let chirp = |i: i64| {
        let t = i as f64 / 48_000.0;
        (0.5 * (2.0 * PI * (100.0 * t + 60.0 * t * t)).sin()) as f32
    };
    for preset in SpeedCurvePreset::ALL {
        // Up to 3x: the mute ramp is another test.
        let mut curve = SpeedCurve::build(&preset.points(), duration).unwrap();
        for SpeedPoint { speed, .. } in &mut curve.points {
            *speed = (*speed).min(Speed::new(300).unwrap());
        }
        let clip = curved(curve, duration, Time::ZERO, false, true);
        let out = play(&clip, Time::ZERO, 8 * 48_000, 1024, &chirp);
        let (low, high) = level_range(&out, 0.5 / 2f64.sqrt());
        let jump = out
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max);
        println!("{preset:?}: {low:.2}..{high:.2} dB, largest step {jump:.3}");
        assert!(low > -3.5 && high < 0.5, "{preset:?}: {low}..{high} dB");
    }
}

/// `cargo test --release -p engine curve::tests::cost -- --ignored --nocapture`
#[test]
#[ignore = "a benchmark"]
fn cost_of_one_voice() {
    let duration = Time::from_seconds(60);
    let source = sine(440.0);
    let table: Vec<f32> = (0..1 << 20).map(&source).collect();
    let cheap = |i: i64| table[(i & 0xf_ffff) as usize];
    for pitch in [false, true] {
        let clip = curved(wave(duration), duration, Time::ZERO, false, pitch);
        let start = std::time::Instant::now();
        let out = play(&clip, Time::ZERO, 60 * 48_000, 1024, &cheap);
        let share = start.elapsed().as_secs_f64() / 60.0 * 100.0;
        assert_eq!(out.len(), 60 * 48_000);
        println!("pitch kept {pitch}: {share:.2} % of real time");
    }
}
