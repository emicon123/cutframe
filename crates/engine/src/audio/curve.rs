//! The sound of a speed curve (design `compound-group-speed-curves.md` §3.6): [`CurveVoice`], what
//! a curved clip asks the audio sources for, and [`CurveStage`], which turns source PCM into output
//! PCM at a speed that changes all the time.
//!
//! The stage pulls the source **in playing order**: reversed clips feed it downwards, so its input
//! always ascends. The place of every output frame (pitch following the speed) or grain (pitch kept)
//! comes from the clip's integer map, never from adding steps, so nothing can drift.
//!
//! - Pitch follows the speed ([`Resample`]): a windowed sinc at the exact position, 16 zero
//!   crossings per side, its cutoff lowered above 1x against aliasing. Sample exact.
//! - Pitch kept ([`Grains`]): overlap-add of 40 ms grains, one every 20 ms, each centred where the
//!   map puts it, moved by at most 8 ms to join the previous one in phase. The shift is chosen
//!   anew for every grain, so it never adds up.
//!
//! The sound fades out between 3.5x and 4x and is silent above, like constant speeds above 4x.
//!
//! Building a stage allocates; feeding and taking from it never does. It runs on the feeder or
//! export thread, never on the real-time callback.

use std::f64::consts::PI;
use std::sync::OnceLock;

use app_core::{Clip, FLICKS_PER_SECOND, MAX_SOUNDING_SPEED, SpeedCurve, Time};

use super::sample_offset;
use crate::media::MediaError;

/// Pulls the next source frames in playing order (interleaved stereo) into its argument.
pub type Feed<'a> = dyn FnMut(&mut [f32]) -> Result<(), MediaError> + 'a;

/// Source frames pulled at a time.
const FEED_FRAMES: usize = 512;

/// The gain falls from 1 at this speed to 0 at [`MAX_SOUNDING_SPEED`].
const FADE_FROM: f64 = 3.5;

/// How a voice plays through a speed curve. `None` in [`super::Voice`]: a constant speed.
#[derive(Debug, Clone, Copy)]
pub struct CurveVoice<'a> {
    pub curve: &'a SpeedCurve,
    /// Curve time of the first frame to read.
    pub time: Time,
    /// Playing position at curve time 0: the position at `u` is `origin + curve.source_at(u)`.
    /// Positions ascend while playing: media time forward, minus the media time reversed. Splits
    /// do not change it, which is how the halves are recognised as one voice.
    pub origin: Time,
    pub reverse: bool,
    pub preserve_pitch: bool,
}

impl<'a> CurveVoice<'a> {
    /// The curve voice of `clip` from timeline time `t`; `None` when its speed is constant.
    pub fn of(clip: &'a Clip, t: Time) -> Option<Self> {
        let curve = clip.curve()?;
        let first = if clip.reversed() {
            -clip.source_end()?
        } else {
            clip.source_in()
        };
        Some(Self {
            curve,
            time: curve.offset + (t - clip.start),
            origin: first - curve.source_at(curve.offset),
            reverse: clip.reversed(),
            preserve_pitch: clip.audio.as_ref().is_none_or(|a| a.preserve_pitch),
        })
    }

    /// Whether `other` plays the same map (any moment of it) the same way.
    pub fn same_map(&self, other: &CurveVoice<'_>) -> bool {
        self.origin == other.origin
            && self.reverse == other.reverse
            && self.preserve_pitch == other.preserve_pitch
            && self.curve.points == other.curve.points
    }
}

/// The map of a [`CurveVoice`], owned, at a sample rate.
#[derive(Debug)]
struct Map {
    /// `offset` is not used.
    curve: SpeedCurve,
    origin: Time,
    /// Curve time of output frame 0.
    start: Time,
    rate: u32,
}

impl Map {
    fn time(&self, frame: i64) -> Time {
        self.start + sample_offset(frame, self.rate)
    }

    /// The playing position of output frame `frame`, in source frames: whole and fraction.
    fn position(&self, frame: i64) -> (i64, f64) {
        let at = self.origin + self.curve.source_at(self.time(frame));
        let scaled = i128::from(at.flicks()) * i128::from(self.rate);
        let second = i128::from(FLICKS_PER_SECOND);
        (
            scaled.div_euclid(second) as i64,
            scaled.rem_euclid(second) as f64 / second as f64,
        )
    }

    fn nearest(&self, frame: i64) -> i64 {
        let (whole, fraction) = self.position(frame);
        whole + i64::from(fraction >= 0.5)
    }

    fn speed(&self, frame: i64) -> f64 {
        self.curve.factor_at(self.time(frame))
    }
}

/// The gain at `speed`: see [`FADE_FROM`].
fn speed_gain(speed: f64) -> f32 {
    let silent = f64::from(MAX_SOUNDING_SPEED.percent()) / 100.0;
    ((silent - speed) / (silent - FADE_FROM)).clamp(0.0, 1.0) as f32
}

/// The source frames around the playing position, in a buffer of fixed size.
#[derive(Debug)]
struct Window {
    /// Interleaved stereo; frame 0 of it is source frame `first`.
    pcm: Vec<f32>,
    first: i64,
    len: usize,
}

impl Window {
    /// Room for any span of `span` frames.
    fn new(span: usize) -> Self {
        Self {
            pcm: vec![0.0; 2 * (span + 2 * FEED_FRAMES)],
            first: 0,
            len: 0,
        }
    }

    fn restart(&mut self, first: i64) {
        self.first = first;
        self.len = 0;
    }

    /// Makes frames `from..to` available; frames before `from` are not needed any more. Both only
    /// grow between restarts.
    fn cover(&mut self, from: i64, to: i64, feed: &mut Feed<'_>) -> Result<(), MediaError> {
        while self.first + (self.len as i64) < to {
            if 2 * (self.len + FEED_FRAMES) > self.pcm.len() {
                let unused = usize::try_from(from - self.first)
                    .unwrap_or(0)
                    .min(self.len);
                self.pcm.copy_within(2 * unused..2 * self.len, 0);
                self.first += unused as i64;
                self.len -= unused;
            }
            feed(&mut self.pcm[2 * self.len..2 * (self.len + FEED_FRAMES)])?;
            self.len += FEED_FRAMES;
        }
        Ok(())
    }

    /// Frames `from..from + n`, which [`Self::cover`] made available.
    fn frames(&self, from: i64, n: usize) -> &[f32] {
        let at = 2 * (from - self.first) as usize;
        &self.pcm[at..at + 2 * n]
    }
}

/// Zero crossings of the interpolation kernel per side, and table steps per crossing.
const CROSSINGS: usize = 16;
const STEPS: usize = 512;

/// Source frames per side the kernel reaches at the highest sounding speed, with a margin.
const REACH: i64 = (CROSSINGS * 4) as i64 + 2;

/// `sinc(x) kaiser(x / 16)` for `x` in `0..=16` crossings, plus one entry to interpolate against.
fn kernel() -> &'static [f32] {
    static KERNEL: OnceLock<Vec<f32>> = OnceLock::new();
    KERNEL.get_or_init(|| {
        // The modified Bessel function of order 0.
        let bessel = |x: f64| {
            let (mut sum, mut term) = (1.0, 1.0);
            for k in 1..50 {
                term *= (x / (2.0 * f64::from(k))).powi(2);
                sum += term;
            }
            sum
        };
        let beta = 9.0;
        let last = CROSSINGS * STEPS;
        (0..=last + 1)
            .map(|i| {
                if i == 0 {
                    return 1.0;
                }
                // Exactly 0 at the crossings: a whole position gives the source sample itself.
                if i >= last || i % STEPS == 0 {
                    return 0.0;
                }
                let x = PI * i as f64 / STEPS as f64;
                let edge = i as f64 / last as f64;
                (x.sin() / x * bessel(beta * (1.0 - edge * edge).sqrt()) / bessel(beta)) as f32
            })
            .collect()
    })
}

/// Plays at the changing speed like a tape: pitch follows it.
#[derive(Debug)]
struct Resample {
    window: Window,
}

impl Resample {
    fn new() -> Self {
        kernel();
        Self {
            window: Window::new(2 * REACH as usize),
        }
    }

    /// Output frame `frame`.
    fn frame(
        &mut self,
        map: &Map,
        frame: i64,
        feed: &mut Feed<'_>,
    ) -> Result<[f32; 2], MediaError> {
        let (whole, fraction) = map.position(frame);
        self.window.cover(whole + 1 - REACH, whole + REACH, feed)?;
        let speed = map.speed(frame);
        let gain = speed_gain(speed);
        if gain == 0.0 {
            return Ok([0.0; 2]);
        }
        let cutoff = (1.0 / speed).min(1.0);
        let table = kernel();
        let end = (CROSSINGS * STEPS) as f64;
        let step = cutoff * STEPS as f64;
        // From source frame `at` on, whose distance to the position is `x` table steps, by `way`.
        let mut sum = [0.0f32; 2];
        let mut side = |mut at: i64, mut x: f64, way: i64| {
            while x < end {
                let i = x as usize;
                let weight = table[i] + (table[i + 1] - table[i]) * (x - i as f64) as f32;
                let pcm = self.window.frames(at, 1);
                sum[0] += pcm[0] * weight;
                sum[1] += pcm[1] * weight;
                at += way;
                x += step;
            }
        };
        side(whole, fraction * step, -1);
        side(whole + 1, (1.0 - fraction) * step, 1);
        let gain = gain * cutoff as f32;
        Ok([sum[0] * gain, sum[1] * gain])
    }
}

/// What the largest shift of a grain costs of its correlation. Without a cost the source's own
/// continuation wins everywhere and pulls sounds up to 14 ms off the picture; at 0.35 bursts stay
/// within 5 ms and music keeps its level better than through `atempo` (measured in the tests).
const SHIFT_COST: f32 = 0.35;

/// Plays at the changing speed with the pitch kept.
#[derive(Debug)]
struct Grains {
    window: Window,
    /// Frames between grains: half a grain, 20 ms.
    hop: usize,
    /// Largest shift of a grain, 8 ms.
    reach: i64,
    /// The rising half of the Hann window.
    fade: Vec<f32>,
    /// The second half of the last grain, not faded yet.
    tail: Vec<f32>,
    /// The current hop of output.
    out: Vec<f32>,
}

impl Grains {
    fn new(rate: u32) -> Self {
        let hop = (rate as usize / 50).max(8);
        let reach = i64::from(rate) * 8 / 1000;
        Self {
            window: Window::new(2 * hop + 2 * reach as usize + 1),
            hop,
            reach,
            fade: (0..hop)
                .map(|i| (0.5 - 0.5 * (PI * (i as f64 + 0.5) / hop as f64).cos()) as f32)
                .collect(),
            tail: vec![0.0; 2 * hop],
            out: vec![0.0; 2 * hop],
        }
    }

    /// Where the grain centred on output frame `frame` starts, before its shift.
    fn start(&self, map: &Map, frame: i64) -> i64 {
        map.nearest(frame) - self.hop as i64
    }

    /// Renders output frames `index * hop..(index + 1) * hop`: the end of one grain fades into the
    /// start of the next.
    fn render(&mut self, map: &Map, index: i64, feed: &mut Feed<'_>) -> Result<(), MediaError> {
        let hop = self.hop as i64;
        if index == 0 {
            // The grain centred on frame 0: only its second half sounds.
            let centre = map.nearest(0);
            self.window
                .cover(centre - hop - self.reach, centre + hop, feed)?;
            self.tail
                .copy_from_slice(self.window.frames(centre, self.hop));
        }
        let nominal = self.start(map, (index + 1) * hop);
        self.window.cover(
            nominal - self.reach,
            nominal + self.reach + 1 + 2 * hop,
            feed,
        )?;
        let start = nominal + self.best_shift(nominal);
        let head = self.window.frames(start, self.hop);
        for (i, &up) in self.fade.iter().enumerate() {
            let gain = speed_gain(map.speed(index * hop + i as i64));
            for c in [2 * i, 2 * i + 1] {
                self.out[c] = (self.tail[c] + (head[c] - self.tail[c]) * up) * gain;
            }
        }
        self.tail
            .copy_from_slice(self.window.frames(start + hop, self.hop));
        Ok(())
    }

    /// The shift, at most `reach` either way, at which the source continues the last grain best:
    /// the highest normalised correlation less [`SHIFT_COST`], first in steps, then around the
    /// best step.
    fn best_shift(&self, nominal: i64) -> i64 {
        let stride = (self.window_rate() / 12_000).max(1);
        let score = |shift: i64, every: usize| {
            let head = self.window.frames(nominal + shift, self.hop);
            let (mut dot, mut energy) = (0.0f32, 0.0f32);
            for (a, b) in self
                .tail
                .chunks_exact(2 * every)
                .zip(head.chunks_exact(2 * every))
            {
                dot += a[0] * b[0] + a[1] * b[1];
                energy += b[0] * b[0] + b[1] * b[1];
            }
            if dot <= 0.0 {
                return 0.0;
            }
            let near = 1.0 - SHIFT_COST * shift.abs() as f32 / self.reach as f32;
            dot / energy.sqrt() * near
        };
        let mut best = (score(0, 2), 0);
        let consider = |shift: i64, every: usize, best: &mut (f32, i64)| {
            if shift.abs() <= self.reach {
                let s = score(shift, every);
                if s > best.0 {
                    *best = (s, shift);
                }
            }
        };
        let mut away = stride as i64;
        while away <= self.reach {
            consider(away, 2, &mut best);
            consider(-away, 2, &mut best);
            away += stride as i64;
        }
        let coarse = best.1;
        let mut fine = (score(coarse, 1), coarse);
        for away in 1..stride as i64 {
            consider(coarse + away, 1, &mut fine);
            consider(coarse - away, 1, &mut fine);
        }
        fine.1
    }

    fn window_rate(&self) -> usize {
        self.hop * 50
    }
}

#[derive(Debug)]
enum Method {
    Resample(Resample),
    Grains(Grains),
}

/// Source PCM in playing order in, output PCM along a [`CurveVoice`] out (see the module docs).
#[derive(Debug)]
pub struct CurveStage {
    map: Map,
    reverse: bool,
    method: Method,
    /// Output frames taken since the start.
    taken: i64,
}

impl CurveStage {
    /// A stage for `voice` at `sample_rate`, started like [`CurveStage::restart`].
    pub fn new(voice: &CurveVoice<'_>, sample_rate: u32) -> Self {
        let rate = sample_rate.max(1);
        let mut points = Vec::with_capacity(SpeedCurve::MAX_POINTS);
        points.extend_from_slice(&voice.curve.points);
        let mut stage = Self {
            map: Map {
                curve: SpeedCurve {
                    points,
                    offset: Time::ZERO,
                },
                origin: voice.origin,
                start: voice.time,
                rate,
            },
            reverse: voice.reverse,
            method: if voice.preserve_pitch {
                Method::Grains(Grains::new(rate))
            } else {
                Method::Resample(Resample::new())
            },
            taken: 0,
        };
        stage.restart(voice);
        stage
    }

    fn preserves_pitch(&self) -> bool {
        matches!(self.method, Method::Grains(_))
    }

    /// Whether this stage can [`CurveStage::restart`] as `voice` (else build a new one).
    pub fn plays(&self, voice: &CurveVoice<'_>, sample_rate: u32) -> bool {
        self.preserves_pitch() == voice.preserve_pitch && self.map.rate == sample_rate
    }

    /// Starts over at `voice.time`; feed from [`CurveStage::first_frame`] next. No allocation.
    pub fn restart(&mut self, voice: &CurveVoice<'_>) {
        self.map.curve.points.clone_from(&voice.curve.points);
        self.map.origin = voice.origin;
        self.map.start = voice.time;
        self.reverse = voice.reverse;
        self.taken = 0;
        let first = self.first_frame();
        match &mut self.method {
            Method::Resample(r) => r.window.restart(first),
            Method::Grains(g) => g.window.restart(first),
        }
    }

    /// The first source frame to feed after a start, counted in playing order (frame `n` of a
    /// reversed voice is media sample `-n - 1`).
    pub fn first_frame(&self) -> i64 {
        match &self.method {
            Method::Resample(_) => self.map.position(0).0 + 1 - REACH,
            Method::Grains(g) => g.start(&self.map, 0) - g.reach,
        }
    }

    /// Whether a read of `voice` goes on where this stage is, within `tolerance`.
    pub fn continues(&self, voice: &CurveVoice<'_>, tolerance: Time) -> bool {
        let here = CurveVoice {
            curve: &self.map.curve,
            time: self.map.time(self.taken),
            origin: self.map.origin,
            reverse: self.reverse,
            preserve_pitch: self.preserves_pitch(),
        };
        here.same_map(voice) && (here.time - voice.time).flicks().abs() <= tolerance.flicks()
    }

    /// Moves the start of a stage nothing was taken from to `voice.time` (it was primed for the
    /// clip's start, and the first output frame falls up to a frame later).
    pub fn align(&mut self, voice: &CurveVoice<'_>) {
        if self.taken == 0 && voice.time > self.map.start {
            self.map.start = voice.time;
        }
    }

    /// Pulls the source around the start in, so the first frames need little decoding.
    pub fn prime(&mut self, feed: &mut Feed<'_>) -> Result<(), MediaError> {
        let first = self.first_frame();
        let window = match &mut self.method {
            Method::Resample(r) => &mut r.window,
            Method::Grains(g) => &mut g.window,
        };
        let room = window.pcm.len() / 2 - FEED_FRAMES;
        window.cover(first, first + room as i64, feed)
    }

    /// Fills `out` (interleaved stereo) with the next output frames.
    pub fn take(&mut self, out: &mut [f32], feed: &mut Feed<'_>) -> Result<(), MediaError> {
        let Self {
            map, method, taken, ..
        } = self;
        match method {
            Method::Resample(r) => {
                for frame in out.as_chunks_mut::<2>().0 {
                    *frame = r.frame(map, *taken, feed)?;
                    *taken += 1;
                }
            }
            Method::Grains(g) => {
                let hop = g.hop as i64;
                let mut rest = out;
                while !rest.is_empty() {
                    let (index, at) = (*taken / hop, (*taken % hop) as usize);
                    if at == 0 {
                        g.render(map, index, feed)?;
                    }
                    let n = (rest.len() / 2).min(g.hop - at);
                    let (now, later) = rest.split_at_mut(2 * n);
                    now.copy_from_slice(&g.out[2 * at..2 * (at + n)]);
                    rest = later;
                    *taken += n as i64;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
