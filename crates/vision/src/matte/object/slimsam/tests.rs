//! With the real files, when `CUTFRAME_TEST_MODELS` names their folder.

use app_core::Vec2;

use super::*;

static NEVER: AtomicBool = AtomicBool::new(false);

/// `cargo test -p vision --release --lib -- --ignored --nocapture padding`
///
/// Why there is a decoder per number of points: should a later export ignore its padding, one is
/// enough.
#[test]
#[ignore = "needs CUTFRAME_TEST_MODELS; slow, run in release by hand"]
fn padding_is_not_neutral() {
    let Some(dir) = std::env::var_os("CUTFRAME_TEST_MODELS") else {
        eprintln!("skipped: CUTFRAME_TEST_MODELS is not set");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let mut model = SlimSam::load(
        &dir.join("slimsam-encoder.onnx"),
        &dir.join("slimsam-decoder.onnx"),
        || {},
    )
    .unwrap();
    // A red square on a grey, uneven ground.
    let pixels = (0..SIDE * SIDE).flat_map(|i| {
        let (x, y) = (i % SIDE, i / SIDE);
        let inside = (300..700).contains(&x) && (350..650).contains(&y);
        let ground = 90 + (x / 16 % 5 + y / 16 % 7) as u8 * 5;
        if inside { [200, 40, 40] } else { [ground; 3] }
    });
    let crop = RgbPicture::new(1024, 1024, pixels.collect()).unwrap();
    let picture = model.encoded(&crop, &NEVER).unwrap();
    let at = |x, y, label| (Vec2 { x, y }, label);
    let mut points = vec![at(0.5, 0.5, 1), at(0.4, 0.4, 1), at(0.1, 0.5, 0)];
    let exact = model.decoded(&picture, &points, &NEVER).unwrap();
    let again = model.decoded(&picture, &points, &NEVER).unwrap();
    assert_eq!(exact, again);
    points.resize(48, at(0.0, 0.0, -10));
    let padded = model.decoded(&picture, &points, &NEVER).unwrap();
    let mut flipped = 0;
    for (i, (a, b)) in exact.iter().zip(&padded).enumerate() {
        let pairs = || a.logits.iter().zip(&b.logits);
        let most = pairs().map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        let count = pairs().filter(|(a, b)| (**a > 0.0) != (**b > 0.0)).count();
        println!(
            "mask {i}: IoU {:.3} exact, {:.3} padded; logits differ by at most {most:.2}, {count} pixels flipped",
            a.iou, b.iou
        );
        flipped += count;
    }
    assert!(flipped > 0, "padding is neutral now");
}
