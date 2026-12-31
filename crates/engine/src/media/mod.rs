//! Media through FFmpeg (rsmpeg, FFmpeg 8.1, LGPL shared build, dynamically linked).
//!
//! - [`ffmpeg`]: versions, licence and configure flags of the linked FFmpeg, and the LGPL-only check
//!   the app runs at startup (CLAUDE.md rule 7, review F26).
//! - [`probe`]: opens a media file, decodes its first frames and describes it as model data.
//! - [`fingerprint`]: the content identity of a media file (cache key, relink match).
//! - [`previews`]: poster, filmstrip and waveform generators for the media panel, on top of
//!   [`picture`] (RGB pictures, JPEG), [`still`] (HEIF tile grids) and [`waveform`].
//! - [`analysis`]: small upright frames on a media-time grid for face detection.
//! - [`cache`]: the content-keyed preview cache on disk.
//! - [`derived`]: the store of derived files (preview proxies, segments, mattes) with its size limit.
//! - [`mattes`]: the opacity pictures of cutouts: which ones a clip needs, their files and the store
//!   the render graph reads them from.
//! - [`patch`]: full frames for taking an object out of a video, and the file with the new pixels.
//! - [`proxy`]: which media get a preview proxy, and making one.
//! - [`upscaled`]: which videos can be made larger, and the file with the larger picture.
//! - `d3d12` (Windows): D3D12VA hardware decode on the render device and zero-copy frames.
//! - `videotoolbox` (macOS): VideoToolbox hardware decode with frames copied back to the CPU.
//! - [`readers`]: the video reader threads and the frame provider of the render graph.
//!
//! FFmpeg 4+ registers its codecs and formats on its own, so there is no global init step.
//! Opening or probing files is I/O: call it from a worker job, never from an IPC handler (ADR-0004).

pub mod analysis;
pub mod cache;
#[cfg(windows)]
mod d3d12;
pub mod decode;
pub mod derived;
mod error;
pub mod ffmpeg;
pub mod fingerprint;
pub(crate) mod frame;
mod heif;
pub(crate) mod input;
pub mod mattes;
pub mod patch;
pub mod picture;
pub mod previews;
pub mod probe;
pub mod proxy;
mod reader;
pub mod readers;
mod short_gop;
pub mod still;
mod tonemap;
pub mod upscaled;
#[cfg(target_os = "macos")]
mod videotoolbox;
pub mod waveform;
mod webp;

#[cfg(windows)]
pub use d3d12::GpuFrame;
pub use error::{MediaError, MediaErrorKind};
pub use ffmpeg::{FfmpegInfo, FfmpegProblem, LibraryInfo};
pub use fingerprint::{fingerprint, modified_millis};
pub use frame::{CpuFrame, DecodedVideoFrame, FrameData, PlaneBuf, PlaneLayout, SampleDepth};
pub use probe::{Probed, probe, probe_cancellable};

/// The hardware video decoders and encoders this machine has, by FFmpeg name (Preferences →
/// Performance, F0.13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoAcceleration {
    pub decoders: Vec<String>,
    pub encoders: Vec<String>,
}

/// The hardware video codecs of this machine, or `None` where they are not detected (Windows for
/// now). On macOS: the codecs VideoToolbox decodes in hardware (`VTIsHardwareDecodeSupported`)
/// and the VideoToolbox encoders our FFmpeg has; whether the media engine accepts an encoder is
/// decided per export (`export::encoders`). Detected once per process.
pub fn video_acceleration() -> Option<VideoAcceleration> {
    #[cfg(target_os = "macos")]
    {
        static DETECTED: std::sync::OnceLock<VideoAcceleration> = std::sync::OnceLock::new();
        let detected = DETECTED.get_or_init(|| VideoAcceleration {
            decoders: videotoolbox::hardware_decoders(),
            encoders: crate::export::encoders::PLATFORM_ENCODERS
                .iter()
                .filter(|name| rsmpeg::avcodec::AVCodec::find_encoder_by_name(name).is_some())
                .map(|name| name.to_string_lossy().into_owned())
                .collect(),
        });
        Some(detected.clone())
    }
    #[cfg(not(target_os = "macos"))]
    None
}

/// File extensions (lowercase, without the dot) that import takes from a folder and the file
/// dialog offers. A file named explicitly is always tried, whatever its extension.
pub const MEDIA_EXTENSIONS: &[&str] = &[
    // video
    "mp4", "mov", "m4v", "mkv", "webm", "avi", "mpg", "mpeg", "mts", "m2ts", "3gp",
    // audio
    "mp3", "wav", "m4a", "aac", "flac", "ogg", "opus", // images
    "jpg", "jpeg", "png", "apng", "webp", "bmp", "tif", "tiff", "gif", "heic", "heif",
];

/// True if `path` has one of [`MEDIA_EXTENSIONS`] (any case).
pub fn has_media_extension(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| MEDIA_EXTENSIONS.iter().any(|m| m.eq_ignore_ascii_case(e)))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn media_extensions_are_lowercase_and_match_any_case() {
        assert!(
            MEDIA_EXTENSIONS
                .iter()
                .all(|e| *e == e.to_lowercase() && !e.starts_with('.'))
        );
        assert!(has_media_extension(Path::new("C:/a/IMG_0042.MOV")));
        assert!(has_media_extension(Path::new("photo.HeIc")));
        assert!(!has_media_extension(Path::new("notes.txt")));
        assert!(!has_media_extension(Path::new("mp4")));
    }
}
