use super::*;

const W: u32 = 640;
const H: u32 = 360;

fn hash(seed: u32, x: i32, y: i32) -> f32 {
    let mut h = seed ^ (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca77);
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
    ((h ^ (h >> 15)) & 0xffff) as f32 / 65_535.0
}

/// Large shapes with details of about 20 pixels on them, as real pictures have both.
fn texture(seed: u32, x: f32, y: f32) -> f32 {
    20.0 + 105.0 * (noise(seed, x / 20.0, y / 20.0) + noise(seed + 1, x / 90.0, y / 90.0))
}

/// Smooth noise, 0..=1, one random value per unit.
fn noise(seed: u32, x: f32, y: f32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let (ax, ay) = (smooth(x - ix), smooth(y - iy));
    let at = |dx: i32, dy: i32| hash(seed, ix as i32 + dx, iy as i32 + dy);
    (at(0, 0) * (1.0 - ax) + at(1, 0) * ax) * (1.0 - ay)
        + (at(0, 1) * (1.0 - ax) + at(1, 1) * ax) * ay
}

/// The picture after `step`: the world point `p` is drawn at `e^s R p + d`. A foreground square moves
/// by `foreground` pixels on its own.
fn picture(step: MotionStep, foreground: Option<f32>) -> GreyImage {
    let (w, h) = (W as f32, H as f32);
    let (sin, cos) = step.angle.sin_cos();
    let k = (-step.ln_scale).exp();
    let data = (0..H)
        .flat_map(|y| (0..W).map(move |x| (x as f32 + 0.5, y as f32 + 0.5)))
        .map(|(x, y)| {
            if let Some(moved) = foreground {
                let u = x - 200.0 - moved;
                if (0.0..200.0).contains(&u) && (100.0..280.0).contains(&y) {
                    return texture(99, u, y).round() as u8;
                }
            }
            let (x, y) = (x - w / 2.0 - step.dx * h, y - h / 2.0 - step.dy * h);
            let (u, v) = (k * (cos * x + sin * y), k * (cos * y - sin * x));
            texture(7, u + 1000.0, v + 1000.0).round() as u8
        })
        .collect();
    GreyImage {
        width: W,
        height: H,
        data,
    }
}

fn measured(a: &GreyImage, b: &GreyImage) -> Option<MotionStep> {
    let mut estimator = MotionEstimator::new();
    assert_eq!(estimator.push(a), None, "nothing before the first frame");
    estimator.push(b)
}

const STILL: MotionStep = MotionStep {
    dx: 0.0,
    dy: 0.0,
    angle: 0.0,
    ln_scale: 0.0,
};

fn assert_close(found: MotionStep, step: MotionStep) {
    let h = H as f32;
    let off = ((found.dx - step.dx) * h).hypot((found.dy - step.dy) * h);
    assert!(off < 0.1, "{off} px: {found:?} for {step:?}");
    let turn = (found.angle - step.angle).to_degrees().abs();
    assert!(turn < 0.02, "{turn} degrees: {found:?} for {step:?}");
    assert!(
        (found.ln_scale - step.ln_scale).abs() < 5e-4,
        "{found:?} for {step:?}"
    );
}

#[test]
fn known_motions_are_measured() {
    let before = picture(STILL, None);
    for (dx, dy, angle, ln_scale) in [
        (0.0, 0.0, 0.0, 0.0),
        (0.0007, -0.0004, 0.0, 0.0),
        (0.02, 0.013, 0.004, 0.0),
        (-0.06, 0.08, -0.02, 0.01),
        (0.12, -0.03, 0.03, -0.02),
    ] {
        let step = MotionStep {
            dx,
            dy,
            angle,
            ln_scale,
        };
        let found = measured(&before, &picture(step, None)).expect("measured");
        assert_close(found, step);
    }
}

#[test]
fn a_moving_foreground_and_a_change_of_light_are_not_the_camera() {
    let step = MotionStep {
        dx: 0.01,
        dy: -0.015,
        angle: 0.005,
        ln_scale: 0.0,
    };
    let mut after = picture(step, Some(15.0));
    for v in &mut after.data {
        *v = v.saturating_add(8);
    }
    assert_close(measured(&picture(STILL, Some(0.0)), &after).unwrap(), step);
}

#[test]
fn pictures_without_a_common_motion_are_not_measured() {
    let textured = picture(STILL, None);
    let flat = |v| GreyImage {
        width: W,
        height: H,
        data: vec![v; (W * H) as usize],
    };
    assert_eq!(measured(&flat(0), &flat(0)), None);
    assert_eq!(measured(&textured, &flat(128)), None);
    // Another scene.
    let mut other = textured.clone();
    for (i, v) in other.data.iter_mut().enumerate() {
        let (x, y) = (i as u32 % W, i as u32 / W);
        *v = texture(1234, x as f32, y as f32) as u8;
    }
    assert_eq!(measured(&textured, &other), None);
    // Detail in one corner only: nothing tells a turn from a shift.
    let corner = |shift: f32| {
        let mut picture = flat(100);
        for y in 0..100u32 {
            for x in 0..160u32 {
                picture.data[(y * W + x) as usize] = texture(7, x as f32 - shift, y as f32) as u8;
            }
        }
        picture
    };
    assert_eq!(measured(&corner(0.0), &corner(3.0)), None);
}

/// `cargo test -p vision --release -- --ignored --nocapture motion_timing`
#[test]
#[ignore = "timing"]
fn motion_timing() {
    let step = MotionStep {
        dx: 0.02,
        dy: 0.013,
        ..STILL
    };
    let frames = [picture(STILL, None), picture(step, None)];
    let mut estimator = MotionEstimator::new();
    let started = std::time::Instant::now();
    for k in 0..100 {
        estimator.push(&frames[k % 2]);
    }
    println!("{:?} a frame", started.elapsed() / 100);
}
