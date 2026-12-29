use app_core::FLICKS_PER_SECOND;

use super::*;

const W: u32 = 96;
const H: u32 = 64;
const FRAME: i64 = FLICKS_PER_SECOND / 30;

fn hash(seed: u32, x: u32, y: u32) -> u32 {
    let mut h =
        seed.wrapping_mul(0x27d4_eb2f) ^ x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77);
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

/// Even noise in `-range..=range`.
fn noise(seed: u32, x: u32, y: u32, range: i32) -> i32 {
    (hash(seed, x, y) % (2 * range as u32 + 1)) as i32 - range
}

fn image(value: impl Fn(u32, u32) -> i32) -> GreyImage {
    let data = (0..H)
        .flat_map(|y| (0..W).map(move |x| (x, y)))
        .map(|(x, y)| value(x, y).clamp(0, 255) as u8)
        .collect();
    GreyImage {
        width: W,
        height: H,
        data,
    }
}

fn plain(value: u8) -> GreyImage {
    image(|_, _| i32::from(value))
}

/// The cover of a disc of radius 20 with a soft edge, 0..=1.
fn disc(cx: f32, x: u32, y: u32) -> f32 {
    let far = (x as f32 - cx).hypot(y as f32 - 32.0);
    ((22.0 - far) / 4.0).clamp(0.0, 1.0)
}

/// A bright disc at `cx` in front of a dark, uneven background.
fn picture(cx: f32) -> GreyImage {
    image(|x, y| {
        let back = 50.0 + noise(9, x / 4, y / 4, 20) as f32;
        (back + (190.0 - back) * disc(cx, x, y)) as i32
    })
}

fn cutout(cx: f32) -> GreyImage {
    image(|x, y| (255.0 * disc(cx, x, y)).round() as i32)
}

fn input(k: usize, luma: GreyImage, matte: impl Into<Option<GreyImage>>) -> MatteInput {
    MatteInput {
        time: Time(k as i64 * FRAME),
        luma,
        matte: matte.into(),
        cut: false,
    }
}

fn run(inputs: impl IntoIterator<Item = MatteInput>) -> Vec<StableMatte> {
    let mut filter = MatteFilter::new();
    let mut out = Vec::new();
    for input in inputs {
        out.extend(filter.push(input).unwrap());
    }
    out.extend(filter.finish());
    out
}

fn mattes(out: Vec<StableMatte>) -> Vec<GreyImage> {
    out.into_iter().map(|m| m.matte.unwrap()).collect()
}

fn mean_flicker(lumas: &[GreyImage], mattes: &[GreyImage]) -> f64 {
    let mut sum = Flicker::default();
    for (l, m) in lumas.windows(2).zip(mattes.windows(2)) {
        sum += flicker(FramePair {
            lumas: [&l[0], &l[1]],
            mattes: [&m[0], &m[1]],
        })
        .unwrap();
    }
    sum.mean().unwrap()
}

/// Where the matte falls through 50 % right of `cx` in the middle row, in pixels.
fn right_edge(matte: &GreyImage, cx: f32) -> f32 {
    let row = &matte.data[(32 * W) as usize..(33 * W) as usize];
    let x = (cx as usize..W as usize - 1)
        .find(|&x| row[x] >= 128 && row[x + 1] < 128)
        .expect("an edge");
    let (a, b) = (f32::from(row[x]), f32::from(row[x + 1]));
    x as f32 + (a - 127.5) / (a - b)
}

/// The same towards the left, where the background appears again.
fn left_edge(matte: &GreyImage, cx: f32) -> f32 {
    let row = &matte.data[(32 * W) as usize..(33 * W) as usize];
    let x = (1..=cx as usize)
        .rev()
        .find(|&x| row[x] >= 128 && row[x - 1] < 128)
        .expect("an edge");
    let (a, b) = (f32::from(row[x]), f32::from(row[x - 1]));
    x as f32 - (a - 127.5) / (a - b)
}

#[test]
fn a_still_noisy_matte_flickers_far_less() {
    let count = 40;
    // The camera's noise on the picture, the model's noise along the edge of the matte.
    let still = picture(48.0);
    let clean = cutout(48.0);
    let at = |image: &GreyImage, x: u32, y: u32| i32::from(image.data[(y * W + x) as usize]);
    let lumas: Vec<_> = (0..count)
        .map(|k| image(|x, y| at(&still, x, y) + noise(100 + k, x, y, 2)))
        .collect();
    let raw: Vec<_> = (0..count)
        .map(|k| {
            image(|x, y| match at(&clean, x, y) {
                edge @ 1..255 => edge + noise(500 + k, x, y, 24),
                flat => flat,
            })
        })
        .collect();
    let inputs = lumas.iter().zip(&raw).enumerate();
    let out = mattes(run(inputs.map(|(k, (l, m))| input(k, l.clone(), m.clone()))));
    let (before, after) = (mean_flicker(&lumas, &raw), mean_flicker(&lumas, &out));
    println!("flicker {before:.2} -> {after:.2} levels");
    assert!(before > 1.0, "{before}");
    assert!(after < before * 0.35, "{before} -> {after}");
}

#[test]
fn a_moving_shape_does_not_lag() {
    for speed in [0.25, 0.5, 1.0, 3.0, 8.0_f32] {
        let place = |k: usize| 24.0 + (k as f32 * speed) % 46.0;
        // One pass over the picture: no jump back.
        let count = ((46.0 / speed) as usize).min(40);
        let raw: Vec<_> = (0..count).map(|k| cutout(place(k))).collect();
        let out = mattes(run(
            (0..count).map(|k| input(k, picture(place(k)), raw[k].clone()))
        ));
        let mut worst = 0.0_f32;
        for (k, (raw, out)) in raw.iter().zip(&out).enumerate() {
            let cx = place(k);
            for edge in [left_edge, right_edge] {
                worst = worst.max((edge(raw, cx) - edge(out, cx)).abs());
            }
        }
        println!("speed {speed}: {worst:.2} px");
        assert!(worst <= 1.0, "speed {speed}: {worst} px");
    }
}

#[test]
fn nothing_crosses_a_cut() {
    // The same picture on both sides, so only the cut keeps the mattes apart.
    let frames = |cut_at: Option<usize>| {
        run((0..10).map(|k| MatteInput {
            cut: Some(k) == cut_at,
            ..input(k, plain(90), plain(if k < 5 { 200 } else { 180 }))
        }))
    };
    let out = frames(Some(5));
    assert_eq!(out.iter().filter(|m| m.cut).count(), 1);
    assert!(out[5].cut);
    for (k, m) in mattes(out).iter().enumerate() {
        assert_eq!(*m, plain(if k < 5 { 200 } else { 180 }), "frame {k}");
    }
    let mixed = mattes(frames(None));
    assert!((181..200).contains(&mixed[4].data[0]) && (181..200).contains(&mixed[5].data[0]));
}

#[test]
fn every_frame_comes_out_once_whatever_the_length() {
    for count in 0..8 {
        for step in 1..4 {
            let out = run((0..count).map(|k| {
                let matte = (k % step == 0).then(|| plain(77));
                input(k, plain(90), matte)
            }));
            let times: Vec<_> = out.iter().map(|m| m.time.flicks() / FRAME).collect();
            assert_eq!(times, (0..count as i64).collect::<Vec<_>>());
            assert!(mattes(out).iter().all(|m| *m == plain(77)));
        }
    }
    // Scenes of one frame each.
    let out = run((0..4).map(|k| MatteInput {
        cut: true,
        ..input(k, plain(90), plain(10 * k as u8))
    }));
    let values: Vec<_> = mattes(out).iter().map(|m| m.data[0]).collect();
    assert_eq!(values, [0, 10, 20, 30]);
}

#[test]
fn one_bad_frame_leaves_no_trace_in_a_still_picture() {
    for step in [1, 2] {
        let out = mattes(run((0..17).map(|k| {
            let matte = if k == 8 { plain(0) } else { cutout(48.0) };
            input(k, picture(48.0), k.is_multiple_of(step).then_some(matte))
        })));
        // Only where the bad frame is less than FAR away, on the outermost part of the soft edge, its
        // share of the average is left: with every second frame filled at most 1.8 / 3.4 of FAR.
        let clean = cutout(48.0);
        for (k, m) in out.iter().enumerate() {
            let pairs = m.data.iter().zip(&clean.data);
            let worst = pairs.map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(worst <= 17, "frame {k}, every {step}: {worst} levels");
        }
    }
}

#[test]
fn a_matte_that_changes_for_good_or_with_the_picture_is_kept() {
    // Two frames in a row are no single bad frame.
    let step =
        mattes(run((0..12).map(|k| {
            input(k, plain(90), plain(if k < 6 { 0 } else { 255 }))
        })));
    assert_eq!((step[2].data[0], step[9].data[0]), (0, 255));
    // The picture flashes together with the matte.
    let flash = mattes(run((0..9).map(|k| {
        let on = k == 4;
        input(
            k,
            plain(if on { 200 } else { 90 }),
            plain(if on { 255 } else { 0 }),
        )
    })));
    for (k, m) in flash.iter().enumerate() {
        assert_eq!(*m, plain(if k == 4 { 255 } else { 0 }), "frame {k}");
    }
}

#[test]
fn missing_mattes_are_mixed_by_time_and_held_at_the_ends_of_a_scene() {
    // Every picture differs, so the average changes nothing.
    let frame = |k: usize, at: i64, matte: Option<u8>| MatteInput {
        time: Time(at * FRAME),
        ..input(k, plain(20 * k as u8), matte.map(plain))
    };
    let values = |inputs: Vec<MatteInput>| -> Vec<Option<u8>> {
        let out = run(inputs).into_iter();
        out.map(|m| m.matte.map(|m| m.data[0])).collect()
    };
    let uneven = vec![
        frame(0, 0, None),
        frame(1, 1, Some(100)),
        frame(2, 2, None),
        frame(3, 4, None),
        frame(4, 5, Some(200)),
        frame(5, 6, None),
    ];
    let expected = [100, 100, 125, 175, 200, 200].map(Some);
    assert_eq!(values(uneven), expected);

    let cut = |input: MatteInput| MatteInput { cut: true, ..input };
    let scenes = vec![
        frame(0, 0, Some(100)),
        frame(1, 1, None),
        cut(frame(2, 2, None)),
        frame(3, 3, Some(200)),
        cut(frame(4, 4, None)),
        frame(5, 5, None),
        cut(frame(6, 6, Some(50))),
    ];
    let expected = [
        Some(100),
        Some(100),
        Some(200),
        Some(200),
        None,
        None,
        Some(50),
    ];
    assert_eq!(values(scenes), expected);
}

#[test]
fn frames_that_do_not_fit_are_refused_and_change_nothing() {
    let mut filter = MatteFilter::new();
    let good = || input(0, plain(90), plain(77));
    let narrow = GreyImage {
        width: W - 1,
        height: H,
        data: vec![0; ((W - 1) * H) as usize],
    };
    let short = GreyImage {
        data: vec![0; 5],
        ..plain(0)
    };
    let empty = GreyImage {
        width: 0,
        height: 0,
        data: Vec::new(),
    };
    let refused = |filter: &mut MatteFilter, luma: &GreyImage, matte: &GreyImage| {
        let bad = MatteInput {
            cut: true,
            ..input(1, luma.clone(), matte.clone())
        };
        assert!(matches!(filter.push(bad), Err(VisionError::InvalidImage)));
    };
    refused(&mut filter, &empty, &empty);
    refused(&mut filter, &plain(90), &narrow);
    let mut out = filter.push(good()).unwrap();
    for bad in [&narrow, &short, &empty] {
        refused(&mut filter, bad, bad);
        refused(&mut filter, &plain(90), bad);
        refused(&mut filter, bad, &plain(77));
    }
    out.extend(filter.push(input(1, plain(90), plain(77))).unwrap());
    out.extend(filter.finish());
    assert_eq!(out.len(), 2, "the refused cuts ended no scene");
    assert!(mattes(out).iter().all(|m| *m == plain(77)));

    let (a, b) = (plain(90), plain(77));
    let pair = FramePair {
        lumas: [&a, &a],
        mattes: [&b, &narrow],
    };
    assert!(matches!(flicker(pair), Err(VisionError::InvalidImage)));
}

#[test]
fn memory_and_delay_are_bounded() {
    for (step, most) in [(1, 5), (2, 8), (MAX_MATTE_GAP + 1, 21)] {
        let mut filter = MatteFilter::new();
        let mut returned = 0;
        for k in 0..120 {
            let matte = (k % step == 0).then(|| plain(77));
            returned += filter.push(input(k, plain(90), matte)).unwrap().len();
            assert!(filter.scene.len() <= most, "{} frames", filter.scene.len());
            assert!(returned + matte_margin(step) > k, "frame {k}, every {step}");
        }
    }
    let mut filter = MatteFilter::new();
    filter.push(input(0, plain(90), plain(77))).unwrap();
    for k in 1..=MAX_MATTE_GAP {
        filter.push(input(k, plain(90), None)).unwrap();
    }
    let late = filter.push(input(99, plain(90), None));
    assert!(matches!(late, Err(VisionError::MatteGap)));
    filter.push(input(9, plain(90), plain(77))).unwrap();
    assert_eq!(filter.finish().len(), 10, "all but the refused one");
}

#[test]
fn a_run_with_its_margin_equals_the_whole_video() {
    for step in [1, 2, 3] {
        let frame = |k: usize| {
            // Noise with a bad frame now and then, so the first step has work too.
            let matte = image(|x, y| match hash(7, k as u32, 0) % 4 {
                0 => 0,
                _ => 150 + noise(k as u32, x, y, 60),
            });
            input(k, plain(90), k.is_multiple_of(step).then_some(matte))
        };
        let whole = run((0..60).map(frame));
        let margin = matte_margin(step);
        for start in [20, 21, 22] {
            let part = run((start - margin..start + 12 + margin).map(frame));
            assert!(
                part[margin..margin + 12] == whole[start..start + 12],
                "every {step}, from {start}"
            );
        }
    }
}

#[test]
fn the_flicker_metric_counts_still_pixels_near_the_edge() {
    let matte = |edge: u32, inside: i32| image(move |x, _| if x < edge { inside } else { 0 });
    let measure = |lumas: [&GreyImage; 2], mattes: [&GreyImage; 2]| {
        flicker(FramePair { lumas, mattes }).unwrap()
    };
    let still = plain(90);
    // The edge lies between columns 39 and 40: columns 31 to 48 count.
    let same = measure([&still, &still], [&matte(40, 255), &matte(40, 245)]);
    assert_eq!(same.pixels, 18 * u64::from(H));
    assert_eq!(same.change, 9 * 10 * u64::from(H));
    assert_eq!(same.mean(), Some(5.0));

    // The left half of the picture changed: only the right side of the edge is left.
    let half = image(|x, _| if x < 40 { 200 } else { 90 });
    let moved = measure([&still, &half], [&matte(40, 255), &matte(40, 245)]);
    assert_eq!(
        moved,
        Flicker {
            change: 0,
            pixels: 8 * u64::from(H)
        }
    );

    let none = measure([&still, &still], [&plain(0), &plain(100)]);
    assert_eq!(none.mean(), None, "no edge");
}

/// `cargo test -p vision --release --lib -- --ignored --nocapture matte_timing`
#[test]
#[ignore = "timing, run in release by hand"]
fn matte_timing() {
    let (width, height) = (672, 384);
    let grey = |seed: u32| GreyImage {
        width,
        height,
        data: (0..width * height)
            .map(|i| (hash(seed, i, 0) % 256) as u8)
            .collect(),
    };
    let images: Vec<_> = (0..8).map(grey).collect();
    for step in [1, 2] {
        let count = 300;
        let inputs: Vec<_> = (0..count)
            .map(|k| {
                let matte = (k % step == 0).then(|| images[(k + 3) % 8].clone());
                input(k, images[k % 8].clone(), matte)
            })
            .collect();
        let started = std::time::Instant::now();
        let out = run(inputs);
        let each = started.elapsed().as_secs_f64() * 1000.0 / count as f64;
        assert_eq!(out.len(), count);
        println!("matte filter {width}x{height}, every {step}: {each:.2} ms per frame");
    }
    let started = std::time::Instant::now();
    for pair in images.windows(2) {
        let lumas = [&pair[0], &pair[1]];
        std::hint::black_box(
            flicker(FramePair {
                lumas,
                mattes: lumas,
            })
            .unwrap(),
        );
    }
    let each = started.elapsed().as_secs_f64() * 1000.0 / 7.0;
    println!("flicker metric: {each:.2} ms per pair");
}
