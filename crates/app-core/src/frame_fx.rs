//! Frame effects of a video clip (F3.35-F3.37, F3.42, schema v24, design
//! `docs/design/retime-image-processing.md`): interpolated frames when a clip plays slower than it
//! was filmed, averaged frames when it plays faster, motion blur and noise reduction.
//!
//! [`FrameFx`] is what the user chose. [`frame_sampling`] turns it into what one project frame
//! needs: the media time to show, how the source frames around it are mixed, and how long the
//! shutter is open. The render plan, the playback scheduler and the placement of stabilised clips
//! share it, so they agree on the time. Pure; the pictures are made by the engine.

use serde::{Deserialize, Serialize};

use crate::media::VideoStreamInfo;
use crate::time::{FLICKS_PER_SECOND, Speed, Time};

/// What fills the time between two source frames (F3.35, F3.36).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum FrameInterpolation {
    /// The last source frame is held.
    #[default]
    Off,
    /// Neighbouring frames are mixed: two in slow motion, all that a project frame covers when
    /// the clip is sped up.
    Blend,
    /// In slow motion new frames are made by following the motion between two source frames.
    Flow,
}

/// The frame effects of a clip ([`crate::props::VisualProps::frame_fx`]). They only show on
/// clips of video files; elsewhere they are kept and ignored. Not animatable.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", default)]
pub struct FrameFx {
    pub interpolation: FrameInterpolation,
    /// Motion blur, 0 (off) ..= 1: the shutter is open for [`MAX_SHUTTER_FRAMES`] project frames
    /// at 1, so 0.25 is the usual 180 degree shutter.
    pub motion_blur: f32,
    /// Noise reduction of the picture, 0 (off) ..= 1.
    pub denoise: f32,
}

impl FrameFx {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The first property out of range.
    pub(crate) fn check(&self) -> Result<(), &'static str> {
        let unit = 0.0..=1.0;
        if !unit.contains(&self.motion_blur) {
            return Err("motionBlur");
        }
        if !unit.contains(&self.denoise) {
            return Err("videoDenoise");
        }
        Ok(())
    }
}

/// How long the shutter is open with full motion blur, in project frames.
pub const MAX_SHUTTER_FRAMES: f32 = 2.0;
/// The most source frames [`FrameMix::Average`] mixes.
pub const MAX_AVERAGED_FRAMES: i64 = 4;
/// One source frame when the stream's frame rate is unknown.
const DEFAULT_SOURCE_FRAME: Time = Time(FLICKS_PER_SECOND / 30);

/// How the source frames around the sample time are mixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrameMix {
    /// The frame shown at that time.
    Hold,
    /// That frame and the next one, weighted by how far the time is between them.
    Blend,
    /// The picture at that time, moved along the motion between the two.
    Flow,
    /// The mean of what is shown in this long a time around it.
    Average { window: Time },
}

/// What is done with the source frames around a sample time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameWork {
    pub mix: FrameMix,
    /// How much media time passes while the shutter is open; zero without motion blur.
    pub exposure: Time,
    /// [`FrameFx::denoise`].
    pub denoise: f32,
}

impl FrameWork {
    /// The frame shown at the sample time, as it is.
    pub const NONE: Self = Self {
        mix: FrameMix::Hold,
        exposure: Time::ZERO,
        denoise: 0.0,
    };

    pub fn is_none(&self) -> bool {
        *self == Self::NONE
    }

    /// Whether the picture lies between two source frames.
    pub fn interpolates(&self) -> bool {
        matches!(self.mix, FrameMix::Blend | FrameMix::Flow)
    }

    /// How many source frames before and after the one shown at the sample time are needed.
    pub fn neighbours(&self) -> (u8, u8) {
        if let FrameMix::Average { .. } = self.mix {
            // Averaging reduces noise as well as comparing frames does.
            let reach = (MAX_AVERAGED_FRAMES / 2) as u8;
            return (reach, reach);
        }
        let next = u8::from(self.interpolates());
        if self.denoise > 0.0 {
            // Each mixed frame is compared with the one before and the one after it.
            (1, 1 + next)
        } else if self.exposure > Time::ZERO {
            // The motion to the next frame, or at the end of the video from the one before.
            (1, 1)
        } else {
            (0, next)
        }
    }
}

/// What one project frame takes from a video.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameSampling {
    /// The media time to show.
    pub time: Time,
    pub work: FrameWork,
}

impl FrameSampling {
    /// The frame shown at `time` as it is.
    pub fn plain(time: Time) -> Self {
        Self {
            time,
            work: FrameWork::NONE,
        }
    }
}

/// How long one frame of `video` is shown on average.
pub fn source_frame(video: &VideoStreamInfo) -> Time {
    video
        .frame_rate
        .filter(|rate| rate.num() > 0)
        .map_or(DEFAULT_SOURCE_FRAME, |rate| {
            let flicks = FLICKS_PER_SECOND * i64::from(rate.den()) / i64::from(rate.num());
            Time(flicks.max(1))
        })
}

/// What a project frame lasting `frame` takes from a video whose frames last `source_frame`, when
/// it samples media time `centre` in its middle ([`crate::Clip::handle_sample_time`]) at `speed`.
///
/// - Playing slower than filmed (a project frame covers less than one source frame), the
///   interpolated picture is the one at the **start** of the project frame. So where frames
///   coincide the source frame itself shows, not a mix half way to the next.
/// - At about the filmed rate nothing is interpolated: slightly different rates (29.97 in 30)
///   would only soften the picture.
/// - Faster, [`FrameInterpolation::Blend`] averages the source frames the project frame covers.
pub fn frame_sampling(
    fx: &FrameFx,
    centre: Time,
    speed: Speed,
    frame: Time,
    source_frame: Time,
) -> FrameSampling {
    if fx.is_default() {
        return FrameSampling::plain(centre);
    }
    let advance = frame.flicks() * i64::from(speed.percent()) / 100;
    let source = source_frame.flicks().max(1);
    let slower = advance * 20 < source * 19;
    let faster = advance * 20 > source * 21;
    let mix = match fx.interpolation {
        FrameInterpolation::Blend if slower => FrameMix::Blend,
        FrameInterpolation::Flow if slower => FrameMix::Flow,
        FrameInterpolation::Blend if faster => FrameMix::Average {
            window: Time(advance.min(source * MAX_AVERAGED_FRAMES)),
        },
        _ => FrameMix::Hold,
    };
    let time = match mix {
        FrameMix::Blend | FrameMix::Flow => (centre - Time(advance / 2)).max(Time::ZERO),
        FrameMix::Hold | FrameMix::Average { .. } => centre,
    };
    let shutter = f64::from(fx.motion_blur * MAX_SHUTTER_FRAMES);
    FrameSampling {
        time,
        work: FrameWork {
            mix,
            exposure: Time((advance as f64 * shutter) as i64),
            denoise: fx.denoise,
        },
    }
}

#[cfg(test)]
mod tests;
