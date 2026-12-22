//! Which file a media's video frames are read from: the original or, in the preview only, a
//! derived file (`docs/design/performance.md` §4.3).

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use app_core::Time;
use app_core::media::VideoStreamInfo;

use crate::media::derived::DerivedFile;

/// The derived files the preview may read. The shell publishes a new value whenever a file is
/// made or deleted, or the user turns proxies on or off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreviewSources {
    /// Proxies by the fingerprint hash of their original; empty when proxies are off.
    pub proxies: HashMap<String, DerivedFile>,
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
