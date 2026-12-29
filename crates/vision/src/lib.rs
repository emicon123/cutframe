//! On-device face detection and tracking (ADR-0013, design `face-tracking.md` §5.3). Its own
//! crate (like `speech`) so the `app-core` and `engine` test loops never compile the ONNX runtime.
//!
//! - [`FaceDetector`]: YuNet (embedded, MIT) run by `tract-onnx` on the CPU.
//! - [`RegionTracker`]: the classical NCC region tracker for any object drawn by the user
//!   (design `region-tracking.md` §5).
//! - [`track_faces`]: the pure classical tracker that links per-frame detections into
//!   [`app_core::tracking::RegionTrack`]s.
//! - [`SceneDetector`] and [`MotionEstimator`]: hard cuts and the camera's motion (design
//!   `motion-analysis.md` §5), classical too.
//! - [`cover`]: which frames make a good cover (design `auto-enhance-cover.md` §3), classical too.
//! - [`inpaint`]: a video without one of its objects (design `object-removal.md` §4), classical too.
//! - [`MatteFilter`]: fills and steadies the mattes of a cutout (design `local-cutout.md` §4.3).
//!
//! Frames arrive as plain RGB buffers: this crate does not depend on `engine`.

pub mod cover;
mod detect;
pub mod inpaint;
mod matte;
mod motion;
mod region;
mod scenes;
mod track;

pub use detect::{
    DETECTOR_ID, DETECTOR_THREADS, Face, FaceDetector, MIN_REPORTED_SCORE, MODEL, MODEL_SHA256,
    NMS_IOU, iou,
};
pub use matte::{
    Flicker, FramePair, MAX_MATTE_GAP, MatteFilter, MatteInput, StableMatte, flicker, matte_margin,
};
pub use motion::MotionEstimator;
pub use region::{
    GreyImage, Region, RegionTracker, RegionTrackerOptions, StartError, Step, finish_region_track,
};
pub use scenes::SceneDetector;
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
    /// Too many frames in a row came without a matte ([`MAX_MATTE_GAP`]).
    #[error("too many frames without a matte")]
    MatteGap,
}
