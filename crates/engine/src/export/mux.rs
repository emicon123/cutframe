//! The MP4 muxer of export (export.md §4.6): `libavformat`'s `mp4` muxer on the partial file,
//! `movflags=+faststart` (the trailer moves `moov` before `mdat`), BT.709 / limited-range colour
//! tags on the video stream, `hvc1` for HEVC, `creation_time` = now, packets rescaled from the
//! encoder time bases (video `1 / fps`, CFR, `pts = n`; audio `1 / sample_rate`) and written with
//! `av_interleaved_write_frame`.
//!
//! **Cover** (task 0650, export-extended.md §3.3): with a cover, a third stream follows video and
//! audio: MJPEG with `AV_DISPOSITION_ATTACHED_PIC`, one packet with the JPEG written right after
//! the header. `movenc` keeps it as the cover image and writes the iTunes `covr` atom
//! (`moov/udta/meta/ilst`) in the trailer; it is not a playable track. Because the interleaver
//! waits for every stream and the cover stream never gets a second packet, the context's
//! `max_interleave_delta` is set to [`COVER_INTERLEAVE_DELTA_US`] while a cover is present.
//!
//! Audio-only exports (task 0400) use the same muxer with one audio stream in a WAV, MP3 or
//! iPod-style MP4 (`.m4a`, `+faststart`) container ([`AudioContainer`], [`Muxer::create_audio`]).
//!
//! Preview proxies (`media::proxy`, performance.md §4.2) use it with one video stream, the source's
//! colour tags and the source's own timestamps ([`Muxer::create_video_only`],
//! [`Muxer::write_video_at`]).
//!
//! [`StreamError`] is the error of the muxer and of the audio encoder ([`super::audio`]); the run
//! loop maps it to its error kinds (`DiskFull`, `WriteFailed`, `EncoderFailed`, `Internal`).
//!
//! Threading: a [`Muxer`] lives on the export thread; FFmpeg contexts are not shared.

use std::ffi::CString;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use rsmpeg::UnsafeDerefMut;
use rsmpeg::avcodec::{AVCodecContext, AVPacket};
use rsmpeg::avformat::{AVFormatContextOutput, AVIOContextContainer, AVIOContextCustom};
use rsmpeg::avutil::{AVDictionary, AVFrame, AVMem};
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

/// Why writing the output (or encoding into it) failed. `String`s are English detail for the
/// log.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StreamError {
    /// The output volume is full (`ENOSPC`).
    #[error("the output volume is full: {0}")]
    DiskFull(String),
    /// Any other output error: the file cannot be created or written.
    #[error("writing the output failed: {0}")]
    WriteFailed(String),
    /// An encoder failed to open, take a frame or return a packet.
    #[error("the encoder failed: {0}")]
    Encoder(String),
    /// Invalid parameters or an FFmpeg failure that is not about the file (a bug).
    #[error("internal muxing error: {0}")]
    Internal(String),
}

impl StreamError {
    /// An output (I/O) error from FFmpeg call `what`.
    fn write(err: &RsmpegError, what: &str) -> Self {
        let detail = format!("{what}: {err}");
        match err.raw_error() {
            Some(code) if code == ffi::AVERROR(ffi::ENOSPC) => Self::DiskFull(detail),
            _ => Self::WriteFailed(detail),
        }
    }
}

/// BT.709 limited range, left chroma siting: the colour of every exported video stream.
/// [`apply_color_tags`] puts it on the encoder context (so encoders write it into the bitstream
/// VUI) and [`Muxer::create`] on the stream (the MP4 `colr` nclx box).
pub const COLOR_PRIMARIES: ffi::AVColorPrimaries = ffi::AVCOL_PRI_BT709;
pub const COLOR_TRC: ffi::AVColorTransferCharacteristic = ffi::AVCOL_TRC_BT709;
pub const COLOR_SPACE: ffi::AVColorSpace = ffi::AVCOL_SPC_BT709;
pub const COLOR_RANGE: ffi::AVColorRange = ffi::AVCOL_RANGE_MPEG;
pub const CHROMA_LOCATION: ffi::AVChromaLocation = ffi::AVCHROMA_LOC_LEFT;

/// The colour a video stream is tagged with: on the encoder context, its frames and the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorTags {
    pub primaries: ffi::AVColorPrimaries,
    pub transfer: ffi::AVColorTransferCharacteristic,
    pub matrix: ffi::AVColorSpace,
    pub range: ffi::AVColorRange,
    pub chroma_location: ffi::AVChromaLocation,
}

impl ColorTags {
    /// Every exported file: BT.709 limited range, left chroma siting.
    pub const EXPORT: ColorTags = ColorTags {
        primaries: COLOR_PRIMARIES,
        transfer: COLOR_TRC,
        matrix: COLOR_SPACE,
        range: COLOR_RANGE,
        chroma_location: CHROMA_LOCATION,
    };

    /// Tags a video encoder context. Call before `avcodec_open2`.
    pub fn apply_to_context(self, context: &mut AVCodecContext) {
        // SAFETY: plain field writes on a valid, exclusively borrowed codec context.
        let raw = unsafe { context.deref_mut() };
        raw.color_primaries = self.primaries;
        raw.color_trc = self.transfer;
        raw.colorspace = self.matrix;
        raw.color_range = self.range;
        raw.chroma_sample_location = self.chroma_location;
    }

    /// Tags a frame sent to the encoder (some encoders read them from the frame).
    pub fn apply_to_frame(self, frame: &mut AVFrame) {
        // SAFETY: plain field writes on a valid, exclusively borrowed frame.
        let raw = unsafe { frame.deref_mut() };
        raw.color_primaries = self.primaries;
        raw.color_trc = self.transfer;
        raw.colorspace = self.matrix;
        raw.color_range = self.range;
        raw.chroma_location = self.chroma_location;
    }
}

/// Sets the export colour tags ([`ColorTags::EXPORT`]) on a video encoder context. Call before
/// `avcodec_open2`.
pub fn apply_color_tags(context: &mut AVCodecContext) {
    ColorTags::EXPORT.apply_to_context(context);
}

/// The same tags on a frame sent to the encoder.
pub fn tag_frame(frame: &mut AVFrame) {
    ColorTags::EXPORT.apply_to_frame(frame);
}

/// How [`Muxer::create_with`] writes the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MuxOptions {
    /// `movflags=+faststart`: the trailer moves `moov` before `mdat` (always on in exports).
    pub faststart: bool,
    /// Test fault injection (export.md §11 `diskFull`): write through a custom I/O context that
    /// fails with `ENOSPC` once this many bytes were written. Needs `faststart: false` (the
    /// faststart rewrite reopens the file by name).
    pub write_limit: Option<u64>,
}

impl Default for MuxOptions {
    fn default() -> Self {
        Self {
            faststart: true,
            write_limit: None,
        }
    }
}

/// The container of an audio-only export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioContainer {
    /// `wav` (PCM).
    Wav,
    /// `mp3` (MP3, with the Xing/LAME header that carries the encoder delay).
    Mp3,
    /// `ipod`: MP4 for AAC audio (`.m4a`), with `+faststart`.
    M4a,
}

impl AudioContainer {
    fn format_name(self) -> &'static std::ffi::CStr {
        match self {
            Self::Wav => c"wav",
            Self::Mp3 => c"mp3",
            Self::M4a => c"ipod",
        }
    }
}

/// `max_interleave_delta` of a file with a cover stream, in microseconds (FFmpeg's default is
/// 10 s): at most about 1 s of A/V packets is buffered while the interleaver waits for the cover
/// stream, which never gets a second packet.
pub const COVER_INTERLEAVE_DELTA_US: i64 = 1_000_000;

/// `MKTAG('h', 'v', 'c', '1')`.
const HVC1: u32 = u32::from_le_bytes(*b"hvc1");

/// One stream: its index and the time bases packets are rescaled between.
#[derive(Debug, Clone, Copy)]
struct Track {
    index: i32,
    /// The encoder's time base (packets arrive in it).
    encoder: ffi::AVRational,
    /// The stream's time base after `avformat_write_header` (the muxer may change it).
    stream: ffi::AVRational,
    packets: u64,
}

/// An output file being written: an MP4 with one video and one audio stream, an audio-only
/// file, or a video-only MP4. Created on the partial path by the run loop after the encoders are open;
/// [`Self::finish`] writes the trailer and closes it. Dropping it without `finish` closes an
/// unfinished file (the run loop deletes it).
pub struct Muxer {
    output: AVFormatContextOutput,
    path: PathBuf,
    /// `None` in an audio-only file.
    video: Option<Track>,
    /// `None` in a video-only file.
    audio: Option<Track>,
}

impl std::fmt::Debug for Muxer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Muxer")
            .field("path", &self.path)
            .field("video", &self.video)
            .field("audio", &self.audio)
            .finish_non_exhaustive()
    }
}

impl Muxer {
    /// Creates `path` (the partial file; an existing file is replaced) as MP4 with streams for
    /// the opened encoders `video` and `audio` and writes the header. Both encoders must have
    /// been opened with `AV_CODEC_FLAG_GLOBAL_HEADER`; `video` needs `time_base = 1 / fps` and
    /// `framerate = fps`.
    pub fn create(
        path: &Path,
        video: &AVCodecContext,
        audio: &AVCodecContext,
    ) -> Result<Self, StreamError> {
        Self::create_with(path, video, audio, MuxOptions::default(), None)
    }

    /// [`Self::create`] with explicit [`MuxOptions`] and an optional cover: a JPEG that becomes
    /// an attached-picture stream after video and audio (their indices stay 0 and 1) and the
    /// MP4 `covr` atom (module docs).
    pub fn create_with(
        path: &Path,
        video: &AVCodecContext,
        audio: &AVCodecContext,
        options: MuxOptions,
        cover: Option<&[u8]>,
    ) -> Result<Self, StreamError> {
        let video = Some((video, ColorTags::EXPORT, None));
        Self::open(path, c"mp4", video, Some(audio), options, cover)
    }

    /// Creates `path` (an existing file is replaced) as an audio-only `container` with one
    /// stream for the opened encoder `audio` and writes the header. AAC in [`AudioContainer::M4a`]
    /// needs `AV_CODEC_FLAG_GLOBAL_HEADER` (set by `AudioCodec::Aac`) and gets `+faststart`.
    pub fn create_audio(
        path: &Path,
        container: AudioContainer,
        audio: &AVCodecContext,
    ) -> Result<Self, StreamError> {
        let options = MuxOptions {
            faststart: container == AudioContainer::M4a,
            write_limit: None,
        };
        Self::open(
            path,
            container.format_name(),
            None,
            Some(audio),
            options,
            None,
        )
    }

    /// Creates `path` (an existing file is replaced) as an MP4 with one stream for the opened
    /// encoder `video`, tagged with `color`, and writes the header. No `+faststart`: these are
    /// local cache files, read with an index at the end. Packets are written with
    /// [`Self::write_video_at`], whose timestamps are in `time_base` (the MP4 track keeps its
    /// denominator, so they are stored exactly).
    pub fn create_video_only(
        path: &Path,
        video: &AVCodecContext,
        color: ColorTags,
        time_base: ffi::AVRational,
    ) -> Result<Self, StreamError> {
        let options = MuxOptions {
            faststart: false,
            write_limit: None,
        };
        let video = Some((video, color, Some(time_base)));
        Self::open(path, c"mp4", video, None, options, None)
    }

    /// [`Self::create_video_only`] as a QuickTime file, which takes codecs that MP4 does not (FFV1,
    /// `media::patch`).
    pub fn create_mov(
        path: &Path,
        video: &AVCodecContext,
        color: ColorTags,
        time_base: ffi::AVRational,
    ) -> Result<Self, StreamError> {
        let options = MuxOptions {
            faststart: false,
            write_limit: None,
        };
        let video = Some((video, color, Some(time_base)));
        Self::open(path, c"mov", video, None, options, None)
    }

    fn open(
        path: &Path,
        format: &std::ffi::CStr,
        video: Option<(&AVCodecContext, ColorTags, Option<ffi::AVRational>)>,
        audio: Option<&AVCodecContext>,
        options: MuxOptions,
        cover: Option<&[u8]>,
    ) -> Result<Self, StreamError> {
        let name = path
            .to_str()
            .and_then(|p| CString::new(p).ok())
            .ok_or_else(|| {
                StreamError::WriteFailed(format!("path {} is not valid UTF-8", path.display()))
            })?;
        let io_context = match options.write_limit {
            Some(limit) => Some(limited_file_io(path, limit)?),
            None => None,
        };
        let mut output = AVFormatContextOutput::builder()
            .format_name(format)
            .filename(&name)
            .maybe_io_context(io_context)
            .build()
            .map_err(|err| StreamError::write(&err, "create the output file"))?;

        let video_track = video
            .map(|(video, color, time_base)| {
                let time_base = time_base.unwrap_or(video.time_base);
                add_stream(&mut output, video, time_base, Some(color))
            })
            .transpose()?;
        let audio_track = audio
            .map(|audio| add_stream(&mut output, audio, audio.time_base, None))
            .transpose()?;
        let cover = cover
            .map(|jpeg| add_cover_stream(&mut output, jpeg).map(|index| (index, jpeg)))
            .transpose()?;
        if format == c"mp4" || format == c"ipod" {
            // SAFETY: `metadata` of a valid, exclusively borrowed output context; `av_dict_set`
            // allocates the dictionary when it is null and the context frees it.
            let raw = unsafe { output.deref_mut() };
            // SAFETY: see above; both strings are NUL-terminated literals.
            let ret = unsafe {
                ffi::av_dict_set(
                    &mut raw.metadata,
                    c"creation_time".as_ptr(),
                    c"now".as_ptr(),
                    0,
                )
            };
            if ret < 0 {
                return Err(StreamError::Internal("set creation_time".into()));
            }
        }

        let mut header_options = options
            .faststart
            .then(|| AVDictionary::new(c"movflags", c"+faststart", 0));
        output
            .write_header(&mut header_options)
            .map_err(|err| StreamError::write(&err, "write the header"))?;
        if let Some((index, jpeg)) = cover {
            write_cover_packet(&mut output, index, jpeg)?;
        }
        let opened = |track: Track| Track {
            stream: output.streams()[track.index as usize].time_base,
            ..track
        };
        let video = video_track.map(opened);
        let audio = audio_track.map(opened);
        Ok(Self {
            output,
            path: path.to_path_buf(),
            video,
            audio,
        })
    }

    /// Video packets written so far. Encoder fallback is allowed only while this is 0
    /// (export.md §4.4).
    pub fn video_packets(&self) -> u64 {
        self.video.map_or(0, |track| track.packets)
    }

    /// Audio packets written so far.
    pub fn audio_packets(&self) -> u64 {
        self.audio.map_or(0, |track| track.packets)
    }

    /// Writes a packet from the video encoder (timestamps in its time base; CFR, so a packet
    /// without a duration lasts one frame).
    pub fn write_video(&mut self, mut packet: AVPacket) -> Result<(), StreamError> {
        let Some(track) = self.video else {
            return Err(StreamError::Internal(
                "a video packet for an audio-only file".into(),
            ));
        };
        if packet.duration <= 0 {
            packet.set_duration(1);
        }
        self.write(&mut packet, track)?;
        if let Some(video) = &mut self.video {
            video.packets += 1;
        }
        Ok(())
    }

    /// [`Self::write_video`] at `pts` lasting `duration` in the time base given to
    /// [`Self::create_video_only`], whatever timestamps the encoder put on `packet`. For streams
    /// without B-frames: `pts` must increase from packet to packet.
    pub fn write_video_at(
        &mut self,
        mut packet: AVPacket,
        pts: i64,
        duration: i64,
    ) -> Result<(), StreamError> {
        packet.set_pts(pts);
        packet.set_dts(pts);
        packet.set_duration(duration);
        self.write_video(packet)
    }

    /// Writes a packet from the audio encoder (timestamps in its time base, `1 / sample_rate`).
    pub fn write_audio(&mut self, mut packet: AVPacket) -> Result<(), StreamError> {
        let Some(track) = self.audio else {
            return Err(StreamError::Internal(
                "an audio packet for a video-only file".into(),
            ));
        };
        self.write(&mut packet, track)?;
        if let Some(audio) = &mut self.audio {
            audio.packets += 1;
        }
        Ok(())
    }

    fn write(&mut self, packet: &mut AVPacket, track: Track) -> Result<(), StreamError> {
        packet.set_stream_index(track.index);
        packet.rescale_ts(track.encoder, track.stream);
        packet.set_pos(-1);
        self.output
            .interleaved_write_frame(packet)
            .map_err(|err| StreamError::write(&err, "write a packet"))
    }

    /// Flushes the interleaving queue and writes the trailer: with `+faststart` the muxer reads
    /// the file once more and rewrites it with `moov` first. Then closes the file, so the run
    /// loop can rename it. Call after both encoders were flushed into this muxer.
    pub fn finish(mut self) -> Result<PathBuf, StreamError> {
        self.output
            .write_trailer()
            .map_err(|err| StreamError::write(&err, "write the trailer"))?;
        let pb = self.output.pb;
        if !pb.is_null() {
            // SAFETY: `pb` is the output's open I/O context (set by the builder, freed only when
            // `self.output` drops below); `avio_flush` and the `error` read are valid on it.
            let error = unsafe {
                ffi::avio_flush(pb);
                (*pb).error
            };
            if error < 0 {
                return Err(StreamError::write(
                    &RsmpegError::AVError(error),
                    "flush the output file",
                ));
            }
        }
        let path = std::mem::take(&mut self.path);
        // Closes the file.
        drop(self);
        Ok(path)
    }
}

/// A write-only I/O context on a new file at `path` that fails every write with `ENOSPC` once
/// `limit` bytes were written (the `diskFull` test of export.md §11).
fn limited_file_io(path: &Path, limit: u64) -> Result<AVIOContextContainer, StreamError> {
    /// FFmpeg's `SEEK_*` and `AVSEEK_SIZE` values for the seek callback.
    const SEEK_SET: i32 = 0;
    const SEEK_CUR: i32 = 1;
    const SEEK_END: i32 = 2;
    const AVSEEK_SIZE: i32 = 0x10000;

    let file = std::fs::File::create(path)
        .map_err(|err| StreamError::WriteFailed(format!("create {}: {err}", path.display())))?;
    // (file, bytes written so far); shared by the write and seek callbacks.
    let shared = Arc::new(Mutex::new((file, 0u64)));
    let writer = Arc::clone(&shared);
    let write: rsmpeg::avformat::WritePacketCallback = Box::new(move |_, data: &[u8]| {
        let mut guard = writer.lock().unwrap_or_else(PoisonError::into_inner);
        let (file, written) = &mut *guard;
        if *written + data.len() as u64 > limit {
            return ffi::AVERROR(ffi::ENOSPC);
        }
        match file.write_all(data) {
            Ok(()) => {
                *written += data.len() as u64;
                i32::try_from(data.len()).unwrap_or(i32::MAX)
            }
            Err(_) => ffi::AVERROR(ffi::EIO),
        }
    });
    let seek: rsmpeg::avformat::SeekCallback = Box::new(move |_, offset: i64, whence: i32| {
        let mut guard = shared.lock().unwrap_or_else(PoisonError::into_inner);
        let file = &mut guard.0;
        if whence & AVSEEK_SIZE != 0 {
            return file
                .metadata()
                .map_or(i64::from(ffi::AVERROR(ffi::EIO)), |m| m.len() as i64);
        }
        let target = match whence & !ffi::AVSEEK_FORCE as i32 {
            SEEK_SET => SeekFrom::Start(offset.max(0) as u64),
            SEEK_CUR => SeekFrom::Current(offset),
            SEEK_END => SeekFrom::End(offset),
            _ => return i64::from(ffi::AVERROR(ffi::EINVAL)),
        };
        file.seek(target)
            .map_or(i64::from(ffi::AVERROR(ffi::EIO)), |pos| pos as i64)
    });
    let io = AVIOContextCustom::alloc_context(
        AVMem::new(4096),
        true,
        Vec::new(),
        None,
        Some(write),
        Some(seek),
    );
    Ok(AVIOContextContainer::Custom(io))
}

/// Width and height of a JPEG, from its first SOF marker.
pub fn jpeg_size(jpeg: &[u8]) -> Option<(u32, u32)> {
    if jpeg.get(..2) != Some(&[0xFF, 0xD8]) {
        return None;
    }
    let mut pos = 2;
    while pos + 4 <= jpeg.len() {
        if jpeg[pos] != 0xFF {
            return None;
        }
        let marker = jpeg[pos + 1];
        if marker == 0xFF {
            pos += 1;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([jpeg[pos + 2], jpeg[pos + 3]]));
        // SOF0..SOF15 except DHT (C4), JPG (C8) and DAC (CC).
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let sof = jpeg.get(pos + 4..pos + 9)?;
            let height = u32::from(u16::from_be_bytes([sof[1], sof[2]]));
            let width = u32::from(u16::from_be_bytes([sof[3], sof[4]]));
            return (width > 0 && height > 0).then_some((width, height));
        }
        pos += 2 + len;
    }
    None
}

/// Adds the attached-picture MJPEG stream of `jpeg` and lowers `max_interleave_delta` (module
/// docs). Returns the stream index.
fn add_cover_stream(output: &mut AVFormatContextOutput, jpeg: &[u8]) -> Result<i32, StreamError> {
    let (width, height) = jpeg_size(jpeg).ok_or_else(|| {
        StreamError::Internal("the cover is not a JPEG with a frame header".into())
    })?;
    let mut stream = output.new_stream();
    // SAFETY: plain field writes on the valid stream just created and its codec parameters
    // (allocated by `avformat_new_stream`, owned by the stream).
    unsafe {
        let raw = UnsafeDerefMut::deref_mut(&mut *stream);
        let par = &mut *raw.codecpar;
        par.codec_type = ffi::AVMEDIA_TYPE_VIDEO;
        par.codec_id = ffi::AV_CODEC_ID_MJPEG;
        par.width = width as i32;
        par.height = height as i32;
        raw.disposition = ffi::AV_DISPOSITION_ATTACHED_PIC as i32;
        raw.time_base = ffi::AVRational {
            num: 1,
            den: 90_000,
        };
    }
    let index = stream.index;
    drop(stream);
    // SAFETY: plain field write on a valid, exclusively borrowed output context.
    unsafe { output.deref_mut().max_interleave_delta = COVER_INTERLEAVE_DELTA_US };
    Ok(index)
}

/// Writes the cover's one packet (key frame, `pts = dts = 0`).
fn write_cover_packet(
    output: &mut AVFormatContextOutput,
    index: i32,
    jpeg: &[u8],
) -> Result<(), StreamError> {
    let size = i32::try_from(jpeg.len())
        .map_err(|_| StreamError::Internal("the cover is too large".into()))?;
    let mut packet = AVPacket::new();
    // SAFETY: `av_new_packet` allocates `size` bytes (plus padding) at `data` of the valid,
    // exclusively owned packet; the copy writes exactly `size` bytes into it.
    unsafe {
        let raw = packet.as_mut_ptr();
        if ffi::av_new_packet(raw, size) < 0 {
            return Err(StreamError::Internal("allocate the cover packet".into()));
        }
        std::ptr::copy_nonoverlapping(jpeg.as_ptr(), (*raw).data, jpeg.len());
    }
    packet.set_stream_index(index);
    packet.set_flags(packet.flags | ffi::AV_PKT_FLAG_KEY as i32);
    packet.set_pts(0);
    packet.set_dts(0);
    packet.set_pos(-1);
    output
        .interleaved_write_frame(&mut packet)
        .map_err(|err| StreamError::write(&err, "write the cover"))
}

/// Adds a stream with the parameters of the opened encoder `context`, whose packets arrive in
/// `time_base`: a video stream with the tags `color`, or an audio stream.
fn add_stream(
    output: &mut AVFormatContextOutput,
    context: &AVCodecContext,
    time_base: ffi::AVRational,
    color: Option<ColorTags>,
) -> Result<Track, StreamError> {
    if time_base.num <= 0 || time_base.den <= 0 {
        return Err(StreamError::Internal(format!(
            "packet time base {}/{} is not set",
            time_base.num, time_base.den
        )));
    }
    let mut parameters = context.extract_codecpar();
    if let Some(color) = color {
        // SAFETY: plain field writes on valid, owned codec parameters.
        let raw = unsafe { parameters.deref_mut() };
        raw.color_primaries = color.primaries;
        raw.color_trc = color.transfer;
        raw.color_space = color.matrix;
        raw.color_range = color.range;
        raw.chroma_location = color.chroma_location;
        // QuickTime, iOS and some TVs refuse `hev1` (parameter sets in-band).
        raw.codec_tag = if raw.codec_id == ffi::AV_CODEC_ID_HEVC {
            HVC1
        } else {
            0
        };
    }
    let mut stream = output.new_stream();
    stream.set_codecpar(parameters);
    stream.set_time_base(time_base);
    if color.is_some() {
        let rate = context.framerate;
        stream.set_avg_frame_rate(rate);
        // SAFETY: plain field write on the valid stream just created.
        unsafe { UnsafeDerefMut::deref_mut(&mut *stream).r_frame_rate = rate };
    }
    Ok(Track {
        index: stream.index,
        encoder: time_base,
        stream: time_base,
        packets: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enospc_is_disk_full_and_other_errors_are_write_failures() {
        let full = RsmpegError::AVError(ffi::AVERROR(ffi::ENOSPC));
        assert!(matches!(
            StreamError::write(&full, "x"),
            StreamError::DiskFull(_)
        ));
        let denied = RsmpegError::AVError(ffi::AVERROR(ffi::EACCES));
        assert!(matches!(
            StreamError::write(&denied, "x"),
            StreamError::WriteFailed(_)
        ));
    }

    #[test]
    fn jpeg_size_reads_the_frame_header() {
        // SOI, APP0 (length 4: 2 payload bytes), SOF0 (length 17), 8 bit, 200 high, 320 wide.
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0xC8, 0x01, 0x40, 0x03]);
        jpeg.extend_from_slice(&[0; 9]);
        assert_eq!(jpeg_size(&jpeg), Some((320, 200)));
        assert_eq!(jpeg_size(&jpeg[..12]), None, "truncated before the size");
        assert_eq!(jpeg_size(b"PNG.........."), None);
        assert_eq!(jpeg_size(&[]), None);
    }

    #[test]
    fn hvc1_is_the_quicktime_fourcc() {
        // MKTAG(a, b, c, d) = a | b << 8 | c << 16 | d << 24.
        let mktag = |t: &[u8; 4]| {
            u32::from(t[0]) | u32::from(t[1]) << 8 | u32::from(t[2]) << 16 | u32::from(t[3]) << 24
        };
        assert_eq!(HVC1, mktag(b"hvc1"));
    }
}
