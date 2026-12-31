//! On-device picture analysis (ADR-0013, design `face-tracking.md` §5.3). Its own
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
//! - [`semantic`]: pictures and descriptions as vectors, to search media by what it shows
//!   (ADR-0017, design `content-search.md`); its models are downloaded.
//! - [`inpaint`]: a video without one of its objects (design `object-removal.md` §4), classical too.
//! - [`PeopleMattes`] and [`ObjectMattes`]: the mattes of a cutout (ADR-0018, design
//!   `local-cutout.md`), made by models the caller has on disk. [`MatteFilter`] fills and steadies
//!   them.
//!
//! Frames arrive as plain RGB buffers: this crate does not depend on `engine`.

pub mod cover;
mod detect;
pub mod inpaint;
mod matte;
mod mesh;
mod motion;
mod region;
mod scenes;
pub mod semantic;
mod track;

pub use detect::{
    DETECTOR_ID, DETECTOR_THREADS, Face, FaceDetector, MIN_REPORTED_SCORE, MODEL, MODEL_SHA256,
    NMS_IOU, iou,
};
pub use matte::{
    Candidate, Flicker, FramePair, MASK_SIDE, MAX_MATTE_GAP, MatteFilter, MatteInput, ModNet,
    OBJECT_CROP_SIDE, OBJECT_KEYFRAME_STEP, OBJECT_MARGIN, OBJECT_THREADS, ObjectFrame,
    ObjectMattes, ObjectModel, PEOPLE_STEP, PeopleFrame, PeopleMattes, PeopleModel, PeopleResult,
    PromptPoint, RgbPicture, SlimSam, StableMatte, flicker, matte_margin, object_matte_size,
    people_matte_size, people_workers, region_at,
};
pub use mesh::{
    FACE_SCAN_MARGIN, FACE_SCAN_SIDE, FaceMesh, FaceScanner, MESH_MODEL, MESH_MODEL_SHA256,
    ScannedFrame,
};
pub use motion::MotionEstimator;
pub use region::{
    GreyImage, Region, RegionTracker, RegionTrackerOptions, StartError, Step, finish_region_track,
};
pub use scenes::{Glance, SceneDetector};
pub use track::{
    MAX_TRACKS, MIN_DETECTION_RATIO, TrackerOptions, cap_tracks, track_faces, track_faces_counted,
};

/// Why the analysis of a picture failed.
#[derive(Debug, thiserror::Error)]
pub enum VisionError {
    /// The model could not be loaded, optimised or run (a bug or an unsupported CPU).
    #[error("model: {0}")]
    Model(String),
    /// The picture buffer does not match its size.
    #[error("invalid picture")]
    InvalidImage,
    /// Too many frames in a row came without a matte ([`MAX_MATTE_GAP`]).
    #[error("too many frames without a matte")]
    MatteGap,
    /// The caller stopped the work.
    #[error("cancelled")]
    Cancelled,
}
