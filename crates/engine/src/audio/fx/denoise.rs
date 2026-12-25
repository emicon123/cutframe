//! Noise reduction (F3.14): a short-time Fourier transform turns the bins near the clip's measured
//! noise profile down, with the decision-directed gain of Ephraim and Malah (1984), which avoids
//! the warbling ("musical noise") of plain spectral subtraction. Both channels go through one
//! complex transform and share their gains.
//!
//! [`noise_profile`] measures the profile offline: the average spectrum of the quietest passages.
//!
//! The stage delays by one window; [`super::ClipChain`] reads ahead by as much, so the clip does
//! not move. Building it allocates, running it does not.

use std::sync::Arc;

use app_core::audio_fx::{NOISE_BANDS, NOISE_HIGH_HZ, NOISE_LEVEL_RANGE, NOISE_LOW_HZ};
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

/// Windows overlap by three quarters.
const OVERLAP: usize = 4;
/// Reduction at full amount, dB.
const MAX_REDUCTION_DB: f32 = 30.0;
/// The profile is raised by this much (dB), because noise varies around its average.
const OVERESTIMATE_DB: f32 = 3.0;
/// How much of the previous window's estimate the signal estimate keeps.
const SMOOTHING: f32 = 0.96;

/// Frames of one window: the power of two at or above 40 ms.
fn window_frames(rate: u32) -> usize {
    (rate as usize / 25).next_power_of_two().max(256)
}

/// The square root of a periodic Hann window; its square sums to `OVERLAP / 2`.
fn root_hann(frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| (std::f64::consts::PI * i as f64 / frames as f64).sin() as f32)
        .collect()
}

/// The fractional band of `frequency` in a noise profile, clamped to its ends.
fn band_of(frequency: f32) -> f32 {
    let position = (frequency / NOISE_LOW_HZ).ln() / (NOISE_HIGH_HZ / NOISE_LOW_HZ).ln();
    position.clamp(0.0, 1.0) * (NOISE_BANDS - 1) as f32
}

/// What turns the squared magnitude of a bin into power per hertz (one-sided).
fn density_scale(window: &[f32], rate: u32) -> f32 {
    let energy: f32 = window.iter().map(|w| w * w).sum();
    2.0 / (rate as f32 * energy)
}

/// The mean squared magnitude of both channels in bin `k` of a transform of `l + i r`.
fn bin_power(spectrum: &[Complex32], k: usize) -> f32 {
    let mirror = (spectrum.len() - k) % spectrum.len();
    (spectrum[k].norm_sqr() + spectrum[mirror].norm_sqr()) * 0.25
}

pub struct Denoiser {
    rate: u32,
    amount: f32,
    profile: Vec<f32>,
    window: Vec<f32>,
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    /// The last window of input and the output being added up, both rings of one window.
    input: Vec<Complex32>,
    output: Vec<Complex32>,
    position: usize,
    spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
    /// Per bin up to the middle: the noise power, and gain² x power of the previous window.
    noise: Vec<f32>,
    previous: Vec<f32>,
    fresh: bool,
}

impl std::fmt::Debug for Denoiser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Denoiser")
            .field("rate", &self.rate)
            .field("amount", &self.amount)
            .finish_non_exhaustive()
    }
}

impl Denoiser {
    pub fn new(rate: u32) -> Self {
        let n = window_frames(rate);
        let mut planner = FftPlanner::new();
        let forward = planner.plan_fft_forward(n);
        let inverse = planner.plan_fft_inverse(n);
        let scratch = forward
            .get_inplace_scratch_len()
            .max(inverse.get_inplace_scratch_len());
        let zero = Complex32::default();
        Self {
            rate,
            amount: 0.0,
            profile: Vec::with_capacity(NOISE_BANDS),
            window: root_hann(n),
            forward,
            inverse,
            input: vec![zero; n],
            output: vec![zero; n],
            position: 0,
            spectrum: vec![zero; n],
            scratch: vec![zero; scratch],
            noise: vec![0.0; n / 2 + 1],
            previous: vec![0.0; n / 2 + 1],
            fresh: true,
        }
    }

    /// Frames between a frame going in and coming out.
    pub fn latency(rate: u32) -> usize {
        window_frames(rate)
    }

    /// `profile` has [`NOISE_BANDS`] levels.
    pub fn set(&mut self, amount: f32, profile: &[f32]) {
        self.amount = amount;
        if self.profile == profile {
            return;
        }
        self.profile.clear();
        self.profile.extend_from_slice(profile);
        let n = self.window.len();
        let scale = density_scale(&self.window, self.rate);
        for (k, noise) in self.noise.iter_mut().enumerate() {
            let band = band_of(k as f32 * self.rate as f32 / n as f32);
            let (low, part) = (band as usize, band.fract());
            let high = (low + 1).min(NOISE_BANDS - 1);
            let level = profile[low] + (profile[high] - profile[low]) * part;
            *noise = 10f32.powf((level + OVERESTIMATE_DB) / 10.0) / scale;
        }
    }

    pub fn reset(&mut self) {
        self.input.fill(Complex32::default());
        self.output.fill(Complex32::default());
        self.position = 0;
        self.fresh = true;
    }

    pub fn process(&mut self, pcm: &mut [f32]) {
        let n = self.window.len();
        for frame in pcm.as_chunks_mut::<2>().0 {
            // The slot holds the frame that came in one window ago, finished by now.
            let out = std::mem::take(&mut self.output[self.position]);
            self.input[self.position] = Complex32::new(frame[0], frame[1]);
            *frame = [out.re, out.im];
            self.position = (self.position + 1) % n;
            if self.position.is_multiple_of(n / OVERLAP) {
                self.transform();
            }
        }
    }

    fn transform(&mut self) {
        let n = self.window.len();
        let ring = |i: usize| (self.position + i) % n;
        for (i, (bin, w)) in self.spectrum.iter_mut().zip(&self.window).enumerate() {
            *bin = self.input[ring(i)] * *w;
        }
        self.forward
            .process_with_scratch(&mut self.spectrum, &mut self.scratch);
        let floor = 10f32.powf(-self.amount * MAX_REDUCTION_DB / 20.0);
        let keep = if std::mem::take(&mut self.fresh) {
            0.0
        } else {
            SMOOTHING
        };
        for k in 0..=n / 2 {
            let power = bin_power(&self.spectrum, k);
            let noise = self.noise[k].max(1e-20);
            // The signal-to-noise ratio, partly from what the previous window let through.
            let ratio =
                keep * self.previous[k] / noise + (1.0 - keep) * (power / noise - 1.0).max(0.0);
            let gain = (ratio / (1.0 + ratio)).max(floor);
            self.previous[k] = gain * gain * power;
            self.spectrum[k] *= gain;
            let mirror = n - k;
            if mirror < n && mirror != k {
                self.spectrum[mirror] *= gain;
            }
        }
        self.inverse
            .process_with_scratch(&mut self.spectrum, &mut self.scratch);
        let scale = 2.0 / (OVERLAP * n) as f32;
        for (i, (bin, w)) in self.spectrum.iter().zip(&self.window).enumerate() {
            self.output[(self.position + i) % n] += *bin * (*w * scale);
        }
    }
}

/// The quietest part of the sound that is taken as noise.
const QUIET_PART: f64 = 0.05;
/// Windows (half overlapping) that are averaged to find quiet passages: about 0.2 s.
const PASSAGE_WINDOWS: usize = 8;
/// Quieter than this is digital silence, which says nothing about the noise, dBFS.
const DIGITAL_SILENCE_DB: f32 = -90.0;
/// The loud parts must be this much louder than the quiet ones, dB; otherwise there is no pause.
const MIN_CONTRAST_DB: f32 = 6.0;

/// Collects the spectrum of a sound to find its background noise.
pub struct NoiseMeter {
    rate: u32,
    window: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
    pending: Vec<Complex32>,
    spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
    /// Per window: its mean power and the power per hertz of each band.
    windows: Vec<(f32, [f32; NOISE_BANDS])>,
}

impl std::fmt::Debug for NoiseMeter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoiseMeter")
            .field("rate", &self.rate)
            .field("windows", &self.windows.len())
            .finish_non_exhaustive()
    }
}

impl NoiseMeter {
    pub fn new(rate: u32) -> Self {
        let n = window_frames(rate);
        let fft = FftPlanner::new().plan_fft_forward(n);
        Self {
            rate,
            window: root_hann(n),
            pending: Vec::with_capacity(n),
            spectrum: vec![Complex32::default(); n],
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            fft,
            windows: Vec::new(),
        }
    }

    pub fn add(&mut self, stereo: &[f32]) {
        let n = self.window.len();
        for &[l, r] in stereo.as_chunks::<2>().0 {
            self.pending.push(Complex32::new(l, r));
            if self.pending.len() == n {
                self.measure();
                self.pending.drain(..n / 2);
            }
        }
    }

    fn measure(&mut self) {
        let n = self.window.len();
        let mean = self.pending.iter().map(|x| x.norm_sqr()).sum::<f32>() / (2 * n) as f32;
        if 10.0 * mean.max(1e-20).log10() < DIGITAL_SILENCE_DB {
            return;
        }
        for ((bin, x), w) in self
            .spectrum
            .iter_mut()
            .zip(&self.pending)
            .zip(&self.window)
        {
            *bin = *x * *w;
        }
        self.fft
            .process_with_scratch(&mut self.spectrum, &mut self.scratch);
        let scale = density_scale(&self.window, self.rate);
        let mut bands = [0.0f32; NOISE_BANDS];
        let mut counts = [0u32; NOISE_BANDS];
        let hertz = self.rate as f32 / n as f32;
        for k in 1..n / 2 {
            let frequency = k as f32 * hertz;
            if !(NOISE_LOW_HZ * 0.8..=NOISE_HIGH_HZ * 1.2).contains(&frequency) {
                continue;
            }
            let band = band_of(frequency).round() as usize;
            bands[band] += bin_power(&self.spectrum, k) * scale;
            counts[band] += 1;
        }
        // Narrow low bands may fall between two bins, high ones above half the sample rate.
        for band in 0..NOISE_BANDS {
            if counts[band] > 0 {
                bands[band] /= counts[band] as f32;
            } else {
                let position = band as f32 / (NOISE_BANDS - 1) as f32;
                let frequency = NOISE_LOW_HZ * (NOISE_HIGH_HZ / NOISE_LOW_HZ).powf(position);
                let k = ((frequency / hertz).round() as usize).clamp(1, n / 2 - 1);
                bands[band] = bin_power(&self.spectrum, k) * scale;
            }
        }
        self.windows.push((mean, bands));
    }

    /// The noise profile: the mean spectrum of the quietest passages. `None` when the sound is
    /// shorter than one passage, silent, or has no pause.
    pub fn profile(&self) -> Option<Vec<f32>> {
        let passages = self.windows.windows(PASSAGE_WINDOWS);
        let mut order: Vec<(f32, usize)> = passages
            .map(|p| p.iter().map(|w| w.0).sum::<f32>() / PASSAGE_WINDOWS as f32)
            .enumerate()
            .map(|(i, power)| (power, i))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let quiet = ((order.len() as f64 * QUIET_PART).ceil() as usize).min(order.len());
        let loud = order.get(order.len().checked_sub(1)? * 9 / 10)?.0;
        let mean = order[..quiet].iter().map(|p| p.0).sum::<f32>() / quiet as f32;
        if 10.0 * (loud / mean).log10() < MIN_CONTRAST_DB {
            return None;
        }
        let mut used = vec![false; self.windows.len()];
        for &(_, first) in &order[..quiet] {
            used[first..first + PASSAGE_WINDOWS].fill(true);
        }
        let mut sum = [0.0f64; NOISE_BANDS];
        let mut count = 0;
        for ((_, bands), _) in self.windows.iter().zip(&used).filter(|(_, used)| **used) {
            count += 1;
            for (total, band) in sum.iter_mut().zip(bands) {
                *total += f64::from(*band);
            }
        }
        let (low, high) = NOISE_LEVEL_RANGE;
        let level = |total: f64| 10.0 * (total / f64::from(count)).max(1e-30).log10() as f32;
        Some(sum.iter().map(|&t| level(t).clamp(low, high)).collect())
    }
}
