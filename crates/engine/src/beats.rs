//! What the beat tracker listens to (design `beats.md` §4.1): how strongly something new sounds
//! at every moment of a mix, as the spectral flux of [`speech_blocks`]. The tracker itself is
//! [`app_core::beats`].

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use app_core::Project;
use app_core::beats::ONSET_STEP;
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

use crate::speech::{Cancelled, SPEECH_SAMPLE_RATE, speech_blocks};

/// Samples between two onset values: [`ONSET_STEP`] (10 ms).
const HOP: usize = SPEECH_SAMPLE_RATE as usize / 100;
/// Samples of one spectrum: 32 ms, centred on its onset value.
const WINDOW: usize = 512;
/// Bands of equal width in octaves over [`LOWEST_HZ`]..[`HIGHEST_HZ`].
const BANDS: usize = 24;
const LOWEST_HZ: f32 = 40.0;
const HIGHEST_HZ: f32 = 7_500.0;
/// Below this frequency a band counts [`BASS_WEIGHT`] times: the kick and the bass carry the beat.
const BASS_HZ: f32 = 160.0;
const BASS_WEIGHT: f32 = 2.0;
/// How far the logarithm lifts quiet sounds.
const COMPRESSION: f32 = 100.0;
const _: () = assert!(ONSET_STEP.flicks() == app_core::FLICKS_PER_SECOND / 100);

/// The onset strength of the mix of `project`, one value per [`ONSET_STEP`] from 0 to its end.
/// Runs on a job thread; `progress(done, total)` in samples.
pub fn onset_strength(
    project: &Project,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<f32>, Cancelled> {
    let mut meter = OnsetMeter::new();
    speech_blocks(project, cancel, progress, &mut |block| meter.push(block))?;
    Ok(meter.finish())
}

/// The spectral flux of a mono signal at [`SPEECH_SAMPLE_RATE`], fed in blocks of any size.
struct OnsetMeter {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// The first bin of every band and the end of the last one.
    edges: Vec<usize>,
    /// Samples not yet behind every window. Starts with half a window of silence, so window `i` is
    /// centred on sample `i x HOP`.
    pending: Vec<f32>,
    spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
    before: Option<Vec<f32>>,
    flux: Vec<f32>,
    samples: usize,
}

impl OnsetMeter {
    fn new() -> Self {
        let fft = FftPlanner::new().plan_fft_forward(WINDOW);
        let hann = |i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos();
        let bin_hz = SPEECH_SAMPLE_RATE as f32 / WINDOW as f32;
        let mut edges: Vec<usize> = (0..=BANDS)
            .map(|b| LOWEST_HZ * (HIGHEST_HZ / LOWEST_HZ).powf(b as f32 / BANDS as f32))
            .map(|hz| (hz / bin_hz).round().max(1.0) as usize)
            .collect();
        // The lowest bands are narrower than a bin.
        edges.dedup();
        Self {
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            fft,
            window: (0..WINDOW).map(hann).collect(),
            edges,
            pending: vec![0.0; WINDOW / 2],
            spectrum: vec![Complex32::default(); WINDOW],
            before: None,
            flux: Vec::new(),
            samples: 0,
        }
    }

    fn push(&mut self, block: &[f32]) {
        self.samples += block.len();
        self.pending.extend_from_slice(block);
        self.measure();
    }

    /// Measures every full window in `pending`.
    fn measure(&mut self) {
        let mut at = 0;
        while at + WINDOW <= self.pending.len() {
            self.measure_window(at);
            at += HOP;
        }
        self.pending.drain(..at);
    }

    fn measure_window(&mut self, at: usize) {
        let samples = &self.pending[at..at + WINDOW];
        for ((out, sample), weight) in self.spectrum.iter_mut().zip(samples).zip(&self.window) {
            *out = Complex32::new(sample * weight, 0.0);
        }
        self.fft
            .process_with_scratch(&mut self.spectrum, &mut self.scratch);
        // The flux peaks at the window centred on the start of a sound: with this window and
        // compression, 2 ms early on average (measured with the drums of the tests).
        let bands: Vec<f32> = self
            .edges
            .windows(2)
            .map(|edge| {
                let bins = &self.spectrum[edge[0]..edge[1]];
                let power = bins.iter().map(|bin| bin.norm_sqr()).sum::<f32>() / bins.len() as f32;
                // A full-scale sine has a magnitude of a quarter of the window.
                (1.0 + COMPRESSION * power.sqrt() * 4.0 / WINDOW as f32).ln()
            })
            .collect();
        let bass = (BASS_HZ * WINDOW as f32 / SPEECH_SAMPLE_RATE as f32) as usize;
        let flux = self.before.as_ref().map_or(0.0, |before| {
            let rises = bands.iter().zip(before).zip(&self.edges);
            rises
                .map(|((now, then), &bin)| {
                    let weight = if bin <= bass { BASS_WEIGHT } else { 1.0 };
                    weight * (now - then).max(0.0)
                })
                .sum()
        });
        self.flux.push(flux);
        self.before = Some(bands);
    }

    fn finish(mut self) -> Vec<f32> {
        let values = self.samples.div_ceil(HOP);
        self.pending.resize(self.pending.len() + WINDOW, 0.0);
        self.measure();
        self.flux.resize(values, 0.0);
        self.flux
    }
}

#[cfg(test)]
mod tests;
