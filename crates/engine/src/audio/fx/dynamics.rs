//! Level-dependent gain: the compressor (F3.19), voice enhancement (F3.15) and ducking (F3.16).
//! Channels share one gain, so the stereo picture never moves. Allocation-free.

use app_core::{Compressor, DuckSettings};

use super::biquad::{BUTTERWORTH, Biquad, Coefficients};

/// The compressor's soft knee, dB.
const KNEE_DB: f32 = 6.0;
/// Levels below this count as silence.
const SILENCE_DB: f32 = -120.0;

fn to_db(level: f32) -> f32 {
    if level > 1e-6 {
        20.0 * level.log10()
    } else {
        SILENCE_DB
    }
}

fn from_db(db: f32) -> f32 {
    (db * std::f32::consts::LN_10 / 20.0).exp()
}

/// The factor a one-pole follower keeps per sample to cover 1 - 1/e of a step in `ms`.
fn keep(ms: f32, rate: u32) -> f32 {
    (-1_000.0 / (ms * rate as f32)).exp()
}

/// A feed-forward compressor: the gain follows the louder channel's peak.
#[derive(Debug, Clone)]
pub struct CompressorStage {
    settings: Compressor,
    rate: u32,
    attack: f32,
    release: f32,
    /// The current reduction, dB, >= 0.
    reduction: f32,
}

impl CompressorStage {
    pub fn new(settings: Compressor, rate: u32) -> Self {
        let mut stage = Self {
            settings,
            rate,
            attack: 0.0,
            release: 0.0,
            reduction: 0.0,
        };
        stage.times();
        stage
    }

    fn times(&mut self) {
        self.attack = keep(self.settings.attack, self.rate);
        self.release = keep(self.settings.release, self.rate);
    }

    pub fn set(&mut self, settings: Compressor) {
        if self.settings != settings {
            self.settings = settings;
            self.times();
        }
    }

    pub fn reset(&mut self) {
        self.reduction = 0.0;
    }

    /// The reduction a steady `level` (dB) gets.
    fn wanted(&self, level: f32) -> f32 {
        let slope = 1.0 - 1.0 / self.settings.ratio;
        let over = level - self.settings.threshold;
        if over <= -KNEE_DB / 2.0 {
            0.0
        } else if over >= KNEE_DB / 2.0 {
            slope * over
        } else {
            slope * (over + KNEE_DB / 2.0).powi(2) / (2.0 * KNEE_DB)
        }
    }

    pub fn process(&mut self, pcm: &mut [f32]) {
        for [l, r] in pcm.as_chunks_mut::<2>().0 {
            let wanted = self.wanted(to_db(l.abs().max(r.abs())));
            let keep = if wanted > self.reduction {
                self.attack
            } else {
                self.release
            };
            self.reduction = wanted + (self.reduction - wanted) * keep;
            let gain = from_db(self.settings.makeup - self.reduction);
            *l *= gain;
            *r *= gain;
        }
    }
}

/// Voice enhancement: rumble and mud out, presence and air in, then gentle levelling. Everything
/// scales with the amount.
#[derive(Debug, Clone)]
pub struct EnhanceStage {
    amount: f32,
    rate: u32,
    filters: [Biquad; 4],
    leveller: CompressorStage,
}

impl EnhanceStage {
    pub fn new(rate: u32) -> Self {
        Self {
            amount: 0.0,
            rate,
            filters: [Biquad::new(Coefficients::IDENTITY); 4],
            leveller: CompressorStage::new(Self::levelling(0.0), rate),
        }
    }

    /// The make-up gain follows the slope, so that speech stays about as loud at every amount.
    fn levelling(amount: f32) -> Compressor {
        let ratio = 1.0 + 2.0 * amount;
        Compressor {
            threshold: -28.0,
            ratio,
            attack: 8.0,
            release: 180.0,
            makeup: 10.5 * (1.0 - 1.0 / ratio),
        }
    }

    pub fn set(&mut self, amount: f32) {
        if self.amount == amount {
            return;
        }
        self.amount = amount;
        let (a, rate) = (f64::from(amount), self.rate);
        let filters = [
            Coefficients::high_pass(80.0, BUTTERWORTH, rate),
            Coefficients::bell(280.0, 0.9, -4.0 * a, rate),
            Coefficients::bell(3_500.0, 0.8, 5.0 * a, rate),
            Coefficients::high_shelf(9_000.0, 3.0 * a, rate),
        ];
        for (filter, coefficients) in self.filters.iter_mut().zip(filters) {
            filter.set(coefficients);
        }
        self.leveller.set(Self::levelling(amount));
    }

    pub fn reset(&mut self) {
        self.filters.iter_mut().for_each(Biquad::reset);
        self.leveller.reset();
    }

    pub fn process(&mut self, pcm: &mut [f32]) {
        for filter in &mut self.filters {
            filter.process(pcm);
        }
        self.leveller.process(pcm);
    }
}

/// How long speech may pause before the music starts to come back, ms. Pauses inside a sentence
/// last up to about half a second.
const DUCK_HOLD_MS: f32 = 600.0;
/// Time constant of the speech level, ms.
const DUCK_LEVEL_MS: f32 = 15.0;

/// Turns one track down while there is sound in the speech band of the others.
#[derive(Debug, Clone)]
pub struct Ducker {
    settings: DuckSettings,
    rate: u32,
    /// The speech band of the side signal.
    band: [Biquad; 2],
    /// Mean square of the band.
    power: f32,
    level_keep: f32,
    attack: f32,
    release: f32,
    /// Frames left before the release.
    hold: u32,
    /// The current gain, dB, <= 0.
    gain: f32,
    /// Nothing was processed since the last reset.
    fresh: bool,
}

impl Ducker {
    pub fn new(settings: DuckSettings, rate: u32) -> Self {
        let mut ducker = Self {
            settings,
            rate,
            band: [
                Biquad::new(Coefficients::high_pass(200.0, BUTTERWORTH, rate)),
                Biquad::new(Coefficients::low_pass(4_000.0, BUTTERWORTH, rate)),
            ],
            power: 0.0,
            level_keep: keep(DUCK_LEVEL_MS, rate),
            attack: 0.0,
            release: 0.0,
            hold: 0,
            gain: 0.0,
            fresh: true,
        };
        ducker.times();
        ducker
    }

    /// The followers cover 95 % of the way in the time that was set.
    fn times(&mut self) {
        self.attack = keep(self.settings.attack / 3.0, self.rate);
        self.release = keep(self.settings.release / 3.0, self.rate);
    }

    pub fn set(&mut self, settings: DuckSettings) {
        if self.settings != settings {
            self.settings = settings;
            self.times();
        }
    }

    pub fn reset(&mut self) {
        self.band.iter_mut().for_each(Biquad::reset);
        self.power = 0.0;
        self.hold = 0;
        self.gain = 0.0;
        self.fresh = true;
    }

    /// Whether the level of the side signal so far counts as speech.
    fn speaks(&self) -> bool {
        10.0 * self.power.max(1e-12).log10() > self.settings.threshold
    }

    /// Applies the gain that `side` (stereo frames, the sum of the triggering tracks) asks for to
    /// `pcm`.
    pub fn process(&mut self, side: &[f32], pcm: &mut [f32]) {
        if std::mem::take(&mut self.fresh) {
            // Playback that starts in the middle of a sentence starts turned down.
            let mut probe = self.clone();
            probe.fresh = false;
            let mut spoke = false;
            for frame in side.as_chunks::<2>().0 {
                probe.listen(*frame);
                spoke |= probe.speaks();
            }
            if spoke {
                self.gain = -self.settings.amount;
            }
        }
        let hold = (DUCK_HOLD_MS / 1_000.0 * self.rate as f32) as u32;
        for (frame, pcm) in side
            .as_chunks::<2>()
            .0
            .iter()
            .zip(pcm.as_chunks_mut::<2>().0)
        {
            self.listen(*frame);
            if self.speaks() {
                self.hold = hold;
            } else {
                self.hold = self.hold.saturating_sub(1);
            }
            let (wanted, keep) = if self.hold > 0 {
                (-self.settings.amount, self.attack)
            } else {
                (0.0, self.release)
            };
            self.gain = wanted + (self.gain - wanted) * keep;
            let gain = if self.gain > -1e-3 {
                1.0
            } else {
                from_db(self.gain)
            };
            pcm[0] *= gain;
            pcm[1] *= gain;
        }
    }

    fn listen(&mut self, frame: [f32; 2]) {
        let [low, high] = &mut self.band;
        let [l, r] = high.frame(low.frame(frame));
        let power = (l * l + r * r) * 0.5;
        self.power = power + (self.power - power) * self.level_keep;
    }
}
