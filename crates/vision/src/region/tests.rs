use super::*;

const W: u32 = 320;
const H: u32 = 240;

/// A deterministic pseudo-random generator (SplitMix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Value noise: a `n x n` grid of random values, bilinear in between, over `0..1`.
struct Noise {
    n: usize,
    values: Vec<f32>,
}

impl Noise {
    fn new(seed: u64, n: usize, low: f32, high: f32) -> Self {
        let mut rng = Rng(seed);
        let values = (0..n * n)
            .map(|_| low + (high - low) * rng.unit())
            .collect();
        Self { n, values }
    }

    fn at(&self, u: f32, v: f32) -> f32 {
        let m = (self.n - 1) as f32;
        let (x, y) = (u.clamp(0.0, 1.0) * m, v.clamp(0.0, 1.0) * m);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.n - 1), (y0 + 1).min(self.n - 1));
        let (ax, ay) = (x - x0 as f32, y - y0 as f32);
        let g = |x: usize, y: usize| self.values[y * self.n + x];
        (g(x0, y0) * (1.0 - ax) + g(x1, y0) * ax) * (1.0 - ay)
            + (g(x0, y1) * (1.0 - ax) + g(x1, y1) * ax) * ay
    }
}

/// The object: a textured square of `side` pixels centred at `(cx, cy)`, grey values times `gain`.
#[derive(Clone, Copy)]
struct Object {
    cx: f32,
    cy: f32,
    side: f32,
    gain: f32,
}

/// A frame: a low-contrast textured background, the object, and an optional flat occluder
/// rectangle `(x0, y0, x1, y1)`.
fn frame(object: Option<Object>, occluder: Option<(f32, f32, f32, f32)>) -> GreyImage {
    let background = Noise::new(7, 41, 90.0, 150.0);
    let texture = Noise::new(11, 13, 10.0, 245.0);
    let mut data = Vec::with_capacity((W * H) as usize);
    for y in 0..H {
        for x in 0..W {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut v = background.at(px / W as f32, py / H as f32);
            if let Some(o) = object {
                let (u, w) = ((px - o.cx) / o.side + 0.5, (py - o.cy) / o.side + 0.5);
                if (0.0..1.0).contains(&u) && (0.0..1.0).contains(&w) {
                    v = texture.at(u, w) * o.gain;
                }
            }
            if let Some((x0, y0, x1, y1)) = occluder
                && px >= x0
                && px < x1
                && py >= y0
                && py < y1
            {
                v = 128.0;
            }
            data.push(v.round().clamp(0.0, 255.0) as u8);
        }
    }
    GreyImage {
        width: W,
        height: H,
        data,
    }
}

fn region_of(o: Object) -> Region {
    Region {
        center: Vec2 {
            x: o.cx / W as f32,
            y: o.cy / H as f32,
        },
        size: Vec2 {
            x: o.side / W as f32,
            y: o.side / H as f32,
        },
    }
}

/// Runs a tracker over `path` (the first object starts it); returns per-frame steps.
fn run(path: &[Object]) -> Vec<Step> {
    let mut tracker = RegionTracker::new(
        &frame(Some(path[0]), None),
        region_of(path[0]),
        RegionTrackerOptions::default(),
    )
    .expect("starts");
    path[1..]
        .iter()
        .map(|o| tracker.step(&frame(Some(*o), None)))
        .collect()
}

/// Pixel errors of the found centres against `path[1..]`.
fn errors(path: &[Object], steps: &[Step]) -> Vec<f32> {
    path[1..]
        .iter()
        .zip(steps)
        .map(|(o, s)| match s {
            Step::Found { region, .. } => {
                let (x, y) = (region.center.x * W as f32, region.center.y * H as f32);
                (x - o.cx).hypot(y - o.cy)
            }
            other => panic!("not found: {other:?}"),
        })
        .collect()
}

fn object(cx: f32, cy: f32) -> Object {
    Object {
        cx,
        cy,
        side: 60.0,
        gain: 1.0,
    }
}

#[test]
fn follows_a_translation_within_half_a_pixel() {
    let path: Vec<Object> = (0..30)
        .map(|i| object(60.0 + 4.0 * i as f32, 100.0 + 1.5 * i as f32))
        .collect();
    let errors = errors(&path, &run(&path));
    let mean = errors.iter().sum::<f32>() / errors.len() as f32;
    let max = errors.iter().copied().fold(0.0, f32::max);
    assert!(mean <= 0.5 && max <= 1.5, "mean {mean}, max {max}");
}

#[test]
fn follows_a_circle() {
    let path: Vec<Object> = (0..40)
        .map(|i| {
            let a = i as f32 * std::f32::consts::TAU / 40.0;
            object(160.0 + 60.0 * a.cos(), 120.0 + 50.0 * a.sin())
        })
        .collect();
    let errors = errors(&path, &run(&path));
    let mean = errors.iter().sum::<f32>() / errors.len() as f32;
    let max = errors.iter().copied().fold(0.0, f32::max);
    assert!(mean <= 0.5 && max <= 1.5, "mean {mean}, max {max}");
}

#[test]
fn follows_a_growing_object_within_five_percent() {
    let path: Vec<Object> = (0..31)
        .map(|i| Object {
            side: 60.0 * 1.01f32.powi(i),
            ..object(160.0, 120.0)
        })
        .collect();
    let steps = run(&path);
    let Step::Found { region, .. } = steps[steps.len() - 1] else {
        panic!("lost: {steps:?}");
    };
    let side = region.size.x * W as f32;
    let expected = path[path.len() - 1].side;
    assert!(
        (side - expected).abs() <= 0.05 * expected,
        "{side} vs {expected}"
    );
}

/// Side of an object that comes closer at a constant speed: `a` at `t = 0`, `b` at `t = 1`.
fn approach(a: f32, b: f32, t: f32) -> f32 {
    a / (1.0 - t * (1.0 - a / b))
}

/// Every step finds the box, its side within `tolerance` of the truth and its centre within
/// `tolerance` of the side.
fn assert_follows(path: &[Object], tolerance: f32) {
    for (i, (o, step)) in path[1..].iter().zip(run(path)).enumerate() {
        let Step::Found { region, .. } = step else {
            panic!("step {i}: {step:?}");
        };
        let side = region.size.x * W as f32;
        let (x, y) = (region.center.x * W as f32, region.center.y * H as f32);
        let off = (x - o.cx).hypot(y - o.cy);
        assert!(
            (side - o.side).abs() <= tolerance * o.side && off <= tolerance * o.side,
            "step {i}: side {side} vs {}, centre off by {off}",
            o.side
        );
    }
}

/// Task 0776: a far object that drives up to the camera. The box used to grow at most 2 % per
/// frame, and its templates kept the few pixels of the first frame.
#[test]
fn follows_an_object_that_comes_eight_times_closer() {
    let path: Vec<Object> = (0..90)
        .map(|i| {
            let t = i as f32 / 89.0;
            Object {
                side: approach(24.0, 200.0, t),
                ..object(130.0 + 30.0 * t, 110.0 + 10.0 * t)
            }
        })
        .collect();
    assert_follows(&path, 0.1);
}

#[test]
fn follows_an_object_that_drives_away() {
    let path: Vec<Object> = (0..90)
        .map(|i| {
            let t = i as f32 / 89.0;
            Object {
                side: approach(24.0, 200.0, 1.0 - t),
                ..object(160.0 - 30.0 * t, 120.0 - 10.0 * t)
            }
        })
        .collect();
    assert_follows(&path, 0.1);
}

#[test]
fn follows_an_object_that_outgrows_the_picture() {
    let path: Vec<Object> = (0..90)
        .map(|i| {
            let t = i as f32 / 89.0;
            Object {
                side: approach(40.0, 400.0, t),
                ..object(160.0 + 30.0 * t, 120.0)
            }
        })
        .collect();
    assert_follows(&path, 0.12);
}

#[test]
fn a_weak_match_far_from_the_prediction_is_not_enough() {
    let start = object(160.0, 120.0);
    let options = RegionTrackerOptions::default();
    let tracker = RegionTracker::new(&frame(Some(start), None), region_of(start), options).unwrap();
    let needed = |dx: f32| tracker.needed_score((160.0 + dx, 120.0), (160.0, 120.0));
    assert_eq!(needed(0.0), options.lost_score);
    assert!(needed(30.0) > options.lost_score && needed(30.0) < options.update_score);
    assert!((needed(200.0) - options.update_score).abs() < 1e-6);
}

#[test]
fn a_brightness_ramp_does_not_lose_it() {
    let path: Vec<Object> = (0..30)
        .map(|i| Object {
            gain: 0.8 + 0.4 * i as f32 / 29.0,
            ..object(80.0 + 3.0 * i as f32, 120.0)
        })
        .collect();
    let steps = run(&path);
    assert!(
        steps.iter().all(|s| matches!(s, Step::Found { .. })),
        "{steps:?}"
    );
}

#[test]
fn a_short_occlusion_is_bridged() {
    let start = object(80.0, 120.0);
    let mut tracker = RegionTracker::new(
        &frame(Some(start), None),
        region_of(start),
        RegionTrackerOptions::default(),
    )
    .unwrap();
    let mut steps = Vec::new();
    for i in 1..30 {
        let o = object(80.0 + 3.0 * i as f32, 120.0);
        let occluder = (10..15)
            .contains(&i)
            .then_some((0.0, 60.0, W as f32, 180.0));
        steps.push(tracker.step(&frame(Some(o), occluder)));
    }
    assert!(steps[9..14].iter().all(|s| *s == Step::Missed), "{steps:?}");
    let Step::Found { region, .. } = steps[steps.len() - 1] else {
        panic!("not recovered: {steps:?}");
    };
    assert!((region.center.x * W as f32 - (80.0 + 3.0 * 29.0)).abs() < 1.5);
}

#[test]
fn a_vanished_object_is_lost_after_max_misses() {
    let start = object(160.0, 120.0);
    let options = RegionTrackerOptions::default();
    let mut tracker =
        RegionTracker::new(&frame(Some(start), None), region_of(start), options).unwrap();
    let empty = frame(None, None);
    let steps: Vec<Step> = (0..options.max_misses)
        .map(|_| tracker.step(&empty))
        .collect();
    assert!(steps[..steps.len() - 1].iter().all(|s| *s == Step::Missed));
    assert_eq!(steps[steps.len() - 1], Step::Lost);
}

#[test]
fn an_object_leaving_the_picture_is_lost() {
    let path: Vec<Object> = (0..40)
        .map(|i| object(200.0 + 8.0 * i as f32, 120.0))
        .collect();
    let steps = run(&path);
    assert!(steps.contains(&Step::Lost), "{steps:?}");
    // It is followed until it reaches the edge.
    assert!(matches!(steps[5], Step::Found { .. }));
}

#[test]
fn flat_and_tiny_boxes_do_not_start() {
    let flat = frame(None, Some((0.0, 0.0, W as f32, H as f32)));
    let region = region_of(object(160.0, 120.0));
    assert_eq!(
        RegionTracker::new(&flat, region, RegionTrackerOptions::default()).unwrap_err(),
        StartError::NoDetail
    );
    let tiny = Region {
        size: Vec2 {
            x: 8.0 / W as f32,
            y: 8.0 / H as f32,
        },
        ..region
    };
    assert_eq!(
        RegionTracker::new(
            &frame(Some(object(160.0, 120.0)), None),
            tiny,
            Default::default()
        )
        .unwrap_err(),
        StartError::TooSmall
    );
}

#[test]
fn tracking_is_deterministic() {
    let path: Vec<Object> = (0..15)
        .map(|i| object(80.0 + 5.0 * i as f32, 120.0))
        .collect();
    assert_eq!(run(&path), run(&path));
}

#[test]
fn grey_from_rgb_checks_the_buffer() {
    assert!(GreyImage::from_rgb(&[0; 5], 1, 2).is_err());
    let grey = GreyImage::from_rgb(&[255, 255, 255, 255, 0, 0], 2, 1).unwrap();
    assert_eq!(grey.data, [255, 76]);
}

fn r(x: f32) -> Region {
    Region {
        center: Vec2 { x, y: 0.5 },
        size: Vec2 { x: 0.1, y: 0.1 },
    }
}

#[test]
fn finishing_merges_fills_smooths_and_thins() {
    let step = Time::from_flicks(app_core::FLICKS_PER_SECOND / 30);
    let at = |k: i64| Time::from_flicks(k * step.flicks() + 1_000);
    // Backward newest first: -1, -2, -3; forward 1, 2, (3 missed), 4..=60.
    let backward = [(at(-1), r(0.49)), (at(-2), r(0.48)), (at(-3), r(0.47))];
    let forward: Vec<(Time, Region)> = (1..=60)
        .filter(|&k| k != 3)
        .map(|k| (at(k), r(0.5 + 0.01 * k as f32)))
        .collect();
    let track = finish_region_track((at(0), r(0.5)), &backward, &forward, step);
    assert!(track.check());
    assert_eq!(track.span(), (at(-3), at(60)));
    // A straight path thins to few samples (the gap rule keeps one per second at most apart).
    assert!(track.samples.len() <= 6, "{}", track.samples.len());
    let (center, _) = track.value_at(at(3));
    assert!((center.x - 0.53).abs() < 0.002, "{}", center.x);
}
