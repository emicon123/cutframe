//! `media::analysis` against the committed fixtures: `analysis_frames` (design `face-tracking.md`
//! §5.2, §9) and `source_frames` (design `motion-analysis.md` §5.1).

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use app_core::media::MediaPath;
use app_core::{MediaAsset, Time};
use engine::media::analysis::{analysis_frames, frames_at, source_frames};
use engine::media::picture::RgbImage;
use engine::media::{MediaErrorKind, fingerprint, probe};

const GRID: Time = Time::from_flicks(app_core::FLICKS_PER_SECOND / 15);

fn load(name: &str) -> (PathBuf, MediaAsset) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/media")
        .join(name);
    let probed = probe(&path).unwrap_or_else(|err| panic!("{name}: {err}"));
    let asset = MediaAsset {
        id: app_core::MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: fingerprint(&path).expect("fingerprint"),
        info: probed.info,
    };
    (path, asset)
}

fn all(
    path: &Path,
    asset: &MediaAsset,
    long_side: u32,
    skip: &dyn Fn(i64) -> bool,
) -> (Vec<(i64, RgbImage)>, engine::media::analysis::AnalysisStats) {
    let mut seen = Vec::new();
    let range = Time::ZERO..asset.info.duration.unwrap_or(Time::ZERO);
    let stats = analysis_frames(
        path,
        asset,
        range,
        GRID,
        long_side,
        skip,
        &AtomicBool::new(false),
        &mut |k, picture| {
            seen.push((k, picture.clone()));
            ControlFlow::Continue(())
        },
    )
    .unwrap();
    (seen, stats)
}

/// The number `numbered-gop.mp4` shows: bit b is the 8-pixel bar at x 8b..8b+7, white when set.
fn number(picture: &RgbImage) -> u32 {
    (0..8)
        .filter(|b| picture.pixel(8 * b + 4, picture.height / 2)[1] > 128)
        .map(|b| 1 << b)
        .sum()
}

#[test]
fn a_30_fps_source_gives_every_second_frame_on_the_15_fps_grid() {
    let (path, asset) = load("numbered-gop.mp4");
    let (seen, stats) = all(&path, &asset, 64, &|_| false);
    let indices: Vec<i64> = seen.iter().map(|(k, _)| *k).collect();
    assert_eq!(indices, (0..30).collect::<Vec<_>>());
    for (k, picture) in &seen {
        assert_eq!((picture.width, picture.height), (64, 32));
        assert_eq!(number(picture), 2 * *k as u32, "grid point {k}");
    }
    assert_eq!(stats.seeks, 1);
    assert_eq!(stats.visited, 30);
}

#[test]
fn skipped_indices_are_not_visited_and_short_gaps_do_not_seek() {
    let (path, asset) = load("numbered-gop.mp4");
    let (seen, stats) = all(&path, &asset, 64, &|k| k % 2 == 0 || k < 10);
    let indices: Vec<i64> = seen.iter().map(|(k, _)| *k).collect();
    assert_eq!(indices, (11..30).step_by(2).collect::<Vec<_>>());
    assert!(seen.iter().all(|(k, p)| number(p) == 2 * *k as u32));
    assert_eq!(stats.seeks, 1);
}

#[test]
fn a_slower_source_repeats_its_frames_on_the_grid() {
    // 3 frames at 5 fps (0.6 s): 9 grid points, each showing the frame on screen then.
    let (path, asset) = load("animated.gif");
    let (seen, stats) = all(&path, &asset, 32, &|_| false);
    assert_eq!(seen.len(), 9);
    assert!(stats.decoded <= 4, "{stats:?}");
    assert_eq!(seen[0].1, seen[2].1);
    assert_ne!(seen[0].1, seen[3].1);
}

/// (index, time, picture) of [`frames_at`].
fn at(name: &str, times: &[Time], early: Time) -> Vec<(usize, Time, RgbImage)> {
    let (path, asset) = load(name);
    let mut seen = Vec::new();
    frames_at(
        &path,
        &asset,
        times,
        early,
        64,
        &AtomicBool::new(false),
        &mut |index, time, picture| {
            seen.push((index, time, picture.clone()));
            ControlFlow::Continue(())
        },
    )
    .unwrap();
    seen
}

#[test]
fn frames_at_gives_the_frame_shown_at_each_time() {
    // In the middle of frames 7, 8, 8 again and 44, in another group of pictures.
    let half = Time::from_flicks(frames(1).flicks() / 2);
    let quarter = Time::from_flicks(frames(1).flicks() / 4);
    let times = [
        frames(7) + half,
        frames(8) + quarter,
        frames(8) + half,
        frames(44) + half,
    ];
    let seen = at("numbered-gop.mp4", &times, Time::ZERO);
    let shown: Vec<Time> = seen.iter().map(|(_, time, _)| *time).collect();
    assert_eq!(shown, [7, 8, 8, 44].map(frames));
    assert!(seen.iter().enumerate().all(|(i, s)| s.0 == i));
}

#[test]
fn frames_at_takes_the_first_frame_near_enough_after_a_seek_and_says_its_time() {
    // The keyframe before it is 39.
    let target = frames(44);
    let exact = at("numbered-gop.mp4", &[target], Time::ZERO);
    let early = at("numbered-gop.mp4", &[target], frames(5));
    let too_early = at("numbered-gop.mp4", &[target], frames(4));
    assert_eq!((exact[0].1, number(&exact[0].2)), (target, 44));
    assert_eq!((early[0].1, number(&early[0].2)), (frames(39), 39));
    // Too far away, so it is decoded on to the first frame that is near enough.
    assert_eq!(too_early[0].1, frames(40));
}

#[test]
fn frames_at_turns_videos_upright_and_gives_a_photo_once() {
    let name = "hevc-portrait-cw90-vfr.mov";
    let times = [Time::ZERO, Time::from_flicks(2 * GRID.flicks())];
    let (path, asset) = load(name);
    let (grid, _) = all(&path, &asset, 64, &|k| k != 0 && k != 2);
    let seen = at(name, &times, Time::ZERO);
    assert_eq!(seen.len(), 2);
    for ((_, _, picture), (_, expected)) in seen.iter().zip(&grid) {
        assert!(picture == expected);
    }
    assert_eq!(at("exif-orientation-6.jpg", &times, Time::ZERO).len(), 1);
}

#[test]
fn rotated_sources_come_out_upright_at_the_long_side() {
    let (path, asset) = load("hevc-portrait-cw90-vfr.mov");
    let (seen, _) = all(&path, &asset, 128, &|_| false);
    assert!(!seen.is_empty());
    assert!(
        seen.iter()
            .all(|(_, p)| (p.width, p.height) == (128, 128) || p.height > p.width)
    );
}

#[test]
fn images_give_one_picture_at_index_0() {
    let (path, asset) = load("exif-orientation-6.jpg");
    let (seen, _) = all(&path, &asset, 640, &|_| false);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, 0);
    assert_eq!(
        (seen[0].1.width, seen[0].1.height),
        (48, 64),
        "upright, never upscaled"
    );
    let (seen, _) = all(&path, &asset, 640, &|_| true);
    assert!(seen.is_empty());
}

#[test]
fn cancel_and_break_stop_early() {
    let (path, asset) = load("face-pan-2s.mkv");
    let range = Time::ZERO..asset.info.duration.unwrap();
    let cancel = AtomicBool::new(true);
    let err = analysis_frames(
        &path,
        &asset,
        range.clone(),
        GRID,
        640,
        &|_| false,
        &cancel,
        &mut |_, _| ControlFlow::Continue(()),
    )
    .unwrap_err();
    assert_eq!(err.kind, MediaErrorKind::Cancelled);
    let mut count = 0;
    let stats = analysis_frames(
        &path,
        &asset,
        range,
        GRID,
        640,
        &|_| false,
        &AtomicBool::new(false),
        &mut |_, _| {
            count += 1;
            if count == 3 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    )
    .unwrap();
    assert_eq!((count, stats.visited), (3, 3));
}

#[test]
fn the_face_fixture_gives_30_pictures_at_640_x_360() {
    let (path, asset) = load("face-pan-2s.mkv");
    let (seen, _) = all(&path, &asset, 640, &|_| false);
    assert_eq!(seen.len(), 30);
    assert!(seen.iter().all(|(_, p)| (p.width, p.height) == (640, 360)));
}

/// Backward analysis visits the forward grid indices in reverse, with no gap or duplicate at the
/// chunk borders, and stops on break and cancel.
#[test]
fn backward_analysis_visits_the_forward_grid_in_reverse() {
    use engine::media::analysis::analysis_frames_backward;
    let (path, asset) = load("numbered-gop.mp4");
    let (forward, _) = all(&path, &asset, 64, &|_| false);
    let range = Time::ZERO..asset.info.duration.unwrap();
    let mut backward = Vec::new();
    // A chunk of 0.3 s: several chunks over the clip.
    let stats = analysis_frames_backward(
        &path,
        &asset,
        range.clone(),
        GRID,
        64,
        Time::from_flicks(app_core::FLICKS_PER_SECOND * 3 / 10),
        &AtomicBool::new(false),
        &mut |picture| number(picture),
        &mut |k, n| {
            backward.push((k, n));
            ControlFlow::Continue(())
        },
    )
    .unwrap();
    let mut expected: Vec<(i64, u32)> = forward.iter().map(|(k, p)| (*k, number(p))).collect();
    expected.reverse();
    assert_eq!(backward, expected);
    assert!(stats.seeks >= 2, "{stats:?}");

    let mut count = 0;
    analysis_frames_backward(
        &path,
        &asset,
        range.clone(),
        GRID,
        64,
        Time::from_seconds(1),
        &AtomicBool::new(false),
        &mut |_| (),
        &mut |_, ()| {
            count += 1;
            if count == 4 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    )
    .unwrap();
    assert_eq!(count, 4);
    let err = analysis_frames_backward(
        &path,
        &asset,
        range,
        GRID,
        64,
        Time::from_seconds(1),
        &AtomicBool::new(true),
        &mut |_| (),
        &mut |_, ()| ControlFlow::Continue(()),
    )
    .unwrap_err();
    assert_eq!(err.kind, MediaErrorKind::Cancelled);
}

/// Time, end and picture of every frame in `range`.
fn sources(
    path: &Path,
    asset: &MediaAsset,
    range: std::ops::Range<Time>,
) -> Vec<(Time, Time, RgbImage)> {
    let mut seen = Vec::new();
    source_frames(
        path,
        asset,
        range,
        64,
        &AtomicBool::new(false),
        &mut |frame| {
            seen.push((frame.time, frame.until, frame.picture.clone()));
            ControlFlow::Continue(())
        },
    )
    .unwrap();
    seen
}

/// Every frame ends where the next one starts, and together they fill `range`.
fn assert_fills(seen: &[(Time, Time, RgbImage)], range: &std::ops::Range<Time>) {
    assert_eq!(seen.first().unwrap().0, range.start);
    assert_eq!(seen.last().unwrap().1, range.end);
    for pair in seen.windows(2) {
        assert!(pair[0].0 < pair[1].0);
        assert_eq!(pair[0].1, pair[1].0);
    }
}

fn frames(n: i64) -> Time {
    Time::from_flicks(n * app_core::FLICKS_PER_SECOND / 30)
}

#[test]
fn every_source_frame_is_visited_once_from_the_middle_of_a_gop() {
    let (path, asset) = load("numbered-gop.mp4");
    // Frame 17 is five frames into its GOP; the range starts and ends inside a frame.
    let half = frames(1).flicks() / 2;
    let range = frames(17) + Time::from_flicks(half)..frames(40) + Time::from_flicks(half);
    let seen = sources(&path, &asset, range.clone());
    let numbers: Vec<u32> = seen.iter().map(|(_, _, picture)| number(picture)).collect();
    assert_eq!(numbers, (17..=40).collect::<Vec<_>>());
    assert_fills(&seen, &range);
    let off = (seen[1].0 - frames(18)).flicks().abs();
    assert!(off < app_core::FLICKS_PER_SECOND / 10_000, "{off}");
}

#[test]
fn source_frames_keep_a_variable_frame_rate() {
    // Frames 10 to 19 of 60 are missing.
    let (path, asset) = load("hevc-portrait-cw90-vfr.mov");
    let range = Time::ZERO..asset.info.duration.unwrap();
    let seen = sources(&path, &asset, range.clone());
    assert_eq!(seen.len(), 50);
    assert_fills(&seen, &range);
    let longest = seen
        .iter()
        .map(|(time, until, _)| (*until - *time).flicks())
        .max();
    let expected = frames(11).flicks();
    assert!((longest.unwrap() - expected).abs() < app_core::FLICKS_PER_SECOND / 500);

    let (path, asset) = load("vfr-audio-offset.ts");
    let range = Time::ZERO..asset.info.duration.unwrap();
    assert_fills(&sources(&path, &asset, range.clone()), &range);
}

#[test]
fn source_frames_stop_and_cancel_and_need_a_video() {
    let (path, asset) = load("numbered-gop.mp4");
    let range = Time::ZERO..frames(30);
    let mut count = 0;
    let stats = source_frames(
        &path,
        &asset,
        range.clone(),
        64,
        &AtomicBool::new(false),
        &mut |_| {
            count += 1;
            if count == 3 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    )
    .unwrap();
    assert_eq!((count, stats.visited), (3, 3));
    let go_on = &mut |_: engine::media::analysis::SourceFrame<'_>| ControlFlow::Continue(());
    let err = source_frames(
        &path,
        &asset,
        range.clone(),
        64,
        &AtomicBool::new(true),
        go_on,
    )
    .unwrap_err();
    assert_eq!(err.kind, MediaErrorKind::Cancelled);
    let (path, asset) = load("exif-orientation-6.jpg");
    let err = source_frames(&path, &asset, range, 64, &AtomicBool::new(false), go_on).unwrap_err();
    assert_eq!(err.kind, MediaErrorKind::UnsupportedFormat);
}

mod sampled {
    use engine::media::analysis::sampled_frames;

    use super::*;

    fn times(name: &str, points: std::ops::Range<u32>, interval: Time) -> Vec<(u32, Time)> {
        let (path, asset) = load(name);
        let mut seen = Vec::new();
        sampled_frames(
            &path,
            &asset,
            points,
            interval,
            (64, 64),
            &AtomicBool::new(false),
            &mut |k, time, picture| {
                assert_eq!((picture.width, picture.height), (64, 64));
                seen.push((k, time));
                ControlFlow::Continue(())
            },
        )
        .expect("sampled");
        seen
    }

    /// Every point got a picture shown at most half an interval before it. Which one depends on where
    /// the run began: a key frame, or the exact frame when decoding went on from the point before.
    fn assert_close(name: &str, points: std::ops::Range<u32>) {
        let interval = Time::from_flicks(app_core::FLICKS_PER_SECOND / 4);
        let seen = times(name, points.clone(), interval);
        let numbers: Vec<u32> = seen.iter().map(|s| s.0).collect();
        assert_eq!(numbers, points.collect::<Vec<_>>());
        for (k, time) in seen {
            let point = Time::from_flicks(interval.flicks() * i64::from(k));
            let back = (point - time).flicks();
            assert!(
                (0..=interval.flicks() / 2).contains(&back),
                "{name}: point {k} got the picture of {time:?}"
            );
        }
    }

    #[test]
    fn every_point_gets_a_picture_shown_at_most_half_an_interval_before() {
        assert_close("scene-cuts.mp4", 0..4);
        assert_close("numbered-gop.mp4", 0..4);
    }

    #[test]
    fn a_run_goes_on_from_any_point() {
        for from in 1..=4 {
            assert_close("numbered-gop.mp4", from..4);
        }
    }

    #[test]
    fn turned_videos_and_images_are_squeezed_too() {
        let interval = Time::from_seconds(2);
        assert_eq!(
            times("hevc-portrait-cw90-vfr.mov", 0..1, interval)[0].1,
            Time::ZERO
        );
        assert_eq!(
            times("exif-orientation-6.jpg", 0..1, interval),
            [(0, Time::ZERO)]
        );
        assert_eq!(times("image-grid.heic", 0..1, interval), [(0, Time::ZERO)]);
    }

    #[test]
    fn a_cancelled_run_stops() {
        let (path, asset) = load("numbered-gop.mp4");
        let result = sampled_frames(
            &path,
            &asset,
            0..4,
            Time::from_seconds(1),
            (64, 64),
            &AtomicBool::new(true),
            &mut |_, _, _| panic!("no picture after a cancel"),
        );
        assert_eq!(result.unwrap_err().kind, MediaErrorKind::Cancelled);
    }
}
