use super::*;

const W: u32 = 192;
const H: u32 = 108;
const FRAME: i64 = FLICKS_PER_SECOND / 30;

fn hash(seed: u32, x: i32, y: i32) -> f32 {
    let mut h = seed ^ (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca77);
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
    ((h ^ (h >> 15)) & 0xffff) as f32 / 65_535.0
}

/// A textured scene of its own colours, seen from `(x, y)` (pixels), `light` added.
fn scene(seed: u32, (ox, oy): (f32, f32), light: f32) -> Vec<u8> {
    let tint = [hash(seed, 1, 0), hash(seed, 2, 0), hash(seed, 3, 0)];
    let mut rgb = Vec::with_capacity((W * H * 3) as usize);
    for y in 0..H {
        for x in 0..W {
            let (cx, cy) = ((x as f32 + ox) / 16.0, (y as f32 + oy) / 16.0);
            let (ix, iy) = (cx.floor(), cy.floor());
            let (ax, ay) = (cx - ix, cy - iy);
            let at = |dx: i32, dy: i32| hash(seed, ix as i32 + dx, iy as i32 + dy);
            let v = (at(0, 0) * (1.0 - ax) + at(1, 0) * ax) * (1.0 - ay)
                + (at(0, 1) * (1.0 - ax) + at(1, 1) * ax) * ay;
            for t in tint {
                rgb.push(((0.25 + 0.75 * t) * v * 235.0 + 10.0 + light).clamp(0.0, 255.0) as u8);
            }
        }
    }
    rgb
}

/// The indices of the cuts in `frames` at 30 fps.
fn cuts(frames: impl IntoIterator<Item = Vec<u8>>) -> Vec<i64> {
    let mut detector = SceneDetector::new();
    for (k, rgb) in frames.into_iter().enumerate() {
        detector.push(Time(k as i64 * FRAME), &rgb, W, H);
    }
    let found = detector.finish();
    found.iter().map(|t| t.flicks() / FRAME).collect()
}

#[test]
fn cuts_are_found_on_the_first_frame_of_the_new_scene() {
    let frames = (0..120).map(|k| {
        let seed = match k {
            0..40 => 1,
            40..75 => 2,
            _ => 3,
        };
        scene(seed, (k as f32, 0.0), 0.0)
    });
    assert_eq!(cuts(frames), [40, 75]);
}

#[test]
fn a_cut_right_at_an_end_counts() {
    let frames = (0..40).map(|k| scene(if (2..38).contains(&k) { 1 } else { 2 }, (0.0, 0.0), 0.0));
    assert_eq!(cuts(frames), [2, 38]);
}

#[test]
fn pans_shake_and_fades_are_no_cuts() {
    let pan = (0..60).map(|k| scene(5, (k as f32 * 14.0, 0.0), 0.0));
    assert_eq!(cuts(pan), [0; 0]);
    let shake = (0..60).map(|k| {
        let k = k as f32;
        scene(6, ((k * 1.9).sin() * 12.0, (k * 2.7).cos() * 12.0), 0.0)
    });
    assert_eq!(cuts(shake), [0; 0]);
    let fade = (0..60).map(|k| scene(7, (0.0, 0.0), -4.0 * k as f32));
    assert_eq!(cuts(fade), [0; 0]);
    let still = (0..60).map(|_| scene(8, (0.0, 0.0), 0.0));
    assert_eq!(cuts(still), [0; 0]);
}

#[test]
fn a_flash_is_no_cut_but_a_cut_near_it_is() {
    for length in 1..=3 {
        let flash = (0..60).map(|k| {
            let light = if (30..30 + length).contains(&k) {
                200.0
            } else {
                0.0
            };
            scene(9, (k as f32, 0.0), light)
        });
        assert_eq!(cuts(flash), [0; 0], "{length} frames");
    }
    let both = (0..90).map(|k| {
        let light = if k == 20 { 200.0 } else { 0.0 };
        scene(if k < 50 { 9 } else { 10 }, (k as f32, 0.0), light)
    });
    assert_eq!(cuts(both), [50]);
}

#[test]
fn scenes_shorter_than_half_a_second_are_not_split_off() {
    let frames =
        (0..90).map(|k| scene(if (40..48).contains(&k) { 12 } else { 11 }, (0.0, 0.0), 0.0));
    assert_eq!(cuts(frames).len(), 1);
}

#[test]
fn slow_and_uneven_frames_work_and_bad_buffers_are_ignored() {
    let mut detector = SceneDetector::new();
    let times = [0.0, 0.1, 0.5, 2.5, 2.6, 5.0, 5.1];
    for (i, seconds) in times.into_iter().enumerate() {
        let time = Time((seconds * FLICKS_PER_SECOND as f64) as i64);
        detector.push(
            time,
            &scene(if i < 3 { 1 } else { 2 }, (0.0, 0.0), 0.0),
            W,
            H,
        );
        detector.push(time, &[0; 5], W, H);
    }
    let cut = Time((2.5 * FLICKS_PER_SECOND as f64) as i64);
    assert_eq!(detector.finish(), [cut]);
    assert!(SceneDetector::new().finish().is_empty());
}

#[test]
fn a_glance_tells_another_picture_from_the_same_one() {
    let see = |seed, x, light| Glance::new(&scene(seed, (x, 0.0), light), W, H).unwrap();
    let first = see(1, 0.0, 0.0);
    assert_eq!(first.distance(&first), 0.0);
    let near = first.distance(&see(1, 4.0, 2.0));
    let far = first.distance(&see(2, 0.0, 0.0));
    assert!(near < 0.15 && 0.15 < far && far <= 2.0, "{near} {far}");
    assert!(Glance::new(&[0; 5], 1, 1).is_none());
    assert!(Glance::new(&[], 0, 0).is_none());
}
