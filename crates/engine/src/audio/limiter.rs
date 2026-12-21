//! The master true-peak brickwall limiter (audio-polish.md §5.1): ceiling −1 dBTP, 5 ms
//! look-ahead, 150 ms release, linked stereo. Per sample, allocation-free after [`Limiter::new`].
//!
//! With `x` the input, `p[j]` = the largest of `|x[j]|` and the [`TruePeak`] points in the
//! intervals `(j − 1, j)` and `(j, j + 1)` (both channels), the gain computer is
//!
//! - `r[j] = min(1, threshold / p[j])`, `threshold` = ceiling − [`GUARD_DB`];
//! - `h[j] = min(r[j − L − 2S + 1 ..= j])` (min-hold over the look-ahead `L` plus `2S`,
//!   `S` = [`SPREAD`]);
//! - `f[j] = min(h[j], f[j − 1]^α)` (instant down, exponential up in dB, `α = exp(−1/(τ·rate))`);
//! - `g = box_{L/2}(box_{L/2}(f))` (an S-shaped ramp, support `L − 1` samples).
//!
//! The output is `x[s] · g[s + L − 1 + S]`: every `f[k]` averaged into the gain of any sample
//! within `±S` of `s` has `h[k] <= r[s]` (each min-hold window contains `s`), so no gain near a
//! peak exceeds what the peak needs, and the ceiling holds by construction (up to the detector's
//! grid). Total latency [`Limiter::latency`] = the detector's [`DELAY`] (32) samples + `L − 1 + S`. The detector, the gain computer and the delay always
//! run; switched off, the gain is 1 after the same delay, so toggling never moves the audio.

use super::oversample::{DELAY, TruePeak};

/// The ceiling, dBTP (YouTube's and EBU R128's recommendation for lossy delivery).
pub const CEILING_DB: f32 = -1.0;
/// Detection threshold below the ceiling: the worst under-read of the 8x detector between
/// points (1/16 sample off the peak) at 20 kHz / 44.1 kHz is 0.14 dB.
pub const GUARD_DB: f32 = 0.15;
/// The look-ahead, seconds (rounded to an even number of samples).
const LOOKAHEAD_SECONDS: f64 = 0.005;
/// The release time constant, seconds.
const RELEASE_SECONDS: f64 = 0.150;
/// The highest sample rate the fixed state is sized for.
pub const MAX_SAMPLE_RATE: u32 = 192_000;
/// Samples on either side of a peak whose gain is held at or below the peak's own (a centred
/// min of `±SPREAD` on `r`, made causal by delaying the audio `SPREAD` more): the reconstruction
/// filter that turns samples into the true peak spans about ±16 samples, and a gain still ramping
/// down there would let an intersample peak through by a few tenths of a dB.
const SPREAD: usize = DELAY;
/// Gains this close to 1 (−0.0001 dB, in natural log) are exactly 1: no denormals, and a signal
/// under the threshold passes bit-identical.
const UNITY_LN: f32 = -1.151_3e-5;

/// One limiter at one sample rate.
#[derive(Debug, Clone)]
pub struct Limiter {
    detector: TruePeak,
    /// The min-hold window, `L + 2·SPREAD`.
    hold: usize,
    threshold: f32,
    /// `α` of the release in the log domain.
    release: f32,
    /// The previous detector interval peak (`(j − 1, j)`).
    previous_interval: f32,
    /// Min-hold deque over `ln r`: (index, value) pairs in a ring of `capacity`.
    deque: Vec<(u64, f32)>,
    deque_head: usize,
    deque_len: usize,
    /// `ln f` of the previous sample.
    follower: f32,
    /// The two moving averages: rings of `L/2` gains and their sums.
    box1: Vec<f32>,
    box2: Vec<f32>,
    box_pos: usize,
    sum1: f64,
    sum2: f64,
    /// The input delay line, stereo frames, `latency + 1` long.
    delay: Vec<[f32; 2]>,
    delay_pos: usize,
    /// Detector index `j` of the next sample.
    index: u64,
}

impl Limiter {
    /// A limiter for `sample_rate` (clamped to `8_000..=`[`MAX_SAMPLE_RATE`]). Allocates its
    /// fixed state once.
    pub fn new(sample_rate: u32) -> Self {
        let rate = f64::from(sample_rate.clamp(8_000, MAX_SAMPLE_RATE));
        let lookahead = (((rate * LOOKAHEAD_SECONDS) / 2.0).round() as usize * 2).max(2);
        let half = lookahead / 2;
        let latency = DELAY + lookahead - 1 + SPREAD;
        let hold = lookahead + 2 * SPREAD;
        let threshold = 10f32.powf((CEILING_DB - GUARD_DB) / 20.0);
        let mut limiter = Self {
            detector: TruePeak::new(),
            hold,
            threshold,
            release: (-1.0 / (RELEASE_SECONDS * rate)).exp() as f32,
            previous_interval: 0.0,
            deque: vec![(0, 0.0); hold + 1],
            deque_head: 0,
            deque_len: 0,
            follower: 0.0,
            box1: vec![1.0; half],
            box2: vec![1.0; half],
            box_pos: 0,
            sum1: half as f64,
            sum2: half as f64,
            delay: vec![[0.0; 2]; latency + 1],
            delay_pos: 0,
            index: 0,
        };
        limiter.reset();
        limiter
    }

    /// Input frames between a frame going in and the same frame coming out.
    pub fn latency(&self) -> usize {
        self.delay.len() - 1
    }

    /// Forgets everything: silence before the next sample, gain 1.
    pub fn reset(&mut self) {
        self.detector.reset();
        self.previous_interval = 0.0;
        self.deque_head = 0;
        self.deque_len = 0;
        self.follower = 0.0;
        self.box1.fill(1.0);
        self.box2.fill(1.0);
        self.box_pos = 0;
        self.sum1 = self.box1.len() as f64;
        self.sum2 = self.box2.len() as f64;
        self.delay.fill([0.0; 2]);
        self.delay_pos = 0;
        self.index = 0;
    }

    /// Takes one input frame and returns the output frame `latency` frames earlier and the gain
    /// that was computed for it (applied only when `enabled`). Non-finite input counts as 0.
    #[inline]
    pub fn push(&mut self, left: f32, right: f32, enabled: bool) -> ([f32; 2], f32) {
        let left = if left.is_finite() { left } else { 0.0 };
        let right = if right.is_finite() { right } else { 0.0 };
        // The detector: the interval (j, j + 1) and the sample j.
        let interval = self.detector.push(left, right);
        let [dl, dr] = self.detector.delayed();
        let peak = dl
            .abs()
            .max(dr.abs())
            .max(interval)
            .max(self.previous_interval);
        self.previous_interval = interval;
        let ln_r = if peak > self.threshold {
            (self.threshold / peak).ln()
        } else {
            0.0
        };
        let held = self.hold(ln_r);
        let mut follower = held.min(self.follower * self.release);
        if follower > UNITY_LN {
            follower = 0.0;
        }
        self.follower = follower;
        let gain = self.smooth(if follower == 0.0 { 1.0 } else { follower.exp() });
        // The delay line: write the newest frame, read the one `latency` frames ago.
        let len = self.delay.len();
        self.delay[self.delay_pos] = [left, right];
        self.delay_pos = if self.delay_pos + 1 == len {
            0
        } else {
            self.delay_pos + 1
        };
        let [ol, or] = self.delay[self.delay_pos];
        self.index += 1;
        if enabled && gain < 1.0 {
            ([ol * gain, or * gain], gain)
        } else {
            ([ol, or], gain)
        }
    }

    /// The minimum of `ln r` over the last `L + 2·SPREAD` detector samples (a monotonic deque).
    fn hold(&mut self, value: f32) -> f32 {
        let capacity = self.deque.len();
        let index = self.index;
        // Drop larger-or-equal values from the back.
        while self.deque_len > 0 {
            let back = (self.deque_head + self.deque_len - 1) % capacity;
            if self.deque[back].1 >= value {
                self.deque_len -= 1;
            } else {
                break;
            }
        }
        let slot = (self.deque_head + self.deque_len) % capacity;
        self.deque[slot] = (index, value);
        self.deque_len += 1;
        // Drop the front once it left the window [index − L + 1, index].
        let oldest = index.saturating_sub(self.hold as u64 - 1);
        while self.deque[self.deque_head].0 < oldest {
            self.deque_head = (self.deque_head + 1) % capacity;
            self.deque_len -= 1;
        }
        self.deque[self.deque_head].1
    }

    /// The two moving averages of `L/2`.
    fn smooth(&mut self, gain: f32) -> f32 {
        let pos = self.box_pos;
        self.sum1 += f64::from(gain) - f64::from(self.box1[pos]);
        self.box1[pos] = gain;
        let half = self.box1.len() as f64;
        let first = (self.sum1 / half) as f32;
        self.sum2 += f64::from(first) - f64::from(self.box2[pos]);
        self.box2[pos] = first;
        self.box_pos = if pos + 1 == self.box1.len() {
            0
        } else {
            pos + 1
        };
        let second = (self.sum2 / half) as f32;
        // Rounding of the running sums: a gain within 1e-6 of unity is unity.
        if second >= 1.0 - 1e-6 { 1.0 } else { second }
    }
}
