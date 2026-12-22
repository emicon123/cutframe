use app_core::{Clip, Rgba8, Track, TrackKind};

use super::*;

fn rate(num: u32, den: u32) -> FrameRate {
    FrameRate::new(num, den).unwrap()
}

/// A project with one colour clip of `duration` on a `w x h` canvas.
fn project(w: u32, h: u32, frame_rate: FrameRate, sample_rate: u32, duration: Time) -> Project {
    let mut project = Project::new("Export");
    project.settings.width = w;
    project.settings.height = h;
    project.settings.frame_rate = frame_rate;
    project.settings.sample_rate = sample_rate;
    let mut track = Track::new(TrackKind::Video, "Video 1");
    if duration > Time::ZERO {
        track
            .clips
            .push(Clip::color("Card", Time::ZERO, duration, Rgba8::BLACK));
    }
    project.tracks.push(track);
    project
}

fn settings(resolution: ExportResolution, quality: ExportQuality) -> VideoExportSettings {
    VideoExportSettings {
        codec: VideoCodec::H264,
        resolution,
        frame_rate: None,
        quality,
        encoder: None,
    }
}

const ALL_RESOLUTIONS: [ExportResolution; 6] = [
    ExportResolution::Project,
    ExportResolution::P480,
    ExportResolution::P720,
    ExportResolution::P1080,
    ExportResolution::P1440,
    ExportResolution::P2160,
];

#[test]
fn sizes_keep_the_canvas_aspect_for_every_class() {
    use ExportResolution as R;
    let cases = [
        // landscape 16:9
        ((1920, 1080), R::Project, (1920, 1080)),
        ((1920, 1080), R::P480, (854, 480)),
        ((1920, 1080), R::P720, (1280, 720)),
        ((1920, 1080), R::P1080, (1920, 1080)),
        ((1920, 1080), R::P1440, (2560, 1440)),
        ((1920, 1080), R::P2160, (3840, 2160)),
        // portrait 9:16 (Shorts)
        ((1080, 1920), R::P480, (480, 854)),
        ((1080, 1920), R::P720, (720, 1280)),
        ((1080, 1920), R::P1080, (1080, 1920)),
        ((1080, 1920), R::P2160, (2160, 3840)),
        // square
        ((1080, 1080), R::P720, (720, 720)),
        ((1080, 1080), R::P2160, (2160, 2160)),
        // odd ratios round to the nearest even number: 4:3 at 1080 is 1440 x 1080; 21:9-ish
        ((2560, 1080), R::P720, (1706, 720)),
        ((1000, 750), R::P480, (640, 480)),
        ((1366, 768), R::P720, (1280, 720)),
        ((1366, 768), R::P480, (854, 480)),
        // upscaling is allowed
        ((1280, 720), R::P2160, (3840, 2160)),
        // a tiny canvas still gives at least 16 px per side
        ((16, 4096), R::P480, (480, 122880)),
    ];
    for ((w, h), resolution, expected) in cases {
        assert_eq!(
            output_size(w, h, resolution),
            expected,
            "{w} x {h} at {resolution:?}"
        );
    }
}

#[test]
fn sizes_are_always_even_and_at_least_16() {
    for (w, h) in [
        (16, 16),
        (18, 8192),
        (1918, 1078),
        (4096, 2160),
        (1334, 750),
    ] {
        for resolution in ALL_RESOLUTIONS.into_iter().skip(1) {
            let (ow, oh) = output_size(w, h, resolution);
            assert!(ow % 2 == 0 && oh % 2 == 0, "{w}x{h} {resolution:?}");
            assert!(ow >= 16 && oh >= 16, "{w}x{h} {resolution:?}");
            assert_eq!(ow.min(oh), resolution.short_side().unwrap());
        }
    }
}

#[test]
fn frame_rate_rules() {
    let fps_50 = rate(50, 1);
    // default: the project rate, or 60 above 60
    assert_eq!(
        export_frame_rate(FrameRate::NTSC_30, None),
        Ok(FrameRate::NTSC_30)
    );
    assert_eq!(export_frame_rate(rate(120, 1), None), Ok(FrameRate::FPS_60));
    assert_eq!(export_frame_rate(rate(60, 1), None), Ok(FrameRate::FPS_60));
    // the fixed rates, from any project rate
    for fixed in [
        FrameRate::FPS_24,
        FrameRate::FPS_25,
        FrameRate::FPS_30,
        fps_50,
        FrameRate::FPS_60,
    ] {
        assert_eq!(export_frame_rate(rate(120, 1), Some(fixed)), Ok(fixed));
    }
    // 29.97 only as the project rate
    assert_eq!(
        export_frame_rate(FrameRate::NTSC_30, Some(FrameRate::NTSC_30)),
        Ok(FrameRate::NTSC_30)
    );
    assert_eq!(
        export_frame_rate(FrameRate::FPS_30, Some(FrameRate::NTSC_30)),
        Err(PlanError::InvalidFrameRate {
            num: 30000,
            den: 1001
        })
    );
    // the project rate above 60 is not allowed explicitly
    assert_eq!(
        export_frame_rate(rate(120, 1), Some(rate(120, 1))),
        Err(PlanError::InvalidFrameRate { num: 120, den: 1 })
    );
    // an unreduced fraction is the same rate
    assert_eq!(
        export_frame_rate(FrameRate::FPS_24, Some(rate(60, 2))),
        Ok(rate(60, 2))
    );
}

#[test]
fn frames_round_up_to_cover_the_timeline() {
    let f = FrameRate::FPS_30.frame_duration();
    let plan = |d: Time| {
        plan_video_export(
            &project(1920, 1080, FrameRate::FPS_30, 48_000, d),
            &settings(ExportResolution::Project, ExportQuality::Recommended),
            None,
        )
        .unwrap()
    };
    assert_eq!(plan(Time::from_seconds(10)).frames, 300);
    assert_eq!(plan(Time::from_flicks(1)).frames, 1);
    assert_eq!(plan(Time::from_flicks(f.flicks() * 300 + 1)).frames, 301);
    assert_eq!(plan(Time::from_flicks(f.flicks() * 300 - 1)).frames, 300);
    assert_eq!(
        plan(Time::from_seconds(10)).duration(),
        Time::from_seconds(10)
    );
}

#[test]
fn samples_end_with_the_last_video_frame() {
    let rates = [
        FrameRate::FPS_24,
        FrameRate::FPS_25,
        FrameRate::NTSC_30,
        FrameRate::FPS_30,
        rate(50, 1),
        FrameRate::FPS_60,
    ];
    for frame_rate in rates {
        for sample_rate in [44_100, 48_000] {
            for duration in [
                Time::from_seconds(1),
                Time::from_flicks(1_234_567_891),
                Time::from_seconds(600),
            ] {
                let plan = plan_video_export(
                    &project(1920, 1080, frame_rate, sample_rate, duration),
                    &settings(ExportResolution::Project, ExportQuality::Recommended),
                    None,
                )
                .unwrap();
                let video = i128::from(plan.duration().flicks());
                let audio = i128::from(plan.samples) * i128::from(FLICKS_PER_SECOND);
                let sample = i128::from(FLICKS_PER_SECOND);
                let video_x_rate = video * i128::from(sample_rate);
                // never past the video, and less than one sample short of it
                assert!(audio <= video_x_rate, "{frame_rate:?} {sample_rate}");
                assert!(
                    video_x_rate - audio < sample,
                    "{frame_rate:?} {sample_rate}"
                );
            }
        }
    }
    let plan = plan_video_export(
        &project(
            1920,
            1080,
            FrameRate::FPS_30,
            48_000,
            Time::from_seconds(10),
        ),
        &settings(ExportResolution::Project, ExportQuality::Recommended),
        None,
    )
    .unwrap();
    assert_eq!(plan.samples, 480_000);
}

#[test]
fn bitrate_table_and_factors() {
    use ExportQuality::{High, Low, Recommended};
    use VideoCodec::{H264, Hevc};
    let fps_30 = FrameRate::FPS_30;
    let fps_60 = FrameRate::FPS_60;
    let cases = [
        ((1920, 1080), fps_30, Recommended, H264, 12_000),
        ((1920, 1080), fps_30, Low, H264, 8_000),
        ((1920, 1080), fps_30, High, H264, 20_000),
        ((1920, 1080), fps_60, Recommended, H264, 18_000),
        ((1920, 1080), FrameRate::NTSC_30, Recommended, H264, 12_000),
        ((3840, 2160), fps_30, Recommended, H264, 67_500),
        ((3840, 2160), fps_60, High, H264, 170_000),
        ((1080, 1920), fps_30, Recommended, H264, 12_000),
        // 8000 x 1.5 x 1080^2 / (1920 x 1080) = 6750, rounded half up
        ((1080, 1080), fps_30, Recommended, H264, 7_000),
        // 8000 x 1.5 x 0.6 = 7200
        ((1920, 1080), fps_30, Recommended, Hevc, 7_000),
        ((2560, 1440), fps_30, Recommended, H264, 24_000),
        ((1280, 720), fps_30, Recommended, H264, 7_500),
        ((854, 480), fps_30, Recommended, H264, 4_000),
        // below the smallest class: the 480 class, scaled down by area, at least 500
        ((640, 360), fps_30, Low, H264, 1_500),
        ((16, 16), fps_30, Low, H264, 500),
        // 8K: clamped to the custom maximum
        ((7680, 4320), fps_60, High, H264, 200_000),
    ];
    for ((w, h), frame_rate, quality, codec, expected) in cases {
        assert_eq!(
            video_kbps(w, h, frame_rate, quality, codec),
            expected,
            "{w}x{h} {frame_rate:?} {quality:?} {codec:?}"
        );
    }
}

#[test]
fn custom_bitrate_range() {
    let p = project(1920, 1080, FrameRate::FPS_30, 48_000, Time::from_seconds(1));
    let custom = |kbps| {
        plan_video_export(
            &p,
            &settings(ExportResolution::P1080, ExportQuality::Custom { kbps }),
            None,
        )
    };
    assert_eq!(custom(500).unwrap().video_kbps, 500);
    assert_eq!(custom(200_000).unwrap().video_kbps, 200_000);
    assert_eq!(custom(12_345).unwrap().video_kbps, 12_345);
    assert_eq!(custom(499), Err(PlanError::InvalidBitrate { kbps: 499 }));
    assert_eq!(
        custom(200_001),
        Err(PlanError::InvalidBitrate { kbps: 200_001 })
    );
}

#[test]
fn estimate_gop_and_audio() {
    let plan = plan_video_export(
        &project(
            1920,
            1080,
            FrameRate::FPS_30,
            48_000,
            Time::from_seconds(60),
        ),
        &settings(ExportResolution::P1080, ExportQuality::Recommended),
        None,
    )
    .unwrap();
    assert_eq!(plan.audio_kbps, 384);
    assert_eq!(plan.sample_rate, 48_000);
    assert_eq!(plan.gop, 15);
    // (12000 + 384) kbps x 125 x 60 s x 1.05
    assert_eq!(plan.estimated_bytes, 97_524_000);

    assert_eq!(gop(FrameRate::FPS_24), 12);
    assert_eq!(gop(FrameRate::FPS_25), 13);
    assert_eq!(gop(FrameRate::NTSC_30), 15);
    assert_eq!(gop(FrameRate::FPS_60), 30);
    assert_eq!(gop(rate(1, 1)), 1);
}

#[test]
fn empty_timeline_is_an_error() {
    let p = project(1920, 1080, FrameRate::FPS_30, 48_000, Time::ZERO);
    assert_eq!(
        plan_video_export(
            &p,
            &settings(ExportResolution::P1080, ExportQuality::Recommended),
            None,
        ),
        Err(PlanError::EmptyTimeline)
    );
}

#[test]
fn a_different_export_rate_uses_its_own_frame_grid() {
    let p = project(1920, 1080, FrameRate::FPS_60, 48_000, Time::from_seconds(2));
    let plan = plan_video_export(
        &p,
        &VideoExportSettings {
            frame_rate: Some(FrameRate::FPS_30),
            ..settings(ExportResolution::P1080, ExportQuality::Recommended)
        },
        None,
    )
    .unwrap();
    assert_eq!(plan.frame_rate, FrameRate::FPS_30);
    assert_eq!(plan.frames, 60);
    assert_eq!(plan.video_kbps, 12_000);
}

#[test]
fn audio_plans_cover_the_timeline_to_the_sample() {
    // 10 s at 48 kHz: exactly 480,000 samples; one flick more adds the partly covered sample.
    let ten = Time::from_seconds(10);
    for (duration, rate, samples) in [
        (ten, 48_000, 480_000),
        (ten + Time(1), 48_000, 480_001),
        (ten, 44_100, 441_000),
        // 1001 frames at 29.97 fps are 33.4334 s: 1,603,201.6 samples.
        (
            Time::from_frames(1001, rate(30_000, 1001)),
            48_000,
            1_603_202,
        ),
    ] {
        let p = project(1920, 1080, FrameRate::FPS_30, rate, duration);
        let plan = plan_audio_export(&p, AudioFormat::Wav, None).unwrap();
        assert_eq!(
            (plan.sample_rate, plan.samples),
            (rate, samples),
            "{duration:?}"
        );
        assert!(plan.duration() >= duration);
        assert_eq!(plan.estimated_bytes, 44 + 4 * samples);
    }
    let p = project(1920, 1080, FrameRate::FPS_30, 48_000, ten);
    let wav = plan_audio_export(&p, AudioFormat::Wav, None).unwrap();
    let mp3 = plan_audio_export(&p, AudioFormat::Mp3, None).unwrap();
    let aac = plan_audio_export(&p, AudioFormat::Aac, None).unwrap();
    assert_eq!((wav.kbps, mp3.kbps, aac.kbps), (1536, 320, 256));
    // CBR x 10 s x 1.02.
    assert_eq!(mp3.estimated_bytes, 408_000);
    assert_eq!(aac.estimated_bytes, 326_400);
    assert_eq!(
        [AudioFormat::Wav, AudioFormat::Mp3, AudioFormat::Aac].map(AudioFormat::extension),
        ["wav", "mp3", "m4a"]
    );
    assert_eq!(
        plan_audio_export(
            &project(16, 16, FrameRate::FPS_30, 48_000, Time::ZERO),
            AudioFormat::Mp3,
            None,
        ),
        Err(PlanError::EmptyTimeline)
    );
}

#[test]
fn still_plans_take_the_frame_under_the_time_clamped_to_the_timeline() {
    let p = project(1080, 1920, FrameRate::FPS_30, 48_000, Time::from_seconds(2));
    let frame = FrameRate::FPS_30.frame_duration();
    for (time, expected) in [
        (Time::ZERO, 0),
        (frame - Time(1), 0),
        (frame, 1),
        (Time::from_seconds(1) + Time(5), 30),
        (Time::from_seconds(2), 59),
        (Time::from_seconds(60), 59),
        (Time(-1), 0),
    ] {
        let plan = plan_still_export(&p, StillFormat::Jpeg, time).unwrap();
        assert_eq!(plan.frame, expected, "{time:?}");
        assert_eq!(plan.time, Time::from_frames(expected, FrameRate::FPS_30));
        assert_eq!((plan.width, plan.height), (1080, 1920), "the canvas size");
    }
    assert_eq!(
        [StillFormat::Png, StillFormat::Jpeg].map(StillFormat::extension),
        ["png", "jpg"]
    );
    assert_eq!(
        plan_still_export(
            &project(16, 16, FrameRate::FPS_30, 48_000, Time::ZERO),
            StillFormat::Png,
            Time::ZERO
        ),
        Err(PlanError::EmptyTimeline)
    );
}

/// The plan of a 10 s, 1080p30 project at 48 kHz, ranged.
fn ranged(range: Option<ExportRange>) -> Result<ExportPlan, PlanError> {
    plan_video_export(
        &project(
            1920,
            1080,
            FrameRate::FPS_30,
            48_000,
            Time::from_seconds(10),
        ),
        &settings(ExportResolution::P1080, ExportQuality::Recommended),
        range,
    )
}

fn range(start: Time, end: Time) -> Option<ExportRange> {
    Some(ExportRange { start, end })
}

#[test]
fn no_range_is_the_whole_timeline_plan() {
    let whole = ranged(None).unwrap();
    assert_eq!((whole.first_frame, whole.frames), (0, 300));
    assert_eq!(whole.start(), Time::ZERO);
    // A range of the whole timeline is the same plan, bit for bit.
    assert_eq!(
        ranged(range(Time::ZERO, Time::from_seconds(10))).unwrap(),
        whole
    );
    assert_eq!(
        ranged(range(Time::ZERO, Time::from_seconds(3600))).unwrap(),
        whole,
        "an end past the timeline is clamped"
    );
}

#[test]
fn ranges_snap_outwards_to_the_export_frame_grid() {
    let f = FrameRate::FPS_30.frame_duration();
    let at = |n: i64| Time::from_frames(n, FrameRate::FPS_30);
    for (start, end, first, frames) in [
        // on frame boundaries: frames 30..60
        (at(30), at(60), 30, 30),
        // inside frames: the frames that contain the edges are kept
        (at(30) + Time(1), at(60) - Time(1), 30, 30),
        (at(30) - Time(1), at(60) + Time(1), 29, 32),
        // one flick: one frame
        (at(7), at(7) + Time(1), 7, 1),
        // the last frame only
        (at(299), Time::from_seconds(10), 299, 1),
        (at(299) + f - Time(1), Time::from_seconds(20), 299, 1),
    ] {
        let plan = ranged(range(start, end)).unwrap();
        assert_eq!(
            (plan.first_frame, plan.frames),
            (first, frames),
            "{start:?}..{end:?}"
        );
        assert_eq!(plan.start(), at(i64::from(first)));
        assert_eq!(plan.duration(), Time(f.flicks() * i64::from(frames)));
        // audio starts with the first frame and ends with the last, within one sample
        assert_eq!(
            plan.samples,
            (i128::from(plan.duration().flicks()) * 48_000 / i128::from(FLICKS_PER_SECOND)) as u64
        );
    }
}

#[test]
fn ranged_samples_never_pass_the_video_at_29_97_and_44_1_khz() {
    let p = project(
        1920,
        1080,
        FrameRate::NTSC_30,
        44_100,
        Time::from_seconds(60),
    );
    let s = settings(ExportResolution::P1080, ExportQuality::Recommended);
    for (start, end) in [
        (Time::from_flicks(123_456_789), Time::from_seconds(17)),
        (Time::from_seconds(1), Time::from_seconds(2)),
        (Time::from_flicks(1), Time::from_flicks(2)),
    ] {
        let plan = plan_video_export(&p, &s, range(start, end)).unwrap();
        let video_x_rate = i128::from(plan.duration().flicks()) * 44_100;
        let audio = i128::from(plan.samples) * i128::from(FLICKS_PER_SECOND);
        assert!(audio <= video_x_rate);
        assert!(video_x_rate - audio < i128::from(FLICKS_PER_SECOND));
        assert!(plan.start() <= start);
        assert!(plan.start() + plan.duration() >= end);
    }
}

#[test]
fn invalid_ranges_are_refused() {
    let ten = Time::from_seconds(10);
    for (start, end) in [
        (Time(-1), Time::from_seconds(1)),
        (Time::from_seconds(2), Time::from_seconds(2)),
        (Time::from_seconds(3), Time::from_seconds(2)),
        (ten, ten + Time(1)),
        (Time::from_seconds(11), Time::from_seconds(12)),
    ] {
        assert_eq!(
            ranged(range(start, end)),
            Err(PlanError::InvalidRange),
            "{start:?}..{end:?}"
        );
    }
    // An empty timeline is still reported as empty, not as a bad range.
    let empty = project(16, 16, FrameRate::FPS_30, 48_000, Time::ZERO);
    assert_eq!(
        plan_video_export(
            &empty,
            &settings(ExportResolution::P480, ExportQuality::Low),
            range(Time::ZERO, Time(1)),
        ),
        Err(PlanError::EmptyTimeline)
    );
    assert_eq!(
        plan_audio_export(&empty, AudioFormat::Wav, range(Time::ZERO, Time(1))),
        Err(PlanError::EmptyTimeline)
    );
    let p = project(16, 16, FrameRate::FPS_30, 48_000, ten);
    assert_eq!(
        plan_audio_export(&p, AudioFormat::Wav, range(ten, ten + Time(5))),
        Err(PlanError::InvalidRange)
    );
}

#[test]
fn the_estimate_follows_the_range() {
    let whole = ranged(None).unwrap();
    // 3 s of 10 s
    let part = ranged(range(Time::from_seconds(2), Time::from_seconds(5))).unwrap();
    assert_eq!(part.frames, 90);
    assert_eq!(part.estimated_bytes * 10, whole.estimated_bytes * 3);
    let wav_whole = plan_audio_export(
        &project(16, 16, FrameRate::FPS_30, 48_000, Time::from_seconds(10)),
        AudioFormat::Mp3,
        None,
    )
    .unwrap();
    let wav_part = plan_audio_export(
        &project(16, 16, FrameRate::FPS_30, 48_000, Time::from_seconds(10)),
        AudioFormat::Mp3,
        range(Time::from_seconds(2), Time::from_seconds(5)),
    )
    .unwrap();
    assert_eq!(wav_part.estimated_bytes * 10, wav_whole.estimated_bytes * 3);
}

#[test]
fn audio_ranges_are_exact_to_the_sample() {
    let ten = Time::from_seconds(10);
    for rate in [44_100, 48_000] {
        let p = project(16, 16, FrameRate::FPS_30, rate, ten);
        let per_second = u64::from(rate);
        // whole seconds: exact sample counts
        let plan = plan_audio_export(
            &p,
            AudioFormat::Wav,
            range(Time::from_seconds(2), Time::from_seconds(5)),
        )
        .unwrap();
        assert_eq!(
            (plan.first_sample, plan.samples),
            (2 * per_second, 3 * per_second)
        );
        assert_eq!(plan.start(), Time::from_seconds(2));
        assert_eq!(plan.estimated_bytes, 44 + 4 * 3 * per_second);
        // inside samples: the first sample is the one that contains `start`, the last the one
        // that contains `end - 1 flick`
        let sample = crate::audio::sample_offset(1, rate);
        let plan = plan_audio_export(
            &p,
            AudioFormat::Wav,
            range(sample + Time(1), Time(sample.flicks() * 3 + 1)),
        )
        .unwrap();
        assert_eq!((plan.first_sample, plan.samples), (1, 3), "{rate}");
        // an end past the timeline is clamped to it
        let plan = plan_audio_export(
            &p,
            AudioFormat::Wav,
            range(Time::from_seconds(9), Time::from_seconds(20)),
        )
        .unwrap();
        assert_eq!(
            (plan.first_sample, plan.samples),
            (9 * per_second, per_second)
        );
        // the whole timeline
        let whole = plan_audio_export(&p, AudioFormat::Wav, None).unwrap();
        assert_eq!((whole.first_sample, whole.samples), (0, 10 * per_second));
        assert_eq!(whole.start(), Time::ZERO);
    }
}

#[test]
fn segments_fit_1920_and_scale_their_bitrate() {
    for (canvas, size) in [
        ((3840, 2160), (1920, 1080)),
        ((1920, 1080), (1920, 1080)),
        ((1080, 1920), (1080, 1920)),
        ((2160, 3840), (1080, 1920)),
        ((641, 361), (642, 362)),
    ] {
        assert_eq!(segment_size(canvas), size, "{canvas:?}");
    }
    let mut project = Project::new("Segment");
    (project.settings.width, project.settings.height) = (3840, 2160);
    project.settings.frame_rate = FrameRate::FPS_30;
    let plan = plan_segment(&project, 300, 150);
    assert_eq!((plan.first_frame, plan.frames), (300, 150));
    assert_eq!((plan.width, plan.video_kbps, plan.gop), (1920, 24_000, 10));
    assert_eq!(plan.estimated_bytes, 15_750_000, "5 s");
    project.settings.frame_rate = FrameRate::FPS_60;
    assert_eq!(plan_segment(&project, 0, 1).video_kbps, 40_363);
}
