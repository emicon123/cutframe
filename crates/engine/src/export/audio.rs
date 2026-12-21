//! Export audio (export.md §4.5): the timeline mixed by the shared master stage ([`MasterBus`]:
//! [`crate::audio::mix_block`], the true-peak limiter and the clamp, audio-polish.md §5.1) at the
//! project sample rate, in blocks of the encoder's frame size, encoded as stereo [`AudioCodec`]: AAC-LC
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
//! - **Interleaving.** After video frame `k` the muxer gets the packets of the whole blocks that
//!   end at or before `(k + 1) x F` ([`AudioEncoder::encode_until`] on one thread, or
//!   [`AudioFeed::write_until`] when the encoder runs ahead on its own thread); the rest only at
//!   the end ([`AudioEncoder::finish`], [`AudioFeed::write_rest`]), so at most about one frame of
//!   each stream is buffered. Both paths hand the muxer the same packets in the same order.
//!
//! Speed, reverse, pitch preservation and the 4x mute come through the mixer and the
//! [`AudioSources`] voices, as in playback (clip-speed-audio.md §5.3).
//!
//! Threading: an [`AudioEncoder`] owns its readers and is `Send`. Video exports open it on the
//! encoder thread (the muxer copies its parameters) and move it to the audio thread, where
//! [`AudioEncoder::run_ahead`] mixes and encodes the whole export into a bounded channel that the
//! encoder thread reads through an [`AudioFeed`] (export.md §4.2). Audio-only exports use it on
//! the export thread.

use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::{Project, Time};
use crossbeam_channel::{Receiver, Sender};
use rsmpeg::UnsafeDerefMut;
use rsmpeg::avcodec::{AVCodec, AVCodecContext, AVPacket};
use rsmpeg::avutil::{AVChannelLayout, AVFrame};
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

use super::mux::StreamError;
use crate::audio::mix::MIX_CHUNK_FRAMES;
use crate::audio::{
    AudioSources, LoudnessMeasurement, LoudnessMeter, MasterBus, sample_offset, samples_before,
};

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
    /// The master stage at the project rate: one run from `origin` to the end.
    bus: MasterBus,
    /// Measures every block handed to the encoder (audio-polish.md §5.2.3).
    loudness: LoudnessMeter,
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
            bus: MasterBus::new(sample_rate),
            loudness: LoudnessMeter::new(sample_rate),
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

    /// The loudness of everything handed to the encoder so far (the PCM before encoding).
    pub fn loudness(&self) -> LoudnessMeasurement {
        self.loudness.measurement()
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
        let target = target_samples(until, self.sample_rate, self.total);
        while self.next + self.block as u64 <= target {
            self.encode_block(self.block, sink)?;
        }
        Ok(())
    }

    /// Mixes and encodes the whole export into `tx` as fast as the bounded channel takes it: for
    /// every block a [`Chunk::Block`] mark, then the packets the encoder returned for it; the
    /// short last block and the flush under a mark of `u64::MAX`; [`Chunk::End`] at the end or
    /// [`Chunk::Failed`] on an encoder error. Returns early, quietly, once the receiver is gone
    /// (the export stopped). Returns the time spent mixing and encoding (not waiting on `tx`) and
    /// the loudness of what was encoded.
    pub fn run_ahead(mut self, tx: &Sender<Chunk>) -> (Duration, LoudnessMeasurement) {
        let started = Instant::now();
        let mut out = ChunkSender {
            tx,
            blocked: Duration::ZERO,
            gone: false,
        };
        if let Err(err) = self.produce(&mut out)
            && !out.gone
        {
            // The receiver may have gone meanwhile; nothing else to do then.
            let _ = tx.send(Chunk::Failed(err));
        }
        (
            started.elapsed().saturating_sub(out.blocked),
            self.loudness.measurement(),
        )
    }

    fn produce(&mut self, out: &mut ChunkSender<'_>) -> Result<(), StreamError> {
        let block = self.block as u64;
        while self.next < self.total {
            let end = if self.total - self.next >= block {
                self.next + block
            } else {
                u64::MAX
            };
            out.send(Chunk::Block { end })?;
            self.encode_next(&mut |packet| out.send(Chunk::Packet(packet)))?;
        }
        out.send(Chunk::Block { end: u64::MAX })?;
        self.finish(&mut |packet| out.send(Chunk::Packet(packet)))?;
        out.send(Chunk::End)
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
        self.bus.render(
            &self.project,
            start,
            frames,
            &mut self.sources,
            &mut self.mix,
            None,
        );
        self.loudness.add(&self.mix[..2 * frames]);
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

/// Samples of the file before file time `until`, at most `total`.
fn target_samples(until: Time, sample_rate: u32, total: u64) -> u64 {
    u64::try_from(samples_before(until, sample_rate))
        .unwrap_or(0)
        .min(total)
}

/// What [`AudioEncoder::run_ahead`] sends, in order.
#[derive(Debug)]
pub enum Chunk {
    /// The packets that follow, up to the next mark, came from encoding the block that ends at
    /// sample `end` of the file; `u64::MAX` for the short last block and the flush.
    Block {
        end: u64,
    },
    Packet(AVPacket),
    /// Everything was encoded and flushed.
    End,
    /// The encoder failed; nothing follows.
    Failed(StreamError),
}

/// The sending side of [`AudioEncoder::run_ahead`]: notes the time blocked on a full channel
/// and whether the receiver is gone.
struct ChunkSender<'a> {
    tx: &'a Sender<Chunk>,
    blocked: Duration,
    gone: bool,
}

impl ChunkSender<'_> {
    fn send(&mut self, chunk: Chunk) -> Result<(), StreamError> {
        let t = Instant::now();
        let sent = self.tx.send(chunk);
        self.blocked += t.elapsed();
        sent.map_err(|_| {
            self.gone = true;
            StreamError::Internal("the export stopped reading audio".into())
        })
    }
}

/// The receiving side of [`AudioEncoder::run_ahead`]: hands the muxer the same packets, in the
/// same order, as [`AudioEncoder::encode_until`] and [`AudioEncoder::finish`] would.
#[derive(Debug)]
pub struct AudioFeed {
    rx: Receiver<Chunk>,
    sample_rate: u32,
    total: u64,
    /// A block mark read ahead that belongs to a later `write_until`.
    held: Option<Chunk>,
    ended: bool,
    /// Time spent waiting for the audio thread.
    pub waited: Duration,
}

impl AudioFeed {
    /// Reads the chunks of an encoder of `total` samples at `sample_rate`.
    pub fn new(rx: Receiver<Chunk>, sample_rate: u32, total: u64) -> Self {
        Self {
            rx,
            sample_rate,
            total,
            held: None,
            ended: false,
            waited: Duration::ZERO,
        }
    }

    /// Hands `sink` the packets of the whole blocks that end at or before file time `until`
    /// (as [`AudioEncoder::encode_until`]).
    pub fn write_until(
        &mut self,
        until: Time,
        sink: &mut dyn FnMut(AVPacket) -> Result<(), StreamError>,
    ) -> Result<(), StreamError> {
        let target = target_samples(until, self.sample_rate, self.total);
        self.write(target, sink)
    }

    /// Hands `sink` every remaining packet up to the end of the flush (as
    /// [`AudioEncoder::finish`]).
    pub fn write_rest(
        &mut self,
        sink: &mut dyn FnMut(AVPacket) -> Result<(), StreamError>,
    ) -> Result<(), StreamError> {
        self.write(u64::MAX, sink)
    }

    fn write(
        &mut self,
        target: u64,
        sink: &mut dyn FnMut(AVPacket) -> Result<(), StreamError>,
    ) -> Result<(), StreamError> {
        while !self.ended {
            let chunk = match self.held.take() {
                Some(chunk) => chunk,
                None => {
                    let t = Instant::now();
                    let chunk = self.rx.recv().map_err(|_| {
                        StreamError::Internal("the audio thread stopped early".into())
                    });
                    self.waited += t.elapsed();
                    chunk?
                }
            };
            match chunk {
                Chunk::Block { end } if end <= target => {}
                Chunk::Block { .. } => {
                    self.held = Some(chunk);
                    return Ok(());
                }
                Chunk::Packet(packet) => sink(packet)?,
                Chunk::End => self.ended = true,
                Chunk::Failed(err) => return Err(err),
            }
        }
        Ok(())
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
