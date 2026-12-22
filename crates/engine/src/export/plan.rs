//! The export plan (export.md §4.1): every number an export derives from the project and the
//! dialog's settings, computed once at start and shown in the dialog. Pure: no GPU, no FFmpeg,
//! no I/O.
//!
//! All arithmetic is integer (flicks, `u128`/`i128` intermediates), so the dialog and the export
//! loop always agree on sizes, frame and sample counts and bitrates.

use app_core::{FLICKS_PER_SECOND, FrameRate, Project, Time};

use super::encoders::EncoderKind;

/// The video codec of an export. H.264 is the default; HEVC needs a hardware encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VideoCodec {
    H264,
    Hevc,
}

impl VideoCodec {
    pub const ALL: [VideoCodec; 2] = [Self::H264, Self::Hevc];
}

/// Output size: the canvas, or a short side of 480 ... 2160 px with the canvas aspect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportResolution {
    Project,
    P480,
    P720,
    P1080,
    P1440,
    P2160,
}

impl ExportResolution {
    /// The target short side in pixels; `None` for the project size.
    pub const fn short_side(self) -> Option<u32> {
        match self {
            Self::Project => None,
            Self::P480 => Some(480),
            Self::P720 => Some(720),
            Self::P1080 => Some(1080),
            Self::P1440 => Some(1440),
            Self::P2160 => Some(2160),
        }
    }
}

/// Quality as a factor on YouTube's upload bitrate, or an explicit bitrate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportQuality {
    Low,
    Recommended,
    High,
    /// A bitrate in [`CUSTOM_KBPS`], taken as given.
    Custom {
        kbps: u32,
    },
}

/// What the dialog chose for a video export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoExportSettings {
    pub codec: VideoCodec,
    pub resolution: ExportResolution,
    /// `None`: the project rate, or 60 fps if the project rate is above 60.
    pub frame_rate: Option<FrameRate>,
    pub quality: ExportQuality,
    /// `None`: automatic (export.md §4.4). `Some`: only this encoder, no fallback.
    pub encoder: Option<EncoderKind>,
}

/// A part of the timeline to export (task 0650), in timeline time: `start` inclusive, `end`
/// exclusive. `end` past the timeline end is clamped to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportRange {
    pub start: Time,
    pub end: Time,
}

/// Everything the export loop needs, derived once at start and shown in the dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportPlan {
    pub width: u32,
    pub height: u32,
    pub frame_rate: FrameRate,
    /// First exported frame on the export frame grid; 0 for the whole timeline.
    pub first_frame: u32,
    /// Frames `first_frame..first_frame + frames`; frame `n` shows the timeline at
    /// `n x frame_duration`. File frame `k` is timeline frame `first_frame + k`.
    pub frames: u32,
    pub sample_rate: u32,
    /// Audio samples per channel from [`Self::start`]: audio ends with the last video frame
    /// (within one sample).
    pub samples: u64,
    pub video_kbps: u32,
    pub audio_kbps: u32,
    /// Keyframe interval in frames: half the frame rate, at least 1.
    pub gop: u32,
    pub estimated_bytes: u64,
}

impl ExportPlan {
    /// Length of the exported video, `frames x frame_duration`: at or just past the end of the
    /// timeline (or of the range).
    pub fn duration(&self) -> Time {
        Time::from_flicks(i64::from(self.frames) * self.frame_rate.frame_duration().flicks())
    }

    /// Timeline time of the first exported frame, `first_frame x frame_duration`; audio starts
    /// here.
    pub fn start(&self) -> Time {
        Time::from_flicks(i64::from(self.first_frame) * self.frame_rate.frame_duration().flicks())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    #[error("the timeline is empty")]
    EmptyTimeline,
    #[error("frame rate {num}/{den} is not allowed for export")]
    InvalidFrameRate { num: u32, den: u32 },
    #[error("custom bitrate {kbps} kbps is outside 500..=200000")]
    InvalidBitrate { kbps: u32 },
    #[error("the timeline has more frames or samples than an export supports")]
    TooLong,
    #[error("the range is empty or outside the timeline")]
    InvalidRange,
}

/// The exported part of a timeline of length `duration > 0`: the whole timeline, or `range`
/// with its end clamped to `duration`. `InvalidRange` for `start < 0`, `end <= start` or
/// `start >= duration`.
fn export_window(duration: Time, range: Option<ExportRange>) -> Result<(Time, Time), PlanError> {
    let Some(range) = range else {
        return Ok((Time::ZERO, duration));
    };
    if range.start < Time::ZERO || range.end <= range.start || range.start >= duration {
        return Err(PlanError::InvalidRange);
    }
    Ok((range.start, range.end.min(duration)))
}

/// AAC-LC stereo at YouTube's recommended audio bitrate.
pub const AUDIO_KBPS: u32 = 384;

/// Accepted range of [`ExportQuality::Custom`]; derived bitrates are clamped to it as well.
pub const CUSTOM_KBPS: std::ops::RangeInclusive<u32> = 500..=200_000;

/// The fixed export frame rates as `(num, den)`; the project rate is allowed too if it is at most
/// 60 fps.
pub const EXPORT_FRAME_RATES: [(u32, u32); 5] = [(24, 1), (25, 1), (30, 1), (50, 1), (60, 1)];

/// Smallest exported side, in pixels.
const MIN_SIDE: u32 = 16;

/// Derived bitrates are rounded to a multiple of this, in kbps.
const KBPS_STEP: u128 = 500;

/// YouTube's SDR upload bitrates in kbps by class: (short side, width of its 16:9 reference
/// frame, <= 30 fps, > 30 fps). Largest first.
const BITRATE_TABLE: [(u32, u32, u32, u32); 5] = [
    (2160, 3840, 45_000, 68_000),
    (1440, 2560, 16_000, 24_000),
    (1080, 1920, 8_000, 12_000),
    (720, 1280, 5_000, 7_500),
    (480, 854, 2_500, 4_000),
];

/// Derives the plan for exporting `project` (or the `range` of its timeline) with `settings`.
///
/// With a range the export covers the frames `floor(start / F) .. ceil(min(end, D) / F)` of the
/// export grid (`F` the export frame duration, `D` the timeline duration), so both edges are
/// inclusive; audio starts with the first frame.
pub fn plan_video_export(
    project: &Project,
    settings: &VideoExportSettings,
    range: Option<ExportRange>,
) -> Result<ExportPlan, PlanError> {
    let canvas = &project.settings;
    let duration = project.duration();
    if duration <= Time::ZERO {
        return Err(PlanError::EmptyTimeline);
    }
    let (start, end) = export_window(duration, range)?;
    let frame_rate = export_frame_rate(canvas.frame_rate, settings.frame_rate)?;
    let (width, height) = output_size(canvas.width, canvas.height, settings.resolution);

    let frame_flicks = i128::from(frame_rate.frame_duration().flicks());
    // floor(start / F) and ceil(end / F); 0 <= start < end
    let first = i128::from(start.flicks()) / frame_flicks;
    let last = (i128::from(end.flicks()) + frame_flicks - 1) / frame_flicks;
    let first_frame = u32::try_from(first).map_err(|_| PlanError::TooLong)?;
    let frames = u32::try_from(last - first).map_err(|_| PlanError::TooLong)?;
    u32::try_from(last).map_err(|_| PlanError::TooLong)?;
    let frame_flicks = frame_rate.frame_duration().flicks();
    let video_flicks = i128::from(frames) * i128::from(frame_flicks);
    let samples = u64::try_from(
        video_flicks * i128::from(canvas.sample_rate) / i128::from(FLICKS_PER_SECOND),
    )
    .map_err(|_| PlanError::TooLong)?;

    let video_kbps = match settings.quality {
        ExportQuality::Custom { kbps } if !CUSTOM_KBPS.contains(&kbps) => {
            return Err(PlanError::InvalidBitrate { kbps });
        }
        quality => video_kbps(width, height, frame_rate, quality, settings.codec),
    };
    Ok(ExportPlan {
        width,
        height,
        frame_rate,
        first_frame,
        frames,
        sample_rate: canvas.sample_rate,
        samples,
        video_kbps,
        audio_kbps: AUDIO_KBPS,
        gop: gop(frame_rate),
        estimated_bytes: estimated_bytes(video_kbps + AUDIO_KBPS, video_flicks),
    })
}

/// Longest side of a render-cache segment (design `performance.md` §4.4).
const SEGMENT_LONG_SIDE: u32 = 1920;
/// Keyframe interval of a segment: a jump into one decodes at most this many frames.
const SEGMENT_GOP: u32 = 10;

/// The size of the render-cache segments of a canvas: the canvas scaled down to
/// [`SEGMENT_LONG_SIDE`], even, whatever size the preview has.
pub fn segment_size(canvas: (u32, u32)) -> (u32, u32) {
    let long = u64::from(canvas.0.max(canvas.1)).max(1);
    let to = long.min(u64::from(SEGMENT_LONG_SIDE));
    let side = |value: u32| {
        let even = (u64::from(value) * to + long) / (2 * long) * 2;
        u32::try_from(even).unwrap_or(u32::MAX).max(MIN_SIDE)
    };
    (side(canvas.0), side(canvas.1))
}

/// The plan of the render-cache segment of `frames` project frames from `first_frame` on, at the
/// project's own frame rate: 24 Mb/s for 1080p30, by area and frame rate. No audio.
pub fn plan_segment(project: &Project, first_frame: u32, frames: u32) -> ExportPlan {
    let settings = &project.settings;
    let frame_rate = settings.frame_rate;
    let (width, height) = segment_size((settings.width, settings.height));
    let pixels = f64::from(width) * f64::from(height) / (1920.0 * 1080.0);
    let rate = (frame_rate.as_f64() / 30.0).powf(0.75);
    let video_kbps = (24_000.0 * pixels * rate).round().clamp(6_000.0, 90_000.0) as u32;
    let flicks = i128::from(frames) * i128::from(frame_rate.frame_duration().flicks());
    ExportPlan {
        width,
        height,
        frame_rate,
        first_frame,
        frames,
        sample_rate: settings.sample_rate,
        samples: 0,
        video_kbps,
        audio_kbps: 0,
        gop: SEGMENT_GOP,
        estimated_bytes: estimated_bytes(video_kbps, flicks),
    }
}

/// `requested` if export allows it; `None` picks the project rate, or 60 fps above 60.
pub fn export_frame_rate(
    project: FrameRate,
    requested: Option<FrameRate>,
) -> Result<FrameRate, PlanError> {
    let Some(rate) = requested else {
        return Ok(if at_most(project, FrameRate::FPS_60) {
            project
        } else {
            FrameRate::FPS_60
        });
    };
    let fixed = EXPORT_FRAME_RATES
        .iter()
        .any(|&(num, den)| same_rate(rate, num, den));
    let project_rate =
        same_rate(rate, project.num(), project.den()) && at_most(rate, FrameRate::FPS_60);
    if fixed || project_rate {
        Ok(rate)
    } else {
        Err(PlanError::InvalidFrameRate {
            num: rate.num(),
            den: rate.den(),
        })
    }
}

/// The canvas size, or both sides scaled so the short side is the target, each rounded to the
/// nearest even number (halves up), at least 16 px. Upscaling is allowed.
pub fn output_size(canvas_w: u32, canvas_h: u32, resolution: ExportResolution) -> (u32, u32) {
    let Some(target) = resolution.short_side() else {
        return (canvas_w, canvas_h);
    };
    let short = u64::from(canvas_w.min(canvas_h).max(1));
    let scale = |side: u32| {
        // round(side x target / short / 2) x 2, halves up
        let even = (u64::from(side) * u64::from(target) + short) / (2 * short) * 2;
        u32::try_from(even).unwrap_or(u32::MAX).max(MIN_SIDE)
    };
    (scale(canvas_w), scale(canvas_h))
}

/// YouTube's bitrate for the output's class, scaled by area, quality and codec, rounded to the
/// nearest 500 kbps (halves up) and clamped to [`CUSTOM_KBPS`]. A `Custom` quality is returned
/// as given.
pub fn video_kbps(
    width: u32,
    height: u32,
    rate: FrameRate,
    quality: ExportQuality,
    codec: VideoCodec,
) -> u32 {
    // Factors in tenths: quality Low 1.0, Recommended 1.5, High 2.5; codec H.264 1.0, HEVC 0.6.
    let quality_tenths: u128 = match quality {
        ExportQuality::Low => 10,
        ExportQuality::Recommended => 15,
        ExportQuality::High => 25,
        ExportQuality::Custom { kbps } => return kbps,
    };
    let codec_tenths: u128 = match codec {
        VideoCodec::H264 => 10,
        VideoCodec::Hevc => 6,
    };
    let short = width.min(height);
    let (class, class_w, low_rate, high_rate) = BITRATE_TABLE
        .into_iter()
        .find(|&(class, ..)| class <= short)
        .unwrap_or(BITRATE_TABLE[BITRATE_TABLE.len() - 1]);
    let base = if at_most(rate, FrameRate::FPS_30) {
        low_rate
    } else {
        high_rate
    };
    let class_area = u128::from(class_w) * u128::from(class);
    let numerator =
        u128::from(base) * quality_tenths * codec_tenths * u128::from(width) * u128::from(height);
    let denominator = 100 * class_area;
    // round(numerator / denominator / STEP), halves up
    let steps = (2 * numerator + KBPS_STEP * denominator) / (2 * KBPS_STEP * denominator);
    let kbps = u32::try_from(steps * KBPS_STEP).unwrap_or(u32::MAX);
    kbps.clamp(*CUSTOM_KBPS.start(), *CUSTOM_KBPS.end())
}

/// Keyframe interval: `round(fps / 2)` (halves up), at least 1.
pub fn gop(rate: FrameRate) -> u32 {
    let (num, den) = (u64::from(rate.num()), u64::from(rate.den()));
    u32::try_from((num + den) / (2 * den))
        .unwrap_or(u32::MAX)
        .max(1)
}

/// `kbps x 125 bytes/s x duration x 1.05` (container overhead and VBR overshoot).
fn estimated_bytes(total_kbps: u32, video_flicks: i128) -> u64 {
    let bytes =
        i128::from(total_kbps) * 125 * video_flicks * 105 / (100 * i128::from(FLICKS_PER_SECOND));
    u64::try_from(bytes).unwrap_or(u64::MAX)
}

/// `a <= b`, exactly.
fn at_most(a: FrameRate, b: FrameRate) -> bool {
    u64::from(a.num()) * u64::from(b.den()) <= u64::from(b.num()) * u64::from(a.den())
}

/// `rate == num / den`, exactly (unreduced fractions included).
fn same_rate(rate: FrameRate, num: u32, den: u32) -> bool {
    u64::from(rate.num()) * u64::from(den) == u64::from(num) * u64::from(rate.den())
}

/// The format of an audio-only export (task 0400): stereo at the project sample rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioFormat {
    /// `pcm_s16le` in WAV (`.wav`), lossless.
    Wav,
    /// `libmp3lame` at [`MP3_KBPS`] CBR (`.mp3`).
    Mp3,
    /// AAC-LC at [`M4A_KBPS`] in an iPod-style MP4 with `+faststart` (`.m4a`).
    Aac,
}

impl AudioFormat {
    /// The file extension, without the dot.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Mp3 => "mp3",
            Self::Aac => "m4a",
        }
    }

    /// The bitrate in kbps: fixed for MP3 and AAC, `sample_rate x 2 x 16 / 1000` for WAV.
    pub const fn kbps(self, sample_rate: u32) -> u32 {
        match self {
            Self::Wav => sample_rate * 2 * 16 / 1000,
            Self::Mp3 => MP3_KBPS,
            Self::Aac => M4A_KBPS,
        }
    }
}

/// MP3 bitrate (CBR) of an audio-only export.
pub const MP3_KBPS: u32 = 320;

/// AAC-LC bitrate of an audio-only `.m4a` export.
pub const M4A_KBPS: u32 = 256;

/// Everything an audio-only export derives from the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioPlan {
    pub format: AudioFormat,
    pub sample_rate: u32,
    /// First exported sample of the timeline: `floor(start x rate)`; 0 for the whole timeline.
    pub first_sample: u64,
    /// Samples per channel from `first_sample` to `samples_before(end)` (the last partly
    /// covered sample included); `end` is the timeline end for the whole timeline.
    pub samples: u64,
    pub kbps: u32,
    pub estimated_bytes: u64,
}

impl AudioPlan {
    /// Timeline time of the first exported sample.
    pub fn start(&self) -> Time {
        crate::audio::sample_offset(
            i64::try_from(self.first_sample).unwrap_or(i64::MAX),
            self.sample_rate,
        )
    }

    /// Length of the exported audio, `samples / sample_rate` (at or just past the timeline end).
    pub fn duration(&self) -> Time {
        crate::audio::sample_offset(
            i64::try_from(self.samples).unwrap_or(i64::MAX),
            self.sample_rate,
        )
    }
}

/// Derives the plan of an audio-only export of `project` (or the `range` of its timeline) in
/// `format`.
pub fn plan_audio_export(
    project: &Project,
    format: AudioFormat,
    range: Option<ExportRange>,
) -> Result<AudioPlan, PlanError> {
    let duration = project.duration();
    if duration <= Time::ZERO {
        return Err(PlanError::EmptyTimeline);
    }
    let (start, end) = export_window(duration, range)?;
    let sample_rate = project.settings.sample_rate;
    // floor(start x rate / FLICKS_PER_SECOND); start >= 0
    let first_sample = u64::try_from(
        i128::from(start.flicks()) * i128::from(sample_rate) / i128::from(FLICKS_PER_SECOND),
    )
    .map_err(|_| PlanError::TooLong)?;
    let end_sample = u64::try_from(crate::audio::samples_before(end, sample_rate))
        .map_err(|_| PlanError::TooLong)?;
    let samples = end_sample.saturating_sub(first_sample);
    let kbps = format.kbps(sample_rate);
    let estimated_bytes = match format {
        // Exact: the 44-byte header and 4 bytes per stereo sample.
        AudioFormat::Wav => 44 + samples * 4,
        // CBR plus about 2 % of headers and padding.
        AudioFormat::Mp3 | AudioFormat::Aac => {
            let bytes = u128::from(kbps) * 125 * u128::from(samples) * 102
                / (100 * u128::from(sample_rate.max(1)));
            u64::try_from(bytes).unwrap_or(u64::MAX)
        }
    };
    Ok(AudioPlan {
        format,
        sample_rate,
        first_sample,
        samples,
        kbps,
        estimated_bytes,
    })
}

/// The format of a still-frame export (task 0400).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StillFormat {
    /// FFmpeg's `png` encoder, RGB24 (`.png`), lossless.
    Png,
    /// FFmpeg's `mjpeg` encoder, `yuvj444p` at quality about 95 (`.jpg`).
    Jpeg,
}

impl StillFormat {
    /// The file extension, without the dot.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }
}

/// Everything a still-frame export derives from the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StillPlan {
    pub format: StillFormat,
    /// The canvas size.
    pub width: u32,
    pub height: u32,
    /// The project frame shown: the frame that contains the requested time, clamped to the
    /// timeline like the preview's playhead (`0..=last frame`).
    pub frame: i64,
    /// Start of [`Self::frame`].
    pub time: Time,
    /// An upper bound for the disk check (uncompressed RGB); not a size to show.
    pub estimated_bytes: u64,
}

/// Derives the plan of a still of `project` at `time` in `format`.
pub fn plan_still_export(
    project: &Project,
    format: StillFormat,
    time: Time,
) -> Result<StillPlan, PlanError> {
    let duration = project.duration();
    if duration <= Time::ZERO {
        return Err(PlanError::EmptyTimeline);
    }
    let rate = project.settings.frame_rate;
    let last = (duration - Time(1)).to_frames(rate);
    let frame = time.to_frames(rate).clamp(0, last);
    let (width, height) = (project.settings.width, project.settings.height);
    Ok(StillPlan {
        format,
        width,
        height,
        frame,
        time: Time::from_frames(frame, rate),
        estimated_bytes: u64::from(width) * u64::from(height) * 3,
    })
}

#[cfg(test)]
mod tests;
