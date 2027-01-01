use super::*;
use crate::moments::tests::fixture;

fn at(seconds: f64) -> Time {
    time_from_seconds(seconds).unwrap()
}

fn look(name: &str, args: Value) -> Result<Look, String> {
    media_look(&args, &fixture(name))
}

/// The picture and the text of an answer.
fn parts(outcome: &ToolOutcome) -> (Vec<u8>, Value) {
    let [
        ToolContent::Image { data, mime_type },
        ToolContent::Text { text },
    ] = &outcome.content[..]
    else {
        panic!("a picture and its text");
    };
    assert_eq!(mime_type, "image/jpeg");
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(data)
        .unwrap();
    assert_eq!(jpeg[..2], [0xff, 0xd8]);
    (jpeg, serde_json::from_str(text).unwrap())
}

fn pictures(name: &str, args: Value) -> Value {
    let asset = fixture(name);
    let look = media_look(&args, &asset).unwrap();
    let outcome = media_pictures(&asset, look, None, &AtomicBool::new(false)).unwrap();
    parts(&outcome).1
}

#[test]
fn a_range_is_shown_by_the_middles_of_its_parts() {
    let second = Time::from_seconds(1);
    let look = spread(&(second..at(3.0)), Some(4), None).unwrap();
    assert_eq!(look.times, [1.25, 1.75, 2.25, 2.75].map(at));
    assert_eq!((look.early, look.note), (at(0.25), None));
    // No more pictures than frames, and never more than a sheet holds.
    let frame = Some(at(0.1));
    let few = spread(&(Time::ZERO..at(0.35)), None, frame).unwrap();
    assert_eq!(few.times.len(), 3);
    assert!(few.note.unwrap().contains("only 3 frames"));
    let many = spread(&(Time::ZERO..at(100.0)), Some(60), frame).unwrap();
    assert_eq!(many.times.len(), MAX_TILES);
    assert!(many.note.unwrap().contains("24 pictures"));
    assert!(spread(&(Time::ZERO..second), Some(0), None).is_err());
}

#[test]
fn times_are_checked_against_the_file() {
    let name = "scene-cuts.mp4";
    let one = look(name, json!({ "atSec": 1.5 })).unwrap();
    assert_eq!((one.times, one.early), (vec![at(1.5)], Time::ZERO));
    let sorted = look(name, json!({ "atSec": [2, 0.5, 2] })).unwrap();
    assert_eq!(sorted.times, [0.5, 2.0].map(at));
    assert_eq!(look(name, json!({})).unwrap().times.len(), 12);
    for (args, key) in [
        (json!({ "atSec": 99 }), "outside the file"),
        (json!({ "atSec": [] }), "atSec"),
        (json!({ "atSec": "1" }), "atSec"),
        (json!({ "atSec": 1, "count": 3 }), "not both"),
        (json!({ "startSec": 99 }), "startSec"),
        (json!({ "startSec": 2, "endSec": 1 }), "endSec"),
    ] {
        testing::assert_names(look(name, args), key);
    }
}

#[test]
fn a_sheet_says_when_each_picture_is_shown() {
    let answer = pictures(
        "scene-cuts.mp4",
        json!({ "startSec": 1, "endSec": 2, "count": 4 }),
    );
    let frames = answer["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 4);
    let times: Vec<f64> = frames
        .iter()
        .map(|f| f["atSec"].as_f64().unwrap())
        .collect();
    assert!(
        times.is_sorted() && times[0] >= 1.0 && times[3] < 2.0,
        "{times:?}"
    );
    assert_eq!(answer["name"], "scene-cuts.mp4");
    assert!(answer.get("note").is_none());
}

#[test]
fn a_photo_is_one_picture_whatever_is_asked() {
    for name in [
        "exif-orientation-6.jpg",
        "image-grid.heic",
        "image-alpha.png",
    ] {
        let answer = pictures(name, json!({ "count": 5 }));
        assert_eq!(answer["frames"].as_array().unwrap().len(), 1, "{name}");
        assert!(answer["note"].as_str().unwrap().contains("photo"), "{name}");
    }
}

#[test]
fn a_cancelled_look_stops() {
    let asset = fixture("scene-cuts.mp4");
    let look = media_look(&json!({}), &asset).unwrap();
    let result = media_pictures(&asset, look, None, &AtomicBool::new(true));
    assert_eq!(result.err().as_deref(), Some("cancelled"));
}

#[test]
fn sheets_stay_small_and_use_their_room() {
    for (count, size) in [
        (2, (3840, 2160)),
        (12, (3840, 2160)),
        (24, (1080, 1920)),
        (24, (7680, 1080)),
        (7, (64, 64)),
    ] {
        let layout = Layout::new(count, size, None);
        let (width, height) = layout.tile;
        let tiles = (0..count)
            .map(|i| {
                let time = Time::from_seconds(i as i64);
                (time, RgbImage::filled(width, height, [200, 0, 0]))
            })
            .collect();
        let sheet = layout.sheet(&tiles);
        assert!(
            sheet.width <= SHEET_SIDE && sheet.height <= SHEET_SIDE,
            "{layout:?}"
        );
        assert!(width <= size.0 && height <= size.1, "{layout:?}");
        // Every tile is inside: its last corner has its colour.
        let last = count as u32 - 1;
        let x = GAP + last % layout.columns * (width + GAP) + width - 1;
        let y = (last / layout.columns + 1) * (height + GAP + label_height(layout.dot)) - 1;
        assert_eq!(sheet.pixel(x, y), [200, 0, 0], "{layout:?}");
    }
    assert_eq!(Layout::new(12, (1920, 1080), None).columns, 3);
    assert_eq!(Layout::new(1, (1080, 1920), None).tile, (960, 1706));
    assert_eq!(Layout::new(1, (320, 240), None).tile, (320, 240));
}

#[test]
fn times_are_printed_in_white() {
    let mut image = RgbImage::filled(40, 9, [0; 3]);
    print(&mut image, "1.5s", (0, 0), 1);
    // The stem of the 1, the point, the top of the 5.
    for (x, y) in [(2, 1), (8, 6), (12, 1)] {
        assert_eq!(image.pixel(x, y), [255; 3], "{x} {y}");
    }
    assert_eq!(image.pixel(5, 3), [0; 3]);
}

/// Times a look over each of the big test files (`CUTFRAME_TEST_MEDIA`) and writes the sheets to
/// `CUTFRAME_SHEETS` to look at.
#[test]
#[ignore = "needs CUTFRAME_TEST_MEDIA"]
fn sheets_of_the_test_media() {
    let Some(dir) = std::env::var_os("CUTFRAME_TEST_MEDIA") else {
        return;
    };
    let out = std::env::var_os("CUTFRAME_SHEETS");
    for name in [
        "phone-iphone-4k-hevc-hlg-dv84-30s.mov",
        "phone-android-4k60-hevc-30s.mp4",
        "phone-android-4k-hevc-hdr10-pq-20s.mp4",
        "phone-portrait-rotation-30s.mp4",
        "long-1080p-h264-5min.mp4",
        "photo-iphone-4032x3024.heic",
    ] {
        let asset = crate::moments::tests::asset_at(&Path::new(&dir).join(name));
        for (kind, args) in [
            ("whole", json!({})),
            ("motion", json!({ "startSec": 4, "endSec": 6 })),
        ] {
            let look = media_look(&args, &asset).unwrap();
            let started = Instant::now();
            let outcome = media_pictures(&asset, look, None, &AtomicBool::new(false)).unwrap();
            let (jpeg, answer) = parts(&outcome);
            println!(
                "{name} {kind}: {} pictures, {} ms, {} KB",
                answer["frames"].as_array().unwrap().len(),
                started.elapsed().as_millis(),
                jpeg.len() / 1024
            );
            if let Some(out) = &out {
                std::fs::write(Path::new(out).join(format!("{name}-{kind}.jpg")), jpeg).unwrap();
            }
        }
    }
}
