//! The downloaded search models (ADR-0017). They are too large for the repository, so this runs
//! only by hand: `CUTFRAME_SEARCH_MODELS=<app data>/models/search cargo test -p vision --release
//! --test semantic_models -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use engine::media::previews::upright_picture;
use vision::semantic::{ImageEncoder, PICTURE_SIDE, TextEncoder};

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

#[test]
#[ignore = "needs the downloaded models"]
fn a_photo_is_found_by_its_description() {
    let dir = PathBuf::from(std::env::var("CUTFRAME_SEARCH_MODELS").expect("the model folder"));
    let clock = Instant::now();
    let texts = TextEncoder::load(
        &dir.join("text_model_fp16.onnx"),
        &dir.join("tokenizer.model"),
    )
    .expect("the text model");
    println!("text model loaded in {:?}", clock.elapsed());
    let clock = Instant::now();
    let pictures = ImageEncoder::load(&dir.join("vision_model_fp16.onnx")).expect("the model");
    println!("picture model loaded in {:?}", clock.elapsed());

    let photo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/faces-pd.jpg");
    let photo = upright_picture(&photo, PICTURE_SIDE * 2, &AtomicBool::new(false))
        .and_then(|p| p.resized(PICTURE_SIDE, PICTURE_SIDE))
        .expect("the photo");
    let clock = Instant::now();
    let photo = pictures.embed(&photo.data).expect("an embedding");
    println!("picture: {:?}", clock.elapsed());

    let score = |text: &str| {
        let clock = Instant::now();
        let score = dot(&photo, &texts.embed(text).expect("an embedding"));
        println!("{text}: {score:.3} in {:?}", clock.elapsed());
        score
    };
    for (right, wrong) in [
        ("three astronauts", "a bicycle"),
        ("trzech astronautów", "rower"),
        ("kosmonauci w skafandrach", "talerz spaghetti"),
    ] {
        assert!(score(right) > score(wrong) + 0.03, "{right} / {wrong}");
    }
}
