use app_core::faces::NOSE_TIP;

use super::*;

fn moved(points: &Points, by: f32) -> Points {
    points.map(|p| Vec2 {
        x: p.x + by,
        y: p.y,
    })
}

/// A face 0.2 wide in the middle, looking here.
fn shape() -> Points {
    std::array::from_fn(|n| {
        let angle = n as f32 / OVAL.len() as f32 * std::f32::consts::TAU;
        if OVAL.contains(&n) {
            Vec2 {
                x: 0.5 + 0.1 * angle.sin(),
                y: 0.5 - 0.1 * angle.cos(),
            }
        } else {
            Vec2 { x: 0.5, y: 0.5 }
        }
    })
}

fn run(frames: Vec<(bool, Option<(u64, Points)>)>) -> Vec<ScannedFrame> {
    let mut window = Window::default();
    let mut out = Vec::new();
    for (n, (cut, face)) in frames.into_iter().enumerate() {
        let mut faces: [Option<(u64, Box<Points>)>; MAX_FACES] = Default::default();
        faces[1] = face.map(|(id, points)| (id, Box::new(points)));
        let time = Time(n as i64);
        out.extend(window.push(Seen { time, cut, faces }, 1.0));
    }
    out.extend(window.finish());
    out
}

fn weight(frame: &ScannedFrame) -> f32 {
    frame.faces[1].as_ref().map_or(0.0, |face| face.weight)
}

#[test]
fn every_frame_comes_out_once_and_a_face_that_goes_fades() {
    let frames = (0..30).map(|n| (false, (n < 15).then(|| (7, shape()))));
    let out = run(frames.collect());
    assert!(out.iter().map(|f| f.time.0).eq(0..30));
    assert_eq!((weight(&out[0]), weight(&out[10])), (1.0, 1.0));
    assert!((11..19).all(|n| weight(&out[n]) < weight(&out[n - 1])));
    assert_eq!(weight(&out[19]), 0.0);
}

#[test]
fn nothing_is_mixed_or_faded_across_a_cut() {
    let frames = (0..20).map(|n| {
        let by = if n < 10 { 0.0 } else { 0.004 };
        (n == 10, Some((n / 10, moved(&shape(), by))))
    });
    let out = run(frames.collect());
    assert!(out.iter().all(|f| weight(f) == 1.0));
    let x = |n: usize| out[n].faces[1].as_ref().unwrap().points[NOSE_TIP].x;
    assert!((x(9) - 0.5).abs() < 1e-6 && (x(10) - 0.504).abs() < 1e-6);
}

#[test]
fn jitter_is_steadied_and_motion_is_not() {
    let jitter = run((0..20)
        .map(|n| {
            (
                false,
                Some((
                    1,
                    moved(&shape(), if n % 2 == 0 { 0.0005 } else { -0.0005 }),
                )),
            )
        })
        .collect());
    let motion = run((0..20)
        .map(|n| (false, Some((1, moved(&shape(), n as f32 * 0.02)))))
        .collect());
    let x = |out: &[ScannedFrame], n: usize| out[n].faces[1].as_ref().unwrap().points[NOSE_TIP].x;
    assert!((x(&jitter, 10) - 0.5).abs() < 0.0002);
    assert!((x(&motion, 10) - 0.7).abs() < 1e-4);
}

#[test]
fn a_face_in_profile_has_no_weight() {
    let mut points = shape();
    points[NOSE_BRIDGE] = points[8];
    assert_eq!(weight(&run(vec![(false, Some((1, points)))])[0]), 0.0);
}
