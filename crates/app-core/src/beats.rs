//! Beat tracking (design `beats.md` §4): the beats of a piece of music from its onset strength,
//! the timeline times of beat markers, and which of them a cut goes on. The engine measures the
//! onsets (`engine::beats`).
//!
//! One tempo for the whole piece comes from the autocorrelation of the onsets. Music made to a click
//! gets an even grid at that tempo, which stays on the beat through quiet passages and off-beat
//! accents. Where no grid fits, the beats are the chain of Ellis, "Beat Tracking by Dynamic
//! Programming" (2007), that best trades onset strength against a steady distance. The chain may
//! drift around the tempo, so live music stays on the beat; a piece that changes its tempo for good
//! does not.

use serde::{Deserialize, Serialize};

use crate::model::{Clip, Marker, Rgba8, Track, TrackId};
use crate::silence::ENVELOPE_WINDOW;
use crate::time::{FLICKS_PER_SECOND, Time};

/// The colour that makes a clip marker a beat marker (F2.85, F3.20).
pub const BEAT_MARKER_COLOR: Rgba8 = Rgba8::rgb(0x22, 0xd3, 0xee);

/// Distance of two onset values: one value per 10 ms, value `i` at time `i x ONSET_STEP`.
pub const ONSET_STEP: Time = ENVELOPE_WINDOW;

/// Onset values per second.
const RATE: f64 = FLICKS_PER_SECOND as f64 / ONSET_STEP.flicks() as f64;
/// The tempos looked for, in beats per minute.
const TEMPOS: (f64, f64) = (55.0, 210.0);
/// The tempo preferred between a beat and its double or half, and how strongly (octaves).
const USUAL_TEMPO: f64 = 120.0;
const TEMPO_SPREAD: f64 = 1.0;
/// How much a beat off the steady distance costs against the strength of its onset.
const TIGHTNESS: f64 = 100.0;
/// Below this share of the onsets' energy repeating at the tempo there is no beat.
const MIN_PERIODICITY: f64 = 0.12;
/// The share of the freer chain's onsets an even grid has to hit to be taken instead.
const GRID_SHARE: f64 = 0.7;
/// The onset near a beat it is moved onto, in values to each side.
const SNAP: usize = 3;

/// Whether `marker` is a beat marker.
pub fn is_beat(marker: &Marker) -> bool {
    marker.color == BEAT_MARKER_COLOR
}

/// The beats of a piece whose onset strengths are `onsets` ([`ONSET_STEP`] apart), in time order.
/// Empty when there is no steady beat (speech, noise, silence, less than about four beats).
pub fn detect_beats(onsets: &[f32]) -> Vec<Time> {
    let strength = normalised(onsets);
    let Some(period) = beat_period(&strength) else {
        return Vec::new();
    };
    let smooth = smoothed(&strength, period / 32.0);
    let chain = best_chain(&smooth, period);
    let grid = steady_grid(&smooth, period);
    let hit = |beats: &[usize]| beats.iter().map(|&beat| smooth[beat]).sum::<f64>();
    let beats = if hit(&grid) >= GRID_SHARE * hit(&chain) {
        grid
    } else {
        chain
    };
    without_weak_ends(&beats, &smooth)
        .into_iter()
        .map(|beat| {
            let at = snapped(&strength, beat);
            Time::from_flicks((at * ONSET_STEP.flicks() as f64).round() as i64)
        })
        .collect()
}

/// The tempo of `beats`: the median distance, in beats per minute. `None` for fewer than two.
pub fn tempo(beats: &[Time]) -> Option<f32> {
    let mut steps: Vec<Time> = beats.windows(2).map(|pair| pair[1] - pair[0]).collect();
    steps.sort_unstable();
    let middle = steps.get(steps.len() / 2)?.as_seconds_f64();
    (middle > 0.0).then(|| (60.0 / middle) as f32)
}

/// `onsets` over their surroundings (half a second to each side), in units of their deviation.
/// All zero when nothing changes.
fn normalised(onsets: &[f32]) -> Vec<f64> {
    let reach = (RATE / 2.0) as usize;
    let mut sums = Vec::with_capacity(onsets.len() + 1);
    sums.push(0.0f64);
    for &onset in onsets {
        sums.push(sums[sums.len() - 1] + f64::from(onset));
    }
    let mut out: Vec<f64> = onsets
        .iter()
        .enumerate()
        .map(|(i, &onset)| {
            let (from, to) = (i.saturating_sub(reach), (i + reach + 1).min(onsets.len()));
            let mean = (sums[to] - sums[from]) / (to - from) as f64;
            (f64::from(onset) - mean).max(0.0)
        })
        .collect();
    let power = out.iter().map(|v| v * v).sum::<f64>() / out.len().max(1) as f64;
    let scale = if power > 1e-12 {
        1.0 / power.sqrt()
    } else {
        0.0
    };
    for value in &mut out {
        *value *= scale;
    }
    out
}

/// The distance of two beats, in values; `None` without a steady beat.
fn beat_period(strength: &[f64]) -> Option<f64> {
    let lag_of = |bpm: f64| RATE * 60.0 / bpm;
    let (shortest, longest) = (lag_of(TEMPOS.1) as usize, lag_of(TEMPOS.0).ceil() as usize);
    if strength.len() < 4 * shortest {
        return None;
    }
    // Onsets a value apart still count as the same: real tempos are not whole numbers of values.
    let soft = smoothed(strength, 1.0);
    let mean = soft.iter().sum::<f64>() / soft.len() as f64;
    let centred: Vec<f64> = soft.iter().map(|v| v - mean).collect();
    let correlation = |lag: usize| -> f64 {
        if lag + shortest >= centred.len() {
            return 0.0;
        }
        let sum: f64 = centred
            .iter()
            .zip(&centred[lag..])
            .map(|(a, b)| a * b)
            .sum();
        sum / (centred.len() - lag) as f64
    };
    let energy = correlation(0);
    if energy <= 0.0 {
        return None;
    }
    let table: Vec<f64> = (0..=6 * longest + 3)
        .map(|lag| correlation(lag) / energy)
        .collect();
    // The bar repeats best: four beats, or three, or two bars of three. Accents three sixteenths
    // apart can repeat better than the beat itself does, but make no such bar.
    let near = |lag: usize, slack: usize| {
        table[lag.saturating_sub(slack)..=lag + slack]
            .iter()
            .copied()
            .fold(f64::MIN, f64::max)
    };
    let score = |lag: usize| {
        let octaves = (lag as f64 / lag_of(USUAL_TEMPO)).log2() / TEMPO_SPREAD;
        let bar = near(4 * lag, 2).max(near(3 * lag, 2)).max(near(6 * lag, 3));
        let repeats = 2.0 * table[lag] + near(2 * lag, 1) + 3.0 * bar;
        repeats * (-0.5 * octaves * octaves).exp()
    };
    let best = (shortest..=longest).max_by(|&a, &b| score(a).total_cmp(&score(b)))?;
    if table[best].max(near(2 * best, 1)) < MIN_PERIODICITY {
        return None;
    }
    // The longer the lag, the finer the tempo: read it off the peak at the highest multiple.
    let mut period = peak(&table, best);
    for multiple in [2.0, 4.0] {
        let around = (period * multiple).round() as usize;
        let at = (around - 2..=around + 2).max_by(|&a, &b| table[a].total_cmp(&table[b]))?;
        if table[at] > 0.5 * table[best] {
            period = peak(&table, at) / multiple;
        }
    }
    Some(period)
}

/// The place of the maximum of the parabola through `values[at]` and its neighbours.
fn peak(values: &[f64], at: usize) -> f64 {
    if at == 0 || at + 1 >= values.len() {
        return at as f64;
    }
    let (a, b, c) = (values[at - 1], values[at], values[at + 1]);
    let bend = a - 2.0 * b + c;
    if bend >= 0.0 {
        return at as f64;
    }
    at as f64 + (0.5 * (a - c) / bend).clamp(-0.5, 0.5)
}

/// `values` through a Gaussian of `sigma` values.
fn smoothed(values: &[f64], sigma: f64) -> Vec<f64> {
    let reach = (3.0 * sigma).ceil() as usize;
    let kernel: Vec<f64> = (0..=reach)
        .map(|i| (-0.5 * (i as f64 / sigma).powi(2)).exp())
        .collect();
    let at = |i: Option<usize>| i.and_then(|i| values.get(i)).copied().unwrap_or(0.0);
    (0..values.len())
        .map(|i| {
            let sides = (1..=reach)
                .map(|d| kernel[d] * (at(i.checked_sub(d)) + at(Some(i + d))))
                .sum::<f64>();
            kernel[0] * values[i] + sides
        })
        .collect()
}

/// The chain of beats about `period` apart with the best sum of onsets and steadiness.
fn best_chain(strength: &[f64], period: f64) -> Vec<usize> {
    let (nearest, farthest) = (
        (period / 2.0).round() as usize,
        (2.0 * period).round() as usize,
    );
    let cost: Vec<f64> = (nearest..=farthest)
        .map(|distance| TIGHTNESS * (distance as f64 / period).ln().powi(2))
        .collect();
    let mut total = Vec::with_capacity(strength.len());
    let mut before: Vec<Option<usize>> = Vec::with_capacity(strength.len());
    for (i, onset) in strength.iter().enumerate() {
        // Starting a chain costs nothing, so a quiet beginning has no beats of its own.
        let previous = (nearest..=farthest.min(i))
            .map(|distance| (total[i - distance] - cost[distance - nearest], i - distance))
            .filter(|(score, _)| *score > 0.0)
            .max_by(|a: &(f64, usize), b| a.0.total_cmp(&b.0));
        total.push(onset + previous.map_or(0.0, |(score, _)| score));
        before.push(previous.map(|(_, at)| at));
    }
    // The last beat lies within the last period or so; an earlier one only leaves beats out.
    let tail = total.len().saturating_sub(period.ceil() as usize);
    let last = (tail..total.len()).max_by(|&a, &b| total[a].total_cmp(&total[b]));
    let mut chain: Vec<usize> = std::iter::successors(last, |&at| before[at]).collect();
    chain.reverse();
    chain
}

/// The evenly spaced beats, about `period` apart, that hit the most onset strength. The spacing gets
/// finer while the window around the middle grows to the whole piece.
fn steady_grid(strength: &[f64], period: f64) -> Vec<usize> {
    let middle = strength.len() as f64 / 2.0;
    let beats = |period: f64, first: f64, reach: f64| {
        let count = (reach / period) as i64;
        (-count..=count)
            .map(move |i| (middle + first + i as f64 * period).round())
            .filter(|&at| at >= 0.0 && at < strength.len() as f64)
            .map(|at| at as usize)
    };
    let (mut best, mut first) = (period, 0.0);
    let mut reach = 16.0 * period;
    // The tempo is known to about 2 %.
    let mut steps = (0.02 * reach).ceil() as i64;
    loop {
        // One step moves the beats at both ends of the window by one value.
        let step = period / reach;
        let around = best;
        let mut most = f64::MIN;
        for spacing in (-steps..=steps).map(|i| around + i as f64 * step) {
            for offset in 0..spacing.ceil() as usize {
                let hit = beats(spacing, offset as f64, reach)
                    .map(|at| strength[at])
                    .sum::<f64>();
                if hit > most {
                    (most, best, first) = (hit, spacing, offset as f64);
                }
            }
        }
        if reach >= middle {
            return beats(best, first, middle + period).collect();
        }
        reach *= 2.0;
        // Twice the step before, to each side.
        steps = 4;
    }
}

/// `beats` without those at both ends the music has no onset for (a fade-out, a pause).
fn without_weak_ends(beats: &[usize], strength: &[f64]) -> Vec<usize> {
    let power = beats.iter().map(|&b| strength[b].powi(2)).sum::<f64>();
    let least = 0.3 * (power / beats.len().max(1) as f64).sqrt();
    let strong = |&b: &usize| strength[b] > least;
    let first = beats.iter().position(strong);
    let last = beats.iter().rposition(strong);
    match (first, last) {
        (Some(first), Some(last)) => beats[first..=last].to_vec(),
        _ => Vec::new(),
    }
}

/// `beat` moved onto the peak of the onset next to it, if there is a clear one.
fn snapped(strength: &[f64], beat: usize) -> f64 {
    let (from, to) = (
        beat.saturating_sub(SNAP),
        (beat + SNAP).min(strength.len() - 1),
    );
    let top = (from..=to).max_by(|&a, &b| strength[a].total_cmp(&strength[b]));
    match top {
        Some(top) if strength[top] > 1.0 => peak(strength, top),
        _ => beat as f64,
    }
}

/// The timeline times of the beat markers on `track`, in order, each once.
pub fn beat_times(track: &Track) -> Vec<Time> {
    let on_clip = |clip: &Clip| {
        let start = clip.start;
        let times = clip.markers.iter().filter(|m| is_beat(m));
        times.map(move |m| start + m.time).collect::<Vec<_>>()
    };
    let mut times: Vec<Time> = track.clips.iter().flat_map(on_clip).collect();
    times.sort_unstable();
    times.dedup();
    times
}

/// Which beats get a cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BeatChoice {
    /// The track with the beat markers.
    pub track: TrackId,
    /// A cut on every `every`-th beat, `1..=64`.
    pub every: u32,
    /// The beat to count from, `0..every`: moves the cuts onto the first beat of the bar.
    pub offset: u32,
}

impl BeatChoice {
    pub fn is_valid(&self) -> bool {
        (1..=64).contains(&self.every) && self.offset < self.every
    }
}

#[cfg(test)]
mod tests;
