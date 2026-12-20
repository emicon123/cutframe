//! WAV files written by the editor (design `audio-basics.md` §5.4, §5.5): extracted audio
//! (16-bit PCM stereo, [`extract_wav`]) and voiceover takes (32-bit float mono), with `hound`.
//!
//! [`WavWriter::flush`] rewrites the RIFF sizes without closing the file, so a take that is
//! cut short by a crash still plays up to the last flush.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use app_core::Time;

use super::reader::AudioReader;
use super::samples_before;
use crate::media::MediaError;

/// Frames per read while extracting.
const EXTRACT_CHUNK_FRAMES: usize = 1024;

/// A WAV file being written. Dropping it without [`WavWriter::finalize`] still writes the sizes
/// (hound finalizes on drop, ignoring errors).
pub struct WavWriter {
    inner: hound::WavWriter<BufWriter<File>>,
    float: bool,
}

impl std::fmt::Debug for WavWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WavWriter")
            .field("spec", &self.inner.spec())
            .field("frames", &self.inner.duration())
            .finish()
    }
}

fn io_error(err: hound::Error) -> std::io::Error {
    match err {
        hound::Error::IoError(err) => err,
        other => std::io::Error::other(other),
    }
}

impl WavWriter {
    /// Creates (or truncates) `path` as 16-bit PCM stereo at `sample_rate`.
    pub fn pcm16_stereo(path: &Path, sample_rate: u32) -> std::io::Result<Self> {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        Ok(Self {
            inner: hound::WavWriter::create(path, spec).map_err(io_error)?,
            float: false,
        })
    }

    /// Creates (or truncates) `path` as 32-bit float mono at `sample_rate`.
    pub fn float_mono(path: &Path, sample_rate: u32) -> std::io::Result<Self> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        Ok(Self {
            inner: hound::WavWriter::create(path, spec).map_err(io_error)?,
            float: true,
        })
    }

    /// Appends samples (interleaved for stereo): as they are for a float file, quantised to
    /// 16 bits (clamped, rounded) for a PCM file.
    pub fn write(&mut self, samples: &[f32]) -> std::io::Result<()> {
        if self.float {
            for &sample in samples {
                self.inner.write_sample(sample).map_err(io_error)?;
            }
        } else {
            let mut writer = self.inner.get_i16_writer(samples.len() as u32);
            for &sample in samples {
                writer.write_sample(quantise(sample));
            }
            writer.flush().map_err(io_error)?;
        }
        Ok(())
    }

    /// Appends `frames` frames of silence.
    pub fn write_silence(&mut self, frames: usize) -> std::io::Result<()> {
        let channels = usize::from(self.inner.spec().channels);
        let zeros = [0.0f32; 1024];
        let mut left = frames * channels;
        while left > 0 {
            let n = left.min(zeros.len());
            self.write(&zeros[..n])?;
            left -= n;
        }
        Ok(())
    }

    /// Frames written so far.
    pub fn frames(&self) -> u64 {
        u64::from(self.inner.duration())
    }

    /// Writes the buffered samples and the current sizes into the header; the file stays open.
    pub fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush().map_err(io_error)
    }

    /// Writes the sizes and closes the file.
    pub fn finalize(self) -> std::io::Result<()> {
        self.inner.finalize().map_err(io_error)
    }
}

/// `sample` as a 16-bit PCM value: clamped to -1..=1, scaled by 32767, rounded.
pub fn quantise(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// Why [`extract_wav`] stopped.
#[derive(Debug, thiserror::Error)]
pub enum ExtractError {
    #[error(transparent)]
    Media(#[from] MediaError),
    #[error("cannot write the WAV file: {0}")]
    Io(#[from] std::io::Error),
    #[error("cancelled")]
    Cancelled,
}

/// One audio stream of a media file, to extract.
#[derive(Debug, Clone, Copy)]
pub struct StreamSource<'a> {
    pub path: &'a Path,
    pub stream_index: u32,
    /// The media's `origin` (media time = container time - origin).
    pub origin: Time,
    /// The rate to decode at (the stream's own rate, so nothing is resampled).
    pub sample_rate: u32,
}

/// Decodes `source` with the playback [`AudioReader`] (so timing, `origin` and edit lists match
/// what the editor plays) from media time 0 for `duration` into a 16-bit stereo WAV at `target` (audio-basics.md §5.4). File sample 0 is
/// media time 0. `progress(done, total)` gets frame counts after every chunk; `cancel` is checked
/// between chunks. On any error, cancel included, the partial file is deleted. Returns the frames
/// written.
pub fn extract_wav(
    source: StreamSource<'_>,
    duration: Time,
    target: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<u64, ExtractError> {
    let result = (|| {
        let sample_rate = source.sample_rate;
        let mut reader =
            AudioReader::open(source.path, source.stream_index, source.origin, sample_rate)?;
        let mut writer = WavWriter::pcm16_stereo(target, sample_rate)?;
        let total = samples_before(duration, sample_rate).max(0) as u64;
        let mut buffer = vec![0.0f32; 2 * EXTRACT_CHUNK_FRAMES];
        let mut done = 0u64;
        while done < total {
            if cancel.load(Ordering::Relaxed) {
                return Err(ExtractError::Cancelled);
            }
            let n = (total - done).min(EXTRACT_CHUNK_FRAMES as u64) as usize;
            let chunk = &mut buffer[..2 * n];
            reader.read(chunk)?;
            writer.write(chunk)?;
            done += n as u64;
            progress(done, total);
        }
        writer.finalize()?;
        Ok(done)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(target);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cutframe-wav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn quantising_clamps_and_rounds() {
        assert_eq!(quantise(0.0), 0);
        assert_eq!(quantise(1.0), 32767);
        assert_eq!(quantise(2.0), 32767);
        assert_eq!(quantise(-1.5), -32767);
        assert_eq!(quantise(0.5), 16384);
    }

    #[test]
    fn a_flushed_float_file_is_readable_without_finalising() {
        let path = temp("flushed.wav");
        let mut writer = WavWriter::float_mono(&path, 48_000).unwrap();
        writer.write(&[0.25; 480]).unwrap();
        writer.write_silence(20).unwrap();
        writer.flush().unwrap();
        assert_eq!(writer.frames(), 500);
        // A crash: the writer is never finalised (forget skips hound's drop).
        std::mem::forget(writer);
        let reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.spec().channels, 1);
        assert_eq!(reader.spec().sample_format, hound::SampleFormat::Float);
        let samples: Vec<f32> = reader.into_samples().map(Result::unwrap).collect();
        assert_eq!(samples.len(), 500);
        assert_eq!(samples[0], 0.25);
        assert_eq!(samples[499], 0.0);
    }

    #[test]
    fn a_pcm_stereo_file_holds_quantised_frames() {
        let path = temp("stereo.wav");
        let mut writer = WavWriter::pcm16_stereo(&path, 44_100).unwrap();
        writer.write(&[0.5, -0.5, 1.0, 0.0]).unwrap();
        writer.finalize().unwrap();
        let reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.spec().sample_rate, 44_100);
        let samples: Vec<i16> = reader.into_samples().map(Result::unwrap).collect();
        assert_eq!(samples, [16384, -16384, 32767, 0]);
    }
}
