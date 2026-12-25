//! The audio speech-to-text listens to (design `captions.md` §5.1, ADR-0011 §7): the timeline's
//! mix from 0 to its end, mono at [`SPEECH_SAMPLE_RATE`].
//!
//! It is the export's mixer ([`mix_block`] over [`AudioSources`], muted tracks silent) without
//! the master limiter (whisper needs none) and without effects, clamped, asked for 16 kHz: the readers resample with `swresample` to the rate they are asked for. Block `i` starts
//! at timeline time `sample_offset(i x block)`, as in the export. No real-time thread is involved:
//! it runs on the job thread with its own readers.

use std::sync::atomic::{AtomicBool, Ordering};

use app_core::Project;
use app_core::silence::ENVELOPE_FLOOR_DB;

use crate::audio::mix::MIX_CHUNK_FRAMES;
use crate::audio::{AudioSources, mix_block, sample_offset, samples_before};

/// Whisper's input rate.
pub const SPEECH_SAMPLE_RATE: u32 = 16_000;

/// Samples per value of [`speech_envelope`]: `app_core::silence::ENVELOPE_WINDOW` (10 ms).
const ENVELOPE_SAMPLES: usize = SPEECH_SAMPLE_RATE as usize / 100;

/// The speech mix was cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("cancelled")]
pub struct Cancelled;

/// Hands the timeline's mix (muted tracks silent) from 0 to the timeline end to `sink`, block by
/// block: mono (`(l + r) / 2`) at [`SPEECH_SAMPLE_RATE`]. Checks `cancel` per block of
/// [`MIX_CHUNK_FRAMES`]; `progress(done, total)` in samples after every block.
pub fn speech_blocks(
    project: &Project,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    sink: &mut dyn FnMut(&[f32]),
) -> Result<(), Cancelled> {
    let total = speech_samples(project);
    let mut sources = AudioSources::dry();
    let mut stereo = vec![0.0f32; 2 * MIX_CHUNK_FRAMES];
    let mut mono = Vec::with_capacity(MIX_CHUNK_FRAMES);
    let mut done = 0u64;
    while done < total {
        if cancel.load(Ordering::Relaxed) {
            return Err(Cancelled);
        }
        let frames = (total - done).min(MIX_CHUNK_FRAMES as u64) as usize;
        let start = sample_offset(done as i64, SPEECH_SAMPLE_RATE);
        mix_block(
            project,
            start,
            frames,
            SPEECH_SAMPLE_RATE,
            &mut sources,
            &mut stereo[..2 * frames],
            None,
        );
        mono.clear();
        mono.extend(
            stereo.as_chunks::<2>().0[..frames]
                .iter()
                // `mix_block` does not clamp (the master stage does, audio-polish.md §5.1).
                .map(|[l, r]| ((l + r) * 0.5).clamp(-1.0, 1.0)),
        );
        sink(&mono);
        done += frames as u64;
        progress(done, total);
    }
    Ok(())
}

/// Samples of the timeline at [`SPEECH_SAMPLE_RATE`].
fn speech_samples(project: &Project) -> u64 {
    u64::try_from(samples_before(project.duration(), SPEECH_SAMPLE_RATE)).unwrap_or(0)
}

/// The whole of [`speech_blocks`] in one buffer.
pub fn mix_speech_audio(
    project: &Project,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<f32>, Cancelled> {
    let mut out = Vec::with_capacity(usize::try_from(speech_samples(project)).unwrap_or(0));
    speech_blocks(project, cancel, progress, &mut |block| {
        out.extend_from_slice(block);
    })?;
    Ok(out)
}

/// The loudness of [`speech_blocks`] over time (design `speech-tools.md` §4.2): the RMS level in
/// dBFS of every 10 ms window, at least [`ENVELOPE_FLOOR_DB`]. The last window may be shorter.
pub fn speech_envelope(
    project: &Project,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<f32>, Cancelled> {
    let windows = speech_samples(project).div_ceil(ENVELOPE_SAMPLES as u64);
    let mut envelope = Vec::with_capacity(usize::try_from(windows).unwrap_or(0));
    // The window being filled: its samples so far and the sum of their squares.
    let (mut count, mut sum) = (0usize, 0.0f64);
    speech_blocks(project, cancel, progress, &mut |block| {
        for &sample in block {
            sum += f64::from(sample).powi(2);
            count += 1;
            if count == ENVELOPE_SAMPLES {
                envelope.push(level(sum, count));
                (count, sum) = (0, 0.0);
            }
        }
    })?;
    if count > 0 {
        envelope.push(level(sum, count));
    }
    Ok(envelope)
}

/// The RMS level of `count` samples with the sum of squares `sum`, in dBFS.
fn level(sum: f64, count: usize) -> f32 {
    let db = 10.0 * (sum / count as f64).log10();
    (db as f32).max(ENVELOPE_FLOOR_DB)
}
