//! The cover of a video export (task 0650, export-extended.md §3.3): a frame of the timeline or
//! an image file, as the JPEG the MP4 embeds (an attached picture, the `covr` atom, see
//! [`super::mux`]) and as the small JPEG the home screen keeps (`covers/<id>.jpg`).
//!
//! - **Frame:** the frame that contains the time on the export frame grid, clamped to the
//!   timeline like a still, rendered by the export's [`OfflineRenderer`] (`OutputFormat::Rgba8`)
//!   at the output aspect, long side at most [`COVER_LONG_SIDE`] (never upscaled).
//! - **Image:** decoded upright (rotation applied) by the media previews' still path, long side
//!   at most [`COVER_LONG_SIDE`] (never upscaled). Any read or decode failure is
//!   [`ExportErrorKind::CoverFailed`].
//! - Both are encoded with the JPEG still settings ([`encode_still`]); the home copy is the same
//!   picture at [`POSTER_LONG_SIDE`] through [`encode_jpeg`], like media posters.
//!
//! Threading: runs on the export thread, once per export in `Preparing`.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use app_core::media::POSTER_LONG_SIDE;
use app_core::{Project, Time};

use super::plan::{ExportPlan, StillFormat};
use super::run::{ExportErrorKind, ExportFailure, render_failure, stream_failure};
use super::still::encode_still;
use crate::media::picture::{RgbImage, encode_jpeg, fit_long_side};
use crate::media::previews::upright_picture;
use crate::render::{OfflineRenderer, OutputFormat, RenderedFrame};

/// Long side of the embedded cover, in pixels (never upscaled).
pub const COVER_LONG_SIDE: u32 = 1920;

/// Where a video export's cover comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoverSource {
    /// The frame that contains this timeline time, clamped to the timeline.
    Frame { time: Time },
    /// An image file (absolute path).
    Image { path: PathBuf },
}

/// The cover as the MP4 gets it and as the home screen keeps it.
#[derive(Clone, PartialEq, Eq)]
pub struct Cover {
    /// Long side at most [`COVER_LONG_SIDE`].
    pub jpeg: Vec<u8>,
    /// Long side [`POSTER_LONG_SIDE`].
    pub home_jpeg: Vec<u8>,
}

impl std::fmt::Debug for Cover {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cover")
            .field("jpeg", &self.jpeg.len())
            .field("home_jpeg", &self.home_jpeg.len())
            .finish()
    }
}

/// `size` fitted to a long side of at most `long_side`; smaller sizes stay as they are.
fn capped(size: (u32, u32), long_side: u32) -> (u32, u32) {
    if size.0.max(size.1) <= long_side {
        size
    } else {
        fit_long_side(size.0, size.1, long_side)
    }
}

/// The timeline frame (on `project`'s frame grid) a `Frame` cover at `time` shows.
pub fn cover_frame(project: &Project, time: Time) -> i64 {
    let rate = project.settings.frame_rate;
    let last = (project.duration() - Time(1)).to_frames(rate).max(0);
    time.to_frames(rate).clamp(0, last)
}

/// Renders or decodes the cover of `source`; `project` is the export's snapshot with the export
/// frame rate and `plan` gives the output aspect.
pub fn make_cover(
    renderer: &mut OfflineRenderer,
    project: &Project,
    plan: &ExportPlan,
    source: &CoverSource,
) -> Result<Cover, ExportFailure> {
    let picture = match source {
        CoverSource::Frame { time } => {
            let size = capped((plan.width, plan.height), COVER_LONG_SIDE);
            let frame = cover_frame(project, *time);
            let rgba = match renderer.render_frame(project, frame, size, OutputFormat::Rgba8) {
                Ok(RenderedFrame::Rgba8(rgba)) => rgba,
                Ok(RenderedFrame::Gpu(_)) => {
                    return Err(ExportFailure::new(
                        ExportErrorKind::Internal,
                        "the renderer returned a GPU canvas",
                    ));
                }
                Err(err) => return Err(render_failure(err)),
            };
            RgbImage::from_rgba(size.0, size.1, rgba).ok_or_else(|| {
                ExportFailure::new(ExportErrorKind::Internal, "the cover render has a bad size")
            })?
        }
        CoverSource::Image { path } => {
            upright_picture(path, COVER_LONG_SIDE, &AtomicBool::new(false)).map_err(|err| {
                ExportFailure::new(
                    ExportErrorKind::CoverFailed,
                    format!("cover image {}: {err}", path.display()),
                )
            })?
        }
    };
    encode(&picture)
}

/// The two JPEGs of `picture`.
fn encode(picture: &RgbImage) -> Result<Cover, ExportFailure> {
    let size = (picture.width, picture.height);
    let jpeg = encode_still(&picture.to_rgba(), size, StillFormat::Jpeg).map_err(stream_failure)?;
    let (w, h) = fit_long_side(size.0, size.1, POSTER_LONG_SIDE);
    let home = picture
        .resized(w, h)
        .and_then(|small| encode_jpeg(&small))
        .map_err(|err| {
            ExportFailure::new(ExportErrorKind::Internal, format!("home cover: {err}"))
        })?;
    Ok(Cover {
        jpeg,
        home_jpeg: home,
    })
}

#[cfg(test)]
mod tests {
    use app_core::{Clip, FrameRate, Rgba8};

    use super::*;

    #[test]
    fn covers_are_capped_and_never_upscaled() {
        assert_eq!(capped((3840, 2160), 1920), (1920, 1080));
        assert_eq!(capped((2160, 3840), 1920), (1080, 1920));
        assert_eq!(capped((1280, 720), 1920), (1280, 720));
        assert_eq!(capped((1920, 1920), 1920), (1920, 1920));
    }

    #[test]
    fn a_frame_cover_takes_the_frame_under_the_time_clamped_to_the_timeline() {
        let mut project = Project::new("Cover");
        project.settings.frame_rate = FrameRate::FPS_30;
        project.tracks[0].clips = vec![Clip::color(
            "C",
            Time::ZERO,
            Time::from_seconds(2),
            Rgba8::BLACK,
        )];
        let f = FrameRate::FPS_30.frame_duration();
        assert_eq!(cover_frame(&project, Time::ZERO), 0);
        assert_eq!(cover_frame(&project, f - Time(1)), 0);
        assert_eq!(cover_frame(&project, f), 1);
        assert_eq!(cover_frame(&project, Time::from_seconds(60)), 59);
        assert_eq!(cover_frame(&project, Time(-5)), 0);
    }
}
