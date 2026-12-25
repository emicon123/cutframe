//! Loudness (audio-polish.md §5.2): EBU R128 / ITU-R BS.1770-4 over a stereo stream, through the
//! `ebur128` crate (K-weighting, momentary, short-term, gated integrated, loudness range (EBU
//! Tech 3342), 4x true peak) in histogram mode: fixed memory, no growing history. Everything else
//! talks to [`LoudnessMeter`], so the crate can be swapped behind it.
//!
//! - **Live** (the feeder): one meter at the output rate, reset at each play session; every mixed
//!   1x block of the master bus is added; each 100 ms of audio yields a [`LiveLoudness`] that
//!   rides the level ring with its block.
//! - **Export**: the audio encoder adds every block it encodes ([`LoudnessMeasurement`] in the
//!   export summary).
//! - **Whole timeline** ([`measure_timeline`]): the timeline through a fresh master bus at the
//!   project rate, no encoding.
//!
//! - **Normalising** ([`normalize_timeline`], pro-audio.md §4.4): measures and corrects the master
//!   volume until the timeline is on a chosen target.
//!
//! `add` does not allocate in histogram mode (`tests/audio_master_alloc.rs`). Silence (`-inf`)
//! and values below the −70 LUFS absolute gate become `None`.

use std::sync::atomic::{AtomicBool, Ordering};

use app_core::Project;
use ebur128::{EbuR128, Mode};

use super::master::MasterBus;
use super::mix::MIX_CHUNK_FRAMES;
use super::reader::AudioSources;
use super::{sample_offset, samples_before};

/// YouTube's playback loudness, LUFS: louder uploads are turned down to it, quieter ones are not
/// turned up.
pub const YOUTUBE_TARGET_LUFS: f32 = -14.0;
/// Within this many LU of the target no master change is suggested.
const ON_TARGET_LU: f32 = 1.0;
/// The highest master volume a suggestion may give (+12 dB, the master volume's range).
const MAX_SUGGESTED_MASTER: f32 = app_core::props::MAX_TRACK_VOLUME;
/// Below the absolute gate nothing is "loud".
const ABSOLUTE_GATE_LUFS: f64 = -70.0;

/// The live readings of the meter (the `audio-levels` loudness, audio-polish.md §4.2). `None`
/// until enough audio played or below −70 LUFS; true peak `None` for silence.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LiveLoudness {
    /// Momentary loudness (400 ms), LUFS.
    pub momentary: Option<f32>,
    /// Short-term loudness (3 s), LUFS.
    pub short_term: Option<f32>,
    /// Integrated (gated) since the meter was reset, LUFS.
    pub integrated: Option<f32>,
    /// Maximum true peak of both channels since the reset, dBTP.
    pub true_peak: Option<f32>,
}

/// The loudness of a whole render (audio-polish.md §4.2, without the IPC-only fields).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LoudnessMeasurement {
    /// Integrated loudness, LUFS.
    pub integrated: Option<f32>,
    /// Loudness range, LU (EBU Tech 3342).
    pub range: Option<f32>,
    /// Maximum true peak of both channels, dBTP.
    pub true_peak: Option<f32>,
    /// Highest momentary and short-term loudness, LUFS (sampled every 100 ms).
    pub max_momentary: Option<f32>,
    pub max_short_term: Option<f32>,
}

/// One EBU R128 meter over a stereo stream at one sample rate.
pub struct LoudnessMeter {
    meter: EbuR128,
    /// Frames per reading (100 ms).
    step: usize,
    /// Frames added since the last reading.
    since: usize,
    max_momentary: f64,
    max_short_term: f64,
}

impl std::fmt::Debug for LoudnessMeter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoudnessMeter")
            .field("step", &self.step)
            .finish_non_exhaustive()
    }
}

/// `value` (LUFS or LU from ebur128) as `Some` when it is finite and, for loudness, at or above
/// the absolute gate.
fn gated(value: Result<f64, ebur128::Error>) -> Option<f32> {
    value
        .ok()
        .filter(|v| v.is_finite() && *v >= ABSOLUTE_GATE_LUFS)
        .map(|v| v as f32)
}

impl LoudnessMeter {
    /// A meter for stereo at `sample_rate`. Allocates its fixed state once.
    pub fn new(sample_rate: u32) -> Self {
        let mode = Mode::M | Mode::S | Mode::I | Mode::LRA | Mode::TRUE_PEAK | Mode::HISTOGRAM;
        let meter = EbuR128::new(2, sample_rate.max(1), mode)
            // Only an invalid rate or channel count fails; neither happens here.
            .unwrap_or_else(|err| panic!("ebur128 at {sample_rate} Hz: {err}"));
        Self {
            meter,
            step: (sample_rate as usize / 10).max(1),
            since: 0,
            max_momentary: f64::NEG_INFINITY,
            max_short_term: f64::NEG_INFINITY,
        }
    }

    /// Forgets everything measured.
    pub fn reset(&mut self) {
        self.meter.reset();
        self.since = 0;
        self.max_momentary = f64::NEG_INFINITY;
        self.max_short_term = f64::NEG_INFINITY;
    }

    /// Adds stereo interleaved frames. Returns true if at least one 100 ms reading was taken
    /// inside them (the live meter then sends [`LoudnessMeter::live`]).
    pub fn add(&mut self, stereo: &[f32]) -> bool {
        let mut rest = &stereo[..stereo.len() / 2 * 2];
        let mut read = false;
        while !rest.is_empty() {
            let frames = (self.step - self.since).min(rest.len() / 2);
            let (now, later) = rest.split_at(2 * frames);
            // Only a wrong channel count fails.
            let _ = self.meter.add_frames_f32(now);
            self.since += frames;
            rest = later;
            if self.since == self.step {
                self.since = 0;
                read = true;
                if let Ok(m) = self.meter.loudness_momentary() {
                    self.max_momentary = self.max_momentary.max(m);
                }
                if let Ok(s) = self.meter.loudness_shortterm() {
                    self.max_short_term = self.max_short_term.max(s);
                }
            }
        }
        read
    }

    /// The maximum true peak of both channels, dBTP; `None` for silence.
    fn true_peak(&self) -> Option<f32> {
        let peak = (0..2)
            .filter_map(|c| self.meter.true_peak(c).ok())
            .fold(0.0f64, f64::max);
        (peak > 0.0).then(|| (20.0 * peak.log10()) as f32)
    }

    /// The live readings now.
    pub fn live(&self) -> LiveLoudness {
        LiveLoudness {
            momentary: gated(self.meter.loudness_momentary()),
            short_term: gated(self.meter.loudness_shortterm()),
            integrated: gated(self.meter.loudness_global()),
            true_peak: self.true_peak(),
        }
    }

    /// The measurement of everything added since the reset.
    pub fn measurement(&self) -> LoudnessMeasurement {
        let integrated = gated(self.meter.loudness_global());
        LoudnessMeasurement {
            integrated,
            range: integrated.and_then(|_| {
                self.meter
                    .loudness_range()
                    .ok()
                    .filter(|v| v.is_finite())
                    .map(|v| v as f32)
            }),
            true_peak: self.true_peak(),
            max_momentary: gated(Ok(self.max_momentary)),
            max_short_term: gated(Ok(self.max_short_term)),
        }
    }
}

/// The master volume that puts `integrated` on [`YOUTUBE_TARGET_LUFS`]: `master x
/// 10^((target − integrated)/20)`, clamped to `0..=4`; `None` within 1 LU of the target or when
/// nothing was measurable.
pub fn suggested_master_volume(master: f32, integrated: Option<f32>) -> Option<f32> {
    let integrated = integrated?;
    let difference = YOUTUBE_TARGET_LUFS - integrated;
    if difference.abs() <= ON_TARGET_LU {
        return None;
    }
    let volume = master * 10f32.powf(difference / 20.0);
    volume
        .is_finite()
        .then(|| volume.clamp(0.0, MAX_SUGGESTED_MASTER))
}

/// The measurement was cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("loudness measurement cancelled")]
pub struct Cancelled;

/// Renders `project`'s timeline (0 .. its duration) through a fresh [`MasterBus`] at
/// `sample_rate` in blocks of [`MIX_CHUNK_FRAMES`] with its own readers, and measures it.
/// Checks `cancel` per block; `progress(done, total)` in samples after each.
pub fn measure_timeline(
    project: &Project,
    sample_rate: u32,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<LoudnessMeasurement, Cancelled> {
    let mut sources = AudioSources::new();
    measure_with(project, sample_rate, &mut sources, progress, cancel)
}

/// [`measure_timeline`] over any provider (tests).
pub(crate) fn measure_with(
    project: &Project,
    sample_rate: u32,
    sources: &mut dyn super::mix::PcmProvider,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<LoudnessMeasurement, Cancelled> {
    let total = u64::try_from(samples_before(project.duration(), sample_rate)).unwrap_or(0);
    let mut bus = MasterBus::new(sample_rate);
    let mut meter = LoudnessMeter::new(sample_rate);
    let mut block = vec![0.0f32; 2 * MIX_CHUNK_FRAMES];
    let mut done = 0u64;
    while done < total {
        if cancel.load(Ordering::Relaxed) {
            return Err(Cancelled);
        }
        let frames = (total - done).min(MIX_CHUNK_FRAMES as u64) as usize;
        let start = sample_offset(done as i64, sample_rate);
        bus.render(project, start, frames, sources, &mut block, None);
        meter.add(&block[..2 * frames]);
        done += frames as u64;
        progress(done, total);
    }
    Ok(meter.measurement())
}

/// A timeline is normalised when it is this close to the target, LU.
const NORMALIZED_LU: f32 = 0.3;
/// The most renders [`normalize_timeline`] makes. Without the limiter two are enough; the limiter
/// takes back part of every correction, which the next one makes up for.
const NORMALIZE_PASSES: u32 = 5;

/// What [`normalize_timeline`] found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Normalized {
    /// The master volume that comes closest to the target.
    pub master_volume: f32,
    /// The timeline's integrated loudness with it, LUFS.
    pub integrated: f32,
}

/// Finds the master volume that brings `project`'s timeline, limiter included, to `target` LUFS:
/// renders and measures it, corrects the volume and repeats until it is within 0.3 LU, the volume
/// is at the top of its range or the limiter gives nothing more. `None`: the timeline is silent.
/// `progress(done, total)` in samples of all renders it may take.
pub fn normalize_timeline(
    project: &Project,
    target: f32,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<Option<Normalized>, Cancelled> {
    let sources = &mut AudioSources::new();
    normalize_with(
        project,
        target,
        MAX_SUGGESTED_MASTER,
        sources,
        progress,
        cancel,
    )
}

/// [`normalize_timeline`] over any provider, with a master volume up to `max`.
pub(super) fn normalize_with(
    project: &Project,
    target: f32,
    max: f32,
    sources: &mut dyn super::mix::PcmProvider,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<Option<Normalized>, Cancelled> {
    let mut project = project.clone();
    // A muted master has nothing to scale.
    if project.master_volume <= 0.0 {
        project.master_volume = 1.0;
    }
    let rate = project.settings.sample_rate;
    let mut best: Option<Normalized> = None;
    let mut last: Option<Normalized> = None;
    for pass in 0..u64::from(NORMALIZE_PASSES) {
        let mut report = |done: u64, total: u64| {
            progress(pass * total + done, u64::from(NORMALIZE_PASSES) * total);
        };
        let measured = measure_with(&project, rate, sources, &mut report, cancel)?;
        let Some(integrated) = measured.integrated else {
            break;
        };
        let now = Normalized {
            master_volume: project.master_volume,
            integrated,
        };
        let miss = target - integrated;
        if best.is_none_or(|b| miss.abs() < (target - b.integrated).abs()) {
            best = Some(now);
        }
        if miss.abs() <= NORMALIZED_LU {
            break;
        }
        // How much of the last change arrived behind the limiter.
        let response = last.map_or(1.0, |last| {
            let change = 20.0 * (now.master_volume / last.master_volume).log10();
            ((integrated - last.integrated) / change).clamp(0.25, 1.0)
        });
        last = Some(now);
        let volume = now.master_volume * 10f32.powf(miss / response / 20.0);
        project.master_volume = volume.min(max);
        if project.master_volume == now.master_volume {
            break;
        }
    }
    Ok(best)
}

#[cfg(test)]
pub(super) mod tests;
