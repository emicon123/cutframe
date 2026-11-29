//! Export audio (export.md §4.5): the timeline mixed by the shared [`mix_block`] at the project
//! sample rate, in blocks of the encoder's frame size, encoded as stereo [`AudioCodec`]: AAC-LC
//! at [`AUDIO_BITRATE`] with FFmpeg's native `aac` encoder (LGPL) in video exports, and for
//! audio-only exports (task 0400) AAC-LC at 256 kbps, MP3 (`libmp3lame`, 320 kbps CBR) or
//! 16-bit PCM.
//!
//! - **Timing.** Block `i` starts at sample `i x block` (1024 for AAC and PCM, 1152 for MP3) of
//!   the file, at timeline time `origin + sample_offset(i x block)` (`origin` is the start of an
//!   export range, task 0650, else 0), converted to flicks exactly by [`sample_offset`], never
//!   accumulated; `pts` is the sample index in the file (`1 / sample_rate`).
//! - **Length.** Exactly `samples` samples (the plan's count, export.md §4.1, which ends with the
//!   last video frame, or the timeline for audio-only exports); the last block is short. The
//!   encoder's priming delay becomes the MP4 edit list (AAC) or the LAME header (MP3), FFmpeg's
//!   defaults, so decoders trim it and audio starts with the timeline.
//! - **Silent timelines** still produce an AAC track (of silence).
//! - **Interleaving.** After video frame `k` the run loop calls
//!   [`AudioEncoder::encode_until`] with `(k + 1) x F`; only whole blocks are encoded before
//!   [`AudioEncoder::finish`], so at most about one frame of each stream is buffered.
//!
//! Speed, reverse, pitch preservation and the 4x mute come through `mix_block` and the
//! [`AudioSources`] voices, as in playback (clip-speed-audio.md §5.3).
//!
//! Threading: create and use an [`AudioEncoder`] on the export thread; it owns its readers.

use std::sync::Arc;

use app_core::{Project, Time};
use rsmpeg::UnsafeDerefMut;
use rsmpeg::avcodec::{AVCodec, AVCodecContext, AVPacket};
use rsmpeg::avutil::{AVChannelLayout, AVFrame};
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

use super::mux::StreamError;
use crate::audio::mix::MIX_CHUNK_FRAMES;
use crate::audio::{AudioSources, mix_block, sample_offset, samples_before};

/// AAC bit rate of video exports in bits per second (YouTube's recommendation for stereo).
pub const AUDIO_BITRATE: i64 = 384_000;

/// The audio encoder of an export, always stereo at the project rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    /// FFmpeg's native `aac`, AAC-LC, `fltp`, at `bit_rate` bits per second. Opened with
    /// `AV_CODEC_FLAG_GLOBAL_HEADER` (MP4 and M4A).
    Aac { bit_rate: i64 },
    /// `libmp3lame`, `fltp`, CBR at `bit_rate` bits per second.
    Mp3 { bit_rate: i64 },
    /// `pcm_s16le`, interleaved `s16` (WAV).
    PcmS16,
}

impl AudioCodec {
    /// The video exports' AAC track.
    pub const VIDEO_AAC: Self = Self::Aac {
        bit_rate: AUDIO_BITRATE,
    };

    fn encoder_name(self) -> &'static std::ffi::CStr {
        match self {
            Self::Aac { .. } => c"aac",
            Self::Mp3 { .. } => c"libmp3lame",
            Self::PcmS16 => c"pcm_s16le",
        }
    }

    fn sample_format(self) -> ffi::AVSampleFormat {
        match self {
            Self::Aac { .. } | Self::Mp3 { .. } => ffi::AV_SAMPLE_FMT_FLTP,
            Self::PcmS16 => ffi::AV_SAMPLE_FMT_S16,
        }
    }
}

/// The AAC encoder of one export with its own audio readers.
pub struct AudioEncoder {
    project: Arc<Project>,
    sources: AudioSources,
    sample_rate: u32,
    /// Timeline time of the file's first sample.
    origin: Time,
    /// Samples per channel of the whole export.
    total: u64,
    /// The next sample to encode.
    next: u64,
    /// Samples per channel of one encoder frame (the last one may be shorter).
    block: usize,
    sample_format: ffi::AVSampleFormat,
    context: AVCodecContext,
    frame: AVFrame,
    /// One block, stereo interleaved.
    mix: Vec<f32>,
    flushed: bool,
}

impl std::fmt::Debug for AudioEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioEncoder")
            .field("sample_rate", &self.sample_rate)
            .field("total", &self.total)
            .field("next", &self.next)
            .field("flushed", &self.flushed)
            .finish_non_exhaustive()
    }
}

impl AudioEncoder {
    /// Opens the AAC encoder of a video export for `samples` samples of `project`'s timeline
    /// from timeline time `origin` (the plan's start) at `sample_rate` (the project rate). The
    /// encoder has `AV_CODEC_FLAG_GLOBAL_HEADER` set (MP4).
    pub fn new(
        project: Arc<Project>,
        sample_rate: u32,
        origin: Time,
        samples: u64,
    ) -> Result<Self, StreamError> {
        Self::with_codec(project, sample_rate, origin, samples, AudioCodec::VIDEO_AAC)
    }

    /// Opens `codec` for `samples` samples of `project`'s timeline from `origin` at
    /// `sample_rate`.
    pub fn with_codec(
        project: Arc<Project>,
        sample_rate: u32,
        origin: Time,
        samples: u64,
        codec: AudioCodec,
    ) -> Result<Self, StreamError> {
        let name = codec.encoder_name().to_string_lossy();
        let encoder = AVCodec::find_encoder_by_name(codec.encoder_name())
            .ok_or_else(|| StreamError::Encoder(format!("FFmpeg has no {name} encoder")))?;
        let rate = i32::try_from(sample_rate)
            .ok()
            .filter(|&r| r > 0)
            .ok_or_else(|| StreamError::Internal(format!("sample rate {sample_rate}")))?;
        let sample_format = codec.sample_format();
        let mut context = AVCodecContext::new(&encoder);
        context.set_sample_fmt(sample_format);
        context.set_sample_rate(rate);
        context.set_ch_layout(AVChannelLayout::from_nb_channels(2).into_inner());
        context.set_time_base(ffi::AVRational { num: 1, den: rate });
        match codec {
            AudioCodec::Aac { bit_rate } => {
                context.set_bit_rate(bit_rate);
                context.set_flags(context.flags | ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32);
                // SAFETY: plain field write on a valid, unopened codec context.
                unsafe { context.deref_mut().profile = ffi::AV_PROFILE_AAC_LOW as i32 };
            }
            // No `abr` and no `global_quality`: libmp3lame encodes CBR at `bit_rate`.
            AudioCodec::Mp3 { bit_rate } => context.set_bit_rate(bit_rate),
            AudioCodec::PcmS16 => {}
        }
        context
            .open(None)
            .map_err(|err| StreamError::Encoder(format!("open {name}: {err}")))?;
        // PCM takes any frame size (0); AAC wants 1024, MP3 1152.
        let block = usize::try_from(context.frame_size)
            .ok()
            .filter(|&n| n > 0)
            .unwrap_or(MIX_CHUNK_FRAMES);
        if matches!(codec, AudioCodec::Aac { .. }) && block != MIX_CHUNK_FRAMES {
            return Err(StreamError::Encoder(format!(
                "aac frame size is {block}, not {MIX_CHUNK_FRAMES}"
            )));
        }
        let mut frame = AVFrame::new();
        frame.set_format(sample_format);
        frame.set_nb_samples(i32::try_from(block).unwrap_or(i32::MAX));
        frame.set_ch_layout(AVChannelLayout::from_nb_channels(2).into_inner());
        frame.set_sample_rate(rate);
        frame
            .alloc_buffer()
            .map_err(|err| StreamError::Internal(format!("audio frame: {err}")))?;
        Ok(Self {
            project,
            sources: AudioSources::new(),
            sample_rate,
            origin,
            total: samples,
            next: 0,
            block,
            sample_format,
            context,
            frame,
            mix: vec![0.0; 2 * block],
            flushed: false,
        })
    }

    /// The opened encoder, for [`super::mux::Muxer::create`].
    pub fn context(&self) -> &AVCodecContext {
        &self.context
    }

    /// Samples per channel handed to the encoder so far.
    pub fn encoded_samples(&self) -> u64 {
        self.next
    }

    /// Samples per channel of the whole export.
    pub fn total_samples(&self) -> u64 {
        self.total
    }

    /// Samples per channel of one encoder frame (the last one may be shorter).
    pub fn block_samples(&self) -> usize {
        self.block
    }

    /// Encodes the next block (shorter at the end) and hands its packets to `sink`; after the
    /// last block it flushes the encoder. `false` once everything was encoded and flushed.
    /// Audio-only exports call it in a loop and report progress per block.
    pub fn encode_next(
        &mut self,
        sink: &mut dyn FnMut(AVPacket) -> Result<(), StreamError>,
    ) -> Result<bool, StreamError> {
        if self.next < self.total {
            let n = (self.total - self.next).min(self.block as u64) as usize;
            self.encode_block(n, sink)?;
            return Ok(true);
        }
        self.finish(sink)?;
        Ok(false)
    }

    /// Encodes the whole blocks that end at or before file time `until` (relative to the
    /// file's first sample, and before the end of the export) and hands every packet the encoder returns to `sink` (normally
    /// [`super::mux::Muxer::write_audio`]).
    pub fn encode_until(
        &mut self,
        until: Time,
        sink: &mut dyn FnMut(AVPacket) -> Result<(), StreamError>,
    ) -> Result<(), StreamError> {
        let target = u64::try_from(samples_before(until, self.sample_rate))
            .unwrap_or(0)
            .min(self.total);
        while self.next + self.block as u64 <= target {
            self.encode_block(self.block, sink)?;
        }
        Ok(())
    }

    /// Encodes the rest of the export (the last block is short), flushes the encoder and hands
    /// the remaining packets to `sink`. Further calls do nothing.
    pub fn finish(
        &mut self,
        sink: &mut dyn FnMut(AVPacket) -> Result<(), StreamError>,
    ) -> Result<(), StreamError> {
        if self.flushed {
            return Ok(());
        }
        while self.next < self.total {
            let n = (self.total - self.next).min(self.block as u64) as usize;
            self.encode_block(n, sink)?;
        }
        self.flushed = true;
        send(&mut self.context, None, sink)
    }

    /// Mixes and encodes `frames` samples from `self.next`.
    fn encode_block(
        &mut self,
        frames: usize,
        sink: &mut dyn FnMut(AVPacket) -> Result<(), StreamError>,
    ) -> Result<(), StreamError> {
        let start = self.origin + sample_offset(self.next as i64, self.sample_rate);
        mix_block(
            &self.project,
            start,
            frames,
            self.sample_rate,
            &mut self.sources,
            &mut self.mix,
        );
        self.frame
            .make_writable()
            .map_err(|err| StreamError::Internal(format!("audio frame: {err}")))?;
        self.frame.set_nb_samples(frames as i32);
        self.frame.set_pts(self.next as i64);
        let data = self.frame.data;
        let stereo = &self.mix.as_chunks::<2>().0[..frames];
        if self.sample_format == ffi::AV_SAMPLE_FMT_S16 {
            // SAFETY: the frame is writable, interleaved `s16` stereo, allocated for `block >=
            // frames` samples, so `data[0]` holds `2 x frames` aligned `i16`s.
            let out = unsafe { std::slice::from_raw_parts_mut(data[0].cast::<i16>(), 2 * frames) };
            for (pair, frame) in out.as_chunks_mut::<2>().0.iter_mut().zip(stereo) {
                *pair = [to_s16(frame[0]), to_s16(frame[1])];
            }
        } else {
            for (channel, plane) in data.iter().take(2).enumerate() {
                // SAFETY: the frame is writable, `fltp` stereo, allocated for `block >= frames`
                // samples per plane, so `data[0]` and `data[1]` hold `frames` aligned `f32`s
                // each; the two planes do not overlap.
                let out = unsafe { std::slice::from_raw_parts_mut(plane.cast::<f32>(), frames) };
                for (sample, frame) in out.iter_mut().zip(stereo) {
                    *sample = frame[channel];
                }
            }
        }
        self.next += frames as u64;
        send(&mut self.context, Some(&self.frame), sink)
    }
}

/// A mixed sample (`-1..=1`) as 16-bit PCM, rounded to nearest: 1.0 is 32767, -1.0 is -32767.
fn to_s16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// Sends `frame` (or the flush) to `context` and drains every packet into `sink`.
fn send(
    context: &mut AVCodecContext,
    frame: Option<&AVFrame>,
    sink: &mut dyn FnMut(AVPacket) -> Result<(), StreamError>,
) -> Result<(), StreamError> {
    context
        .send_frame(frame)
        .map_err(|err| StreamError::Encoder(format!("audio send_frame: {err}")))?;
    loop {
        match context.receive_packet() {
            Ok(packet) => sink(packet)?,
            Err(RsmpegError::EncoderDrainError | RsmpegError::EncoderFlushedError) => {
                return Ok(());
            }
            Err(err) => return Err(StreamError::Encoder(format!("audio receive_packet: {err}"))),
        }
    }
}
