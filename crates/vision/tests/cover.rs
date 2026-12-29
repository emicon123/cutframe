//! Cover suggestions on the committed photo (`fixtures/README.md`) with the real detector: the sharp
//! picture wins over blurred, shaken, dark and faded versions of it.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use engine::media::picture::RgbImage;
use vision::FaceDetector;
use vision::cover::{CoverLook, choose, look};

fn fixture() -> RgbImage {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/faces-pd.jpg");
    engine::media::previews::upright_picture(&path, 4096, &AtomicBool::new(false)).expect("decode")
}

/// The mean of `(2 rx + 1) x (2 ry + 1)` pixels around each pixel.
fn blurred(image: &RgbImage, rx: i64, ry: i64) -> RgbImage {
    let (w, h) = (i64::from(image.width), i64::from(image.height));
    let mut out = image.clone();
    // One axis after the other.
    for (dx, dy, r) in [(1, 0, rx), (0, 1, ry)] {
        let from = out.clone();
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0u32; 3];
                for d in -r..=r {
                    let px = (x + d * dx).clamp(0, w - 1) as u32;
                    let py = (y + d * dy).clamp(0, h - 1) as u32;
                    for (sum, c) in sum.iter_mut().zip(from.pixel(px, py)) {
                        *sum += u32::from(c);
                    }
                }
                let i = ((y * w + x) * 3) as usize;
                for (k, sum) in sum.iter().enumerate() {
                    out.data[i + k] = (sum / (2 * r + 1) as u32) as u8;
                }
            }
        }
    }
    out
}

fn dimmed(image: &RgbImage, by: f32) -> RgbImage {
    let mut out = image.clone();
    for c in &mut out.data {
        *c = (f32::from(*c) * by) as u8;
    }
    out
}

fn looks(images: &[RgbImage]) -> Vec<CoverLook> {
    let mut detector = FaceDetector::new().unwrap();
    images
        .iter()
        .map(|i| {
            let faces = detector.detect(&i.data, i.width, i.height).unwrap();
            look(&i.data, i.width, i.height, &faces).unwrap()
        })
        .collect()
}

#[test]
fn the_sharp_face_wins_and_blurred_or_black_frames_are_never_offered() {
    let sharp = fixture();
    let shaken = blurred(&sharp, 6, 0);
    let soft = blurred(&sharp, 5, 5);
    let faded = dimmed(&sharp, 0.06);
    let dim = dimmed(&sharp, 0.45);
    let looks = looks(&[soft, faded, dim, shaken, sharp]);
    for l in &looks {
        println!("{l:?}");
    }
    let usable: Vec<bool> = looks.iter().map(|l| l.usable).collect();
    assert_eq!(usable, [false, false, true, false, true], "{looks:#?}");
    assert!(looks[4].face.is_some());
    assert_eq!(choose(&looks, 3), [4, 2]);
}
