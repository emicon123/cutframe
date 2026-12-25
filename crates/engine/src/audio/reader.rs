//! Audio readers (playback.md §6.4): one FFmpeg demuxer, decoder and resampler per voice, with
//! sample-accurate seeks, and [`AudioSources`], the [`PcmProvider`] that assigns readers to
//! voices the way video readers are assigned to clips (§7): a reader that reaches the next
//! clip's source time by decoding forward continues (a split point plays without a seek), and
//! [`AudioSources::prefetch`] pre-seeks an idle reader for a jump cut within the lookahead.
//!
//! Voices with a pace other than 1x forward (clip-speed-audio.md §5.3) own their reader, a
//! [`TimeStage`] (speed other than 1x) or [`CurveStage`] (a speed curve) and, when reversed, windows read downwards; see
//! [`AudioSources`].
//!
//! Compound clips (`compound-group-speed-curves.md` §4.7) are paced voices too, at any speed: their
//! reader mixes the timeline inside with an [`AudioSources`] of its own ([`NestedReader`]).
//!
//! Both are plain owned values: construct and use them on any one thread (the feeder, the export
//! thread). They allocate and do I/O, so never on the real-time callback.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use app_core::media::MediaId;
use app_core::model::{ClipId, ClipSource};
use app_core::{FLICKS_PER_SECOND, MediaAsset, Project, Time};
use rsmpeg::avcodec::AVCodecContext;
use rsmpeg::avutil::{AVChannelLayout, AVFrame};
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;
use rsmpeg::swresample::SwrContext;

use super::curve::{CurveStage, CurveVoice};
use super::fx::FxRack;
use super::mix::{MixTimeline, PcmProvider, Voice, VoiceSource, mix_nested};
use super::stretch::{AudioPace, TimeStage};
use super::{sample_offset, samples_before};
use crate::media::decode::open_decoder_with_threads;
use crate::media::input::{Input, map_error};
use crate::media::probe::ts_to_time;
use crate::media::{MediaError, MediaErrorKind};

/// Audio readers read local files and are never cancelled.
static NO_CANCEL: AtomicBool = AtomicBool::new(false);

/// A seek lands this far before the target, so decoders with inter-frame state (AAC overlap,
/// MP3 bit reservoir, Opus pre-skip) have settled when the target sample comes.
const SEEK_PREROLL: Time = Time(FLICKS_PER_SECOND / 5);

/// Undecodable packets tolerated in a row before the stream counts as damaged.
const MAX_BAD_PACKETS: usize = 64;

/// A reader within this much before the requested time decodes forward instead of seeking.
const FORWARD_SKIP: Time = Time(FLICKS_PER_SECOND / 2);

/// Readers that no voice used for this long close (playback.md §7).
const IDLE_CLOSE: Duration = Duration::from_secs(5);

/// A media that failed to open is tried again after this long (a USB drive plugged back in).
const RETRY_AFTER: Duration = Duration::from_secs(5);

/// At most this many open readers per [`AudioSources`] (paced voices' readers included, not those
/// inside compounds, which have their own).
const MAX_READERS: usize = 16;

/// Reversed voices read the source in windows of this length, downwards (design §5.3): one
/// seek per second of source.
const REVERSE_WINDOW: Time = Time(FLICKS_PER_SECOND);

/// A paced read continues the previous read of its voice when it asks within this much of where
/// that one ended; otherwise the voice re-anchors (seek, fresh stage): a jump, a seek, a pace
/// change.
const CONTINUE_TOLERANCE: Time = Time(FLICKS_PER_SECOND / 500);

/// A stage whose backlog leaves its bounds by more than this (10 ms) has drifted and re-anchors
/// at the requested time.
const DRIFT_LIMIT: Time = Time(FLICKS_PER_SECOND / 100);

/// Converts decoded frames to interleaved stereo `f32` at the output rate.
struct Resampler {
    swr: SwrContext,
    in_rate: i32,
    in_format: i32,
    in_channels: i32,
    /// Mono sources are resampled as mono and played on both channels at full level (the
    /// default matrix would put them at -3 dB).
    mono: bool,
}

/// One audio stream of a media file, decoded forward from the last seek, resampled to stereo
/// `f32` at a fixed rate. Media time is container time minus `origin` (media-import.md §5).
pub struct AudioReader {
    path: PathBuf,
    input: Input<'static>,
    decoder: AVCodecContext,
    index: usize,
    time_base: ffi::AVRational,
    origin: Time,
    /// Media time of the stream's first sample (later than 0 when the audio starts after the
    /// video).
    stream_start: Time,
    sample_rate: u32,
    resampler: Option<Resampler>,
    /// Resampled stereo frames not read yet, from `fifo_read` on.
    fifo: Vec<f32>,
    fifo_read: usize,
    mono: Vec<f32>,
    /// Media time of output frame 0 after the last seek, and frames handed out since.
    anchor: Time,
    delivered: i64,
    /// After a seek: input before this media time is dropped.
    pending: Option<Time>,
    /// The seek landed past its target once and the file was read from the start.
    retried: bool,
    /// The decoder was flushed (end of file) / everything was handed out.
    flushed: bool,
    eof: bool,
    seeks: u64,
}

impl std::fmt::Debug for AudioReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioReader")
            .field("path", &self.path)
            .field("index", &self.index)
            .field("sample_rate", &self.sample_rate)
            .field("position", &self.position())
            .field("seeks", &self.seeks)
            .finish_non_exhaustive()
    }
}

impl AudioReader {
    /// Opens audio stream `stream_index` of `path`, resampling to `sample_rate`. Media time is
    /// container time minus `origin`. The reader is positioned at media time 0 without a seek.
    pub fn open(
        path: &Path,
        stream_index: u32,
        origin: Time,
        sample_rate: u32,
    ) -> Result<Self, MediaError> {
        let input = Input::open(path, &NO_CANCEL)?;
        let index = stream_index as usize;
        let stream = *input
            .streams()
            .get(index)
            .ok_or_else(|| MediaError::new(MediaErrorKind::Damaged, "the audio stream is gone"))?;
        if stream.codecpar.is_null()
            // SAFETY: `codecpar` of an opened stream is valid (checked for NULL first).
            || unsafe { (*stream.codecpar).codec_type } != ffi::AVMEDIA_TYPE_AUDIO
        {
            return Err(MediaError::new(
                MediaErrorKind::UnsupportedFormat,
                "not an audio stream",
            ));
        }
        let time_base = stream.time_base;
        let stream_start =
            ts_to_time(stream.start_time, time_base).map_or(Time::ZERO, |t| t - origin);
        let decoder = open_decoder_with_threads(stream, 1)?;
        Ok(Self {
            path: path.to_owned(),
            input,
            decoder,
            index,
            time_base,
            origin,
            stream_start,
            sample_rate: sample_rate.max(1),
            resampler: None,
            fifo: Vec::new(),
            fifo_read: 0,
            mono: Vec::new(),
            anchor: Time::ZERO,
            delivered: 0,
            pending: Some(Time::ZERO),
            retried: false,
            flushed: false,
            eof: false,
            seeks: 0,
        })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Media time of the next frame [`Self::read`] hands out.
    pub fn position(&self) -> Time {
        self.anchor + sample_offset(self.delivered, self.sample_rate)
    }

    /// Seeks done so far (tests count them: a split point plays without one).
    pub fn seeks(&self) -> u64 {
        self.seeks
    }

    /// Moves to media time `t`, sample-accurately: seeks to a packet before `t` (with preroll
    /// for the decoder), flushes the decoder and resampler, and drops decoded samples before `t`
    /// by their timestamps.
    pub fn seek(&mut self, t: Time) -> Result<(), MediaError> {
        self.seeks += 1;
        let target = (t - SEEK_PREROLL).max(Time::ZERO.min(t));
        let ts = self.ticks(target)?;
        // SAFETY: an opened input context and a valid stream index.
        let ret = unsafe {
            ffi::avformat_seek_file(
                self.input.as_mut_ptr(),
                self.index as i32,
                i64::MIN,
                ts,
                ts,
                0,
            )
        };
        if ret < 0 {
            tracing::debug!(path = %self.path.display(), "audio seek failed; reading from the start");
            self.input = Input::open(&self.path, &NO_CANCEL)?;
        }
        self.reset(t);
        Ok(())
    }

    /// Decodes until at least `frames` frames are buffered (a pre-seeked reader is then ready
    /// before its clip starts).
    pub fn prime(&mut self, frames: usize) -> Result<(), MediaError> {
        while self.buffered() < frames && !self.eof {
            self.decode_more()?;
        }
        Ok(())
    }

    /// Fills `out` (stereo interleaved) with the next `out.len() / 2` frames; silence past the
    /// end of the stream.
    pub fn read(&mut self, out: &mut [f32]) -> Result<(), MediaError> {
        let frames = out.len() / 2;
        self.prime(frames)?;
        let available = self.buffered().min(frames);
        let from = self.fifo_read;
        out[..2 * available].copy_from_slice(&self.fifo[from..from + 2 * available]);
        out[2 * available..].fill(0.0);
        self.fifo_read += 2 * available;
        self.delivered += frames as i64;
        if self.fifo_read >= 1 << 15 {
            self.fifo.drain(..self.fifo_read);
            self.fifo_read = 0;
        }
        Ok(())
    }

    /// Skips `frames` frames by decoding forward.
    pub fn discard(&mut self, mut frames: usize) -> Result<(), MediaError> {
        let mut scratch = [0.0f32; 2048];
        while frames > 0 {
            let n = frames.min(1024);
            self.read(&mut scratch[..2 * n])?;
            frames -= n;
        }
        Ok(())
    }

    fn buffered(&self) -> usize {
        (self.fifo.len() - self.fifo_read) / 2
    }

    fn ticks(&self, t: Time) -> Result<i64, MediaError> {
        let tb =
            app_core::Rational::new(i64::from(self.time_base.num), i64::from(self.time_base.den))
                .map_err(|_| MediaError::new(MediaErrorKind::Damaged, "invalid time base"))?;
        Ok((t + self.origin).to_ticks(tb))
    }

    fn reset(&mut self, t: Time) {
        // SAFETY: an opened decoder context.
        unsafe { ffi::avcodec_flush_buffers(self.decoder.as_mut_ptr()) };
        self.resampler = None;
        self.fifo.clear();
        self.fifo_read = 0;
        self.anchor = t;
        self.delivered = 0;
        self.pending = Some(t);
        self.retried = false;
        self.flushed = false;
        self.eof = false;
    }

    /// Decodes one more frame into the FIFO, or marks the end of the stream.
    fn decode_more(&mut self) -> Result<(), MediaError> {
        match self.next_frame()? {
            Some(frame) => self.take(&frame),
            None => {
                self.flush_resampler()?;
                self.eof = true;
                Ok(())
            }
        }
    }

    /// The next decoded frame, `None` at the end of the stream.
    fn next_frame(&mut self) -> Result<Option<AVFrame>, MediaError> {
        let mut bad_packets = 0;
        loop {
            match self.decoder.receive_frame() {
                Ok(frame) => return Ok(Some(frame)),
                Err(RsmpegError::DecoderDrainError) => {}
                Err(RsmpegError::DecoderFlushedError) => return Ok(None),
                Err(RsmpegError::ReceiveFrameError(code)) => return Err(map_error(code, "decode")),
                Err(err) => return Err(MediaError::new(MediaErrorKind::Damaged, err.to_string())),
            }
            if self.flushed {
                return Ok(None);
            }
            match self.input.read_packet()? {
                Some(packet) if packet.stream_index as usize == self.index => {
                    match self.decoder.send_packet(Some(&packet)) {
                        Ok(()) => bad_packets = 0,
                        Err(err) => {
                            bad_packets += 1;
                            if bad_packets > MAX_BAD_PACKETS {
                                return Err(MediaError::new(
                                    MediaErrorKind::Damaged,
                                    format!("too many undecodable audio packets: {err}"),
                                ));
                            }
                        }
                    }
                }
                Some(_) => {}
                None => {
                    self.decoder.send_packet(None).ok();
                    self.flushed = true;
                }
            }
        }
    }

    /// Adds a decoded frame, aligned to the pending seek target if there is one.
    fn take(&mut self, frame: &AVFrame) -> Result<(), MediaError> {
        let in_rate = frame.sample_rate.max(1) as u32;
        let samples = frame.nb_samples.max(0) as usize;
        let mut skip = 0;
        if let Some(target) = self.pending {
            if let Some(start) = ts_to_time(frame.best_effort_timestamp, self.time_base) {
                let start = start - self.origin;
                let end = start + sample_offset(samples as i64, in_rate);
                if end <= target {
                    return Ok(()); // before the target
                }
                let tolerance = sample_offset(1, self.sample_rate);
                if start > target + tolerance {
                    if !self.retried && target >= self.stream_start + tolerance {
                        // The seek landed past the target (an inexact index): read from the start.
                        tracing::debug!(path = %self.path.display(), "audio seek overshot; reading from the start");
                        self.retried = true;
                        self.input = Input::open(&self.path, &NO_CANCEL)?;
                        // SAFETY: an opened decoder context.
                        unsafe { ffi::avcodec_flush_buffers(self.decoder.as_mut_ptr()) };
                        self.flushed = false;
                        return Ok(());
                    }
                    // The audio starts after the target: silence first.
                    let gap = samples_before(start - target, self.sample_rate) as usize;
                    self.fifo.resize(self.fifo.len() + 2 * gap, 0.0);
                } else if start < target {
                    let late = i128::from((target - start).flicks()) * i128::from(in_rate);
                    let fps = i128::from(FLICKS_PER_SECOND);
                    skip = usize::try_from((late + fps / 2) / fps)
                        .unwrap_or(0)
                        .min(samples);
                }
            }
            self.pending = None;
        }
        self.resample(frame, skip)
    }

    fn ensure_resampler(&mut self, frame: &AVFrame) -> Result<(), MediaError> {
        let channels = frame.ch_layout.nb_channels.max(1);
        let fits = self.resampler.as_ref().is_some_and(|r| {
            r.in_rate == frame.sample_rate
                && r.in_format == frame.format
                && r.in_channels == channels
        });
        if fits {
            return Ok(());
        }
        let mono = channels == 1;
        let out_layout = AVChannelLayout::from_nb_channels(if mono { 1 } else { 2 });
        // Decoders that leave the layout unspecified get the default layout of their channels.
        let default_in = AVChannelLayout::from_nb_channels(channels);
        let in_layout = if frame.ch_layout.order == ffi::AV_CHANNEL_ORDER_UNSPEC {
            &*default_in
        } else {
            &frame.ch_layout
        };
        let failed = |err: RsmpegError| {
            MediaError::new(
                MediaErrorKind::UnsupportedCodec,
                format!("cannot resample the audio: {err}"),
            )
        };
        let mut swr = SwrContext::new(
            &out_layout,
            ffi::AV_SAMPLE_FMT_FLT,
            self.sample_rate as i32,
            in_layout,
            frame.format,
            frame.sample_rate,
        )
        .map_err(failed)?;
        swr.init().map_err(failed)?;
        self.resampler = Some(Resampler {
            swr,
            in_rate: frame.sample_rate,
            in_format: frame.format,
            in_channels: channels,
            mono,
        });
        Ok(())
    }

    /// Resamples `frame` from sample `skip` on into the FIFO.
    fn resample(&mut self, frame: &AVFrame, skip: usize) -> Result<(), MediaError> {
        self.ensure_resampler(frame)?;
        let samples = frame.nb_samples.max(0) as usize;
        if skip >= samples {
            return Ok(());
        }
        let channels = frame.ch_layout.nb_channels.max(1) as usize;
        // SAFETY: plain lookups on the frame's valid sample format.
        let planar = unsafe { ffi::av_sample_fmt_is_planar(frame.format) } != 0;
        // SAFETY: as above.
        let bytes = unsafe { ffi::av_get_bytes_per_sample(frame.format) }.max(0) as usize;
        let planes = if planar { channels } else { 1 };
        let mut inputs = [ptr::null::<u8>(); 64];
        if planes > inputs.len() {
            return Err(MediaError::new(
                MediaErrorKind::UnsupportedFormat,
                "too many audio channels",
            ));
        }
        let offset = if planar {
            skip * bytes
        } else {
            skip * bytes * channels
        };
        for (plane, input) in inputs.iter_mut().enumerate().take(planes) {
            // SAFETY: `extended_data` holds one valid pointer per plane (all channels for planar
            // audio, one for packed), each with `nb_samples` samples; `skip < nb_samples`.
            *input = unsafe { (*frame.extended_data.add(plane)).add(offset).cast_const() };
        }
        let count = (samples - skip) as i32;
        // SAFETY: `inputs` holds `planes` valid plane pointers with `count` samples each.
        unsafe { self.convert(inputs.as_ptr(), count) }
    }

    fn flush_resampler(&mut self) -> Result<(), MediaError> {
        if self.resampler.is_none() {
            return Ok(());
        }
        // SAFETY: a NULL input with count 0 drains the resampler.
        unsafe { self.convert(ptr::null(), 0) }
    }

    /// Runs the resampler on `count` input samples at `inputs` (NULL and 0: drain) and appends
    /// the output to the FIFO.
    ///
    /// # Safety
    /// `inputs` is NULL with `count == 0`, or points at one valid pointer per input plane, each
    /// with `count` samples in the resampler's input format.
    unsafe fn convert(&mut self, inputs: *const *const u8, count: i32) -> Result<(), MediaError> {
        let resampler = self.resampler.as_mut().expect("ensure_resampler ran");
        let capacity = resampler.swr.get_out_samples(count).max(0) as usize + 32;
        let failed = |err: RsmpegError| {
            MediaError::new(MediaErrorKind::Damaged, format!("resampling failed: {err}"))
        };
        if resampler.mono {
            self.mono.resize(capacity, 0.0);
            let mut out = self.mono.as_mut_ptr().cast::<u8>();
            // SAFETY: `out` has room for `capacity` mono f32 samples; the inputs are valid as
            // the caller promises.
            let written = unsafe {
                resampler
                    .swr
                    .convert(&mut out, capacity as i32, inputs, count)
            }
            .map_err(failed)?
            .max(0) as usize;
            self.fifo.reserve(2 * written);
            for &s in &self.mono[..written] {
                self.fifo.extend([s, s]);
            }
        } else {
            let len = self.fifo.len();
            self.fifo.resize(len + 2 * capacity, 0.0);
            // SAFETY: `len` is inside the vector, which has room for `capacity` stereo frames
            // after it.
            let mut out = unsafe { self.fifo.as_mut_ptr().add(len) }.cast::<u8>();
            // SAFETY: as above; the inputs are valid as the caller promises.
            let written = unsafe {
                resampler
                    .swr
                    .convert(&mut out, capacity as i32, inputs, count)
            }
            .map_err(failed)?
            .max(0) as usize;
            self.fifo.truncate(len + 2 * written);
        }
        Ok(())
    }
}

/// Frames a [`NestedReader`] mixes at a time.
const NESTED_CHUNK_FRAMES: usize = 1024;

/// The sound of a compound clip as a source: the mix of the timeline inside it, from the last seek
/// on. The timeline comes with every call, because the project may change in between.
#[derive(Debug)]
struct NestedReader {
    sources: AudioSources,
    sample_rate: u32,
    /// Time inside of the next frame to mix.
    next: Time,
    /// Frames mixed ahead by [`Self::prime`], from `ready_read` on.
    ready: Vec<f32>,
    ready_read: usize,
    seeks: u64,
}

impl NestedReader {
    fn new(sample_rate: u32, dry: bool) -> Self {
        Self {
            sources: AudioSources::with(dry),
            sample_rate,
            next: Time::ZERO,
            ready: Vec::with_capacity(2 * BLOCK_PRIME_FRAMES),
            ready_read: 0,
            seeks: 0,
        }
    }

    fn seek(&mut self, t: Time) {
        self.seeks += 1;
        self.next = t;
        self.ready.clear();
        self.ready_read = 0;
    }

    fn mix(&mut self, inside: MixTimeline<'_>, out: &mut [f32]) {
        for chunk in out.chunks_mut(2 * NESTED_CHUNK_FRAMES) {
            let frames = chunk.len() / 2;
            let rate = self.sample_rate;
            mix_nested(inside, self.next, frames, rate, &mut self.sources, chunk);
            self.next = self.next + sample_offset(frames as i64, rate);
        }
    }

    /// Mixes ahead after a seek, at most [`BLOCK_PRIME_FRAMES`].
    fn prime(&mut self, inside: MixTimeline<'_>, frames: usize) {
        if self.ready.is_empty() {
            let mut ready = std::mem::take(&mut self.ready);
            ready.resize(2 * frames.min(BLOCK_PRIME_FRAMES), 0.0);
            self.mix(inside, &mut ready);
            self.ready = ready;
        }
    }

    fn read(&mut self, inside: MixTimeline<'_>, out: &mut [f32]) {
        let ready = &self.ready[self.ready_read..];
        let n = ready.len().min(out.len());
        out[..n].copy_from_slice(&ready[..n]);
        self.ready_read += n;
        if self.ready_read == self.ready.len() {
            self.ready.clear();
            self.ready_read = 0;
        }
        self.mix(inside, &mut out[n..]);
    }
}

/// The reader of a [`PacedVoice`].
#[derive(Debug)]
#[allow(
    clippy::large_enum_variant,
    reason = "a few hundred bytes for each paced voice; files are the common case"
)]
enum VoiceReader {
    Media(AudioReader),
    Nested(Box<NestedReader>),
}

impl VoiceReader {
    fn sample_rate(&self) -> u32 {
        match self {
            VoiceReader::Media(reader) => reader.sample_rate(),
            VoiceReader::Nested(reader) => reader.sample_rate,
        }
    }

    fn seeks(&self) -> u64 {
        match self {
            VoiceReader::Media(reader) => reader.seeks(),
            VoiceReader::Nested(reader) => reader.seeks + reader.sources.seeks(),
        }
    }

    /// Open files.
    fn files(&self) -> usize {
        match self {
            VoiceReader::Media(_) => 1,
            VoiceReader::Nested(reader) => reader.sources.reader_count(),
        }
    }
}

/// A [`VoiceReader`] with what its voice plays now.
struct Pcm<'a, 's> {
    reader: &'a mut VoiceReader,
    source: VoiceSource<'s>,
}

impl Pcm<'_, '_> {
    fn sample_rate(&self) -> u32 {
        self.reader.sample_rate()
    }

    fn seek(&mut self, t: Time) -> Result<(), MediaError> {
        match self.reader {
            VoiceReader::Media(reader) => reader.seek(t),
            VoiceReader::Nested(reader) => {
                reader.seek(t);
                Ok(())
            }
        }
    }

    fn prime(&mut self, frames: usize) -> Result<(), MediaError> {
        match (&mut *self.reader, self.source) {
            (VoiceReader::Media(reader), _) => reader.prime(frames),
            (VoiceReader::Nested(reader), VoiceSource::Compound(inside)) => {
                reader.prime(inside, frames);
                Ok(())
            }
            (VoiceReader::Nested(_), VoiceSource::Media(_)) => Ok(()),
        }
    }

    fn read(&mut self, out: &mut [f32]) -> Result<(), MediaError> {
        match (&mut *self.reader, self.source) {
            (VoiceReader::Media(reader), _) => reader.read(out),
            (VoiceReader::Nested(reader), VoiceSource::Compound(inside)) => {
                reader.read(inside, out);
                Ok(())
            }
            // `PacedVoice::serves` keeps these apart.
            (VoiceReader::Nested(_), VoiceSource::Media(_)) => {
                out.fill(0.0);
                Ok(())
            }
        }
    }
}

/// A source handed out downwards: windows of [`REVERSE_WINDOW`] decoded forward (one seek
/// each), reversed in place. Sample indices are at the reader's rate; sample `i` is media time
/// `sample_offset(i)`.
#[derive(Debug, Default)]
struct ReverseWindows {
    /// Exclusive index above the next window.
    top: i64,
    /// The current window, already reversed; `buf[2 x pos..2 x len]` is not handed out yet.
    buf: Vec<f32>,
    len: usize,
    pos: usize,
}

impl ReverseWindows {
    /// The next frame handed out is sample `top - 1`.
    fn start(&mut self, top: i64) {
        self.top = top;
        self.len = 0;
        self.pos = 0;
    }

    /// Decodes the next window down if the current one is used up.
    fn load(&mut self, reader: &mut Pcm<'_, '_>) -> Result<(), MediaError> {
        if self.pos < self.len || self.top <= 0 {
            return Ok(());
        }
        let rate = reader.sample_rate();
        let window = samples_before(REVERSE_WINDOW, rate).max(1);
        let hi = self.top;
        let lo = hi - window;
        let n = (hi - lo) as usize;
        self.buf.resize(2 * n, 0.0);
        // Before media time 0 the reader gives silence.
        reader.seek(sample_offset(lo, rate))?;
        reader.read(&mut self.buf[..2 * n])?;
        self.buf[..2 * n].as_chunks_mut::<2>().0.reverse();
        self.len = n;
        self.pos = 0;
        self.top = lo;
        Ok(())
    }

    /// Fills `out` (stereo interleaved) with the next frames downwards; silence below sample 0.
    fn read(&mut self, reader: &mut Pcm<'_, '_>, out: &mut [f32]) -> Result<(), MediaError> {
        let frames = out.len() / 2;
        let mut done = 0;
        while done < frames {
            self.load(reader)?;
            if self.pos == self.len {
                out[2 * done..].fill(0.0);
                return Ok(());
            }
            let k = (self.len - self.pos).min(frames - done);
            out[2 * done..2 * (done + k)]
                .copy_from_slice(&self.buf[2 * self.pos..2 * (self.pos + k)]);
            self.pos += k;
            done += k;
        }
        Ok(())
    }
}

/// What turns a paced voice's source PCM into its output.
#[derive(Debug)]
enum Stage {
    Constant(TimeStage),
    Curve(CurveStage),
}

/// Whether a voice needs a [`PacedVoice`]: anything but media at a constant 1x forward.
fn is_paced(source: VoiceSource<'_>, pace: AudioPace, curve: Option<&CurveVoice<'_>>) -> bool {
    matches!(source, VoiceSource::Compound(_)) || pace != AudioPace::NORMAL || curve.is_some()
}

/// The audio stream of a media file that a voice reads.
#[derive(Debug, Clone, PartialEq)]
struct Origin {
    media: MediaId,
    path: String,
    stream: u32,
}

/// The stream of `asset` that is played.
fn stream_of(asset: &MediaAsset) -> Option<u32> {
    asset.info.audio.first().map(|a| a.stream_index)
}

/// A voice that is a compound or not at a constant 1x forward: it owns its reader (taken from the pool, given
/// back when the voice plays at 1x again), its [`Stage`] unless the speed is a constant 1x and
/// its reverse windows.
#[derive(Debug)]
struct PacedVoice {
    /// `None` for a compound.
    origin: Option<Origin>,
    reader: VoiceReader,
    pace: AudioPace,
    stage: Option<Stage>,
    reverse: ReverseWindows,
    /// Source time the next read of the voice continues from.
    next: Time,
    used_block: u64,
    last_used: Instant,
}

impl PacedVoice {
    fn new(origin: Option<Origin>, reader: VoiceReader) -> Self {
        Self {
            origin,
            reader,
            pace: AudioPace::NORMAL,
            stage: None,
            reverse: ReverseWindows::default(),
            next: Time(i64::MIN),
            used_block: 0,
            last_used: Instant::now(),
        }
    }

    fn serves(&self, source: VoiceSource<'_>, sample_rate: u32) -> bool {
        let same = match (&self.origin, source) {
            (Some(origin), VoiceSource::Media(asset)) => {
                origin.media == asset.id
                    && origin.path == asset.path.absolute
                    && Some(origin.stream) == stream_of(asset)
            }
            (None, VoiceSource::Compound(_)) => true,
            _ => false,
        };
        same && self.reader.sample_rate() == sample_rate
    }

    /// Whether a read of `pace` and `curve` at source time `x` continues this voice within
    /// `tolerance`.
    fn continues(
        &self,
        pace: AudioPace,
        curve: Option<&CurveVoice<'_>>,
        x: Time,
        tolerance: Time,
    ) -> bool {
        match (&self.stage, curve) {
            (Some(Stage::Curve(stage)), Some(curve)) => return stage.continues(curve, tolerance),
            (Some(Stage::Curve(_)), None) | (_, Some(_)) => return false,
            (_, None) => {}
        }
        self.pace == pace
            && self.next != Time(i64::MIN)
            && (self.next - x).flicks().abs() <= tolerance.flicks()
    }

    /// Re-anchors at source time `x` with `pace` (and `curve`): resets (or builds) the stage and
    /// positions the reader its preroll before `x` in the reading direction.
    fn restart(
        &mut self,
        source: VoiceSource<'_>,
        pace: AudioPace,
        curve: Option<&CurveVoice<'_>>,
        x: Time,
    ) -> Result<(), MediaError> {
        let rate = self.reader.sample_rate();
        self.pace = pace;
        self.next = x;
        if let Some(curve) = curve {
            return self.restart_curve(source, curve, rate);
        }
        if pace.stretches() {
            match &mut self.stage {
                Some(Stage::Constant(stage))
                    if stage.plays(pace.speed, pace.preserve_pitch, rate) =>
                {
                    stage.reset()?;
                }
                _ => {
                    let stage = TimeStage::new(pace.speed, pace.preserve_pitch, rate)?;
                    self.stage = Some(Stage::Constant(stage));
                }
            }
        } else {
            self.stage = None;
        }
        let preroll = match &self.stage {
            Some(Stage::Constant(stage)) => stage.preroll_frames() as i64,
            _ => 0,
        };
        if pace.reverse {
            // The first frame plays the sample that contains `x`.
            let top = samples_before(x + Time(1), rate);
            self.reverse.start(top + preroll);
        } else {
            self.pcm(source).seek(x - sample_offset(preroll, rate))?;
        }
        Ok(())
    }

    fn pcm<'s>(&mut self, source: VoiceSource<'s>) -> Pcm<'_, 's> {
        Pcm {
            reader: &mut self.reader,
            source,
        }
    }

    fn restart_curve(
        &mut self,
        source: VoiceSource<'_>,
        curve: &CurveVoice<'_>,
        rate: u32,
    ) -> Result<(), MediaError> {
        let first = match &mut self.stage {
            Some(Stage::Curve(stage)) if stage.plays(curve, rate) => {
                stage.restart(curve);
                stage.first_frame()
            }
            stage => {
                let new = CurveStage::new(curve, rate);
                let first = new.first_frame();
                *stage = Some(Stage::Curve(new));
                first
            }
        };
        if curve.reverse {
            // Frame `n` in playing order is media sample `-n - 1`.
            self.reverse.start(-first);
            Ok(())
        } else {
            self.pcm(source).seek(sample_offset(first, rate))
        }
    }

    /// Decodes ahead so the first `frames` frames are ready (a prefetched voice).
    fn prime(&mut self, source: VoiceSource<'_>, frames: usize) -> Result<(), MediaError> {
        let Self {
            reader,
            reverse,
            stage,
            pace,
            ..
        } = self;
        let reader = &mut Pcm { reader, source };
        match stage {
            Some(stage) => {
                let feed = &mut |chunk: &mut [f32]| {
                    if pace.reverse {
                        reverse.read(reader, chunk)
                    } else {
                        reader.read(chunk)
                    }
                };
                match stage {
                    Stage::Constant(stage) => stage.fill(frames, feed),
                    Stage::Curve(stage) => stage.prime(feed),
                }
            }
            None if pace.reverse => reverse.load(reader),
            None => reader.prime(frames),
        }
    }

    /// Fills `out` with the voice's next frames, from source time `x` (the continuation of the
    /// previous read), and moves `next` past them.
    fn read(
        &mut self,
        source: VoiceSource<'_>,
        x: Time,
        out: &mut [f32],
    ) -> Result<(), MediaError> {
        let Self {
            reader,
            reverse,
            stage,
            pace,
            ..
        } = self;
        let reader = &mut Pcm { reader, source };
        let mut feed = |chunk: &mut [f32]| {
            if pace.reverse {
                reverse.read(reader, chunk)
            } else {
                reader.read(chunk)
            }
        };
        match stage {
            // The curve stage keeps its own place in the clip's map.
            Some(Stage::Curve(stage)) => return stage.take(out, &mut feed),
            Some(Stage::Constant(stage)) => stage.take(out, &mut feed)?,
            None => feed(out)?,
        }
        let rate = self.reader.sample_rate();
        let span = self
            .pace
            .source_span(sample_offset((out.len() / 2) as i64, rate));
        self.next = if self.pace.reverse {
            x - span
        } else {
            x + span
        };
        if let Some(Stage::Constant(stage)) = &self.stage {
            let slack = samples_before(DRIFT_LIMIT, rate) as usize;
            let backlog = stage.backlog_frames();
            if backlog < -(slack as i64) || backlog > stage.backlog_limit(slack) {
                tracing::debug!(backlog, "audio time stage drifted; re-anchoring the voice");
                // The next read re-anchors at the time it asks for.
                self.next = Time(i64::MIN);
            }
        }
        Ok(())
    }
}

/// One open reader of [`AudioSources`].
#[derive(Debug)]
struct Slot {
    media: MediaId,
    path: String,
    stream: u32,
    reader: AudioReader,
    /// The clip it last read for, or was primed for.
    clip: Option<ClipId>,
    /// Pre-seeked for `clip`, not read yet: other voices leave it alone.
    primed: bool,
    used_block: u64,
    last_used: Instant,
}

impl Slot {
    fn serves(&self, media: MediaId, path: &str, stream: u32, sample_rate: u32) -> bool {
        self.media == media
            && self.path == path
            && self.stream == stream
            && self.reader.sample_rate() == sample_rate
    }
}

/// The [`PcmProvider`] over FFmpeg [`AudioReader`]s (playback.md §6.4, §7): at most 16 readers,
/// closed after 5 s unused. A media that cannot be opened is silent and logged once; a decode
/// error silences the voice until its clip ends.
///
/// Voices at 1x forward share the pool of readers by position (a split point continues, a jump
/// cut is pre-seeked). A voice with another pace (clip-speed-audio.md §5.3) is a [`PacedVoice`]
/// keyed by its clip: it owns a reader, a [`TimeStage`] (or, with a speed curve, a [`CurveStage`])
/// and reverse windows. A read that
/// continues the voice's previous one (within 2 ms) feeds the stage on; anything else (a seek,
/// a jump, a pace change, a drifted stage) re-anchors it. At a split point the next clip takes
/// over the previous clip's voice, and [`AudioSources::prefetch`] builds and primes the voices
/// of jump cuts ahead, so no graph is built in the block that starts playing them.
///
/// A compound clip is a paced voice at every speed, with [`AudioSources`] of its own for what is
/// inside; an error in there silences only the clip it happened to.
#[derive(Debug)]
pub struct AudioSources {
    /// The effects of what is mixed from here; `None` while a mix has it, and always for
    /// [`AudioSources::dry`].
    rack: Option<Box<FxRack>>,
    dry: bool,
    slots: Vec<Slot>,
    voices: HashMap<ClipId, PacedVoice>,
    block: u64,
    failed_open: HashMap<MediaId, Instant>,
    logged: HashSet<MediaId>,
    /// Clips whose reader failed while decoding, with the block that last asked for them:
    /// silent until the next clip.
    dead: HashMap<ClipId, u64>,
    last_sweep: Option<Instant>,
}

impl Default for AudioSources {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioSources {
    pub fn new() -> Self {
        Self::with(false)
    }

    /// Sources whose sound is mixed without clip effects, track strips and ducking: for listening
    /// to the recording itself (speech recognition, noise and loudness of the source).
    pub fn dry() -> Self {
        Self::with(true)
    }

    fn with(dry: bool) -> Self {
        Self {
            rack: (!dry).then(Box::default),
            dry,
            slots: Vec::new(),
            voices: HashMap::new(),
            block: 0,
            failed_open: HashMap::new(),
            logged: HashSet::new(),
            dead: HashMap::new(),
            last_sweep: None,
        }
    }

    /// Open readers (the paced voices' included, also inside compounds).
    pub fn reader_count(&self) -> usize {
        self.slots.len()
            + self
                .voices
                .values()
                .map(|v| v.reader.files())
                .sum::<usize>()
    }

    /// The readers that [`MAX_READERS`] limits.
    fn own_readers(&self) -> usize {
        let media = |v: &&PacedVoice| v.origin.is_some();
        self.slots.len() + self.voices.values().filter(media).count()
    }

    /// Compounds and voices with a pace other than 1x forward (tests).
    pub fn paced_voice_count(&self) -> usize {
        self.voices.len()
    }

    /// Seeks of every open reader so far (tests).
    pub fn seeks(&self) -> u64 {
        let slots: u64 = self.slots.iter().map(|s| s.reader.seeks()).sum();
        slots + self.voices.values().map(|v| v.reader.seeks()).sum::<u64>()
    }

    /// Closes every reader (stream closed, project replaced).
    pub fn close_all(&mut self) {
        self.slots.clear();
        self.voices.clear();
        self.dead.clear();
    }

    /// Prepares the voices that start within `(from, from + window]` and that no reader will
    /// reach by decoding forward (jump cuts), so no seek happens when they start: 1x forward
    /// voices get a pre-seeked reader; paced voices a positioned reader, a built stage and their
    /// first frames decoded. The same inside the compounds that play forward.
    pub fn prefetch(&mut self, project: &Project, from: Time, window: Time, sample_rate: u32) {
        self.prefetch_in(MixTimeline::root(project), from, window, sample_rate);
    }

    fn prefetch_in(&mut self, source: MixTimeline<'_>, from: Time, window: Time, sample_rate: u32) {
        let until = from + window;
        let tracks = source.timeline.tracks;
        let active: HashSet<ClipId> = tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .filter(|c| c.start <= from && from < c.end())
            .map(|c| c.id)
            .collect();
        for track in tracks.iter().filter(|t| !t.muted) {
            for (i, clip) in track.clips.iter().enumerate() {
                if let Some(inside) = source.inside(clip) {
                    self.prefetch_compound(clip, inside, from, until, sample_rate, &active);
                    continue;
                }
                if clip.start <= from || clip.start > until || clip.audio.is_none() {
                    continue;
                }
                let ClipSource::Media {
                    media, source_in, ..
                } = clip.source
                else {
                    continue;
                };
                let pace = AudioPace::of(clip);
                if !pace.sounds() {
                    continue;
                }
                let Some(asset) = source.project.media_asset(media) else {
                    continue;
                };
                let Some(stream) = stream_of(asset) else {
                    continue;
                };
                if self.failed_open.contains_key(&media) {
                    continue;
                }
                let previous = i.checked_sub(1).map(|p| &track.clips[p]);
                let voice = VoiceSource::Media(asset);
                if is_paced(voice, pace, CurveVoice::of(clip, clip.start).as_ref()) {
                    self.prefetch_paced(clip, previous, pace, voice, sample_rate, &active);
                    continue;
                }
                let path = asset.path.absolute.as_str();
                let serves = |s: &Slot| s.serves(media, path, stream, sample_rate);
                let tolerance = sample_offset(1, sample_rate);
                if self.slots.iter().any(|s| {
                    serves(s)
                        && (s.reader.position() - source_in).flicks().abs() < tolerance.flicks()
                }) {
                    continue; // already primed
                }
                // A split point: the reader of the previous clip continues into this one.
                let continues = previous.is_some_and(|p| {
                    p.end() == clip.start
                        && p.source.media() == Some(media)
                        && AudioPace::of(p) == AudioPace::NORMAL
                        && p.curve().is_none()
                        && p.source_end() == Some(source_in)
                        && self.slots.iter().any(|s| serves(s) && s.clip == Some(p.id))
                });
                if continues {
                    continue;
                }
                let idle = self.slots.iter().position(|s| {
                    serves(s) && !s.primed && s.clip.is_none_or(|c| !active.contains(&c))
                });
                let slot = match idle {
                    Some(slot) => Some(slot),
                    None => self.open_slot(asset, stream, sample_rate),
                };
                let Some(slot) = slot else { continue };
                let entry = &mut self.slots[slot];
                let primed = entry
                    .reader
                    .seek(source_in)
                    .and_then(|()| entry.reader.prime(1024));
                if let Err(err) = primed {
                    self.log_once(media, &err);
                    self.slots.swap_remove(slot);
                    continue;
                }
                let entry = &mut self.slots[slot];
                entry.clip = Some(clip.id);
                entry.primed = true;
                entry.last_used = Instant::now();
            }
        }
    }

    /// [`Self::prefetch`] for a compound: its own voice if it starts within `(from, until]`, and
    /// what starts inside it from where its reader is.
    fn prefetch_compound(
        &mut self,
        clip: &app_core::Clip,
        inside: MixTimeline<'_>,
        from: Time,
        until: Time,
        sample_rate: u32,
        active: &HashSet<ClipId>,
    ) {
        let pace = AudioPace::of(clip);
        if clip.audio.is_none() || !pace.sounds() || clip.end() <= from || clip.start > until {
            return;
        }
        if clip.start > from {
            let voice = VoiceSource::Compound(inside);
            self.prefetch_paced(clip, None, pace, voice, sample_rate, active);
        }
        if clip.reversed() {
            return; // Its windows read a second at a time.
        }
        let at = |t: Time| clip.source_time(t.clamp(clip.start, clip.end() - Time(1)));
        if let (Some(voice), Some(first), Some(last)) =
            (self.voices.get_mut(&clip.id), at(from), at(until))
            && let VoiceReader::Nested(reader) = &mut voice.reader
        {
            let next = reader.next;
            reader
                .sources
                .prefetch_in(inside, next, last - first, sample_rate);
        }
    }

    /// [`Self::prefetch`] for a paced voice: unless the clip has its voice already or continues
    /// the previous clip's (a split point), builds it at the clip's first source time.
    #[allow(clippy::too_many_arguments)]
    fn prefetch_paced(
        &mut self,
        clip: &app_core::Clip,
        previous: Option<&app_core::Clip>,
        pace: AudioPace,
        source: VoiceSource<'_>,
        sample_rate: u32,
        active: &HashSet<ClipId>,
    ) {
        let media = clip.source.media();
        let curve = CurveVoice::of(clip, clip.start);
        let Some(x) = clip.source_time(clip.start) else {
            return;
        };
        if self.voices.get(&clip.id).is_some_and(|v| {
            v.serves(source, sample_rate)
                && match &curve {
                    Some(_) => v.continues(pace, curve.as_ref(), x, CONTINUE_TOLERANCE),
                    None => v.pace == pace && !matches!(v.stage, Some(Stage::Curve(_))),
                }
        }) {
            return; // already primed
        }
        let continues = previous.is_some_and(|p| {
            let before = CurveVoice::of(p, clip.start);
            let contiguous = if let (Some(before), Some(curve)) = (&before, &curve) {
                before.same_map(curve) && before.time == curve.time
            } else if before.is_some() || curve.is_some() {
                false
            } else if pace.reverse {
                clip.source_end() == Some(p.source_in())
            } else {
                p.source_end() == Some(clip.source_in())
            };
            p.end() == clip.start
                && p.source.media() == media
                && AudioPace::of(p) == pace
                && contiguous
                // A curved clip that is just starting to play gets its voice in the next block.
                && (curve.is_some() && active.contains(&p.id)
                    || self
                        .voices
                        .get(&p.id)
                        .is_some_and(|v| v.serves(source, sample_rate)))
        });
        if continues {
            return;
        }
        let Some(mut voice) = self.new_voice(source, sample_rate, Some(active), None) else {
            return;
        };
        if let Err(err) = voice
            .restart(source, pace, curve.as_ref(), x)
            .and_then(|()| voice.prime(source, BLOCK_PRIME_FRAMES))
        {
            self.log_voice(source, &err);
            return;
        }
        if let Some(old) = self.voices.insert(clip.id, voice) {
            self.give_back(old);
        }
    }

    fn log_once(&mut self, media: MediaId, err: &MediaError) {
        if self.logged.insert(media) {
            tracing::warn!(%media, %err, "audio unavailable; the voice is silent");
        }
    }

    fn log_voice(&mut self, source: VoiceSource<'_>, err: &MediaError) {
        match source {
            VoiceSource::Media(asset) => self.log_once(asset.id, err),
            VoiceSource::Compound(_) => tracing::warn!(%err, "a compound's sound failed"),
        }
    }

    /// Makes room for one more reader: at the limit, closes the least recently used reader
    /// (pooled or a paced voice's) that no voice read in this block. False if all are busy.
    fn make_room(&mut self) -> bool {
        if self.own_readers() < MAX_READERS {
            return true;
        }
        let block = self.block;
        let slot = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.used_block != block)
            .min_by_key(|(_, s)| s.last_used)
            .map(|(i, s)| (i, s.last_used));
        let voice = self
            .voices
            .iter()
            .filter(|(_, v)| v.origin.is_some() && v.used_block != block)
            .min_by_key(|(_, v)| v.last_used)
            .map(|(id, v)| (*id, v.last_used));
        match (slot, voice) {
            (Some((i, a)), Some((_, b))) if a <= b => {
                self.slots.swap_remove(i);
            }
            (_, Some((id, _))) => {
                self.voices.remove(&id);
            }
            (Some((i, _)), None) => {
                self.slots.swap_remove(i);
            }
            (None, None) => return false,
        }
        true
    }

    /// Opens a reader for `asset` (making room at the limit), or `None` (logged once).
    fn open_reader(
        &mut self,
        asset: &app_core::MediaAsset,
        stream: u32,
        sample_rate: u32,
    ) -> Option<AudioReader> {
        if let Some(at) = self.failed_open.get(&asset.id) {
            if at.elapsed() < RETRY_AFTER {
                return None;
            }
            self.failed_open.remove(&asset.id);
        }
        if !self.make_room() {
            return None;
        }
        let path = Path::new(&asset.path.absolute);
        match AudioReader::open(path, stream, asset.info.origin, sample_rate) {
            Ok(reader) => Some(reader),
            Err(err) => {
                self.failed_open.insert(asset.id, Instant::now());
                self.log_once(asset.id, &err);
                None
            }
        }
    }

    /// Opens a pooled reader for `asset`.
    fn open_slot(
        &mut self,
        asset: &app_core::MediaAsset,
        stream: u32,
        sample_rate: u32,
    ) -> Option<usize> {
        let reader = self.open_reader(asset, stream, sample_rate)?;
        self.slots.push(Slot {
            media: asset.id,
            path: asset.path.absolute.clone(),
            stream,
            reader,
            clip: None,
            primed: false,
            used_block: 0,
            last_used: Instant::now(),
        });
        Some(self.slots.len() - 1)
    }

    /// A reader for a new paced voice: an idle pooled one of the same media (taken out of the
    /// pool), or a new one. Idle means not read in this block, not primed for another clip than
    /// `owner` and, while prefetching, not serving a clip in `active`.
    fn take_reader(
        &mut self,
        asset: &app_core::MediaAsset,
        stream: u32,
        sample_rate: u32,
        active: Option<&HashSet<ClipId>>,
        owner: Option<ClipId>,
    ) -> Option<AudioReader> {
        let block = self.block;
        let path = asset.path.absolute.as_str();
        let idle = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.serves(asset.id, path, stream, sample_rate)
                    && s.used_block != block
                    && (!s.primed || (owner.is_some() && s.clip == owner))
                    && active.is_none_or(|a| s.clip.is_none_or(|c| !a.contains(&c)))
            })
            .min_by_key(|(_, s)| s.last_used)
            .map(|(i, _)| i);
        match idle {
            Some(i) => Some(self.slots.swap_remove(i).reader),
            None => self.open_reader(asset, stream, sample_rate),
        }
    }

    /// A new paced voice for `source` ([`Self::take_reader`]); a compound's opens nothing yet.
    fn new_voice(
        &mut self,
        source: VoiceSource<'_>,
        sample_rate: u32,
        active: Option<&HashSet<ClipId>>,
        owner: Option<ClipId>,
    ) -> Option<PacedVoice> {
        let VoiceSource::Media(asset) = source else {
            let reader = Box::new(NestedReader::new(sample_rate, self.dry));
            return Some(PacedVoice::new(None, VoiceReader::Nested(reader)));
        };
        let stream = stream_of(asset)?;
        let reader = self.take_reader(asset, stream, sample_rate, active, owner)?;
        let origin = Origin {
            media: asset.id,
            path: asset.path.absolute.clone(),
            stream,
        };
        Some(PacedVoice::new(Some(origin), VoiceReader::Media(reader)))
    }

    /// Returns a paced voice's reader to the pool; the one of a compound closes.
    fn give_back(&mut self, voice: PacedVoice) {
        let (Some(origin), VoiceReader::Media(reader)) = (voice.origin, voice.reader) else {
            return;
        };
        self.slots.push(Slot {
            media: origin.media,
            path: origin.path,
            stream: origin.stream,
            reader,
            clip: None,
            primed: false,
            used_block: voice.used_block,
            last_used: voice.last_used,
        });
    }

    /// The reader for `voice`, positioned at its source time: one that is already there (the
    /// same clip, a split point, a primed jump cut), one shortly before it (decodes forward), an
    /// idle one of the same media (seeks), or a new one.
    fn reader_for(
        &mut self,
        voice: &Voice<'_>,
        asset: &MediaAsset,
        stream: u32,
    ) -> Result<Option<usize>, MediaError> {
        let block = self.block;
        let media = asset.id;
        let path = asset.path.absolute.as_str();
        let rate = voice.sample_rate;
        let t = voice.source_time;
        let tolerance = sample_offset(1, rate).flicks().max(1) / 2 + 1;
        let free = |s: &Slot| s.serves(media, path, stream, rate) && s.used_block != block;
        let lead = |s: &Slot| (t - s.reader.position()).flicks();
        let owned = |s: &Slot| !s.primed || s.clip == Some(voice.clip);

        // Exactly at the source time: continue, even if the reader was read in this block (a
        // split point inside the block: the previous clip ended at the sample before).
        if let Some(i) = self.slots.iter().position(|s| {
            s.serves(media, path, stream, rate) && owned(s) && lead(s).abs() < tolerance
        }) {
            return Ok(Some(i));
        }
        if let Some(i) = self
            .slots
            .iter()
            .position(|s| free(s) && owned(s) && lead(s) > 0 && lead(s) <= FORWARD_SKIP.flicks())
        {
            let frames = samples_before(Time(lead(&self.slots[i])), rate) as usize;
            self.slots[i].reader.discard(frames)?;
            return Ok(Some(i));
        }
        let idle = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| free(s) && owned(s))
            .min_by_key(|(_, s)| s.last_used)
            .map(|(i, _)| i);
        let slot = match idle {
            Some(i) => Some(i),
            None => self.open_slot(asset, stream, rate),
        };
        if let Some(i) = slot {
            let reader = &mut self.slots[i].reader;
            // A new reader starts at media time 0 without a seek.
            if (t - reader.position()).flicks().abs() >= tolerance {
                reader.seek(t)?;
            }
        }
        Ok(slot)
    }

    /// The paced voice of `voice.clip`, continued or re-anchored at its source time: its own
    /// voice if the read continues it, the voice of the clip before a split point, its own voice
    /// re-anchored, or a new one. `None` if no reader can be opened.
    fn paced_for(&mut self, voice: &Voice<'_>) -> Result<Option<&mut PacedVoice>, MediaError> {
        let source = voice.source;
        let rate = voice.sample_rate;
        let (pace, curve, x) = (voice.pace, voice.curve.as_ref(), voice.source_time);
        // A voice of other media (the clip's media was replaced) starts over.
        if self
            .voices
            .get(&voice.clip)
            .is_some_and(|v| !v.serves(source, rate))
            && let Some(old) = self.voices.remove(&voice.clip)
        {
            self.give_back(old);
        }
        if !self.voices.contains_key(&voice.clip) {
            // A split point: the voice of the previous clip ended exactly where this one starts.
            // Compounds start anew, because nothing says that two of them hold the same.
            let exact = sample_offset(1, rate);
            let previous = self
                .voices
                .iter()
                .find(|(_, v)| {
                    v.origin.is_some()
                        && v.serves(source, rate)
                        && v.continues(pace, curve, x, exact)
                })
                .map(|(id, _)| *id);
            let taken = match previous.and_then(|id| self.voices.remove(&id)) {
                Some(v) => v,
                None => {
                    let Some(new) = self.new_voice(source, rate, None, Some(voice.clip)) else {
                        return Ok(None);
                    };
                    new
                }
            };
            self.voices.insert(voice.clip, taken);
        }
        let v = self.voices.get_mut(&voice.clip).expect("inserted above");
        if !v.continues(pace, curve, x, CONTINUE_TOLERANCE) {
            v.restart(source, pace, curve, x)?;
        } else if let (Some(Stage::Curve(stage)), Some(curve)) = (&mut v.stage, curve) {
            stage.align(curve);
        }
        Ok(Some(v))
    }

    fn read_paced(&mut self, voice: &Voice<'_>, out: &mut [f32]) -> bool {
        let block = self.block;
        let result = match self.paced_for(voice) {
            Ok(Some(v)) => {
                v.used_block = block;
                v.last_used = Instant::now();
                v.read(voice.source, voice.source_time, out).map(|()| true)
            }
            Ok(None) => Ok(false),
            Err(err) => Err(err),
        };
        result.unwrap_or_else(|err| {
            self.voices.remove(&voice.clip);
            self.log_voice(voice.source, &err);
            self.dead.insert(voice.clip, self.block);
            false
        })
    }

    fn sweep(&mut self) {
        let now = Instant::now();
        if self
            .last_sweep
            .is_some_and(|at| now - at < Duration::from_secs(1))
        {
            return;
        }
        self.last_sweep = Some(now);
        self.slots.retain(|s| now - s.last_used < IDLE_CLOSE);
        self.voices.retain(|_, v| now - v.last_used < IDLE_CLOSE);
        // A dead clip is forgotten once its voice stopped asking.
        let block = self.block;
        self.dead.retain(|_, asked| block - *asked < 8);
    }
}

/// Output frames a prefetched paced voice decodes ahead.
const BLOCK_PRIME_FRAMES: usize = 1024;

impl PcmProvider for AudioSources {
    fn begin_block(&mut self) {
        self.block += 1;
        self.sweep();
    }

    fn take_rack(&mut self) -> Option<Box<FxRack>> {
        self.rack.take()
    }

    fn put_rack(&mut self, rack: Box<FxRack>) {
        self.rack = Some(rack);
    }

    fn read(&mut self, voice: &Voice<'_>, out: &mut [f32]) -> bool {
        if let Some(asked) = self.dead.get_mut(&voice.clip) {
            *asked = self.block;
            return false;
        }
        let asset = match voice.source {
            VoiceSource::Media(asset)
                if !is_paced(voice.source, voice.pace, voice.curve.as_ref()) =>
            {
                asset
            }
            _ => return self.read_paced(voice, out),
        };
        let Some(stream) = stream_of(asset) else {
            return false;
        };
        // Back at 1x forward (a pace gesture, a scrub grain): the voice's reader returns to
        // the pool.
        if let Some(old) = self.voices.remove(&voice.clip) {
            self.give_back(old);
        }
        let slot = match self.reader_for(voice, asset, stream) {
            Ok(Some(slot)) => slot,
            Ok(None) => return false,
            Err(err) => {
                self.log_once(asset.id, &err);
                self.dead.insert(voice.clip, self.block);
                return false;
            }
        };
        let entry = &mut self.slots[slot];
        entry.clip = Some(voice.clip);
        entry.primed = false;
        entry.used_block = self.block;
        entry.last_used = Instant::now();
        match entry.reader.read(out) {
            Ok(()) => true,
            Err(err) => {
                self.slots.swap_remove(slot);
                self.log_once(asset.id, &err);
                self.dead.insert(voice.clip, self.block);
                false
            }
        }
    }
}
