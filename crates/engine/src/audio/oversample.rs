//! The 8x oversampling true-peak detector of the master limiter (audio-polish.md §5.1).
//!
//! A polyphase FIR: 8 phases x 64 taps of one 512-tap Kaiser-windowed sinc (β = 5, cut-off at the
//! input's Nyquist frequency), each phase normalised to unity gain at DC. When input sample `m`
//! arrives, phase `p` gives the reconstructed signal at `m − 31.9375 + p/8`: eight points spaced
//! 1/8 sample apart inside the interval `(m − 32, m − 31)`, at odd sixteenths, so a peak is never
//! more than 1/16 sample from a point or a sample. Up to 0.47 fs (20.7 kHz at 44.1 kHz) the
//! phases read within 0 / +0.04 dB of the true amplitude.
//!
//! The design asked for 16 taps per phase; measured, those under-read a 19.5 kHz sine at
//! 44.1 kHz by up to 1.7 dB (the transition band of a 128-tap filter starts near 17 kHz), and
//! 32 taps still under-read full-band white noise by 0.3 dB, so the limiter let intersample
//! peaks through above the ceiling. 64 taps cost 1024 multiply-adds per stereo sample (about
//! 50 M/s at 48 kHz, well under 1 % of a core in release) and delay detection by 32 samples.

/// Oversampling factor.
pub const PHASES: usize = 8;
/// Taps per phase.
pub const TAPS: usize = 64;
/// Input samples between a sample's arrival and the interval it closes: phase `p` of input `m`
/// lies in `(m − DELAY, m − DELAY + 1)`.
pub const DELAY: usize = TAPS / 2;
/// The Kaiser window's β (about 50 dB stop band).
const BETA: f64 = 5.0;

/// The phase filters, `[phase][tap]`, tap 0 for the newest sample.
pub fn coefficients() -> [[f32; TAPS]; PHASES] {
    let n = PHASES * TAPS;
    let centre = (n as f64 - 1.0) / 2.0;
    let mut phases = [[0.0f32; TAPS]; PHASES];
    for (p, phase) in phases.iter_mut().enumerate() {
        let mut taps = [0.0f64; TAPS];
        for (k, tap) in taps.iter_mut().enumerate() {
            let i = (PHASES * k + p) as f64;
            let x = (i - centre) / PHASES as f64;
            let sinc = if x == 0.0 {
                1.0
            } else {
                (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
            };
            let w = (i - centre) / (centre + 0.5);
            let window = bessel_i0(BETA * (1.0 - w * w).max(0.0).sqrt()) / bessel_i0(BETA);
            *tap = sinc * window;
        }
        let sum: f64 = taps.iter().sum();
        for (out, tap) in phase.iter_mut().zip(taps) {
            *out = (tap / sum) as f32;
        }
    }
    phases
}

/// The modified Bessel function of the first kind, order 0 (power series).
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let mut k = 1.0;
    loop {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
        if term < 1e-12 * sum {
            return sum;
        }
        k += 1.0;
    }
}

/// The stereo detector: a history of the last [`TAPS`] input frames and the phase filters.
/// Fixed size, never allocates.
#[derive(Debug, Clone)]
pub struct TruePeak {
    coefficients: [[f32; TAPS]; PHASES],
    /// Each channel's history twice in a row, so the newest `TAPS` samples are always one
    /// contiguous slice: `history[c][pos..pos + TAPS]`, newest first.
    history: [[f32; 2 * TAPS]; 2],
    pos: usize,
}

impl Default for TruePeak {
    fn default() -> Self {
        Self::new()
    }
}

impl TruePeak {
    pub fn new() -> Self {
        Self {
            coefficients: coefficients(),
            history: [[0.0; 2 * TAPS]; 2],
            pos: 0,
        }
    }

    /// Forgets the history (silence before the next sample).
    pub fn reset(&mut self) {
        self.history = [[0.0; 2 * TAPS]; 2];
        self.pos = 0;
    }

    /// Adds one stereo frame and returns the largest absolute value of both channels at the
    /// eight points of the interval `(m − DELAY, m − DELAY + 1)` (`m` = this frame).
    pub fn push(&mut self, left: f32, right: f32) -> f32 {
        self.pos = if self.pos == 0 {
            TAPS - 1
        } else {
            self.pos - 1
        };
        let mut peak = 0.0f32;
        for (history, sample) in self.history.iter_mut().zip([left, right]) {
            history[self.pos] = sample;
            history[self.pos + TAPS] = sample;
            let recent = &history[self.pos..self.pos + TAPS];
            for phase in &self.coefficients {
                let value: f32 = phase.iter().zip(recent).map(|(c, x)| c * x).sum();
                peak = peak.max(value.abs());
            }
        }
        peak
    }

    /// The input sample `DELAY` frames ago, both channels (the sample at the start of the
    /// interval [`TruePeak::push`] just returned).
    pub fn delayed(&self) -> [f32; 2] {
        [
            self.history[0][self.pos + DELAY],
            self.history[1][self.pos + DELAY],
        ]
    }
}
