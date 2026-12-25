//! Pitch change at constant speed (F3.17): overlapping 40 ms grains, each read faster or slower
//! than it was recorded. A grain is moved by up to 10 ms to continue the previous one in phase; the
//! shift is chosen anew for every grain, so the sound never drifts away from the picture (the same
//! idea as the grains of [`crate::audio::curve`]).
//!
//! The stage delays by a fixed number of frames that [`super::ClipChain`] reads ahead. Building it
//! allocates, running it does not.

use super::biquad::{Biquad, Coefficients};

/// Seconds between two grains (half a grain).
const HOP_SECONDS: f64 = 0.020;
/// The furthest a grain moves, seconds: more than half a period of a 60 Hz voice.
const SHIFT_SECONDS: f64 = 0.010;
/// The interpolator reads this many frames beyond a position.
const MARGIN: usize = 4;
/// Frames between the points compared in the coarse search.
const COARSE: usize = 4;

#[derive(Debug)]
pub struct PitchShifter {
    rate: u32,
    /// Input frames read per output frame.
    ratio: f64,
    hop: usize,
    shift: usize,
    /// Keeps what would fold over when reading faster out of the input.
    anti_alias: [Biquad; 2],
    /// The last input, a power of two long, and its mono sum.
    ring: Vec<[f32; 2]>,
    mono: Vec<f32>,
    /// Frames that came in since the reset.
    written: i64,
    /// Where the fading and the rising grain are centred (input frames), and their ratios.
    grains: [(f64, f64); 2],
    /// The rising half of the grain window; the falling half is `1 - rise`.
    rise: Vec<f32>,
    /// The end of the previous grain as mono, to compare new grains with.
    tail: Vec<f32>,
}

impl PitchShifter {
    fn sizes(rate: u32) -> (usize, usize) {
        let rate = f64::from(rate);
        let shift = (rate * SHIFT_SECONDS).round() as usize;
        ((rate * HOP_SECONDS).round() as usize, shift)
    }

    pub fn new(rate: u32) -> Self {
        let (hop, shift) = Self::sizes(rate);
        // Room for the look-ahead and the furthest look back: a grain read at double speed from
        // its start.
        let len = (4 * (hop + shift + MARGIN)).next_power_of_two();
        let rise = |i: usize| {
            let x = (i as f64 + 0.5) / hop as f64;
            (0.5 - 0.5 * (std::f64::consts::PI * x).cos()) as f32
        };
        Self {
            rate,
            ratio: 1.0,
            hop,
            shift,
            anti_alias: [Biquad::new(Coefficients::IDENTITY); 2],
            ring: vec![[0.0; 2]; len],
            mono: vec![0.0; len],
            written: 0,
            grains: [(0.0, 1.0); 2],
            rise: (0..hop).map(rise).collect(),
            tail: vec![0.0; hop],
        }
    }

    /// Frames between a frame going in and coming out: when a grain is chosen, the falling half of
    /// the previous one, at double speed, must be there to compare with.
    pub fn latency(rate: u32) -> usize {
        let (hop, shift) = Self::sizes(rate);
        2 * hop + shift + MARGIN
    }

    /// Semitones, at most an octave either way. New grains use it.
    pub fn set(&mut self, semitones: f32) {
        let ratio = 2f64.powf(f64::from(semitones) / 12.0);
        if self.ratio == ratio {
            return;
        }
        self.ratio = ratio;
        // A fourth-order low-pass (Butterworth) when reading faster.
        let cutoff = 0.42 * f64::from(self.rate) / ratio;
        for (filter, q) in self.anti_alias.iter_mut().zip([0.541_2, 1.306_6]) {
            filter.set(if ratio > 1.0 {
                Coefficients::low_pass(cutoff, q, self.rate)
            } else {
                Coefficients::IDENTITY
            });
        }
    }

    pub fn reset(&mut self) {
        self.anti_alias.iter_mut().for_each(Biquad::reset);
        self.ring.fill([0.0; 2]);
        self.mono.fill(0.0);
        self.written = 0;
        self.grains = [(0.0, self.ratio); 2];
    }

    pub fn process(&mut self, pcm: &mut [f32]) {
        for filter in &mut self.anti_alias {
            filter.process(pcm);
        }
        let mask = self.ring.len() - 1;
        let latency = Self::latency(self.rate) as i64;
        let hop = self.hop as i64;
        for frame in pcm.as_chunks_mut::<2>().0 {
            let at = self.written as usize & mask;
            self.ring[at] = *frame;
            self.mono[at] = (frame[0] + frame[1]) * 0.5;
            let out = self.written - latency;
            self.written += 1;
            if out < 0 {
                *frame = [0.0; 2];
                continue;
            }
            let phase = out.rem_euclid(hop);
            if phase == 0 {
                self.next_grain(out + hop);
            }
            let rise = self.rise[phase as usize];
            // The rising grain is centred at the end of this hop, the fading one at its start.
            let old = self.sample(self.grains[0], phase as f64);
            let new = self.sample(self.grains[1], (phase - hop) as f64);
            for ((y, old), new) in frame.iter_mut().zip(old).zip(new) {
                *y = old + (new - old) * rise;
            }
        }
    }

    /// Starts the grain whose centre plays at output frame `centre`.
    fn next_grain(&mut self, centre: i64) {
        let previous = self.grains[1];
        self.grains[0] = previous;
        let ratio = self.ratio;
        let hop = self.hop;
        for (d, tail) in self.tail.iter_mut().enumerate().step_by(COARSE) {
            let at = (previous.0 + d as f64 * previous.1).round() as i64;
            *tail = self.mono[at as usize & (self.mono.len() - 1)];
        }
        let first = centre as f64 - hop as f64 * ratio;
        let shift = self.shift as i64;
        let mut best = (f32::MIN, 0);
        let mut consider = |shift: i64| {
            let score = self.likeness(first + shift as f64);
            if score > best.0 {
                best = (score, shift);
            }
        };
        // No shift first: it wins in silence.
        consider(0);
        for step in 1..=shift / COARSE as i64 {
            consider(step * COARSE as i64);
            consider(-step * COARSE as i64);
        }
        let around = best.1;
        for step in 1..COARSE as i64 {
            for candidate in [around - step, around + step] {
                if candidate.abs() <= shift {
                    let score = self.likeness(first + candidate as f64);
                    if score > best.0 {
                        best = (score, candidate);
                    }
                }
            }
        }
        self.grains[1] = (centre as f64 + best.1 as f64, ratio);
    }

    /// The normalised correlation of the new grain, starting at input frame `first`, with the
    /// tail of the previous one.
    fn likeness(&self, first: f64) -> f32 {
        let mask = self.mono.len() - 1;
        let (mut product, mut energy) = (0.0f32, 1e-9f32);
        for (d, tail) in self.tail.iter().enumerate().step_by(COARSE) {
            let at = (first + d as f64 * self.ratio).round() as i64;
            let x = self.mono[at as usize & mask];
            product += x * tail;
            energy += x * x;
        }
        product / energy.sqrt()
    }

    /// The input at `offset` output frames from the centre of a grain (cubic interpolation).
    fn sample(&self, (centre, ratio): (f64, f64), offset: f64) -> [f32; 2] {
        let position = centre + offset * ratio;
        let whole = position.floor();
        let t = (position - whole) as f32;
        let mask = self.ring.len() - 1;
        let at = |k: i64| self.ring[(whole as i64 + k) as usize & mask];
        let (a, b, c, d) = (at(-1), at(0), at(1), at(2));
        std::array::from_fn(|i| {
            let (a, b, c, d) = (a[i], b[i], c[i], d[i]);
            let slope = (c - a) * 0.5;
            let square = a - 2.5 * b + 2.0 * c - 0.5 * d;
            let cube = (d - a) * 0.5 + 1.5 * (b - c);
            ((cube * t + square) * t + slope) * t + b
        })
    }
}
