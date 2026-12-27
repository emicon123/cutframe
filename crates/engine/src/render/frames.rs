//! How the compositor gets decoded frames (render-graph.md §4.1): the fetch policy, the lookup
//! result and the placeholder kinds. The readers implement [`FrameProvider`]; `build_plan` and the
//! compositor only use these types.

use std::sync::Arc;

use app_core::media::MediaId;
use app_core::{Clip, ClipSource, Speed, Time};

#[cfg(windows)]
use crate::media::GpuFrame;
use crate::media::{CpuFrame, DecodedVideoFrame, FrameData};

/// What a layer shows instead of its media (render-graph.md §4.3, §10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlaceholderKind {
    /// The media file is missing or unreadable.
    Offline,
    /// The file opened but its decoder failed.
    DecodeError,
}

/// What happens when the exact frame is not decoded yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchPolicy {
    /// Preview: never wait; the exact frame if ready, else the nearest decoded frame of that
    /// reader (`Stale`), else `Missing`.
    BestAvailable,
    /// Export, golden tests, `--smoke-test`: block until the exact frame is decoded or the source
    /// fails. Deterministic.
    Exact,
}

/// How a video layer's source moves from one project frame to the next
/// (`clip-speed-audio.md` §5.1). It steers the reader that serves the layer: the effective rate
/// (transport rate x `speed`) decides between every frame and keyframes only, `Reverse` is
/// served by a reader in GOP-reverse mode, and `Still` decodes the exact frame and nothing ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pace {
    /// Forward at `speed` times the transport rate.
    Forward { speed: Speed },
    /// Backwards at `speed` times the transport rate (a reversed clip).
    Reverse { speed: Speed },
    /// The same source time on every frame (a freeze frame).
    Still,
}

impl Pace {
    /// Forward at normal speed.
    pub const NORMAL: Pace = Pace::Forward {
        speed: Speed::NORMAL,
    };

    /// This pace inside a compound clip that itself moves at `outer`: the speeds multiply (kept
    /// in the range of [`Speed`]) and two reversals cancel. A still stays still, and so does
    /// everything inside a still.
    pub fn within(self, outer: Pace) -> Pace {
        let parts = |pace| match pace {
            Pace::Forward { speed } => Some((speed, false)),
            Pace::Reverse { speed } => Some((speed, true)),
            Pace::Still => None,
        };
        let (Some((a, back_a)), Some((b, back_b))) = (parts(self), parts(outer)) else {
            return Pace::Still;
        };
        let percent = (u32::from(a.percent()) * u32::from(b.percent()) + 50) / 100;
        let percent = percent.clamp(u32::from(Speed::MIN), u32::from(Speed::MAX));
        let speed = u16::try_from(percent).ok().and_then(Speed::new);
        let speed = speed.unwrap_or(a);
        if back_a == back_b {
            Pace::Forward { speed }
        } else {
            Pace::Reverse { speed }
        }
    }

    /// How fast the source moves; normal speed for a still, whose frames do not depend on it.
    pub fn speed(self) -> Speed {
        match self {
            Pace::Forward { speed } | Pace::Reverse { speed } => speed,
            Pace::Still => Speed::NORMAL,
        }
    }

    /// The pace of `clip`'s video at timeline time `t`: `Still` for a freeze frame, else the
    /// direction of its source and its speed at that moment (a speed curve changes it).
    pub fn of(clip: &Clip, t: Time) -> Pace {
        let speed = clip.speed_at(t);
        match clip.source {
            ClipSource::Freeze { .. } => Pace::Still,
            ClipSource::Media { .. } | ClipSource::Compound { .. } if clip.reversed() => {
                Pace::Reverse { speed }
            }
            ClipSource::Media { .. } | ClipSource::Compound { .. } => Pace::Forward { speed },
            ClipSource::Color { .. }
            | ClipSource::Text { .. }
            | ClipSource::Shape { .. }
            | ClipSource::Adjustment {} => Pace::NORMAL,
        }
    }
}

/// Identity of one source frame: equal ids mean equal pixels. The compositor keys its source
/// texture cache with it (render-graph.md §6) and compares it to skip redundant composites (§7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameId {
    pub media: MediaId,
    /// Which file, stream and (for images) decode size of the media the frame came from. It
    /// changes when the media is relinked or an image is decoded again at another size.
    pub source: u64,
    /// The frame's media time; `None` for images.
    pub pts: Option<Time>,
}

/// A decoded frame handed to the compositor. Cheap to clone (reference counted).
///
/// **Release contract.** The reader keeps its own reference only while the frame is in its
/// queue. A `FrameRef` keeps the pixels alive, and for [`FrameData::Gpu`] it keeps the decoder
/// surface out of FFmpeg's pool. The compositor therefore:
/// 1. converts a GPU frame right away (render-graph.md §6: the source cache stores the converted
///    texture, never the decoder surface);
/// 2. records `GpuFrame::record_release` into the same command encoder after the frame's last
///    use;
/// 3. keeps a clone of the `FrameRef` until that submission has completed
///    (`Queue::on_submitted_work_done`, or a later `Device::poll` that has seen it), then drops
///    it. Only then may FFmpeg reuse the surface.
///
/// CPU frames have no such rule: they can be dropped as soon as they are uploaded.
#[derive(Debug, Clone)]
pub struct FrameRef {
    id: FrameId,
    frame: Arc<DecodedVideoFrame>,
}

impl FrameRef {
    pub(crate) fn new(id: FrameId, frame: Arc<DecodedVideoFrame>) -> Self {
        Self { id, frame }
    }

    pub fn id(&self) -> FrameId {
        self.id
    }

    /// The frame's media time; `None` for images.
    pub fn pts(&self) -> Option<Time> {
        self.id.pts
    }

    pub fn data(&self) -> &FrameData {
        &self.frame.data
    }

    /// The picture size inside the planes (CPU) or the surface (GPU, whose `coded` size can be
    /// larger). Stored orientation: the convert pass applies `ConvertParams::rotation` and
    /// `display_size`.
    pub fn visible(&self) -> (u32, u32) {
        self.frame.data.visible()
    }

    /// The planes of a CPU frame.
    pub fn cpu(&self) -> Option<&CpuFrame> {
        match &self.frame.data {
            FrameData::Cpu(frame) => Some(frame),
            #[cfg(windows)]
            FrameData::Gpu(_) => None,
        }
    }

    /// The surface of a zero-copy hardware frame.
    #[cfg(windows)]
    pub fn gpu(&self) -> Option<&GpuFrame> {
        match &self.frame.data {
            FrameData::Gpu(frame) => Some(frame),
            FrameData::Cpu(_) => None,
        }
    }
}

/// The answer of a [`FrameProvider`].
#[derive(Debug, Clone)]
pub enum FrameLookup {
    /// The frame for the requested time: the last frame with `pts <= sample_time` (or the first
    /// frame of a stream that starts later; the last frame after the end of the stream).
    Exact(FrameRef),
    /// Not decoded yet (only with [`FetchPolicy::BestAvailable`]): the nearest frame the reader
    /// has, e.g. the keyframe while a seek decodes forward (progressive scrub).
    Stale(FrameRef),
    /// Nothing decoded yet (only with [`FetchPolicy::BestAvailable`]).
    Missing,
    /// The media is offline or its decoder failed: draw the placeholder.
    Failed(PlaceholderKind),
}

impl FrameLookup {
    /// The frame of an `Exact` or `Stale` answer.
    pub fn frame(&self) -> Option<&FrameRef> {
        match self {
            Self::Exact(frame) | Self::Stale(frame) => Some(frame),
            Self::Missing | Self::Failed(_) => None,
        }
    }
}

/// The answer to a lookup of a frame and the ones next to it ([`FrameProvider::video_span`]).
#[derive(Debug, Clone)]
pub struct FrameSpan {
    /// The frame for the requested time.
    pub frame: FrameLookup,
    /// The source frames right before and after it, in time order: fewer than asked for at the
    /// ends of the stream and while `complete` is false.
    pub before: Vec<FrameRef>,
    pub after: Vec<FrameRef>,
    /// `false`: some are not decoded yet (only with [`FetchPolicy::BestAvailable`]).
    pub complete: bool,
}

impl From<FrameLookup> for FrameSpan {
    /// Only the frame.
    fn from(frame: FrameLookup) -> Self {
        Self {
            frame,
            before: Vec::new(),
            after: Vec::new(),
            complete: true,
        }
    }
}

/// Where the compositor gets decoded frames (render-graph.md §4.1). Implemented by
/// `engine::media::readers::ReaderPool`; tests can implement it with fixed frames.
pub trait FrameProvider {
    /// Called once before the lookups of one composited frame, so the provider knows which
    /// readers that frame already uses (two layers of one media at different times get two
    /// readers). The default does nothing.
    fn begin_frame(&mut self) {}

    /// The frame for a video layer: the last decoded frame with `pts <= sample_time` (sample and
    /// hold, media-import.md §5). `pace` says how the layer's source moves (it steers decoding,
    /// never which frame is the answer); `policy` decides what happens when the frame is not
    /// decoded yet.
    fn video(
        &mut self,
        media: MediaId,
        sample_time: Time,
        pace: Pace,
        policy: FetchPolicy,
    ) -> FrameLookup;

    /// [`Self::video`] with up to `(before, after)` source frames next to the frame, for layers
    /// that mix or compare frames ([`app_core::FrameWork::neighbours`]). A provider that wraps
    /// another one must pass this on. The default has no neighbours, so the frame shows as it is.
    fn video_span(
        &mut self,
        media: MediaId,
        sample_time: Time,
        neighbours: (u8, u8),
        pace: Pace,
        policy: FetchPolicy,
    ) -> FrameSpan {
        let _ = neighbours;
        self.video(media, sample_time, pace, policy).into()
    }

    /// The decoded picture of an image layer (decoded once, CPU, packed RGBA with straight
    /// alpha, in stored orientation).
    fn image(&mut self, media: MediaId, policy: FetchPolicy) -> FrameLookup;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paces_inside_a_compound_multiply_and_two_reversals_cancel() {
        let forward = |p| Pace::Forward {
            speed: Speed::new(p).unwrap(),
        };
        let reverse = |p| Pace::Reverse {
            speed: Speed::new(p).unwrap(),
        };
        assert_eq!(forward(150).within(Pace::NORMAL), forward(150));
        assert_eq!(forward(150).within(forward(200)), forward(300));
        assert_eq!(forward(50).within(reverse(200)), reverse(100));
        assert_eq!(reverse(50).within(reverse(50)), forward(25));
        assert_eq!(
            forward(Speed::MAX).within(forward(300)),
            forward(Speed::MAX)
        );
        assert_eq!(Pace::Still.within(reverse(200)), Pace::Still);
        assert_eq!(forward(100).within(Pace::Still), Pace::Still);
    }
}
