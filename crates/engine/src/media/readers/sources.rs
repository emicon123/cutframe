//! Which file a media's video frames are read from: the original or, in the preview only, a
//! derived file (`docs/design/performance.md` §4.3).

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;

use app_core::media::{ColorInfo, Rotation, VideoStreamInfo};
use app_core::{MediaId, Project, Rational, Time};

use super::Binding;
use crate::media::derived::DerivedFile;
use crate::render::segments::Segment;

/// The derived files the preview may read. The shell publishes a new value whenever a file is
/// made or deleted, or the user turns proxies on or off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreviewSources {
    /// Proxies by the fingerprint hash of their original; empty when proxies are off.
    pub proxies: HashMap<String, DerivedFile>,
    /// The rendered segments of the render cache (§4.4).
    pub segments: Option<SegmentMap>,
}

/// The rendered segments of one state of the timeline.
#[derive(Debug, Clone)]
pub struct SegmentMap {
    /// The snapshot they were computed for. They are used for this very `Arc` only: after an
    /// edit the preview shows another one and draws live.
    pub project: Arc<Project>,
    /// `LutStore::generation` and the font library's generation they were computed with.
    pub luts: u64,
    pub fonts: u64,
    /// In time order, never overlapping.
    pub ready: Vec<(Segment, DerivedFile)>,
}

impl PartialEq for SegmentMap {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.project, &other.project)
            && (self.luts, self.fonts) == (other.luts, other.fonts)
            && self.ready == other.ready
    }
}

impl Eq for SegmentMap {}

impl SegmentMap {
    /// The segment that holds project frame `frame`.
    pub fn at(&self, frame: i64) -> Option<&(Segment, DerivedFile)> {
        let index = self
            .ready
            .partition_point(|(segment, _)| segment.end_frame() <= frame);
        self.ready
            .get(index)
            .filter(|(segment, _)| segment.contains(frame))
    }
}

/// The stream of every segment: what the export writes (`mux::ColorTags::EXPORT`).
pub(crate) fn segment_stream(size: (u32, u32), rate: Option<Rational>) -> VideoStreamInfo {
    VideoStreamInfo {
        stream_index: 0,
        codec: "h264".into(),
        width: size.0,
        height: size.1,
        sample_aspect: Rational::ONE,
        rotation: Rotation::None,
        frame_rate: rate,
        pixel_format: "yuv420p".into(),
        bit_depth: 8,
        color: ColorInfo {
            primaries: Some("bt709".into()),
            transfer: Some("bt709".into()),
            matrix: Some("bt709".into()),
            range: Some("tv".into()),
        },
        hdr: None,
    }
}

/// The media id a segment is read under: its hash, which has the size of one.
pub(crate) fn segment_media(hash: &str) -> Option<MediaId> {
    hash.parse().ok().map(MediaId)
}

/// The binding of a segment's file. There is no original behind it: when it fails, the caller
/// draws the timeline live.
pub(super) fn segment_binding(file: &DerivedFile, project: &Project) -> Binding {
    let rate = project.settings.frame_rate;
    let rate = Rational::new(rate.num().into(), rate.den().into()).ok();
    let read = BindingFile::proxy(file);
    Binding {
        hash: file.hash.clone(),
        video: Some(segment_stream(read.extent, rate)),
        source: read.source(),
        original: read.clone(),
        file: read,
        webp_animation: false,
    }
}

/// The file a video reader opens for a media.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BindingFile {
    pub path: PathBuf,
    /// Container time of media time zero.
    pub origin: Time,
    pub stream: u32,
    /// The stored picture size.
    pub extent: (u32, u32),
    /// The hash of the derived file; `None` for the original.
    pub derived: Option<String>,
}

impl BindingFile {
    pub fn original(asset: &app_core::MediaAsset, video: Option<&VideoStreamInfo>) -> Self {
        Self {
            path: PathBuf::from(&asset.path.absolute),
            origin: asset.info.origin,
            stream: video.map_or(0, |v| v.stream_index),
            extent: video.map_or((0, 0), |v| (v.width, v.height)),
            derived: None,
        }
    }

    pub fn proxy(file: &DerivedFile) -> Self {
        Self {
            path: file.path.clone(),
            // The first frame has timestamp 0 in the file and media time `start`.
            origin: Time::ZERO - file.meta.start,
            stream: 0,
            extent: (file.meta.width, file.meta.height),
            derived: Some(file.hash.clone()),
        }
    }

    /// The id of its frames ([`FrameId::source`](crate::render::frames::FrameId::source)).
    pub fn source(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.path.hash(&mut hasher);
        self.stream.hash(&mut hasher);
        self.origin.hash(&mut hasher);
        self.derived.hash(&mut hasher);
        hasher.finish()
    }
}
