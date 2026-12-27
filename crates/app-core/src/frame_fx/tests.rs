use super::*;

const FRAME: Time = Time(FLICKS_PER_SECOND / 30);

fn speed(percent: u16) -> Speed {
    Speed::new(percent).unwrap()
}

fn fx(interpolation: FrameInterpolation) -> FrameFx {
    FrameFx {
        interpolation,
        ..FrameFx::default()
    }
}

/// The sampling of project frame `n` of a 30 fps project at `percent`, in 30 fps source frames.
fn at(fx: &FrameFx, n: i64, percent: u16, source_frame: Time) -> FrameSampling {
    let centre = (2 * n + 1) * FRAME.flicks() / 2 * i64::from(percent) / 100;
    frame_sampling(fx, Time(centre), speed(percent), FRAME, source_frame)
}

#[test]
fn nothing_chosen_keeps_the_sample_time() {
    for percent in [10, 25, 100, 400] {
        let sampling = at(&FrameFx::default(), 7, percent, FRAME);
        assert!(sampling.work.is_none());
        assert_eq!(sampling.work.neighbours(), (0, 0));
    }
}

#[test]
fn slow_motion_shows_the_start_of_the_project_frame() {
    for (interpolation, mix) in [
        (FrameInterpolation::Blend, FrameMix::Blend),
        (FrameInterpolation::Flow, FrameMix::Flow),
    ] {
        for n in 0..12 {
            let sampling = at(&fx(interpolation), n, 25, FRAME);
            assert_eq!(sampling.work.mix, mix);
            assert!((sampling.time.flicks() - n * FRAME.flicks() / 4).abs() <= 1);
            assert_eq!(sampling.work.neighbours(), (0, 1));
        }
    }
}

#[test]
fn only_missing_frames_are_made() {
    let flow = fx(FrameInterpolation::Flow);
    // 120 fps at 0.25x has a frame of its own for every project frame.
    assert!(at(&flow, 3, 25, Time(FRAME.flicks() / 4)).work.is_none());
    // 29.97 fps in a 30 fps project.
    assert!(
        at(&flow, 3, 100, Time(FRAME.flicks() * 1001 / 1000))
            .work
            .is_none()
    );
    assert!(at(&flow, 3, 200, FRAME).work.is_none());
    // 24 fps in a 30 fps project at normal speed.
    assert_eq!(
        at(&flow, 3, 100, Time(FRAME.flicks() * 5 / 4)).work.mix,
        FrameMix::Flow
    );
}

#[test]
fn fast_clips_average_what_a_frame_covers() {
    let blend = fx(FrameInterpolation::Blend);
    let window = |percent| match at(&blend, 5, percent, FRAME).work.mix {
        FrameMix::Average { window } => window.flicks() as f64 / FRAME.flicks() as f64,
        other => panic!("{other:?}"),
    };
    assert_eq!(window(200), 2.0);
    assert_eq!(window(300), 3.0);
    assert_eq!(window(1000), 4.0, "at most four frames");
    assert_eq!(at(&blend, 5, 200, FRAME).work.neighbours(), (2, 2));
}

#[test]
fn the_shutter_is_open_for_a_part_of_the_project_frame() {
    let blur = FrameFx {
        motion_blur: 0.25,
        ..FrameFx::default()
    };
    let half = Time(FRAME.flicks() / 2);
    assert_eq!(at(&blur, 0, 100, FRAME).work.exposure, half);
    assert_eq!(
        at(&blur, 0, 400, FRAME).work.exposure,
        Time(4 * half.flicks())
    );
    assert_eq!(at(&blur, 0, 100, FRAME).work.neighbours(), (1, 1));
}

#[test]
fn noise_reduction_needs_the_frames_around_each_mixed_one() {
    let clean = FrameFx {
        denoise: 0.5,
        ..FrameFx::default()
    };
    assert_eq!(at(&clean, 0, 100, FRAME).work.neighbours(), (1, 1));
    let slow = FrameFx {
        interpolation: FrameInterpolation::Flow,
        ..clean
    };
    assert_eq!(at(&slow, 0, 50, FRAME).work.neighbours(), (1, 2));
}

#[test]
fn values_out_of_range_are_named() {
    for bad in [-0.1, 1.1, f32::NAN] {
        let blur = FrameFx {
            motion_blur: bad,
            ..FrameFx::default()
        };
        assert_eq!(blur.check(), Err("motionBlur"));
        let noise = FrameFx {
            denoise: bad,
            ..FrameFx::default()
        };
        assert_eq!(noise.check(), Err("videoDenoise"));
    }
}
