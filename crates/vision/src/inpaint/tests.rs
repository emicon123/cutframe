use super::*;
use crate::GreyImage;

const W: usize = 320;
const H: usize = 180;
const FRAMES: usize = 60;

/// A world of soft random shapes, larger than the picture.
fn world(x: f64, y: f64) -> f64 {
    let corner = |x: f64, y: f64| {
        let at = (x as i64).wrapping_mul(0x9E37_79B9) ^ (y as i64).wrapping_mul(0x85EB_CA6B);
        let mixed = (at ^ (at >> 13)).wrapping_mul(0x5BD1_E995);
        f64::from(((mixed ^ (mixed >> 15)) & 0xFF) as u8) / 255.0
    };
    let noise = |size: f64| {
        let (x, y) = (x / size + 100.0, y / size + 100.0);
        let (x0, y0) = (x.floor(), y.floor());
        let ease = |t: f64| t * t * (3.0 - 2.0 * t);
        let (tx, ty) = (ease(x - x0), ease(y - y0));
        let row = |y: f64| corner(x0, y) * (1.0 - tx) + corner(x0 + 1.0, y) * tx;
        row(y0) * (1.0 - ty) + row(y0 + 1.0) * ty
    };
    40.0 + 110.0 * noise(37.0) + 60.0 * noise(9.0)
}

/// Where the camera and the object are in a frame.
#[derive(Clone, Copy)]
struct Shot {
    camera: (f64, f64),
    object: [f32; 4],
    light: f64,
}

fn planes(shot: &Shot, with_object: bool, max: u16) -> [Vec<u16>; 3] {
    let scale = f64::from(max) / 255.0;
    let sample = |x: f64, y: f64| {
        let [x0, y0, x1, y1] = shot.object.map(f64::from);
        // A little smaller than what is masked.
        if with_object && x > x0 + 3.0 && x < x1 - 3.0 && y > y0 + 3.0 && y < y1 - 3.0 {
            return 250.0;
        }
        world(x + shot.camera.0, y + shot.camera.1) * shot.light
    };
    let plane = |step: usize, tint: f64| {
        let (w, h) = (W / step, H / step);
        (0..w * h)
            .map(|at| {
                let x = ((at % w) as f64 + 0.5) * step as f64;
                let y = ((at / w) as f64 + 0.5) * step as f64;
                let v = sample(x, y) * tint * scale;
                v.clamp(0.0, f64::from(max)).round() as u16
            })
            .collect::<Vec<_>>()
    };
    [plane(1, 1.0), plane(2, 0.7), plane(2, 0.5)]
}

fn picture(planes: &[Vec<u16>; 3], max: u16) -> Picture<'_> {
    let plane = |n: usize, step: usize| Plane {
        width: W / step,
        height: H / step,
        step,
        data: &planes[n],
    };
    Picture {
        width: W,
        height: H,
        max,
        rgb: false,
        planes: [plane(0, 1), plane(1, 2), plane(2, 2)],
    }
}

/// Pixels to the planner's coordinates.
fn rect(r: [f32; 4]) -> Rect {
    let size = W as f64;
    let [x0, y0, x1, y1] = r.map(f64::from);
    let (cx, cy) = (W as f64 / 2.0, H as f64 / 2.0);
    Rect {
        x0: (x0 - cx) / size,
        y0: (y0 - cy) / size,
        x1: (x1 - cx) / size,
        y1: (y1 - cy) / size,
    }
}

fn tile_of(object: [f32; 4]) -> TileRect {
    let side = |v: f32, most: usize| ((v.max(0.0) as usize) & !1).min(most);
    let (width, height) = (80, 72);
    TileRect {
        x: side(object[0] - 16.0, W - width),
        y: side(object[1] - 16.0, H - height),
        width,
        height,
    }
}

fn plan(shots: &[Shot], max: u16) -> Vec<Scene> {
    let mut planner = Planner::default();
    for (index, shot) in shots.iter().enumerate() {
        let shown = planes(shot, true, max);
        let data = shown[0]
            .iter()
            .map(|v| (u32::from(*v) * 255 / u32::from(max)) as u8)
            .collect();
        let grey = GreyImage::new(W as u32, H as u32, data).unwrap();
        let t = tile_of(shot.object);
        let tile = [t.x, t.y, t.x + t.width, t.y + t.height].map(|v| v as f32);
        planner.push(index, grey, rect(shot.object), rect(tile));
    }
    planner.finish()
}

fn remover(shots: &[Shot], max: u16) -> Remover {
    let never = || false;
    let mut stages = Stages::new(plan(shots, max));
    let (first, last) = stages.span();
    for (index, shot) in shots.iter().enumerate().take(last + 1).skip(first) {
        if stages.wants(index) {
            let shown = planes(shot, true, max);
            let done = stages.push(index, &picture(&shown, max), &never);
            assert_eq!(done, Ok(()));
        }
    }
    stages.finish(&never).unwrap()
}

/// Mean error of the brightness inside the object, in steps of 255, over the frames.
fn error(shots: &[Shot], remover: &Remover, max: u16) -> f64 {
    let mut sum = 0.0;
    let mut count = 0;
    for (index, shot) in shots.iter().enumerate() {
        let (with, without) = (planes(shot, true, max), planes(shot, false, max));
        let tile = tile_of(shot.object);
        let made = remover.fill(index, &picture(&with, max), tile, shot.object, 4.0);
        for y in 0..tile.height {
            for x in 0..tile.width {
                let at = (tile.y + y) * W + tile.x + x;
                let new = made.planes[0][y * tile.width + x];
                let edge = x == 0 || y == 0 || x + 1 == tile.width || y + 1 == tile.height;
                if edge {
                    assert_eq!(new, with[0][at], "the tile meets the picture around it");
                }
                if distance(tile, 1, x, y, shot.object) == 0.0 {
                    sum += (f64::from(new) - f64::from(without[0][at])).abs();
                    count += 1;
                }
            }
        }
    }
    sum / f64::from(count) * 255.0 / f64::from(max)
}

/// A box that crosses the picture.
fn crossing(camera: impl Fn(f64) -> (f64, f64), light: impl Fn(f64) -> f64) -> Vec<Shot> {
    (0..FRAMES)
        .map(|n| {
            let t = n as f64;
            let x = 40.0 + 3.0 * t as f32;
            Shot {
                camera: camera(t),
                object: [x, 60.0, x + 40.0, 100.0],
                light: light(t),
            }
        })
        .collect()
}

#[test]
fn a_moving_object_leaves_the_real_background() {
    let shots = crossing(|_| (0.0, 0.0), |_| 1.0);
    let remover = remover(&shots, 255);
    assert_eq!(remover.span(), Some((0, FRAMES - 1)));
    assert_eq!(remover.made_up(), 0.0);
    let error = error(&shots, &remover, 255);
    assert!(error < 1.0, "{error}");
}

#[test]
fn a_moving_camera_and_changing_light_are_followed() {
    let shots = crossing(
        |t| (0.8 * t + 2.0 * (t * 0.4).sin(), 1.5 * (t * 0.3).cos()),
        |t| 0.8 + 0.15 * (t * 0.05).sin(),
    );
    let remover = remover(&shots, 1023);
    let error = error(&shots, &remover, 1023);
    assert!(error < 3.0, "{error}");
}

#[test]
fn what_no_frame_shows_is_made_up() {
    let shots = vec![
        Shot {
            camera: (0.0, 0.0),
            object: [140.0, 60.0, 180.0, 100.0],
            light: 1.0,
        };
        20
    ];
    let remover = remover(&shots, 255);
    assert!(remover.made_up() > 0.2, "{}", remover.made_up());
    let with = planes(&shots[0], true, 255);
    let tile = tile_of(shots[0].object);
    let made = remover.fill(0, &picture(&with, 255), tile, shots[0].object, 4.0);
    assert!(made.planes[0].iter().all(|v| *v < 235), "no object left");
    // The same picture every time, so nothing flickers.
    let later = remover.fill(19, &picture(&with, 255), tile, shots[0].object, 4.0);
    assert_eq!(made, later);
}

#[test]
fn a_cut_starts_a_new_scene_and_memory_bounds_a_run() {
    let mut shots = crossing(|_| (0.0, 0.0), |_| 1.0);
    for shot in &mut shots[30..] {
        shot.camera = (5000.0, 900.0);
    }
    let scenes = plan(&shots, 255);
    let spans: Vec<_> = scenes.iter().map(|s| (s.first(), s.last())).collect();
    assert_eq!(spans, [(0, 29), (30, 59)]);
    for scene in &scenes {
        let (first, last) = scene.source_span().unwrap();
        assert!(
            first >= scene.first() && last <= scene.last(),
            "no foreign frames"
        );
    }
    // The same scenes of a picture so large that only one fits.
    assert_eq!(batches(scenes, 20_000).len(), 2);
    assert_eq!(batches(plan(&shots, 255), W).len(), 1);
}

#[test]
fn it_stops_when_told_to() {
    let shots = vec![
        Shot {
            camera: (0.0, 0.0),
            object: [140.0, 60.0, 180.0, 100.0],
            light: 1.0,
        };
        3
    ];
    let mut stages = Stages::new(plan(&shots, 255));
    let shown = planes(&shots[0], true, 255);
    let stop = || true;
    let result = (0..3).try_for_each(|n| stages.push(n, &picture(&shown, 255), &stop));
    assert_eq!(result, Err(Cancelled));
}
