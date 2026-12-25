//! The region tracker on the committed `face-pan-2s.mkv` (decoded through `engine`, both
//! directions from the middle), and its per-step timing (ignored; release build):
//!
//! `cargo test -p vision --release --test region -- --ignored --nocapture region_timing`

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use app_core::media::MediaPath;
use app_core::{MediaAsset, Time, Vec2};
use engine::media::analysis::{analysis_frames, analysis_frames_backward};
use engine::media::picture::RgbImage;
use vision::{GreyImage, Region, RegionTracker, RegionTrackerOptions, Step, finish_region_track};

const FRAME: Time = Time::from_flicks(app_core::FLICKS_PER_SECOND / 30);

fn fixture() -> (PathBuf, MediaAsset) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../engine/tests/fixtures/media/face-pan-2s.mkv");
    let probed = engine::media::probe(&path).unwrap();
    let asset = MediaAsset {
        id: app_core::MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: engine::media::fingerprint(&path).unwrap(),
        info: probed.info,
    };
    (path, asset)
}

fn grey(picture: &RgbImage) -> GreyImage {
    GreyImage::from_rgb(&picture.data, picture.width, picture.height).unwrap()
}

/// The head's centre x in the 320-px source at `t` seconds: the 90-px crop's left edge moves
/// `10 + 105 t` (`generate.sh`).
fn head_x(t: f64) -> f64 {
    55.0 + 105.0 * t
}

/// Distance of `x` from the head at grid time `t`. Matroska stores milliseconds, so a frame's
/// timestamp can fall just after its grid point and the picture there is the previous frame:
/// either frame counts.
fn head_error(x: f64, t: f64) -> f64 {
    (x - head_x(t))
        .abs()
        .min((x - head_x(t - 1.0 / 30.0)).abs())
}

#[test]
fn follows_the_panning_head_both_ways_from_the_middle() {
    let (path, asset) = fixture();
    let duration = asset.info.duration.unwrap();
    let cancel = AtomicBool::new(false);
    let start_k = 30;
    let start_t = Time::from_flicks(start_k * FRAME.flicks());
    // Box on the head at 1.0 s: centre (160 + 0, 90) of 320 x 180, 90 px wide.
    let region = Region {
        center: Vec2 {
            x: (head_x(1.0) / 320.0) as f32,
            y: 0.5,
        },
        size: Vec2 {
            x: 90.0 / 320.0,
            y: 90.0 / 180.0,
        },
    };
    let mut start_frame = None;
    let mut forward_frames = Vec::new();
    analysis_frames(
        &path,
        &asset,
        start_t..duration,
        FRAME,
        960,
        &|_| false,
        &cancel,
        &mut |k, picture| {
            if k == start_k {
                start_frame = Some(grey(picture));
            } else {
                forward_frames.push((k, grey(picture)));
            }
            ControlFlow::Continue(())
        },
    )
    .unwrap();
    let start_frame = start_frame.expect("the start frame");
    let options = RegionTrackerOptions::default();
    let mut forward = Vec::new();
    let mut tracker = RegionTracker::new(&start_frame, region, options).unwrap();
    for (k, frame) in &forward_frames {
        match tracker.step(frame) {
            Step::Found { region, .. } => {
                forward.push((Time::from_flicks(k * FRAME.flicks()), region))
            }
            Step::Missed => {}
            Step::Lost => break,
        }
    }
    let mut backward = Vec::new();
    let mut tracker = RegionTracker::new(&start_frame, region, options).unwrap();
    analysis_frames_backward(
        &path,
        &asset,
        Time::ZERO..start_t,
        FRAME,
        960,
        Time::from_seconds(2),
        &cancel,
        &mut grey,
        &mut |k, frame| match tracker.step(&frame) {
            Step::Found { region, .. } => {
                backward.push((Time::from_flicks(k * FRAME.flicks()), region));
                ControlFlow::Continue(())
            }
            Step::Missed => ControlFlow::Continue(()),
            Step::Lost => ControlFlow::Break(()),
        },
    )
    .unwrap();
    assert!(forward.len() >= 27, "forward {}", forward.len());
    assert!(backward.len() >= 28, "backward {}", backward.len());
    for (t, r) in backward.iter().chain(&forward) {
        let x = f64::from(r.center.x) * 320.0;
        let error = head_error(x, t.as_seconds_f64());
        assert!(error <= 3.0, "{t:?}: {x}, error {error}");
    }
    let track = finish_region_track((start_t, region), &backward, &forward, FRAME);
    assert!(track.check());
    let (first, last) = track.span();
    assert!(first <= Time::from_flicks(2 * FRAME.flicks()), "{first:?}");
    assert!(last >= Time::from_flicks(57 * FRAME.flicks()), "{last:?}");
    for k in [5, 20, 45] {
        let t = Time::from_flicks(k * FRAME.flicks());
        let (center, _) = track.value_at(t);
        let x = f64::from(center.x) * 320.0;
        assert!(head_error(x, t.as_seconds_f64()) <= 3.0, "{k}: {x}");
    }
}

/// A textured 960 x 540 frame with fine detail (4-px blocks of hashed grey), shifted by `dx`.
fn textured(dx: i64) -> GreyImage {
    let (w, h) = (960u32, 540u32);
    let mut data = Vec::with_capacity((w * h) as usize);
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let (bx, by) = ((x - dx).div_euclid(4), y.div_euclid(4));
            let mut z = (bx as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                ^ (by as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z ^= z >> 29;
            z = z.wrapping_mul(0x94d0_49bb_1331_11eb);
            data.push((z >> 56) as u8);
        }
    }
    GreyImage {
        width: w,
        height: h,
        data,
    }
}

/// Budget §5.4: `RegionTracker::step` on 960 x 540 with a 200 x 200 and a 40 x 15 box, at most
/// 3 ms each in a release build.
#[test]
#[ignore = "timing needs a release build: cargo test -p vision --release --test region -- --ignored --nocapture region_timing"]
fn region_timing() {
    let frames: Vec<GreyImage> = (0..31).map(|i| textured(3 * i)).collect();
    for (w, h) in [(200.0f32, 200.0f32), (40.0, 15.0)] {
        let region = Region {
            center: Vec2 { x: 0.4, y: 0.5 },
            size: Vec2 {
                x: w / 960.0,
                y: h / 540.0,
            },
        };
        let mut tracker =
            RegionTracker::new(&frames[0], region, RegionTrackerOptions::default()).unwrap();
        let started = Instant::now();
        let mut found = 0;
        for frame in &frames[1..] {
            if matches!(tracker.step(frame), Step::Found { .. }) {
                found += 1;
            }
        }
        let each = started.elapsed() / 30;
        println!("region step {w} x {h} box: {each:?} per frame, {found}/30 found");
        assert!(found >= 28, "{found}");
        assert!(each <= Duration::from_millis(3), "{each:?}");
    }
}

/// The same budget while the box grows from 40 to 400 pixels (task 0776): the step cost must not
/// follow the size of the object.
#[test]
#[ignore = "timing needs a release build: cargo test -p vision --release --test region -- --ignored --nocapture region_timing"]
fn region_timing_of_a_growing_object() {
    let base = textured(0);
    let side = |i: usize| 40.0f32 * 10f32.powf(i as f32 / 60.0);
    // The picture zoomed about its centre.
    let zoomed = |zoom: f32| {
        let (w, h) = (base.width as usize, base.height as usize);
        let at = |v: usize, n: usize| {
            let c = n as f32 / 2.0;
            ((c + (v as f32 + 0.5 - c) / zoom) as usize).min(n - 1)
        };
        let data = (0..w * h)
            .map(|i| base.data[at(i / w, h) * w + at(i % w, w)])
            .collect();
        GreyImage {
            data,
            ..base.clone()
        }
    };
    let region = Region {
        center: Vec2 { x: 0.5, y: 0.5 },
        size: Vec2 {
            x: side(0) / 960.0,
            y: side(0) / 540.0,
        },
    };
    let mut tracker =
        RegionTracker::new(&zoomed(1.0), region, RegionTrackerOptions::default()).unwrap();
    let mut spent = Duration::ZERO;
    let mut last = 0.0;
    for i in 1..=60 {
        let frame = zoomed(side(i) / side(0));
        let started = Instant::now();
        let step = tracker.step(&frame);
        spent += started.elapsed();
        let Step::Found { region, .. } = step else {
            panic!("{i}: {step:?}");
        };
        last = region.size.x * 960.0;
    }
    let each = spent / 60;
    println!("region step 40 -> 400 box: {each:?} per frame, last side {last}");
    assert!((last - 400.0).abs() <= 40.0, "{last}");
    assert!(each <= Duration::from_millis(3), "{each:?}");
}
