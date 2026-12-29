//! The cutout models on real footage from `%CUTFRAME_TEST_MEDIA%\people\` with the model files of
//! `%CUTFRAME_TEST_MODELS%` (`modnet.onnx`, `slimsam-encoder.onnx`, `slimsam-decoder.onnx`; both
//! outside the repository): speed, flicker (ADR-0018, spike S4) and how well a box selects an object
//! (S6). Skips when a variable is unset. With `CUTFRAME_MATTE_OUT` naming a folder, pictures of the
//! results are written there as `.ppm`.
//!
//! `cargo test -p vision --release --test matte_real_media -- --ignored --nocapture --test-threads 1`

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use app_core::{Time, Vec2};
use vision::{
    Candidate, Flicker, FramePair, GreyImage, MASK_SIDE, MatteFilter, ModNet, ObjectFrame,
    ObjectMattes, ObjectModel, PEOPLE_STEP, PeopleFrame, PeopleMattes, PeopleModel, PromptPoint,
    Region, RegionTracker, RegionTrackerOptions, RgbPicture, SlimSam, StableMatte, Step,
    VisionError, finish_region_track, flicker, people_workers, region_at,
};

static NEVER: AtomicBool = AtomicBool::new(false);
const TALKING: &str = "talking-1080p-ccbysa.webm";
const PORTRAIT: &str = "talking-portrait-cc0.webm";
/// The size of [`PORTRAIT`].
const SMALL: (u32, u32) = (464, 832);

/// The folders of the clips and of the models.
fn folders() -> Option<(PathBuf, PathBuf)> {
    let folder = |name| {
        let dir = std::env::var_os(name).map(PathBuf::from);
        if dir.is_none() {
            eprintln!("skipped: {name} is not set");
        }
        dir
    };
    let media = folder("CUTFRAME_TEST_MEDIA")?.join("people");
    Some((media, folder("CUTFRAME_TEST_MODELS")?))
}

fn slimsam(models: &Path) -> SlimSam {
    let started = Instant::now();
    let model = SlimSam::load(
        &models.join("slimsam-encoder.onnx"),
        &models.join("slimsam-decoder.onnx"),
        || {},
    )
    .unwrap();
    println!("SlimSAM loaded in {:.2} s", started.elapsed().as_secs_f64());
    model
}

/// The first `seconds` of a clip, 30 frames per second, in `size`. Decoded by the `ffmpeg` program
/// (in `.ffmpeg/bin`, which has to be on the `PATH` of every test anyway).
fn frames(clip: &Path, seconds: f64, (width, height): (u32, u32)) -> Vec<(Time, RgbPicture)> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(clip)
        .args(["-t", &seconds.to_string()])
        .args(["-vf", &format!("fps=30,scale={width}:{height}:flags=area")])
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .expect("ffmpeg on the PATH");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let pictures = out.stdout.chunks_exact((width * height * 3) as usize);
    pictures
        .enumerate()
        .map(|(i, data)| {
            let picture = RgbPicture::new(width, height, data.to_vec()).unwrap();
            (Time(i as i64 * app_core::FLICKS_PER_SECOND / 30), picture)
        })
        .collect()
}

/// Writes `picture` with everything outside of `matte` in magenta.
fn show(name: &str, picture: &RgbPicture, matte: Option<&GreyImage>) {
    let Some(dir) = std::env::var_os("CUTFRAME_MATTE_OUT") else {
        return;
    };
    let (w, h) = matte.map_or((960, 540), |m| (m.width, m.height));
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for (i, p) in picture
        .scaled(w, h)
        .data()
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
    {
        let alpha = matte.map_or(0, |m| u32::from(m.data[i]));
        for (value, back) in p.iter().zip([255, 0, 255]) {
            out.push(((u32::from(*value) * alpha + back * (255 - alpha)) / 255) as u8);
        }
    }
    std::fs::write(PathBuf::from(dir).join(format!("{name}.ppm")), out).unwrap();
}

/// The flicker over neighbours in `frames`, and the worst pair.
fn measured(frames: &[(&GreyImage, &GreyImage)]) -> (f64, f64) {
    let mut sum = Flicker::default();
    let mut worst = 0.0f64;
    for pair in frames.windows(2) {
        let one = flicker(FramePair {
            lumas: [pair[0].0, pair[1].0],
            mattes: [pair[0].1, pair[1].1],
        })
        .unwrap();
        worst = worst.max(one.mean().unwrap_or(0.0));
        sum += one;
    }
    (sum.mean().unwrap_or(0.0), worst)
}

#[test]
#[ignore = "needs CUTFRAME_TEST_MEDIA and CUTFRAME_TEST_MODELS; slow, run in release by hand"]
fn people() {
    let Some((media, models)) = folders() else {
        return;
    };
    for (clip, seconds, (width, height)) in [(TALKING, 10.0, (960, 540)), (PORTRAIT, 8.6, SMALL)] {
        let frames = frames(&media.join(clip), seconds, (width, height));
        let started = Instant::now();
        let model = ModNet::load(&models.join("modnet.onnx"), width, height).unwrap();
        let load = started.elapsed();
        let size = model.size();
        let workers = people_workers(std::thread::available_parallelism().unwrap().get());
        let mut pool = PeopleMattes::new(Arc::new(model), workers, || {}).unwrap();
        let mut results = Vec::new();
        let started = Instant::now();
        for (i, (time, picture)) in frames.iter().enumerate() {
            let frame = PeopleFrame {
                time: *time,
                picture: picture.clone(),
                infer: i % PEOPLE_STEP == 0,
                cut: i == 0,
            };
            results.extend(pool.push(frame, &NEVER).unwrap());
        }
        results.extend(pool.finish(&NEVER).unwrap());
        let inferred = started.elapsed();
        assert!(results.iter().all(|r| r.error.is_none()));
        let inputs: Vec<_> = results.into_iter().map(|r| r.input).collect();

        let started = Instant::now();
        let mut filter = MatteFilter::new();
        let mut out: Vec<StableMatte> = Vec::new();
        for input in inputs.clone() {
            out.extend(filter.push(input).unwrap());
        }
        out.extend(filter.finish());
        let filtered = started.elapsed();
        assert_eq!(out.len(), frames.len());

        let raw: Vec<_> = inputs
            .iter()
            .filter_map(|i| Some((&i.luma, i.matte.as_ref()?)))
            .collect();
        let steady: Vec<_> = inputs
            .iter()
            .zip(&out)
            .map(|(i, m)| (&i.luma, m.matte.as_ref().unwrap()))
            .collect();
        // The same frames as `raw`.
        let steady_raw: Vec<_> = steady.iter().step_by(PEOPLE_STEP).copied().collect();
        let count = frames.len();
        println!(
            "{clip}: {count} frames at {size:?}, {workers} workers: loaded in {:.2} s, mattes in {:.1} s = {:.2} frames/s ({:.2} runs/s), filter {:.1} ms per frame",
            load.as_secs_f64(),
            inferred.as_secs_f64(),
            count as f64 / inferred.as_secs_f64(),
            raw.len() as f64 / inferred.as_secs_f64(),
            filtered.as_secs_f64() * 1000.0 / count as f64,
        );
        let (mean, worst) = measured(&steady);
        let (before, before_worst) = measured(&raw);
        let (after, after_worst) = measured(&steady_raw);
        println!("  flicker, frame to frame: {mean:.2} of 255 (worst pair {worst:.2})");
        println!(
            "  flicker, every {PEOPLE_STEP}nd frame: {before:.2} from the model (worst {before_worst:.2}), {after:.2} filtered (worst {after_worst:.2})"
        );
        for (i, (_, picture)) in frames.iter().enumerate() {
            show(
                &format!("{}-{i:03}", &clip[..12]),
                picture,
                out[i].matte.as_ref(),
            );
        }
        // The other clip is no talking head: a room with furniture, which MODNet partly takes in.
        assert!(clip != TALKING || mean <= 2.0, "{mean}");
    }
}

/// The model, and what it said last.
struct Recorder {
    model: SlimSam,
    last: Vec<Candidate>,
    spent: Vec<Duration>,
}

impl ObjectModel for &mut Recorder {
    fn candidates(
        &mut self,
        crop: &RgbPicture,
        prompts: &[Vec<PromptPoint>],
        cancel: &AtomicBool,
    ) -> Result<Vec<Candidate>, VisionError> {
        let started = Instant::now();
        self.last = self.model.candidates(crop, prompts, cancel)?;
        self.spent.push(started.elapsed());
        Ok(self.last.clone())
    }
}

/// A box from left, top, right, bottom in pixels of a picture of `w x h`.
fn region([l, t, r, b]: [f32; 4], w: f32, h: f32) -> Region {
    Region {
        center: Vec2 {
            x: (l + r) / 2.0 / w,
            y: (t + b) / 2.0 / h,
        },
        size: Vec2 {
            x: (r - l) / w,
            y: (b - t) / h,
        },
    }
}

/// An object on the first frame of a clip: its box and its outline drawn by hand (a second polygon
/// is a hole), in pixels of `size`.
struct Object {
    name: &'static str,
    clip: &'static str,
    size: (f32, f32),
    bounds: [f32; 4],
    outline: &'static [&'static [(f32, f32)]],
}

const FULL_HD: (f32, f32) = (1920.0, 1080.0);
const UPRIGHT: (f32, f32) = (928.0, 1664.0);

const OBJECTS: [Object; 7] = [
    Object {
        name: "person",
        clip: TALKING,
        size: FULL_HD,
        bounds: [300.0, 43.0, 1320.0, 1080.0],
        outline: &[&[
            (300.0, 1080.0),
            (330.0, 950.0),
            (380.0, 770.0),
            (480.0, 700.0),
            (640.0, 618.0),
            (715.0, 575.0),
            (722.0, 460.0),
            (700.0, 455.0),
            (668.0, 370.0),
            (665.0, 320.0),
            (700.0, 310.0),
            (655.0, 240.0),
            (668.0, 160.0),
            (715.0, 90.0),
            (760.0, 60.0),
            (840.0, 45.0),
            (930.0, 45.0),
            (1000.0, 75.0),
            (1045.0, 105.0),
            (1070.0, 170.0),
            (1060.0, 240.0),
            (1045.0, 330.0),
            (1052.0, 345.0),
            (1035.0, 420.0),
            (1020.0, 470.0),
            (1000.0, 560.0),
            (960.0, 620.0),
            (1060.0, 690.0),
            (1160.0, 735.0),
            (1200.0, 790.0),
            (1250.0, 890.0),
            (1280.0, 980.0),
            (1320.0, 1080.0),
        ]],
    },
    Object {
        name: "shirt",
        clip: TALKING,
        size: FULL_HD,
        bounds: [300.0, 615.0, 1320.0, 1080.0],
        outline: &[&[
            (300.0, 1080.0),
            (330.0, 950.0),
            (380.0, 770.0),
            (480.0, 700.0),
            (645.0, 615.0),
            (700.0, 680.0),
            (780.0, 735.0),
            (870.0, 762.0),
            (940.0, 745.0),
            (980.0, 690.0),
            (970.0, 625.0),
            (1060.0, 690.0),
            (1160.0, 735.0),
            (1200.0, 790.0),
            (1250.0, 890.0),
            (1280.0, 980.0),
            (1320.0, 1080.0),
        ]],
    },
    Object {
        name: "chair",
        clip: TALKING,
        size: FULL_HD,
        bounds: [1355.0, 742.0, 1708.0, 1080.0],
        outline: &[
            &[
                (1362.0, 748.0),
                (1550.0, 745.0),
                (1562.0, 830.0),
                (1580.0, 875.0),
                (1705.0, 915.0),
                (1700.0, 1080.0),
                (1395.0, 1080.0),
                (1412.0, 1010.0),
                (1410.0, 910.0),
                (1358.0, 885.0),
                (1375.0, 860.0),
            ],
            &[
                (1585.0, 915.0),
                (1665.0, 935.0),
                (1665.0, 1010.0),
                (1575.0, 1000.0),
            ],
        ],
    },
    Object {
        name: "man",
        clip: PORTRAIT,
        size: UPRIGHT,
        bounds: [333.0, 625.0, 583.0, 1453.0],
        outline: &[&[
            (400.0, 660.0),
            (410.0, 630.0),
            (450.0, 625.0),
            (487.0, 640.0),
            (488.0, 680.0),
            (480.0, 745.0),
            (545.0, 765.0),
            (575.0, 820.0),
            (583.0, 905.0),
            (570.0, 930.0),
            (515.0, 970.0),
            (548.0, 1000.0),
            (552.0, 1065.0),
            (550.0, 1180.0),
            (553.0, 1350.0),
            (565.0, 1450.0),
            (520.0, 1452.0),
            (505.0, 1400.0),
            (490.0, 1280.0),
            (460.0, 1130.0),
            (445.0, 1240.0),
            (438.0, 1360.0),
            (445.0, 1390.0),
            (380.0, 1440.0),
            (348.0, 1435.0),
            (355.0, 1405.0),
            (380.0, 1380.0),
            (390.0, 1250.0),
            (365.0, 1060.0),
            (365.0, 960.0),
            (333.0, 915.0),
            (340.0, 830.0),
            (360.0, 775.0),
            (410.0, 755.0),
            (420.0, 735.0),
            (403.0, 700.0),
        ]],
    },
    Object {
        name: "ceiling-unit",
        clip: PORTRAIT,
        size: UPRIGHT,
        bounds: [498.0, 8.0, 928.0, 190.0],
        outline: &[&[
            (498.0, 22.0),
            (928.0, 8.0),
            (928.0, 60.0),
            (885.0, 175.0),
            (518.0, 190.0),
            (508.0, 100.0),
        ]],
    },
    // Too intricate to draw by hand: looked at only.
    Object {
        name: "office-chair",
        clip: PORTRAIT,
        size: UPRIGHT,
        bounds: [538.0, 1180.0, 928.0, 1664.0],
        outline: &[],
    },
    Object {
        name: "cake",
        clip: PORTRAIT,
        size: UPRIGHT,
        bounds: [597.0, 987.0, 690.0, 1030.0],
        outline: &[],
    },
];

impl Object {
    /// The size its clip has.
    fn decoded(&self) -> (u32, u32) {
        if self.clip == PORTRAIT {
            SMALL
        } else {
            (1920, 1080)
        }
    }
}

/// Overlap of the 50 % area of `matte` with the outline of `object`.
fn overlap(object: &Object, matte: &GreyImage) -> f64 {
    let inside = |x: f32, y: f32| {
        let crossings = object.outline.iter().flat_map(|polygon| {
            let ends = polygon.iter().cycle().skip(1);
            polygon.iter().zip(ends)
        });
        let left = |&(&(ax, ay), &(bx, by)): &(&(f32, f32), &(f32, f32))| {
            (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax
        };
        crossings.filter(left).count() % 2 == 1
    };
    let (mut both, mut any) = (0u32, 0u32);
    for (i, a) in matte.data.iter().enumerate() {
        let (px, py) = (i as u32 % matte.width, i as u32 / matte.width);
        let x = (px as f32 + 0.5) / matte.width as f32 * object.size.0;
        let y = (py as f32 + 0.5) / matte.height as f32 * object.size.1;
        let (drawn, found) = (inside(x, y), *a >= 128);
        both += u32::from(drawn && found);
        any += u32::from(drawn || found);
    }
    f64::from(both) / f64::from(any.max(1))
}

#[test]
#[ignore = "needs CUTFRAME_TEST_MEDIA and CUTFRAME_TEST_MODELS; slow, run in release by hand"]
fn objects_from_boxes() {
    let Some((media, models)) = folders() else {
        return;
    };
    let mut model = Recorder {
        model: slimsam(&models),
        last: Vec::new(),
        spent: Vec::new(),
    };
    let mut good = 0;
    for object in &OBJECTS {
        let (_, picture) = frames(&media.join(object.clip), 0.02, object.decoded()).remove(0);
        let mut mattes = ObjectMattes::new(&mut model, Vec::new());
        let frame = ObjectFrame {
            time: Time::ZERO,
            picture: picture.clone(),
            region: Some(region(object.bounds, object.size.0, object.size.1)),
            cut: false,
        };
        let mut out = mattes.push(frame, &NEVER).unwrap();
        out.extend(mattes.finish().unwrap());
        let matte = out[0].matte.as_ref();
        let fit = matte
            .filter(|_| !object.outline.is_empty())
            .map(|m| overlap(object, m));
        good += u32::from(fit.is_some_and(|fit| fit >= 0.8));
        let share = |c: &Candidate| {
            let inside = c.logits.iter().filter(|l| **l > 0.0).count();
            (c.iou, inside as f32 / (MASK_SIDE * MASK_SIDE) as f32)
        };
        let offered: Vec<_> = model.last.iter().map(share).collect();
        println!(
            "{}: {}, IoU with the outline {fit:.3?}; offered (predicted IoU, share of the crop) {offered:.2?}, {:.1} s",
            object.name,
            if matte.is_some() { "found" } else { "MISS" },
            model.spent.last().unwrap().as_secs_f64(),
        );
        show(&format!("box-{}", object.name), &picture, matte);
    }
    println!("{good} of 5 outlines matched");
    assert!(good >= 4, "{good}");
}

/// Compares every 10th matte of a person with the one MODNet makes, which knows nothing of the box.
fn print_agreement(models: &Path, frames: &[(Time, RgbPicture)], mattes: &[StableMatte]) {
    let (width, height) = (frames[0].1.width(), frames[0].1.height());
    let model = ModNet::load(&models.join("modnet.onnx"), width, height).unwrap();
    let (width, height) = model.size();
    let mut fits = Vec::new();
    for ((_, picture), matte) in frames.iter().zip(mattes).step_by(10) {
        let people = model.matte(&picture.scaled(width, height), &NEVER).unwrap();
        // The same places of both, whatever their sizes.
        let object = |i: usize| {
            let matte = matte.matte.as_ref()?;
            let x = (i as u32 % width * 2 + 1) * matte.width / (width * 2);
            let y = (i as u32 / width * 2 + 1) * matte.height / (height * 2);
            Some(matte.data[(y * matte.width + x) as usize])
        };
        let (mut both, mut any) = (0u64, 0u64);
        for (i, &a) in people.data.iter().enumerate() {
            let b = object(i).unwrap_or(0);
            both += u64::from(a.min(b));
            any += u64::from(a.max(b));
        }
        fits.push(both as f64 / any.max(1) as f64);
    }
    let mean = fits.iter().sum::<f64>() / fits.len() as f64;
    println!("  overlap with MODNet: {mean:.3} on average, every 10th frame: {fits:.2?}");
}

#[test]
#[ignore = "needs CUTFRAME_TEST_MEDIA and CUTFRAME_TEST_MODELS; slow, run in release by hand"]
fn objects_through_a_clip() {
    let Some((media, models)) = folders() else {
        return;
    };
    let mut model = Recorder {
        model: slimsam(&models),
        last: Vec::new(),
        spent: Vec::new(),
    };
    for (index, seconds) in [(0, 10.0), (1, 10.0), (3, 8.6)] {
        let object = &OBJECTS[index];
        let size = if object.clip == PORTRAIT {
            SMALL
        } else {
            (1280, 720)
        };
        let frames = frames(&media.join(object.clip), seconds, size);
        let start = region(object.bounds, object.size.0, object.size.1);
        let grey = |p: &RgbPicture| {
            let long = p.width().max(p.height());
            let side = |n: u32| n * 960.min(long) / long;
            p.scaled(side(p.width()), side(p.height())).luma()
        };
        let options = RegionTrackerOptions::default();
        let mut tracker = RegionTracker::new(&grey(&frames[0].1), start, options).unwrap();
        // The frames are numbered here, whatever their times are.
        let number = |i: usize| Time(i as i64);
        let mut found = Vec::new();
        for (i, (_, picture)) in frames.iter().enumerate().skip(1) {
            match tracker.step(&grey(picture)) {
                Step::Found { region, .. } => found.push((number(i), region)),
                Step::Missed => {}
                Step::Lost => break,
            }
        }
        let track = finish_region_track((number(0), start), &[], &found, number(1));
        let boxes: Vec<_> = (0..frames.len())
            .map(|i| region_at(&track, number(i)))
            .collect();
        let tracked = boxes.iter().flatten().count();
        model.spent.clear();
        let started = Instant::now();
        let mut mattes = ObjectMattes::new(&mut model, Vec::new());
        let mut out = Vec::new();
        for ((time, picture), region) in frames.iter().zip(&boxes) {
            let frame = ObjectFrame {
                time: *time,
                picture: picture.clone(),
                region: *region,
                cut: false,
            };
            out.extend(mattes.push(frame, &NEVER).unwrap());
        }
        out.extend(mattes.finish().unwrap());
        let spent = started.elapsed().as_secs_f64();
        let inference: f64 = model.spent.iter().map(Duration::as_secs_f64).sum();
        let count = frames.len();
        let shown: Vec<_> = out
            .iter()
            .zip(&frames)
            .filter_map(|(m, (_, p))| {
                let matte = m.matte.as_ref()?;
                Some((p.scaled(matte.width, matte.height).luma(), matte))
            })
            .collect();
        let pairs: Vec<_> = shown.iter().map(|(l, m)| (l, *m)).collect();
        let (mean, worst) = measured(&pairs);
        println!(
            "{}: {count} frames, {tracked} tracked, {} shown, {} keyframes; {spent:.1} s, of it {inference:.1} s in the model and {:.1} ms per frame elsewhere; flicker {mean:.2} of 255 (worst pair {worst:.2})",
            object.name,
            shown.len(),
            model.spent.len(),
            (spent - inference) * 1000.0 / count as f64,
        );
        if object.name == "person" {
            print_agreement(&models, &frames, &out);
        }
        for (i, (_, picture)) in frames.iter().enumerate() {
            show(
                &format!("run-{}-{i:03}", object.name),
                picture,
                out[i].matte.as_ref(),
            );
        }
        assert!(
            shown.len() * 10 >= tracked * 9,
            "{} of {tracked}",
            shown.len()
        );
    }
}

/// Prints the most memory this process has had, committed and in RAM (Windows).
fn print_memory(when: &str) {
    let script = format!(
        "$p = Get-Process -Id {}; '{{0:n0}} MB committed, {{1:n0}} MB in RAM' -f ($p.PeakPagedMemorySize64 / 1MB), ($p.PeakWorkingSet64 / 1MB)",
        std::process::id()
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output();
    if let Ok(out) = out {
        let text = String::from_utf8_lossy(&out.stdout);
        println!("{when}: at most {}", text.trim());
    }
}

/// Run each of the two alone: the peak belongs to the process.
#[test]
#[ignore = "needs CUTFRAME_TEST_MEDIA and CUTFRAME_TEST_MODELS; run in release by hand"]
fn memory_of_people() {
    let Some((_, models)) = folders() else {
        return;
    };
    print_memory("before");
    let model = ModNet::load(&models.join("modnet.onnx"), 1920, 1080).unwrap();
    print_memory("MODNet loaded");
    let workers = people_workers(std::thread::available_parallelism().unwrap().get());
    let mut pool = PeopleMattes::new(Arc::new(model), workers, || {}).unwrap();
    for i in 0..5 * workers {
        let frame = PeopleFrame {
            time: Time(i as i64),
            picture: RgbPicture::new(672, 384, vec![90; 672 * 384 * 3]).unwrap(),
            infer: true,
            cut: i == 0,
        };
        pool.push(frame, &NEVER).unwrap();
    }
    pool.finish(&NEVER).unwrap();
    print_memory(&format!("{workers} workers"));
}

#[test]
#[ignore = "needs CUTFRAME_TEST_MEDIA and CUTFRAME_TEST_MODELS; run in release by hand"]
fn memory_of_objects() {
    let Some((_, models)) = folders() else {
        return;
    };
    let mut mattes = ObjectMattes::new(slimsam(&models), Vec::new());
    print_memory("SlimSAM loaded");
    let frame = ObjectFrame {
        time: Time::ZERO,
        picture: RgbPicture::new(1920, 1080, vec![90; 1920 * 1080 * 3]).unwrap(),
        region: Some(region([400.0, 300.0, 900.0, 800.0], 1920.0, 1080.0)),
        cut: false,
    };
    mattes.push(frame, &NEVER).unwrap();
    print_memory("one keyframe");
}
