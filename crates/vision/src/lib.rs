//! On-device face detection and tracking (ADR-0013, design `face-tracking.md` §5.3). Its own
//! crate (like `speech`) so the `app-core` and `engine` test loops never compile the ONNX runtime.
//!
//! - [`FaceDetector`]: YuNet (embedded, MIT) run by `tract-onnx` on the CPU.
//! - [`RegionTracker`]: the classical NCC region tracker for any object drawn by the user
//!   (design `region-tracking.md` §5).
//! - [`track_faces`]: the pure classical tracker that links per-frame detections into
//!   [`app_core::tracking::RegionTrack`]s.
//!
//! Frames arrive as plain RGB buffers: this crate does not depend on `engine`.

mod detect;
mod region;
mod track;

pub use detect::{
    DETECTOR_ID, DETECTOR_THREADS, Face, FaceDetector, MIN_REPORTED_SCORE, MODEL, MODEL_SHA256,
    NMS_IOU, iou,
};
pub use region::{
    GreyImage, Region, RegionTracker, RegionTrackerOptions, StartError, Step, finish_region_track,
};
pub use track::{
    MAX_TRACKS, MIN_DETECTION_RATIO, TrackerOptions, cap_tracks, track_faces, track_faces_counted,
};

/// Why detection failed.
#[derive(Debug, thiserror::Error)]
pub enum VisionError {
    /// The model could not be loaded, optimised or run (a bug or an unsupported CPU).
    #[error("face model: {0}")]
    Model(String),
    /// The picture buffer does not match its size.
    #[error("invalid picture")]
    InvalidImage,
}
