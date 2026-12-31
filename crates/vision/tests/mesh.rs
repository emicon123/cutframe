//! The landmark model on the committed photo of three faces (`fixtures/README.md`).

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use app_core::faces::{EYE_A, FaceShape, IRIS_A, IRIS_B, LIPS_INNER, LIPS_OUTER, NOSE_TIP, OVAL};
use app_core::{Time, Vec2};
use sha2::{Digest, Sha256};
use vision::{FaceScanner, MESH_MODEL, MESH_MODEL_SHA256, RgbPicture};

const SIZE: (u32, u32) = (640, 502);

fn photo() -> RgbPicture {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/faces-pd.jpg");
    let image = engine::media::previews::upright_picture(&path, 4096, &AtomicBool::new(false));
    let image = image.expect("decode");
    assert_eq!((image.width, image.height), SIZE);
    RgbPicture::new(image.width, image.height, image.data).unwrap()
}

/// `picture` turned clockwise around `center`, nearest pixels, black where nothing is.
fn turned(picture: &RgbPicture, center: Vec2, degrees: f32) -> RgbPicture {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (width, height) = (picture.width() as i32, picture.height() as i32);
    let mut data = Vec::new();
    for at in 0..width * height {
        let (x, y) = (
            (at % width) as f32 - center.x,
            (at / width) as f32 - center.y,
        );
        let from_x = (center.x + x * cos + y * sin).round() as i32;
        let from_y = (center.y - x * sin + y * cos).round() as i32;
        if (0..width).contains(&from_x) && (0..height).contains(&from_y) {
            let from = (from_y * width + from_x) as usize * 3;
            data.extend(&picture.data()[from..from + 3]);
        } else {
            data.extend([0; 3]);
        }
    }
    RgbPicture::new(width as u32, height as u32, data).unwrap()
}

/// The faces from left to right, in pixels.
fn scan(picture: &RgbPicture) -> Vec<FaceShape> {
    let mut scanner = FaceScanner::new().unwrap();
    let early = scanner.push(Time::ZERO, 0, false, picture).unwrap();
    assert!(early.is_empty());
    let frames = scanner.finish();
    assert_eq!(frames.len(), 1);
    let mut faces: Vec<FaceShape> = frames[0].faces.iter().flatten().cloned().collect();
    for face in &mut faces {
        for point in &mut face.points {
            point.x *= picture.width() as f32;
            point.y *= picture.height() as f32;
        }
    }
    faces.sort_by(|a, b| a.points[NOSE_TIP].x.total_cmp(&b.points[NOSE_TIP].x));
    faces
}

fn near(point: Vec2, x: f32, y: f32, distance: f32) -> bool {
    (point.x - x).hypot(point.y - y) <= distance
}

#[test]
fn the_model_matches_its_recorded_hash() {
    let hash = Sha256::digest(MESH_MODEL);
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, MESH_MODEL_SHA256);
}

#[test]
fn finds_the_parts_of_the_three_faces() {
    let faces = scan(&photo());
    assert_eq!(faces.len(), 3);
    assert!(
        faces.iter().all(|face| face.weight > 0.9),
        "{:?}",
        faces[0].weight
    );
    for face in &faces {
        let height = |part: std::ops::Range<usize>| {
            let ys = || face.points[part.clone()].iter().map(|p| p.y);
            ys().fold(f32::MIN, f32::max) - ys().fold(f32::MAX, f32::min)
        };
        assert!(face.points[IRIS_A].x < face.points[IRIS_B].x);
        assert!(face.points[IRIS_A].y < face.points[NOSE_TIP].y);
        assert!(face.points[NOSE_TIP].y < face.points[LIPS_OUTER.start].y);
        assert!(height(LIPS_INNER) < height(LIPS_OUTER));
        assert!(height(EYE_A) < 0.15 * height(OVAL));
    }
    // By eye, in the photo.
    let middle = &faces[1];
    assert!(
        near(middle.points[IRIS_A], 298.0, 111.0, 3.0),
        "{:?}",
        middle.points[IRIS_A]
    );
    assert!(
        near(middle.points[IRIS_B], 322.0, 110.0, 3.0),
        "{:?}",
        middle.points[IRIS_B]
    );
    // Armstrong laughs, Collins does not.
    let open = |face: &FaceShape| {
        let lips = &face.points[LIPS_INNER];
        lips[5].y - lips[15].y
    };
    assert!(open(&faces[0]) > 2.0 && open(middle) < 1.0);
}

#[test]
fn a_tilted_head_keeps_its_points() {
    let photo = photo();
    let center = Vec2 { x: 310.0, y: 117.0 };
    let straight = scan(&photo);
    let tilted = scan(&turned(&photo, center, 25.0));
    let (sin, cos) = 25f32.to_radians().sin_cos();
    let expected = |p: Vec2| {
        let (x, y) = (p.x - center.x, p.y - center.y);
        (center.x + x * cos - y * sin, center.y + x * sin + y * cos)
    };
    let head = |face: &&FaceShape| near(face.points[NOSE_TIP], center.x, center.y, 20.0);
    let straight = straight.iter().find(head).unwrap();
    let tilted = tilted.iter().find(head).unwrap();
    for n in [
        IRIS_A,
        IRIS_B,
        NOSE_TIP,
        LIPS_OUTER.start,
        LIPS_OUTER.start + 10,
    ] {
        let (x, y) = expected(straight.points[n]);
        assert!(
            near(tilted.points[n], x, y, 3.0),
            "{n}: {:?} {x} {y}",
            tilted.points[n]
        );
    }
}

#[test]
fn a_picture_without_faces_has_none() {
    let grey = RgbPicture::new(320, 180, vec![128; 320 * 180 * 3]).unwrap();
    assert!(scan(&grey).is_empty());
}

/// Time per frame with three faces that are followed: `cargo test -p vision --release -- --ignored timing`.
#[test]
#[ignore = "a measurement"]
fn timing_of_the_landmarks() {
    let photo = photo().scaled(1280, 1004);
    let mut scanner = FaceScanner::new().unwrap();
    scanner.push(Time::ZERO, 1, false, &photo).unwrap();
    let started = Instant::now();
    for n in 1..=30 {
        scanner.push(Time(n), n, false, &photo).unwrap();
    }
    eprintln!("{:?} per frame", started.elapsed() / 30);
}
