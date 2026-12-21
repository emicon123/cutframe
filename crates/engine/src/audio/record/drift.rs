//! Voiceover drift correction (design `audio-polish.md` §5.5): the input and output clocks of a
//! take as fitted lines, the take's place on the timeline from them ([`align_take`]), and the
//! resampling that makes the file run at the timeline's pace ([`resample_take`]).
//!
//! The input clock (the microphone) and the output clock (the speakers, which drive the
//! timeline) are different crystals: over a long take they drift apart by tens of ppm, so a
//! voiceover recorded against the picture slowly slides off it. The recorder samples both
//! clocks against the same monotonic nanoseconds; the ratio of their slopes is the drift.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use app_core::{FLICKS_PER_SECOND, Time};
use rsmpeg::avutil::AVChannelLayout;
use rsmpeg::ffi;
use rsmpeg::swresample::SwrContext;

use super::{Take, place_take};
use crate::audio::sample_offset;
use crate::audio::wav::WavWriter;

/// Online least-squares line `y = a + b·x` (Welford-style co-moment updates on values relative to
/// the first point and to a nominal slope, `f64`): O(1) memory, stable over hours of nanosecond
/// timestamps. The nominal slope only conditions the sums (they then hold the small deviations
/// from it); the fit is the same for any nominal slope.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LineFit {
    nominal: f64,
    n: u64,
    x0: f64,
    y0: f64,
    mean_x: f64,
    mean_y: f64,
    c_xx: f64,
    c_xy: f64,
    c_yy: f64,
    min_x: f64,
    max_x: f64,
}

impl LineFit {
    /// An empty fit whose slope is expected near `nominal` (y per x).
    pub fn new(nominal: f64) -> Self {
        Self {
            nominal,
            ..Self::default()
        }
    }

    pub fn add(&mut self, x: f64, y: f64) {
        if self.n == 0 {
            self.x0 = x;
            self.y0 = y;
        }
        let dx = x - self.x0;
        let dy = (y - self.y0) - self.nominal * dx;
        self.n += 1;
        let n = self.n as f64;
        let ex = dx - self.mean_x;
        let ey = dy - self.mean_y;
        self.mean_x += ex / n;
        self.mean_y += ey / n;
        self.c_xx += ex * (dx - self.mean_x);
        self.c_xy += ex * (dy - self.mean_y);
        self.c_yy += ey * (dy - self.mean_y);
        if self.n == 1 {
            (self.min_x, self.max_x) = (dx, dx);
        } else {
            self.min_x = self.min_x.min(dx);
            self.max_x = self.max_x.max(dx);
        }
    }

    /// Points added.
    pub fn len(&self) -> u64 {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// The first point added.
    pub fn first(&self) -> Option<(f64, f64)> {
        (self.n > 0).then_some((self.x0, self.y0))
    }

    /// The slope; `None` with fewer than 2 points or no spread in x.
    pub fn slope(&self) -> Option<f64> {
        Some(self.nominal + self.deviation()?)
    }

    /// The slope's deviation from the nominal slope.
    fn deviation(&self) -> Option<f64> {
        (self.n >= 2 && self.c_xx > 0.0).then(|| self.c_xy / self.c_xx)
    }

    /// The fitted line's value at `x` (computed relative to the points, so it stays exact).
    pub fn at(&self, x: f64) -> Option<f64> {
        let deviation = self.deviation()?;
        let dx = x - self.x0;
        Some(self.y0 + self.nominal * dx + self.mean_y + deviation * (dx - self.mean_x))
    }

    /// `(intercept at x = 0, slope)`; `None` with fewer than 2 points or no spread in x.
    pub fn line(&self) -> Option<(f64, f64)> {
        Some((self.at(0.0)?, self.slope()?))
    }

    /// The range of x the points cover.
    pub fn span_x(&self) -> f64 {
        if self.n == 0 {
            0.0
        } else {
            self.max_x - self.min_x
        }
    }

    /// The root mean square of the points' distance (in y) from the line.
    pub fn residual_rms(&self) -> Option<f64> {
        let deviation = self.deviation()?;
        let residual = (self.c_yy - deviation * self.c_xy).max(0.0);
        Some((residual / self.n as f64).sqrt())
    }
}

/// Both fits must cover this much time before their slopes are trusted.
const MIN_FIT_SPAN_SECONDS: f64 = 10.0;
/// A drift beyond this (0.5 %) is a broken clock or a broken fit, not a crystal: not corrected.
const MAX_DRIFT: f64 = 0.005;
/// Below this predicted end drift the file is not resampled.
const MIN_END_DRIFT_SECONDS: f64 = 0.001;
const NANOS_PER_SECOND: f64 = 1e9;

/// Where a take goes on the timeline (design `audio-polish.md` §5.5.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Alignment {
    pub start: Time,
    pub source_in: Time,
    /// Resample the file by this ratio (output frames = round(frames · ratio)) before adding it;
    /// `None`: use it as it is.
    pub ratio: Option<f64>,
}

/// How the fits judged a take, for the log.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DriftReport {
    /// Input clock rate over output clock rate − 1, in ppm; `None` when the fits were too short.
    pub ppm: Option<f64>,
    pub input_span_s: f64,
    pub output_span_s: f64,
    /// Residual RMS of the input fit, ns, and of the output fit, ms of timeline time.
    pub input_rms_ns: Option<f64>,
    pub output_rms_ms: Option<f64>,
}

/// The fits' summary for the log.
pub fn drift_report(take: &Take) -> DriftReport {
    let rate = f64::from(take.sample_rate.max(1));
    let flicks_per_ms = FLICKS_PER_SECOND as f64 / 1000.0;
    DriftReport {
        ppm: fitted_ratio(take).map(|ratio| (ratio - 1.0) * 1e6),
        input_span_s: take.input.span_x() / rate,
        output_span_s: take.output.span_x() / NANOS_PER_SECOND,
        input_rms_ns: take.input.residual_rms(),
        output_rms_ms: take.output.residual_rms().map(|rms| rms / flicks_per_ms),
    }
}

/// `ρ = k·v·R / FLICKS_PER_SECOND` from fits that span at least 10 s each (`k`: ns per file
/// sample, `v`: timeline flicks per ns, `R`: the file rate); 1 = no drift.
fn fitted_ratio(take: &Take) -> Option<f64> {
    let rate = f64::from(take.sample_rate.max(1));
    if take.input.span_x() < MIN_FIT_SPAN_SECONDS * rate
        || take.output.span_x() < MIN_FIT_SPAN_SECONDS * NANOS_PER_SECOND
    {
        return None;
    }
    let k = take.input.slope()?;
    let v = take.output.slope()?;
    let ratio = k * v * rate / FLICKS_PER_SECOND as f64;
    ratio.is_finite().then_some(ratio)
}

/// The take's place on the timeline with the latency correction `latency` (positive moves it
/// earlier), design `audio-polish.md` §5.5.2:
///
/// - A take that did not play the timeline goes at the playhead, from its start.
/// - With fits that span at least 10 s and a drift within 0.5 %: the timeline time of file
///   sample 0 comes from the fitted lines, and `ratio` is `Some` when the drift adds up to at
///   least 1 ms over the take.
/// - Otherwise the first clock reading places it ([`place_take`]; without one, the playhead at
///   the take's start).
pub fn align_take(take: &Take, latency: Time) -> Alignment {
    let p = take.playhead;
    if !take.played {
        return Alignment {
            start: p,
            source_in: Time::ZERO,
            ratio: None,
        };
    }
    let rate = take.sample_rate.max(1);
    let fitted = fitted_ratio(take)
        .filter(|ratio| (ratio - 1.0).abs() <= MAX_DRIFT)
        .and_then(|ratio| {
            let tau0 = take.output.at(take.input.at(0.0)?)? - latency.flicks() as f64;
            tau0.is_finite().then_some((ratio, tau0))
        });
    let Some((ratio, tau0)) = fitted else {
        let (t1, n1) = take
            .output
            .first()
            .map_or((take.playhead, take.start_nanos), |(nanos, flicks)| {
                (Time(flicks.round() as i64), nanos.round() as u64)
            });
        let (start, source_in) = place_take(take.c0, t1, n1, p, latency, rate);
        return Alignment {
            start,
            source_in,
            ratio: None,
        };
    };
    let seconds = take.frames as f64 / f64::from(rate);
    let corrected = ((ratio - 1.0).abs() * seconds >= MIN_END_DRIFT_SECONDS).then_some(ratio);
    let lead = p.flicks() as f64 - tau0;
    if lead >= 0.0 {
        let samples = (lead * f64::from(rate) / FLICKS_PER_SECOND as f64).round() as i64;
        Alignment {
            start: p,
            source_in: sample_offset(samples, rate),
            ratio: corrected,
        }
    } else {
        Alignment {
            start: Time(tau0.round() as i64),
            source_in: Time::ZERO,
            ratio: corrected,
        }
    }
}

/// Input frames per resampler call (and per progress report).
const RESAMPLE_BLOCK: usize = 64 * 1024;

fn swr_error(what: &str, err: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("{what}: {err}"))
}

/// `<stem>.aligning.wav` next to `path`.
fn aligning_path(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map_or_else(|| "take".into(), |s| s.to_string_lossy().into_owned());
    path.with_file_name(format!("{stem}.aligning.wav"))
}

/// Resamples the mono `f32` WAV at `path` by `ratio` (output frames = round(frames · ratio)) with
/// swresample's soft compensation: the same rate in and out, forced resampling (filter size 32,
/// phase shift 10, linear interpolation) and `swr_set_compensation(out − in, out)` once after
/// init, so the whole file is stretched evenly. Writes `<stem>.aligning.wav` next to it, then
/// renames it over `path`. `progress(done, total)` in input frames after each 64 k frames;
/// `cancel` stops it (error kind `Interrupted`), deleting the temporary file and keeping the
/// original. Returns the new frame count.
pub fn resample_take(
    path: &Path,
    ratio: f64,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> io::Result<u64> {
    let temp = aligning_path(path);
    let result = resample_into(path, &temp, ratio, progress, cancel);
    match result {
        Ok(frames) => {
            std::fs::rename(&temp, path)?;
            Ok(frames)
        }
        Err(err) => {
            let _ = std::fs::remove_file(&temp);
            Err(err)
        }
    }
}

fn resample_into(
    path: &Path,
    temp: &Path,
    ratio: f64,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> io::Result<u64> {
    let mut reader = hound::WavReader::open(path).map_err(|err| swr_error("open the take", err))?;
    let spec = reader.spec();
    if spec.channels != 1 || spec.sample_format != hound::SampleFormat::Float {
        return Err(io::Error::other("the take is not mono float"));
    }
    let frames = u64::from(reader.duration());
    let wanted = (frames as f64 * ratio).round();
    if !(ratio.is_finite() && ratio > 0.0 && wanted >= 1.0 && wanted < f64::from(i32::MAX)) {
        return Err(io::Error::other(format!("cannot resample by {ratio}")));
    }
    let wanted = wanted as u64;
    let delta = i32::try_from(wanted as i64 - frames as i64)
        .map_err(|_| io::Error::other("the correction is too large"))?;
    let rate = i32::try_from(spec.sample_rate).map_err(|_| io::Error::other("bad sample rate"))?;
    let mono = AVChannelLayout::from_nb_channels(1);
    let mut swr = SwrContext::new(
        &mono,
        ffi::AV_SAMPLE_FMT_FLT,
        rate,
        &mono,
        ffi::AV_SAMPLE_FMT_FLT,
        rate,
    )
    .map_err(|err| swr_error("create the resampler", err))?;
    let options: [(&std::ffi::CStr, i64); 4] = [
        (c"filter_size", 32),
        (c"phase_shift", 10),
        (c"linear_interp", 1),
        // SWR_FLAG_RESAMPLE: resample even though the rates are equal.
        (c"flags", i64::from(ffi::SWR_FLAG_RESAMPLE)),
    ];
    for (name, value) in options {
        // SAFETY: the context is a valid, not yet initialised `SwrContext` (an AVClass object);
        // `name` is a NUL-terminated option name.
        let ret = unsafe { ffi::av_opt_set_int(swr.as_mut_ptr().cast(), name.as_ptr(), value, 0) };
        if ret < 0 {
            return Err(swr_error("set a resampler option", ret));
        }
    }
    swr.init()
        .map_err(|err| swr_error("start the resampler", err))?;
    let distance = i32::try_from(wanted).map_err(|_| io::Error::other("the take is too long"))?;
    // SAFETY: an initialised context; distance > 0. rsmpeg 0.17 has no wrapper for this call.
    let ret = unsafe { ffi::swr_set_compensation(swr.as_mut_ptr(), delta, distance) };
    if ret < 0 {
        return Err(swr_error("set the drift compensation", ret));
    }

    let mut writer = WavWriter::float_mono(temp, spec.sample_rate)?;
    let mut input = Vec::with_capacity(RESAMPLE_BLOCK);
    let mut output = vec![0.0f32; RESAMPLE_BLOCK * 2 + 256];
    let mut samples = reader.samples::<f32>();
    let mut done = 0u64;
    let mut written = 0u64;
    let mut write = |out: &[f32], written: &mut u64| -> io::Result<()> {
        let room = usize::try_from(wanted - *written).unwrap_or(usize::MAX);
        let take = out.len().min(room);
        writer.write(&out[..take])?;
        *written += take as u64;
        Ok(())
    };
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        input.clear();
        for sample in samples.by_ref().take(RESAMPLE_BLOCK) {
            input.push(sample.map_err(|err| swr_error("read the take", err))?);
        }
        let count = input.len();
        let last = count == 0;
        let capacity = swr.get_out_samples(count as i32).max(0) as usize + 256;
        if output.len() < capacity {
            output.resize(capacity, 0.0);
        }
        let mut out_ptr = output.as_mut_ptr().cast::<u8>();
        let in_planes = [input.as_ptr().cast::<u8>()];
        let in_ptr = if last {
            std::ptr::null()
        } else {
            in_planes.as_ptr()
        };
        // SAFETY: `output` has room for `capacity` mono f32 samples; `in_ptr` is NULL with a
        // count of 0 (drain) or points at one plane of `count` f32 samples.
        let converted = unsafe {
            swr.convert(
                &mut out_ptr,
                capacity as i32,
                in_ptr,
                if last { 0 } else { count as i32 },
            )
        }
        .map_err(|err| swr_error("resample the take", err))?;
        write(&output[..converted.max(0) as usize], &mut written)?;
        if last {
            break;
        }
        done += count as u64;
        progress(done, frames);
    }
    // The filter may leave the last sample or two in its delay line: pad to the exact length.
    let missing = usize::try_from(wanted - written).unwrap_or(0);
    if missing > 0 {
        writer.write_silence(missing)?;
    }
    writer.finalize()?;
    Ok(wanted)
}

#[cfg(test)]
mod tests;
