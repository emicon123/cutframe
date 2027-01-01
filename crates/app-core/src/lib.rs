//! Project model, edit commands and undo/redo history.
//!
//! This crate is pure: no GPU, media, UI or file-system dependencies. Everything here is testable
//! with plain `cargo test`.

pub mod adjust;
pub mod animation;
pub mod audio_fx;
pub mod auto_edit;
pub mod beats;
pub mod captions;
pub mod command;
pub mod cutout;
pub mod document;
pub mod effects;
pub mod faces;
pub mod fillers;
pub mod footage_rate;
pub mod frame_fx;
pub mod highlights;
pub mod lut;
pub mod media;
pub mod metadata;
pub mod model;
pub mod moments;
pub mod motion;
pub mod placement;
pub mod props;
pub mod removal;
pub mod serialization;
pub mod shape;
pub mod silence;
pub mod speed_curve;
pub mod subtitles;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod text;
pub mod time;
pub mod timeline;
pub mod tracking;
pub mod transcript;
pub mod transition;
pub mod upscale;
pub mod validate;

pub use animation::{Interpolate, VisualValues};
pub use audio_fx::{
    AudioFx, Compressor, DuckSettings, Ducking, Equalizer, FadeCurve, TrackAudio, VoiceEffect,
    VoiceEffectKind,
};
pub use auto_edit::{
    AutoEditPace, AutoEditPlan, AutoEditSegment, AutoEditSettings, Material, MomentRef,
    UnusedMedia, UnusedReason,
};
pub use beats::BeatChoice;
pub use captions::CaptionWord;
pub use cutout::{CutoutMark, CutoutSubject};
pub use document::{Document, EditPhase, HistoryPosition};
pub use fillers::{FillerLanguage, FillerMatch, FillerTier};
pub use frame_fx::{
    FrameFx, FrameInterpolation, FrameMix, FrameSampling, FrameWork, frame_sampling,
};
pub use highlights::{Highlight, HighlightList, HighlightReason, HighlightSettings};
pub use media::{MediaAsset, MediaId, MediaKind, cover_hash};
pub use metadata::{Chapter, MetadataError, MetadataIssue, MetadataPatch, ProjectMetadata};
pub use model::{
    CanvasBackground, Clip, ClipFields, ClipId, ClipSource, GroupId, LinkId, LutId, LutItem,
    MAX_COMPOUND_DEPTH, Marker, MarkerId, Project, ProjectId, ProjectSettings, Rgba8, Timeline,
    TimelineRef, Track, TrackId, TrackKind,
};
pub use moments::{Footage, Sample};
pub use props::{
    Animated, AudioProps, BlendMode, ChannelMode, CropInsets, Easing, FitMode, Flip, Keyframe,
    Vec2, VisualProps,
};
pub use removal::{ObjectRemoval, ObjectRemovalId, TilePath, TileStep};
pub use shape::{DEFAULT_SHAPE_DURATION, ShapeKind, ShapeStroke, ShapeStyle};
pub use silence::{SilenceSettings, SpeechTrack};
pub use speed_curve::{CurvePoint, SpeedCurve, SpeedCurveChoice, SpeedCurvePreset, SpeedPoint};
pub use text::{
    FontRef, TextAlign, TextBackground, TextCase, TextFill, TextGlow, TextGradient, TextHighlight,
    TextShadow, TextStroke, TextStyle,
};
pub use time::{
    FLICKS_PER_SECOND, FrameRate, MAX_IPC_FLICKS, MAX_SOUNDING_SPEED, Rational, Speed, Time,
    TimeRange,
};
pub use transcript::WordRef;
pub use transition::Transition;
pub use upscale::{Upscale, UpscaleId};
pub use validate::ValidationError;

/// Extension of project files, without the leading dot (ADR-0002 amendment §1).
///
/// A working choice tied to the codename: this is the only place it is written. The UI gets it from
/// the generated bindings, so renaming it here renames it everywhere.
pub const PROJECT_FILE_EXTENSION: &str = "cutframe";
