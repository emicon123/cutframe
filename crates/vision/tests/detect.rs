//! The real model on the committed public-domain photo (`fixtures/README.md`): Apollo 11 crew
//! portrait, 640 x 502, three faces.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use engine::media::picture::RgbImage;
use sha2::{Digest, Sha256};
use vision::{Face, FaceDetector, MODEL, MODEL_SHA256};

/// Score threshold of the tracker's defaults (`TrackerOptions::min_score`).
const MIN_SCORE: f32 = 0.6;

fn fixture() -> RgbImage {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/faces-pd.jpg");
    engine::media::previews::upright_picture(&path, 4096, &AtomicBool::new(false)).expect("decode")
}

/// `image` placed at the top left of a black `width x height` picture.
fn letterboxed(image: &RgbImage, width: u32, height: u32) -> RgbImage {
    let mut out = RgbImage::filled(width, height, [0; 3]);
    out.blit(image, 0, 0);
    out
}

/// Faces above [`MIN_SCORE`] as pixel boxes `[cx, cy, w, h]` of a `width x height` picture,
/// ordered left to right.
fn boxes(faces: &[Face], width: u32, height: u32) -> Vec<[f32; 4]> {
    let mut out: Vec<[f32; 4]> = faces
        .iter()
        .filter(|f| f.score >= MIN_SCORE)
        .map(|f| {
            [
                f.center.x * width as f32,
                f.center.y * height as f32,
                f.size.x * width as f32,
                f.size.y * height as f32,
            ]
        })
        .collect();
    out.sort_by(|a, b| a[0].total_cmp(&b[0]));
    out
}

/// The three faces at the fixture's own size (640 x 502 → model input 640 x 512), recorded from
/// the first tract run of the spike and checked by eye against the photo: Armstrong (left),
/// Collins (middle, higher), Aldrin (right). Pixels: centre x, centre y, width, height.
const EXPECTED: [[f32; 4]; 3] = [
    [160.2, 208.7, 53.4, 70.8],
    [310.0, 116.8, 48.8, 66.0],
    [464.3, 218.3, 52.8, 68.4],
];

fn assert_close(actual: &[[f32; 4]], expected: &[[f32; 4]], tolerance: f32) {
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    for (a, e) in actual.iter().zip(expected) {
        for (x, y) in a.iter().zip(e) {
            assert!((x - y).abs() <= tolerance, "{a:?} vs {e:?}");
        }
    }
}

#[test]
fn model_matches_its_recorded_hash() {
    let hash = Sha256::digest(MODEL);
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, MODEL_SHA256);
}

#[test]
fn finds_the_three_faces_of_the_fixture() {
    let image = fixture();
    assert_eq!((image.width, image.height), (640, 502));
    let mut detector = FaceDetector::new().unwrap();
    let faces = detector
        .detect(&image.data, image.width, image.height)
        .unwrap();
    assert_close(&boxes(&faces, image.width, image.height), &EXPECTED, 2.0);
    assert!(faces.iter().all(|f| f.score >= vision::MIN_REPORTED_SCORE));
}

#[test]
fn runs_at_the_landscape_and_square_analysis_sizes() {
    // ADR-0013 spike: concrete input facts of 640 x 384 and 640 x 640. The photo is taller than
    // 384, so it is scaled into 489 x 384 first; the 640 x 640 case letterboxes it unscaled.
    let image = fixture();
    let mut detector = FaceDetector::new().unwrap();
    let square = letterboxed(&image, 640, 640);
    let faces = detector.detect(&square.data, 640, 640).unwrap();
    assert_close(&boxes(&faces, 640, 640), &EXPECTED, 2.0);

    let small = image.resized(489, 384).unwrap();
    let landscape = letterboxed(&small, 640, 384);
    let faces = detector.detect(&landscape.data, 640, 384).unwrap();
    let k = 384.0 / 502.0;
    let scaled: Vec<[f32; 4]> = EXPECTED
        .iter()
        .map(|b| [b[0] * k, b[1] * k, b[2] * k, b[3] * k])
        .collect();
    // Detected afresh on a resampled picture: a looser tolerance than the 2 px at native size.
    assert_close(&boxes(&faces, 640, 384), &scaled, 4.0);
}

#[test]
fn finds_no_face_in_a_blank_or_test_pattern_picture() {
    let mut detector = FaceDetector::new().unwrap();
    let blank = RgbImage::filled(640, 360, [128; 3]);
    let faces = detector.detect(&blank.data, 640, 360).unwrap();
    assert!(boxes(&faces, 640, 360).is_empty(), "{faces:?}");

    // Colour bars over a gradient with a few hard-edged squares, like `testsrc2`.
    let (w, h) = (640u32, 360u32);
    let bars: [[u8; 3]; 7] = [
        [192, 192, 192],
        [192, 192, 0],
        [0, 192, 192],
        [0, 192, 0],
        [192, 0, 192],
        [192, 0, 0],
        [0, 0, 192],
    ];
    let mut pattern = RgbImage::filled(w, h, [0; 3]);
    for y in 0..h {
        for x in 0..w {
            let rgb = if y < h * 2 / 3 {
                bars[(x * 7 / w) as usize]
            } else if (x / 40 + y / 40) % 2 == 0 {
                [255; 3]
            } else {
                let g = (x * 255 / w) as u8;
                [g, g, g]
            };
            let i = ((y * w + x) * 3) as usize;
            pattern.data[i..i + 3].copy_from_slice(&rgb);
        }
    }
    let faces = detector.detect(&pattern.data, w, h).unwrap();
    assert!(boxes(&faces, w, h).is_empty(), "{faces:?}");
}

#[test]
fn rejects_a_buffer_that_does_not_match_its_size() {
    let mut detector = FaceDetector::new().unwrap();
    assert!(detector.detect(&[0; 10], 4, 4).is_err());
    assert!(detector.detect(&[], 0, 0).is_err());
}

/// ADR-0013 spike, speed: one 640 x 384 inference at most 15 ms on the dev PC in a release build.
/// `cargo test -p vision --release -- --ignored timing --nocapture`
#[test]
#[ignore = "timing, run in release by hand"]
fn timing() {
    let image = fixture();
    let mut detector = FaceDetector::new().unwrap();
    let pictures = [
        letterboxed(&image.resized(489, 384).unwrap(), 640, 384),
        letterboxed(&image, 640, 640),
    ];
    for picture in &pictures {
        let (w, h) = (picture.width, picture.height);
        let started = Instant::now();
        detector.detect(&picture.data, w, h).unwrap();
        let first = started.elapsed();
        let runs = 50;
        let started = Instant::now();
        for _ in 0..runs {
            detector.detect(&picture.data, w, h).unwrap();
        }
        eprintln!(
            "{w} x {h}: first (with plan) {first:?}, then {:?} per frame",
            started.elapsed() / runs
        );
    }
}
