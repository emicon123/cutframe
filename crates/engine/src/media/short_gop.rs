//! Writes a video as short groups of pictures: one H.264 file for the preview proxies (`media::proxy`) and
//! for enlarged videos (`media::upscaled`).

use std::collections::VecDeque;
use std::path::Path;
use std::time::{Duration, Instant};

use rsmpeg::avcodec::AVPacket;
use rsmpeg::avutil::AVFrame;
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

use crate::export::encoders::{EncoderCandidate, EncoderSettings, OpenEncoder, open_encoder};
use crate::export::mux::{Muxer, StreamError};
use crate::export::nv12::{YuvLayout, alloc_video_frame};

/// How long an encoder may keep saying "try again" without a packet.
const ENCODER_STALL: Duration = Duration::from_secs(10);

/// An MP4 with one video stream, without B-frames, whose frames keep given timestamps.
pub(super) struct ShortGopWriter {
    encoder: OpenEncoder,
    muxer: Muxer,
    layout: YuvLayout,
    settings: EncoderSettings,
    /// Timestamp and duration (ticks, from the first frame) of the frames whose packets have not come out
    /// yet. Without B-frames packet `n` is frame `n`.
    pending: VecDeque<(i64, i64)>,
    frames: i64,
    packets: i64,
}

impl ShortGopWriter {
    /// Opens the encoder and creates `path`. Timestamps are in `time_base`. `StreamError::Encoder`: another
    /// candidate may work.
    pub fn create(
        path: &Path,
        candidate: EncoderCandidate,
        settings: EncoderSettings,
        time_base: ffi::AVRational,
    ) -> Result<Self, StreamError> {
        let encoder =
            open_encoder(candidate, &settings).map_err(|e| StreamError::Encoder(e.to_string()))?;
        let layout = YuvLayout::from_pixel_format(encoder.pixel_format)
            .ok_or_else(|| StreamError::Encoder("unexpected input format".into()))?;
        let muxer = Muxer::create_video_only(path, &encoder.context, settings.color, time_base)?;
        Ok(Self {
            encoder,
            muxer,
            layout,
            settings,
            pending: VecDeque::new(),
            frames: 0,
            packets: 0,
        })
    }

    pub fn layout(&self) -> YuvLayout {
        self.layout
    }

    /// A frame to fill and [`Self::write`]. Make it writable before each use: the encoder may still hold it.
    pub fn picture(&self) -> Result<AVFrame, StreamError> {
        let size = (self.settings.width, self.settings.height);
        let mut picture = alloc_video_frame(size, self.layout)
            .map_err(|e| StreamError::Encoder(e.to_string()))?;
        self.settings.color.apply_to_frame(&mut picture);
        Ok(picture)
    }

    /// Adds `picture`, shown from `pts` for `duration` ticks.
    pub fn write(
        &mut self,
        picture: &mut AVFrame,
        pts: i64,
        duration: i64,
    ) -> Result<(), StreamError> {
        picture.set_pts(self.frames);
        self.frames += 1;
        self.pending.push_back((pts, duration));
        self.encode(Some(picture))
    }

    /// Completes the file: how many frames it has.
    pub fn finish(mut self) -> Result<u32, StreamError> {
        self.encode(None)?;
        if !self.pending.is_empty() {
            return Err(StreamError::Encoder(format!(
                "{} frames came back without a packet",
                self.pending.len()
            )));
        }
        self.muxer.finish()?;
        Ok(u32::try_from(self.frames).unwrap_or(u32::MAX))
    }

    /// Sends `picture` (`None`: the flush, which waits for every packet) and muxes the packets
    /// that are ready.
    fn encode(&mut self, picture: Option<&AVFrame>) -> Result<(), StreamError> {
        let failed = |what: &str, err: RsmpegError| StreamError::Encoder(format!("{what}: {err}"));
        let mut deadline = Instant::now() + ENCODER_STALL;
        loop {
            match self.encoder.context.send_frame(picture) {
                Ok(()) => break,
                Err(RsmpegError::SendFrameAgainError) if Instant::now() < deadline => {
                    if !self.drain()?.0 {
                        std::thread::sleep(Duration::from_micros(500));
                    }
                }
                Err(err) => return Err(failed("send_frame", err)),
            }
        }
        loop {
            let (any, flushed) = self.drain()?;
            if flushed || picture.is_some() {
                return Ok(());
            }
            if any {
                deadline = Instant::now() + ENCODER_STALL;
            } else if Instant::now() > deadline {
                return Err(StreamError::Encoder("the encoder did not finish".into()));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Muxes the packets that are ready: whether there was one, and whether the encoder is
    /// flushed.
    fn drain(&mut self) -> Result<(bool, bool), StreamError> {
        let mut any = false;
        loop {
            match self.encoder.context.receive_packet() {
                Ok(packet) => self.write_packet(packet)?,
                Err(RsmpegError::EncoderDrainError) => return Ok((any, false)),
                Err(RsmpegError::EncoderFlushedError) => return Ok((any, true)),
                Err(err) => return Err(StreamError::Encoder(format!("receive_packet: {err}"))),
            }
            any = true;
        }
    }

    fn write_packet(&mut self, packet: AVPacket) -> Result<(), StreamError> {
        let in_order = packet.pts == self.packets;
        let Some((pts, duration)) = self.pending.pop_front().filter(|_| in_order) else {
            return Err(StreamError::Encoder(format!(
                "packet {} came back for frame {}",
                self.packets, packet.pts
            )));
        };
        self.packets += 1;
        self.muxer.write_video_at(packet, pts, duration)
    }
}
