//! The master stage shared by playback and export (audio-polish.md §5.1): mix (tracks, channel
//! mode, pan, track and master volume, [`mix_block`]) → true-peak limiter ([`Limiter`]) → final
//! clamp to -1..=1.
//!
//! **Read ahead, do not delay.** The bus keeps its input cursor [`MasterBus::latency_frames`]
//! ahead of its output: the block it returns for `[s, s + n)` is the limited audio *of*
//! `[s, s + n)`, computed from the mix of `[s + latency, s + latency + n)` pushed into the
//! limiter. A run (play start, seek, loop wrap, return to 1x, an export) starts with a *prime*:
//! the bus mixes `[s, s + latency)` once. So the limiter adds no offset to block times: the clock,
//! the level ring and the export's `pts` are unchanged.
//!
//! **Runs.** A call is contiguous with the previous one iff its `start` is exactly where the
//! previous one ended (`run_start + sample_offset(frames so far)`); otherwise the bus resets the
//! limiter and primes. Callers never say when a run starts.
//!
//! Threading: one bus per output (the feeder thread), per export and per loudness measurement;
//! never shared. [`MasterBus::render`] does not allocate.

use app_core::{Project, Time};

use super::limiter::Limiter;
use super::mix::{MIX_CHUNK_FRAMES, MixLevels, PcmProvider, mix_block};
use super::sample_offset;

/// The master stage at one sample rate.
#[derive(Debug, Clone)]
pub struct MasterBus {
    sample_rate: u32,
    limiter: Limiter,
    /// The mix of one chunk at the input cursor.
    scratch: Vec<f32>,
    /// The current run: its first output time and the frames output since.
    run: Option<(Time, i64)>,
}

impl MasterBus {
    /// A bus for `sample_rate`; allocates its fixed state once.
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            limiter: Limiter::new(sample_rate),
            scratch: vec![0.0; 2 * MIX_CHUNK_FRAMES],
            run: None,
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// The look-ahead and detector delay in frames: how far the input cursor runs ahead.
    pub fn latency_frames(&self) -> usize {
        self.limiter.latency()
    }

    /// The next [`MasterBus::render`] starts a new run whatever its `start`.
    pub fn reset(&mut self) {
        self.run = None;
    }

    /// Writes the master output of timeline `[start, start + frames)` into `out` (stereo,
    /// at least `2 x frames`; the first `2 x frames` values are written). With `levels`: the
    /// track peaks of the mix (`latency` ahead: 5 ms, irrelevant for meters), the master peaks
    /// after the limiter before the clamp, and the limiter's largest gain reduction in dB.
    pub fn render(
        &mut self,
        project: &Project,
        start: Time,
        frames: usize,
        sources: &mut dyn PcmProvider,
        out: &mut [f32],
        levels: Option<&mut MixLevels>,
    ) {
        let rate = self.sample_rate;
        let contiguous = self
            .run
            .is_some_and(|(run_start, done)| start == run_start + sample_offset(done, rate));
        if !contiguous {
            self.limiter.reset();
            self.run = Some((start, 0));
            self.prime(project, start, sources);
        }
        let (run_start, index) = self.run.unwrap_or((start, 0));
        let latency = self.latency_frames() as i64;
        let enabled = project.master_limiter;
        let mut result = MixLevels::SILENT;
        let mut peaks = [0.0f32; 2];
        let mut min_gain = 1.0f32;
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(MIX_CHUNK_FRAMES);
            let time = run_start + sample_offset(index + latency + done as i64, rate);
            let mut chunk = MixLevels::SILENT;
            mix_block(
                project,
                time,
                n,
                rate,
                sources,
                &mut self.scratch[..2 * n],
                levels.is_some().then_some(&mut chunk),
            );
            if levels.is_some() {
                for &(track, peak) in chunk.tracks() {
                    result.raise_track(track, peak);
                }
            }
            let input = self.scratch[..2 * n].as_chunks::<2>().0;
            let output = out[2 * done..2 * (done + n)].as_chunks_mut::<2>().0;
            for (&[l, r], frame) in input.iter().zip(output) {
                let ([l, r], gain) = self.limiter.push(l, r, enabled);
                min_gain = min_gain.min(gain);
                peaks[0] = peaks[0].max(l.abs());
                peaks[1] = peaks[1].max(r.abs());
                *frame = [l.clamp(-1.0, 1.0), r.clamp(-1.0, 1.0)];
            }
            done += n;
        }
        self.run = Some((run_start, index + frames as i64));
        if let Some(levels) = levels {
            result.master = peaks;
            result.reduction = if enabled && min_gain < 1.0 {
                -20.0 * min_gain.log10()
            } else {
                0.0
            };
            *levels = result;
        }
    }

    /// Mixes `[start, start + latency)` into the limiter (its output is the silence before the
    /// run).
    fn prime(&mut self, project: &Project, start: Time, sources: &mut dyn PcmProvider) {
        let rate = self.sample_rate;
        let latency = self.latency_frames();
        let mut done = 0;
        while done < latency {
            let n = (latency - done).min(MIX_CHUNK_FRAMES);
            let time = start + sample_offset(done as i64, rate);
            mix_block(
                project,
                time,
                n,
                rate,
                sources,
                &mut self.scratch[..2 * n],
                None,
            );
            for &[l, r] in self.scratch[..2 * n].as_chunks::<2>().0 {
                self.limiter.push(l, r, false);
            }
            done += n;
        }
    }

    /// Limits a scrub grain `pcm` (stereo) as one self-contained run: the look-ahead runs into a
    /// silent tail and the first `latency` outputs are dropped, so the grain keeps its timing
    /// and never clips either. Ends the current run.
    pub fn limit_grain(&mut self, project: &Project, pcm: &mut [f32]) {
        self.run = None;
        self.limiter.reset();
        let enabled = project.master_limiter;
        let latency = self.latency_frames();
        let frames = pcm.len() / 2;
        for i in 0..frames + latency {
            let [l, r] = if i < frames {
                [pcm[2 * i], pcm[2 * i + 1]]
            } else {
                [0.0; 2]
            };
            let ([l, r], _) = self.limiter.push(l, r, enabled);
            if i >= latency {
                let k = i - latency;
                pcm[2 * k] = l.clamp(-1.0, 1.0);
                pcm[2 * k + 1] = r.clamp(-1.0, 1.0);
            }
        }
        self.limiter.reset();
    }
}

#[cfg(test)]
mod tests;
