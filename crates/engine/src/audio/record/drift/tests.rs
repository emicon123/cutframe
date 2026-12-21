use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use super::*;

const SR: u32 = 48_000;
const FPS: f64 = FLICKS_PER_SECOND as f64;

fn ms(n: i64) -> Time {
    Time(FLICKS_PER_SECOND / 1000 * n)
}

#[test]
fn a_line_fit_is_exact_on_a_line_far_from_zero() {
    let mut fit = LineFit::new(0.705_6);
    assert_eq!((fit.slope(), fit.first(), fit.span_x()), (None, None, 0.0));
    // Nanosecond timestamps two hours into the process, flicks of a 30-minute timeline.
    let (x0, a, b) = (7.2e12, 3.0e9, 0.705_6);
    for i in 0..360_000u64 {
        let x = x0 + i as f64 * 5e6;
        fit.add(x, a + b * (x - x0));
    }
    assert_eq!(fit.len(), 360_000);
    assert_eq!(fit.first(), Some((x0, a)));
    assert!((fit.slope().unwrap() - b).abs() < 1e-12);
    // Within a tenth of a flick (0.14 ns).
    assert!((fit.at(x0).unwrap() - a).abs() < 0.1);
    let (intercept, slope) = fit.line().unwrap();
    assert!((intercept + slope * x0 - a).abs() < 1e-2);
    assert!((fit.span_x() - 359_999.0 * 5e6).abs() < 1.0);
    assert!(fit.residual_rms().unwrap() < 0.01);
    // Without a nominal slope the fit is the same, only the residual is coarse.
    let mut plain = LineFit::default();
    for i in 0..1_000u64 {
        let x = x0 + i as f64 * 5e6;
        plain.add(x, a + b * (x - x0));
    }
    assert!((plain.slope().unwrap() - b).abs() < 1e-12);
    let mut single = LineFit::default();
    single.add(1.0, 2.0);
    assert_eq!(single.slope(), None, "one point has no slope");
}

/// A deterministic ±1 jitter.
fn jitter(i: u64) -> f64 {
    let x = i
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (x >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
}

/// A take of `seconds` whose input runs `input_ppm` fast and whose output (the timeline) runs
/// `output_ppm` fast against the monotonic clock; file sample 0 is captured at `c0`, the
/// timeline time `p` becomes audible at `n_p`. Jitter: ±`input_jitter` ns, ±`output_jitter` ns.
struct Sim {
    seconds: f64,
    input_ppm: f64,
    output_ppm: f64,
    c0: f64,
    n_p: f64,
    input_jitter: f64,
    output_jitter: f64,
}

const P: Time = Time(10 * FLICKS_PER_SECOND);

impl Sim {
    fn take(&self) -> Take {
        let rate = f64::from(SR);
        let ns_per_sample = 1e9 / (rate * (1.0 + self.input_ppm * 1e-6));
        let flicks_per_ns = FPS / 1e9 * (1.0 + self.output_ppm * 1e-6);
        let frames = (self.seconds * rate) as u64;
        let mut input = LineFit::new(1e9 / rate);
        for (i, s) in (0..frames).step_by(512).enumerate() {
            let c = self.c0 + s as f64 * ns_per_sample + jitter(i as u64) * self.input_jitter;
            input.add(s as f64, c.round());
        }
        let mut output = LineFit::new(FPS / 1e9);
        let mut n = self.n_p;
        let end = self.c0 + self.seconds * 1e9;
        let mut i = 0u64;
        while n < end {
            let t = P.flicks() as f64
                + (n + jitter(1_000_000 + i) * self.output_jitter - self.n_p) * flicks_per_ns;
            output.add(n, t.round());
            n += 5e6;
            i += 1;
        }
        Take {
            path: PathBuf::new(),
            sample_rate: SR,
            frames,
            c0: self.c0 as u64,
            start_nanos: self.c0 as u64,
            playhead: P,
            played: true,
            input,
            output,
        }
    }

    /// The exact ratio and the timeline time of file sample 0.
    fn expected(&self) -> (f64, f64) {
        let ratio = (1.0 + self.output_ppm * 1e-6) / (1.0 + self.input_ppm * 1e-6);
        let flicks_per_ns = FPS / 1e9 * (1.0 + self.output_ppm * 1e-6);
        let tau0 = P.flicks() as f64 + (self.c0 - self.n_p) * flicks_per_ns;
        (ratio, tau0)
    }
}

fn sim(seconds: f64, input_ppm: f64, output_ppm: f64) -> Sim {
    Sim {
        seconds,
        input_ppm,
        output_ppm,
        c0: 5e12,
        n_p: 5e12 + 250e6,
        input_jitter: 0.0,
        output_jitter: 0.0,
    }
}

#[test]
fn drift_between_the_clocks_is_measured_and_corrected() {
    for (input_ppm, output_ppm) in [(100.0, 0.0), (0.0, 40.0), (-35.0, 20.0)] {
        let s = sim(120.0, input_ppm, output_ppm);
        let (ratio, tau0) = s.expected();
        let alignment = align_take(&s.take(), Time::ZERO);
        let measured = alignment.ratio.expect("drift over 1 ms is corrected");
        assert!(
            (measured - ratio).abs() < 1e-9,
            "{input_ppm}/{output_ppm} ppm: {measured} vs {ratio}"
        );
        // The file starts 250 ms before p is audible: the clip starts at p, ~250 ms in.
        assert_eq!(alignment.start, P);
        let lead = P.flicks() as f64 - tau0;
        let samples = (lead * f64::from(SR) / FPS).round() as i64;
        assert_eq!(alignment.source_in, sample_offset(samples, SR));
        assert!((samples - 12_000).abs() <= 1, "{samples}");
    }
}

#[test]
fn jittery_clocks_still_measure_the_drift_to_a_ppm() {
    let s = Sim {
        input_jitter: 200_000.0,
        output_jitter: 1_000_000.0,
        ..sim(600.0, 60.0, 0.0)
    };
    let (ratio, tau0) = s.expected();
    let take = s.take();
    let alignment = align_take(&take, Time::ZERO);
    let measured = alignment.ratio.unwrap();
    assert!(
        ((measured - ratio) * 1e6).abs() < 1.0,
        "{:.2} ppm off",
        (measured - ratio) * 1e6
    );
    let lead = P.flicks() as f64 - tau0;
    let error = (alignment.source_in.flicks() as f64 - lead) / FPS;
    assert!(error.abs() < 0.000_2, "placed {error} s off");
    let report = drift_report(&take);
    assert!(
        report.ppm.is_some_and(|ppm| (ppm + 60.0).abs() < 1.0),
        "{report:?}"
    );
    assert!(report.input_span_s > 599.0 && report.output_span_s > 599.0);
}

#[test]
fn a_late_file_starts_later_and_latency_moves_it_earlier() {
    // File sample 0 captured 100 ms after p was audible.
    let s = Sim {
        c0: 5e12 + 100e6,
        n_p: 5e12,
        ..sim(30.0, 50.0, 0.0)
    };
    let alignment = align_take(&s.take(), Time::ZERO);
    let (_, tau0) = s.expected();
    assert_eq!(alignment.start, Time(tau0.round() as i64));
    assert_eq!(alignment.source_in, Time::ZERO);
    assert!((alignment.start - P - ms(100)).flicks().abs() < 1_000);
    // A 30 ms latency correction moves the take 30 ms earlier.
    let earlier = align_take(&s.take(), ms(30));
    assert_eq!(earlier.start, alignment.start - ms(30));
}

#[test]
fn small_or_short_drift_is_not_corrected() {
    // 10 ppm over 60 s = 0.6 ms: under 1 ms.
    let small = align_take(&sim(60.0, 10.0, 0.0).take(), Time::ZERO);
    assert_eq!(small.ratio, None);
    assert_eq!(small.start, P);
    // 200 ppm, but the fits span under 10 s: the first reading places it, as before.
    let s = sim(8.0, 200.0, 0.0);
    let take = s.take();
    let short = align_take(&take, Time::ZERO);
    assert_eq!(short.ratio, None);
    let (n1, t1) = take.output.first().unwrap();
    let reference = place_take(take.c0, Time(t1 as i64), n1 as u64, P, Time::ZERO, SR);
    assert_eq!((short.start, short.source_in), reference);
    // A drift beyond 0.5 % is a broken clock: not corrected, placed by the first reading.
    let broken = align_take(&sim(60.0, 0.0, 8_000.0).take(), Time::ZERO);
    assert_eq!(broken.ratio, None);
}

#[test]
fn takes_without_playback_go_to_the_playhead() {
    let mut take = sim(60.0, 100.0, 0.0).take();
    take.played = false;
    assert_eq!(
        align_take(&take, ms(30)),
        Alignment {
            start: P,
            source_in: Time::ZERO,
            ratio: None
        }
    );
    // Played, but the clock never became audible: the take's start stands in for it.
    let mut take = sim(5.0, 0.0, 0.0).take();
    take.output = LineFit::default();
    take.start_nanos = take.c0 - 20_000_000;
    let alignment = align_take(&take, Time::ZERO);
    assert_eq!(
        (alignment.start, alignment.source_in),
        (P + ms(20), Time::ZERO)
    );
}

fn temp_wav(name: &str, samples: &[f32]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cutframe-drift-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let mut writer = WavWriter::float_mono(&path, SR).unwrap();
    writer.write(samples).unwrap();
    writer.finalize().unwrap();
    path
}

fn read(path: &Path) -> Vec<f32> {
    hound::WavReader::open(path)
        .unwrap()
        .into_samples()
        .map(Result::unwrap)
        .collect()
}

fn tone(k: f64) -> f32 {
    (0.5 * (2.0 * std::f64::consts::PI * 440.0 * k / f64::from(SR)).sin()) as f32
}

/// The shift `d` (samples, ±3 in 0.01 steps) for which `window[i]` best matches
/// `tone((start + i) / ratio + d)`, and the largest difference there.
fn best_shift(window: &[f32], start: usize, ratio: f64) -> (f64, f32) {
    (-300..=300)
        .map(|step| {
            let d = f64::from(step) / 100.0;
            let worst = window
                .iter()
                .enumerate()
                .map(|(i, &v)| (v - tone((start + i) as f64 / ratio + d)).abs())
                .fold(0.0f32, f32::max);
            (d, worst)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap()
}

/// The corrected file is the original stretched evenly: sample `s'` carries input sample
/// `s'/ρ`, all the way to the end.
#[test]
fn a_take_is_resampled_evenly_to_the_exact_length() {
    let frames = 10 * SR as usize;
    let input: Vec<f32> = (0..frames).map(|k| tone(k as f64)).collect();
    let path = temp_wav("take.wav", &input);
    for ratio in [1.0005, 0.9996] {
        std::fs::write(&path, b"").unwrap();
        let mut writer = WavWriter::float_mono(&path, SR).unwrap();
        writer.write(&input).unwrap();
        writer.finalize().unwrap();
        let mut reports = Vec::new();
        let written = resample_take(
            &path,
            ratio,
            &mut |done, total| reports.push((done, total)),
            &AtomicBool::new(false),
        )
        .unwrap();
        let expected = (frames as f64 * ratio).round() as u64;
        assert_eq!(written, expected);
        let output = read(&path);
        assert_eq!(output.len() as u64, expected);
        assert_eq!(reports.last(), Some(&(frames as u64, frames as u64)));
        // Away from the filter's edges, every sample is the stretched tone.
        // Every half second, the output matches the stretched tone within half a sample
        // (10 µs; swresample's integer step leaves well under a ppm of rate error).
        for centre in (SR as usize / 2..output.len() - 1_000).step_by(SR as usize / 2) {
            let (shift, residual) = best_shift(&output[centre..centre + 200], centre, ratio);
            assert!(
                shift.abs() <= 0.5 && residual < 1e-3,
                "ratio {ratio} at {centre}: {shift} samples off, residual {residual}"
            );
        }
        assert!(!aligning_path(&path).exists());
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_cancelled_resample_keeps_the_original() {
    let input: Vec<f32> = (0..SR as usize * 3).map(|k| tone(k as f64)).collect();
    let path = temp_wav("take.wav", &input);
    let err = resample_take(&path, 1.001, &mut |_, _| {}, &AtomicBool::new(true)).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert_eq!(read(&path), input);
    assert!(!aligning_path(&path).exists());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
