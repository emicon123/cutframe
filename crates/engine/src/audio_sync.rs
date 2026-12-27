//! Where one recording lies in another (design `audio-sync.md` §3): the camera's sound and the
//! recorder's, compared by what they have in common.
//!
//! 1. **Coarse:** both sounds become the changes of their loudness in [`BANDS`] frequency bands,
//!    every 10 ms. That survives another microphone, distance, echo and automatic gain, which a
//!    comparison of the waves does not. Their cross-correlation over every possible offset, each
//!    judged by the length of its overlap, gives the few offsets that stand out.
//! 2. **Fine:** around each, pieces of the waves themselves are compared (GCC-PHAT). The pieces that
//!    agree tell the true offset from its look-alikes (another bar of the same music), to a
//!    fraction of a millisecond, and how far the two clocks drift apart.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use app_core::{FLICKS_PER_SECOND, Project, Time};
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

use crate::speech::{Cancelled, SPEECH_SAMPLE_RATE, speech_blocks};

/// Rate of the kept waves: half of the speech mix. Voices and most noises lie below 4 kHz.
const RATE: usize = SPEECH_SAMPLE_RATE as usize / 2;
/// Samples between two feature values (10 ms) and of one spectrum (32 ms).
const HOP: usize = RATE / 100;
const WINDOW: usize = 256;
/// Bands of equal width in octaves over [`LOWEST_HZ`]..[`HIGHEST_HZ`]: above rumble and wind.
const BANDS: usize = 12;
const LOWEST_HZ: f32 = 150.0;
const HIGHEST_HZ: f32 = 3_800.0;
/// Below this share of its mean power a band counts as silent.
const SILENCE: f64 = 1e-3;
/// The power of a band below which only the rounding to 16 bits is heard (about -65 dBFS).
const ROUNDING: f64 = 1e4;
/// A band whose level changes less than this (mean square; its root is 0.4 dB) holds nothing but a
/// steady tone: what changes is rounding.
const STEADY: f64 = 0.01;
/// Feature values two sounds have to share at least (1.5 s).
const MIN_OVERLAP: usize = 150;
/// How far an offset has to stand out, in deviations of all the others: to be looked at closely,
/// and to be taken although the waves do not confirm it. Of a million offsets of unrelated sounds,
/// the best is about 5 deviations out; steady rhythms reach 9.
const MIN_SCORE: f32 = 4.0;
const SURE_SCORE: f32 = 12.0;
/// The most offsets looked at closely, their least distance in values, and the least share of the
/// best one's score.
const CANDIDATES: usize = 12;
const APART: usize = 5;
const MIN_SHARE: f32 = 0.5;

/// One piece of the fine comparison: 4 s.
const PIECE: usize = 1 << 15;
/// The most pieces compared.
const PIECES: usize = 64;
/// How far from the coarse offset the fine one may be, and how much farther per sample from the
/// middle of the overlap: two clocks 200 ppm apart.
const SLACK: usize = RATE / 20;
const MAX_DRIFT: f64 = 200e-6;
/// How far a piece's best offset has to stand out from its others, in deviations.
const MIN_PEAK: f32 = 7.0;
/// How far the pieces that agree have to stand out together: 3 s of speech behind loud noise reach
/// 14, chance meetings of two drum tracks 10.
const MIN_STRENGTH: f32 = 12.0;
/// Pieces agree when they are this close to the common line, in samples (3 ms).
const AGREE: f64 = RATE as f64 * 0.003;

/// The sound of one clip, ready to be compared.
pub struct SyncSound {
    wave: Vec<i16>,
    /// [`BANDS`] values per [`HOP`], one band after the other.
    features: Vec<Vec<f32>>,
}

/// Where a sound lies in another one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyncMatch {
    /// The start of the second sound, from the start of the first; may be negative.
    pub offset: Time,
    /// How sure the match is, to choose between sounds: how far it stands out in the waves, or 0
    /// when only the loudness tells.
    pub strength: f32,
    /// How far apart the sounds are at the ends of what they share, when their clocks differ. In
    /// the middle they are in sync.
    pub drift: Time,
}

impl std::fmt::Debug for SyncSound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut debug = f.debug_struct("SyncSound");
        debug
            .field("samples", &self.wave.len())
            .finish_non_exhaustive()
    }
}

impl SyncSound {
    /// Listens to the mix of `project` from 0 to its end. `progress(done, total)` in samples.
    pub fn listen(
        project: &Project,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Self, Cancelled> {
        let mut wave = Vec::new();
        // The last sample of the block before; pairs never straddle blocks of even length.
        let mut before = 0.0f32;
        speech_blocks(project, cancel, progress, &mut |block| {
            for pair in block.chunks(2) {
                // A small low-pass (1 2 1) before every second sample is dropped.
                let next = pair.get(1).copied().unwrap_or(0.0);
                let sample = 0.25 * before + 0.5 * pair[0] + 0.25 * next;
                before = next;
                wave.push((sample * f32::from(i16::MAX)) as i16);
            }
        })?;
        Ok(Self::new(wave))
    }

    fn new(wave: Vec<i16>) -> Self {
        let features = features(&wave);
        Self { wave, features }
    }

    fn values(&self) -> usize {
        self.features[0].len()
    }
}

/// How the loudness of every band changes, one value per [`HOP`] and band, each band with a mean
/// square of 1 (0 throughout for a silent or steady one).
fn features(wave: &[i16]) -> Vec<Vec<f32>> {
    let fft = FftPlanner::new().plan_fft_forward(WINDOW);
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut spectrum = vec![Complex32::default(); WINDOW];
    let window: Vec<f32> = (0..WINDOW)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos())
        .collect();
    let edges: Vec<usize> = (0..=BANDS)
        .map(|b| LOWEST_HZ * (HIGHEST_HZ / LOWEST_HZ).powf(b as f32 / BANDS as f32))
        .map(|hz| (hz * WINDOW as f32 / RATE as f32).round() as usize)
        .collect();

    // Whole windows only: a cut-off one would sound like a change where the clip just ends.
    let values = (wave.len() + HOP).saturating_sub(WINDOW) / HOP;
    let mut bands = vec![Vec::new(); BANDS];
    for i in 0..values {
        for (k, (out, weight)) in spectrum.iter_mut().zip(&window).enumerate() {
            *out = Complex32::new(f32::from(wave[i * HOP + k]) * weight, 0.0);
        }
        fft.process_with_scratch(&mut spectrum, &mut scratch);
        for (band, edge) in bands.iter_mut().zip(edges.windows(2)) {
            let bins = &spectrum[edge[0]..edge[1].max(edge[0] + 1)];
            band.push(bins.iter().map(|bin| bin.norm_sqr()).sum::<f32>());
        }
    }
    for band in &mut bands {
        let mean = band.iter().map(|&p| f64::from(p)).sum::<f64>() / values.max(1) as f64;
        let floor = (mean * SILENCE).max(ROUNDING) as f32;
        let level: Vec<f32> = band.iter().map(|&p| (p + floor).ln()).collect();
        for (i, out) in band.iter_mut().enumerate() {
            let (from, to) = (i.saturating_sub(1), (i + 1).min(values - 1));
            *out = level[to] - level[from];
        }
        let power = band.iter().map(|&v| f64::from(v * v)).sum::<f64>() / values.max(1) as f64;
        let scale = if power > STEADY {
            power.sqrt().recip() as f32
        } else {
            0.0
        };
        for out in band {
            *out *= scale;
        }
    }
    bands
}

/// Where `moving` lies in `fixed`, or `None` when they have no sound in common that stands out.
pub fn find_offset(
    fixed: &SyncSound,
    moving: &SyncSound,
    cancel: &AtomicBool,
) -> Result<Option<SyncMatch>, Cancelled> {
    let candidates = coarse(fixed, moving, cancel)?;
    let mut best: Option<Line> = None;
    for &(lag, _) in &candidates {
        let near = (lag * HOP as f64).round() as i64;
        let line = fine(&fixed.wave, &moving.wave, near, cancel)?;
        if let Some(line) = line.filter(|l| l.strength > best.map_or(MIN_STRENGTH, |b| b.strength))
        {
            best = Some(line);
        }
    }
    // The microphones may have heard the same too differently to compare the waves.
    let unconfirmed = || {
        let &(lag, _) = candidates.first().filter(|c| c.1 >= SURE_SCORE)?;
        Some(Line {
            offset: lag * HOP as f64,
            drift: 0.0,
            strength: 0.0,
        })
    };
    let Some(line) = best.or_else(unconfirmed) else {
        return Ok(None);
    };
    let time = |samples: f64| {
        Time::from_flicks((samples * (FLICKS_PER_SECOND / RATE as i64) as f64).round() as i64)
    };
    Ok(Some(SyncMatch {
        offset: time(line.offset),
        strength: line.strength,
        drift: time(line.drift.abs()),
    }))
}

/// The offsets in feature values that stand out, and by how much; the best first.
fn coarse(
    fixed: &SyncSound,
    moving: &SyncSound,
    cancel: &AtomicBool,
) -> Result<Vec<(f64, f32)>, Cancelled> {
    let (a, b) = (fixed.values(), moving.values());
    if a.min(b) < MIN_OVERLAP {
        return Ok(Vec::new());
    }
    let size = (a + b).next_power_of_two();
    let mut planner = FftPlanner::new();
    let (forward, inverse) = (
        planner.plan_fft_forward(size),
        planner.plan_fft_inverse(size),
    );
    let mut sum = vec![Complex32::default(); size];
    // Both are real, so one transform does for both: x = f + im.
    let mut both = vec![Complex32::default(); size];
    for (f, m) in fixed.features.iter().zip(&moving.features) {
        if cancel.load(Ordering::Relaxed) {
            return Err(Cancelled);
        }
        for (i, out) in both.iter_mut().enumerate() {
            let at = |values: &[f32]| values.get(i).copied().unwrap_or(0.0);
            *out = Complex32::new(at(f), at(m));
        }
        forward.process(&mut both);
        for (i, out) in sum.iter_mut().enumerate() {
            let (f, m) = split_pair(&both, i);
            *out += f * m.conj();
        }
    }
    drop(both);
    inverse.process(&mut sum);

    let (fixed_energy, moving_energy) = (energy(&fixed.features), energy(&moving.features));
    // Offsets from -(b - MIN_OVERLAP) to a - MIN_OVERLAP.
    let first = MIN_OVERLAP as i64 - b as i64;
    let scores: Vec<f32> = (first..=(a - MIN_OVERLAP) as i64)
        .map(|lag| {
            let from = lag.max(0) as usize;
            let to = (lag + b as i64).min(a as i64) as usize;
            let shared = |energy: &[f64], shift: i64| {
                energy[(to as i64 - shift) as usize] - energy[(from as i64 - shift) as usize]
            };
            let power = shared(&fixed_energy, 0) * shared(&moving_energy, lag);
            // Next to nothing but silence.
            let least = 1e-4 * ((to - from) as f64 * BANDS as f64).powi(2);
            if power <= least {
                return 0.0;
            }
            let index = lag.rem_euclid(size as i64) as usize;
            let product = f64::from(sum[index].re) / size as f64;
            (product / power.sqrt() * ((to - from) as f64).sqrt()) as f32
        })
        .collect();
    let mut sizes: Vec<f32> = scores.iter().map(|s| s.abs()).collect();
    let middle = sizes.len() / 2;
    // The median size of a normally distributed value is 0.6745 deviations.
    let deviation = *sizes.select_nth_unstable_by(middle, f32::total_cmp).1 / 0.6745;
    if deviation <= 0.0 {
        return Ok(Vec::new());
    }
    let top = scores.iter().copied().fold(0.0, f32::max);
    let least = (MIN_SCORE * deviation).max(MIN_SHARE * top);
    let mut standing: Vec<usize> = (0..scores.len()).filter(|&i| scores[i] >= least).collect();
    standing.sort_by(|&i, &j| scores[j].total_cmp(&scores[i]));
    let mut chosen: Vec<usize> = Vec::new();
    for at in standing {
        if chosen.len() < CANDIDATES && chosen.iter().all(|&c| c.abs_diff(at) >= APART) {
            chosen.push(at);
        }
    }
    Ok(chosen
        .into_iter()
        .map(|at| {
            let lag = (first + at as i64) as f64 + peak_shift(&scores, at);
            (lag, scores[at] / deviation)
        })
        .collect())
}

/// The spectra of two real signals out of the one of `a + ib`, at bin `i`.
fn split_pair(both: &[Complex32], i: usize) -> (Complex32, Complex32) {
    let mirror = both[(both.len() - i) % both.len()].conj();
    let (sum, difference) = (both[i] + mirror, both[i] - mirror);
    (
        sum * 0.5,
        Complex32::new(difference.im * 0.5, -difference.re * 0.5),
    )
}

/// The energy of all values before each one, and of all.
fn energy(features: &[Vec<f32>]) -> Vec<f64> {
    let mut sum = 0.0;
    std::iter::once(0.0)
        .chain((0..features[0].len()).map(|i| {
            sum += features.iter().map(|b| f64::from(b[i] * b[i])).sum::<f64>();
            sum
        }))
        .collect()
}

/// How far the top of the parabola through `values` around `at` is from it, within half a value.
fn peak_shift(values: &[f32], at: usize) -> f64 {
    let (Some(&before), Some(&after)) = (at.checked_sub(1).map(|i| &values[i]), values.get(at + 1))
    else {
        return 0.0;
    };
    let bend = f64::from(before) - 2.0 * f64::from(values[at]) + f64::from(after);
    if bend >= 0.0 {
        return 0.0;
    }
    (0.5 * f64::from(before - after) / bend).clamp(-0.5, 0.5)
}

/// What pieces of two waves agree on.
#[derive(Debug, Clone, Copy)]
struct Line {
    /// The offset in samples, exact in the middle of the overlap.
    offset: f64,
    /// By how many samples it differs at the ends of the overlap.
    drift: f64,
    /// How far the peaks of the pieces that agree stand out, together.
    strength: f32,
}

/// The offset around `coarse` that pieces of the waves agree on, if they do.
fn fine(
    fixed: &[i16],
    moving: &[i16],
    coarse: i64,
    cancel: &AtomicBool,
) -> Result<Option<Line>, Cancelled> {
    let from = coarse.max(0);
    let to = (coarse + moving.len() as i64).min(fixed.len() as i64);
    let (length, middle) = (to - from, (from + to) as f64 / 2.0);
    let count = (2 * length / PIECE as i64 + 1).clamp(1, PIECES as i64);
    let mut phat = Phat::new();
    let mut found: Vec<Piece> = Vec::new();
    for i in 0..count {
        if cancel.load(Ordering::Relaxed) {
            return Err(Cancelled);
        }
        let room = (length - PIECE as i64).max(0);
        let start = from + if count > 1 { room * i / (count - 1) } else { 0 };
        let at = start as f64 + PIECE.min(length as usize) as f64 / 2.0 - middle;
        let reach = SLACK + (at.abs() * MAX_DRIFT) as usize;
        if let Some((shift, peak)) = phat.shift(fixed, start, moving, start - coarse, reach) {
            found.push(Piece { at, shift, peak });
        }
    }
    Ok(
        common_line(&found, count as usize).map(|(shift, slope, strength)| Line {
            offset: coarse as f64 + shift,
            drift: slope * length as f64 / 2.0,
            strength,
        }),
    )
}

/// One piece of the fine comparison.
struct Piece {
    /// Its middle, from the middle of the overlap.
    at: f64,
    /// Its offset from the coarse one.
    shift: f64,
    /// How far that stands out.
    peak: f32,
}

/// The line most of `found` lie on, as its shift at 0, its slope and its strength. `None` when
/// fewer than a quarter of the `of` pieces compared, or than half of those found, do.
fn common_line(found: &[Piece], of: usize) -> Option<(f64, f64, f32)> {
    let on = |shift: f64, slope: f64| {
        found
            .iter()
            .filter(move |p| (p.shift - shift - slope * p.at).abs() <= AGREE)
    };
    let level = found.iter().map(|p| (p.shift, 0.0));
    let through_two = found.iter().enumerate().flat_map(|(i, p)| {
        found[i + 1..].iter().filter_map(move |q| {
            let slope = (q.shift - p.shift) / (q.at - p.at);
            // Also not when it is not a number.
            (slope.abs() <= MAX_DRIFT).then_some((p.shift - slope * p.at, slope))
        })
    });
    let (agree, shift, slope) = level
        .chain(through_two)
        .map(|(shift, slope)| (on(shift, slope).count(), shift, slope))
        // The first of equals: no slope without need.
        .reduce(|best, line| if line.0 > best.0 { line } else { best })?;
    if 4 * agree < of || 2 * agree < found.len() {
        return None;
    }
    // Least squares over those that agree.
    let n = agree as f64;
    let mean = |f: &dyn Fn(&Piece) -> f64| on(shift, slope).map(f).sum::<f64>() / n;
    let (at, value) = (mean(&|p| p.at), mean(&|p| p.shift));
    let spread = mean(&|p| (p.at - at).powi(2));
    let strength = on(shift, slope)
        .map(|p| p.peak * p.peak)
        .sum::<f32>()
        .sqrt();
    // A few pieces side by side say nothing about the clocks.
    let slope = if agree >= 4 && spread > 0.0 {
        mean(&|p| (p.at - at) * (p.shift - value)) / spread
    } else {
        0.0
    };
    Some((value - slope * at, slope, strength))
}

/// The generalised cross-correlation with phase transform of two pieces: only the phases count, so
/// echo and the colour of a microphone smear its peak little.
struct Phat {
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    both: Vec<Complex32>,
    scratch: Vec<Complex32>,
}

impl Phat {
    fn new() -> Self {
        let mut planner = FftPlanner::new();
        let forward = planner.plan_fft_forward(2 * PIECE);
        let inverse = planner.plan_fft_inverse(2 * PIECE);
        let scratch = forward
            .get_inplace_scratch_len()
            .max(inverse.get_inplace_scratch_len());
        Self {
            forward,
            inverse,
            both: vec![Complex32::default(); 2 * PIECE],
            scratch: vec![Complex32::default(); scratch],
        }
    }

    /// By how many samples, at most `reach`, `moving` from `moving_at` on lies later than `fixed`
    /// from `fixed_at` on, and how far that stands out. `None` when no offset does.
    fn shift(
        &mut self,
        fixed: &[i16],
        fixed_at: i64,
        moving: &[i16],
        moving_at: i64,
        reach: usize,
    ) -> Option<(f64, f32)> {
        let size = self.both.len();
        for (i, out) in self.both.iter_mut().enumerate() {
            let at = |wave: &[i16], from: i64| {
                let sample = usize::try_from(from + i as i64)
                    .ok()
                    .filter(|_| i < PIECE)
                    .and_then(|i| wave.get(i));
                sample.map_or(0.0, |&s| f32::from(s))
            };
            *out = Complex32::new(at(fixed, fixed_at), at(moving, moving_at));
        }
        self.forward
            .process_with_scratch(&mut self.both, &mut self.scratch);
        let bin = |hz: f32| (hz * size as f32 / RATE as f32) as usize;
        let (low, high) = (bin(LOWEST_HZ), bin(HIGHEST_HZ));
        let half = size / 2;
        let cross: Vec<Complex32> = (0..=half)
            .map(|i| {
                if !(low..=high).contains(&i) {
                    return Complex32::default();
                }
                let (f, m) = split_pair(&self.both, i);
                let product = f * m.conj();
                let size = product.norm();
                if size > 0.0 {
                    product / size
                } else {
                    Complex32::default()
                }
            })
            .collect();
        for (i, value) in cross.into_iter().enumerate() {
            self.both[i] = value;
            if i > 0 && i < half {
                self.both[size - i] = value.conj();
            }
        }
        self.inverse
            .process_with_scratch(&mut self.both, &mut self.scratch);
        let near: Vec<f32> = (0..=2 * reach)
            .map(|i| self.both[(size + i - reach) % size].re)
            .collect();
        let best = (0..near.len()).max_by(|&i, &j| near[i].total_cmp(&near[j]))?;
        let deviation = (near.iter().map(|v| v * v).sum::<f32>() / near.len() as f32).sqrt();
        let peak = near[best] / deviation;
        (peak >= MIN_PEAK).then(|| (best as f64 - reach as f64 + peak_shift(&near, best), peak))
    }
}

#[cfg(test)]
mod tests;
