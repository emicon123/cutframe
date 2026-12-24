//! Voice effects that need no pitch change (F3.17): robot, telephone, echo and reverb. Chipmunk and
//! monster are pitch changes ([`super::pitch`]). Building a stage allocates its delay lines, running
//! it does not.

use app_core::{VoiceEffect, VoiceEffectKind};

use super::biquad::{Biquad, Coefficients};

/// A delay line with feedback, stereo.
#[derive(Debug, Clone)]
struct Delay {
    line: Vec<[f32; 2]>,
    at: usize,
}

impl Delay {
    fn new(seconds: f64, rate: u32) -> Self {
        let frames = (seconds * f64::from(rate)).round().max(1.0) as usize;
        Self {
            line: vec![[0.0; 2]; frames],
            at: 0,
        }
    }

    fn reset(&mut self) {
        self.line.fill([0.0; 2]);
    }

    /// The oldest frame.
    fn oldest(&self) -> [f32; 2] {
        self.line[self.at]
    }

    /// Replaces the oldest frame.
    fn push(&mut self, frame: [f32; 2]) {
        // A dying tail must not reach denormals.
        self.line[self.at] = frame.map(|s| if s.abs() < 1e-15 { 0.0 } else { s });
        self.at = (self.at + 1) % self.line.len();
    }
}

fn blend(dry: [f32; 2], wet: [f32; 2], dry_gain: f32, wet_gain: f32) -> [f32; 2] {
    std::array::from_fn(|i| dry[i] * dry_gain + wet[i] * wet_gain)
}

/// Ring modulation through a short resonating comb.
#[derive(Debug, Clone)]
struct Robot {
    comb: Delay,
    phase: f32,
    step: f32,
}

/// Echoes of the whole sound, a little duller each time.
#[derive(Debug, Clone)]
struct Echo {
    delay: Delay,
    damped: [f32; 2],
}

const ECHO_SECONDS: f64 = 0.28;

/// The Schroeder-Moorer reverberator with the public-domain "Freeverb" tunings: eight damped combs
/// in parallel, then four all-passes, per channel. The channels use slightly different lengths.
#[derive(Debug, Clone)]
struct Reverb {
    combs: Vec<(Delay, [f32; 2])>,
    all_passes: Vec<Delay>,
}

/// Delay lengths in frames at 44.1 kHz.
const COMBS: [f64; 8] = [
    1116.0, 1188.0, 1277.0, 1356.0, 1422.0, 1491.0, 1557.0, 1617.0,
];
const ALL_PASSES: [f64; 4] = [556.0, 441.0, 341.0, 225.0];

impl Reverb {
    fn new(rate: u32) -> Self {
        let delay = |frames: f64| Delay::new(frames / 44_100.0, rate);
        Self {
            combs: COMBS.map(|c| (delay(c), [0.0; 2])).to_vec(),
            all_passes: ALL_PASSES.map(delay).to_vec(),
        }
    }

    fn frame(&mut self, dry: [f32; 2], room: f32) -> [f32; 2] {
        const DAMP: f32 = 0.35;
        const INPUT: f32 = 0.03;
        let input = (dry[0] + dry[1]) * INPUT;
        let mut wet = [0.0f32; 2];
        for (index, (delay, damped)) in self.combs.iter_mut().enumerate() {
            let out = delay.oldest();
            for i in 0..2 {
                damped[i] = out[i] + (damped[i] - out[i]) * DAMP;
            }
            // Opposite signs in every other comb widen the reverb without a second set of lines.
            let side = if index % 2 == 0 { 1.0 } else { -1.0 };
            delay.push([input + damped[0] * room, input * side + damped[1] * room]);
            wet[0] += out[0];
            wet[1] += out[1];
        }
        for delay in &mut self.all_passes {
            let old = delay.oldest();
            delay.push(std::array::from_fn(|i| wet[i] + old[i] * 0.5));
            wet = std::array::from_fn(|i| old[i] - wet[i]);
        }
        wet
    }
}

#[derive(Debug, Clone)]
enum Stage {
    None,
    Robot(Robot),
    Telephone(Box<[Biquad; 4]>),
    Echo(Echo),
    Reverb(Reverb),
}

#[derive(Debug, Clone)]
pub struct VoiceStage {
    rate: u32,
    kind: Option<VoiceEffectKind>,
    amount: f32,
    stage: Stage,
}

impl VoiceStage {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            kind: None,
            amount: 0.0,
            stage: Stage::None,
        }
    }

    /// Another kind of effect builds its stage (allocates); another amount does not.
    pub fn set(&mut self, effect: Option<VoiceEffect>) {
        self.amount = effect.map_or(0.0, |e| e.amount);
        let kind = effect.map(|e| e.kind);
        if self.kind == kind {
            return;
        }
        self.kind = kind;
        let rate = self.rate;
        self.stage = match kind {
            None | Some(VoiceEffectKind::Chipmunk | VoiceEffectKind::Monster) => Stage::None,
            Some(VoiceEffectKind::Robot) => Stage::Robot(Robot {
                comb: Delay::new(0.009, rate),
                phase: 0.0,
                step: std::f32::consts::TAU * 55.0 / rate as f32,
            }),
            Some(VoiceEffectKind::Telephone) => {
                let steep = [0.541_2, 1.306_6];
                let high = steep.map(|q| Biquad::new(Coefficients::high_pass(350.0, q, rate)));
                let low = steep.map(|q| Biquad::new(Coefficients::low_pass(3_200.0, q, rate)));
                Stage::Telephone(Box::new([high[0], high[1], low[0], low[1]]))
            }
            Some(VoiceEffectKind::Echo) => Stage::Echo(Echo {
                delay: Delay::new(ECHO_SECONDS, rate),
                damped: [0.0; 2],
            }),
            Some(VoiceEffectKind::Reverb) => Stage::Reverb(Reverb::new(rate)),
        };
    }

    pub fn reset(&mut self) {
        match &mut self.stage {
            Stage::None => {}
            Stage::Robot(robot) => {
                robot.comb.reset();
                robot.phase = 0.0;
            }
            Stage::Telephone(filters) => filters.iter_mut().for_each(Biquad::reset),
            Stage::Echo(echo) => {
                echo.delay.reset();
                echo.damped = [0.0; 2];
            }
            Stage::Reverb(reverb) => {
                for (delay, damped) in &mut reverb.combs {
                    delay.reset();
                    *damped = [0.0; 2];
                }
                reverb.all_passes.iter_mut().for_each(Delay::reset);
            }
        }
    }

    pub fn process(&mut self, pcm: &mut [f32]) {
        let amount = self.amount;
        let frames = pcm.as_chunks_mut::<2>().0;
        match &mut self.stage {
            Stage::None => {}
            Stage::Robot(robot) => {
                for frame in frames {
                    let carrier = robot.phase.sin();
                    robot.phase = (robot.phase + robot.step) % std::f32::consts::TAU;
                    let old = robot.comb.oldest();
                    let ring = frame.map(|s| s * carrier);
                    let wet = std::array::from_fn(|i| ring[i] + old[i] * 0.6);
                    robot.comb.push(wet);
                    *frame = blend(*frame, wet, 1.0 - amount, 1.6 * amount);
                }
            }
            Stage::Telephone(filters) => {
                for frame in frames {
                    let narrow = filters.iter_mut().fold(*frame, |x, f| f.frame(x));
                    // A small speaker driven a little too hard.
                    let wet = narrow.map(|s| (2.5 * s).tanh() * 0.6);
                    *frame = blend(*frame, wet, 1.0 - amount, amount);
                }
            }
            Stage::Echo(echo) => {
                let feedback = 0.2 + 0.4 * amount;
                for frame in frames {
                    let old = echo.delay.oldest();
                    for (damped, old) in echo.damped.iter_mut().zip(old) {
                        *damped = old + (*damped - old) * 0.3;
                    }
                    let damped = echo.damped;
                    echo.delay
                        .push(std::array::from_fn(|i| frame[i] + damped[i] * feedback));
                    *frame = blend(*frame, damped, 1.0, 0.7 * amount);
                }
            }
            Stage::Reverb(reverb) => {
                let room = 0.75 + 0.2 * amount;
                for frame in frames {
                    let wet = reverb.frame(*frame, room);
                    *frame = blend(*frame, wet, 1.0 - 0.3 * amount, amount);
                }
            }
        }
    }
}
