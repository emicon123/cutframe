use std::sync::{Arc, Mutex};

use super::*;

static NEVER: AtomicBool = AtomicBool::new(false);
const FRAME: i64 = FLICKS_PER_SECOND / 30;
/// Frames between keyframes at 30 fps.
const STEP: i64 = 15;

fn v(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

fn region(x: f32, y: f32, w: f32, h: f32) -> Region {
    Region {
        center: v(x, y),
        size: v(w, h),
    }
}

/// A mask that is inside where `inside(x, y)` (0..1 of the crop) says so.
fn logits(inside: impl Fn(f32, f32) -> bool) -> Vec<f32> {
    let place = |i: usize| (i as f32 + 0.5) / MASK_SIDE as f32;
    (0..MASK_SIDE * MASK_SIDE)
        .map(|i| {
            let inside = inside(place(i % MASK_SIDE), place(i / MASK_SIDE));
            if inside { 12.0 } else { -12.0 }
        })
        .collect()
}

fn boxed(bounds: [f32; 4], iou: f32) -> Candidate {
    let [l, t, r, b] = bounds;
    Candidate {
        iou,
        logits: logits(|x, y| x >= l && x < r && y >= t && y < b),
    }
}

// --- Prompt -----------------------------------------------------------------------------------

/// How many points of a prompt keep and how many remove.
fn kinds(points: &[PromptPoint]) -> (usize, usize) {
    let keep = points.iter().filter(|p| p.keep).count();
    (keep, points.len() - keep)
}

#[test]
fn a_box_becomes_points_inside_and_outside() {
    // 400 x 200 pixels in the middle of the picture.
    let prompt = Prompt::new(region(0.5, 0.5, 0.4, 0.4), &[], 1000, 500).unwrap();
    let side = 400.0 * CROP;
    assert_eq!((prompt.crop.width, prompt.crop.height), (side, side));
    assert!((prompt.crop.x - (500.0 - side / 2.0)).abs() < 1e-3);
    assert!((prompt.crop.y - (250.0 - side / 2.0)).abs() < 1e-3);
    let [l, t, r, b] = prompt.bounds;
    let inside = |p: Vec2| p.x > l && p.x < r && p.y > t && p.y < b;
    let counts: Vec<_> = prompt.prompts.iter().map(|p| kinds(p)).collect();
    assert_eq!(counts, [(1, 0), (5, 4), (5, 4)]);
    for point in prompt.prompts.iter().flatten() {
        assert_eq!(inside(point.at), point.keep, "{point:?}");
    }
    assert!((r - l - 1.0 / CROP).abs() < 1e-4 && (b - t - 0.5 / CROP).abs() < 1e-4);
}

#[test]
fn only_the_visible_part_of_a_box_counts() {
    // Half of it is left of the picture: 100 x 100 pixels are seen.
    let prompt = Prompt::new(region(0.0, 0.5, 0.2, 0.1), &[], 1000, 1000).unwrap();
    assert_eq!(prompt.crop.width, 100.0 * CROP);
    // The point left of the picture is gone.
    assert_eq!(kinds(&prompt.prompts[1]), (5, 3));
    for out in [region(-0.2, 0.5, 0.2, 0.2), region(0.5, 1.5, 0.2, 0.2)] {
        assert_eq!(Prompt::new(out, &[], 1000, 1000), None);
    }
}

#[test]
fn marks_follow_the_box_and_win_over_opposite_points() {
    let mark = |x, y, keep| CutoutMark { at: v(x, y), keep };
    let at = region(0.5, 0.5, 0.4, 0.4);
    let prompts = |marks: &[CutoutMark]| Prompt::new(at, marks, 1000, 1000).unwrap().prompts;
    let plain = prompts(&[]);
    // "Not this" on the middle: the point there goes, the mark is there instead.
    let removed = prompts(&[mark(0.52, 0.5, false)]);
    for (removed, plain) in removed.iter().zip(&plain) {
        assert_eq!(removed.len(), plain.len());
        assert!(!removed.contains(&plain[0]));
        let mark = removed.last().unwrap();
        assert!((mark.at.x - (0.5 + 0.02 / CROP)).abs() < 1e-4 && !mark.keep);
    }
    // The same kind, or farther away: both stay.
    for both in [mark(0.5, 0.5, true), mark(0.6, 0.5, false)] {
        assert_eq!(prompts(&[both])[1].len(), plain[1].len() + 1);
    }
    // Outside of the crop: left out.
    assert_eq!(prompts(&[mark(2.0, 0.5, false)]), plain);
    // As many as a project may hold.
    let many = [mark(0.4, 0.4, true); app_core::cutout::MAX_CUTOUT_MARKS];
    assert_eq!(prompts(&many)[1].len(), 9 + many.len());
}

// --- Choice -----------------------------------------------------------------------------------

/// The predicted IoU of the first choice, which tells the candidates of a test apart.
fn first(candidates: Vec<Candidate>, bounds: [f32; 4], marks: &[PromptPoint]) -> Option<f32> {
    let (offers, ious): (Vec<_>, Vec<_>) = candidates
        .iter()
        .filter_map(|c| {
            let (agreed, score) = rated(c, bounds, marks)?;
            Some((offer(agreed, score, &c.logits), c.iou))
        })
        .unzip();
    first_choice(&offers).map(|i| ious[i])
}

/// An offer in a picture that is all box.
fn offer(agreed: usize, score: f32, logits: &[f32]) -> Offer {
    let (region, window) = (region(0.5, 0.5, 1.0, 1.0), [0.0, 0.0, 1.0, 1.0]);
    Offer {
        agreed,
        score,
        shape: Shape::new(logits, region, window),
        mask: Mask {
            region,
            window,
            logits: Vec::new(),
        },
    }
}

/// An offer that covers the columns up to `right`.
fn wide(right: f32, score: f32) -> Offer {
    offer(0, score, &logits(|x, _| x < right))
}

#[test]
fn the_candidate_that_fits_the_box_wins_over_a_surer_one() {
    let bounds = [0.2, 0.3, 0.8, 0.7];
    let whole = boxed([0.0, 0.0, 1.0, 1.0], 0.99);
    let fits = boxed(bounds, 0.9);
    let small = boxed([0.4, 0.4, 0.5, 0.5], 0.95);
    let all = vec![whole.clone(), fits.clone(), small.clone()];
    assert_eq!(first(all, bounds, &[]), Some(0.9));
    assert_eq!(first(vec![whole, small], bounds, &[]), None, "none fits");
    let unsure = Candidate { iou: 0.4, ..fits };
    assert_eq!(first(vec![unsure], bounds, &[]), None);
    let empty = Candidate {
        iou: 1.0,
        logits: logits(|_, _| false),
    };
    assert_eq!(first(vec![empty], bounds, &[]), None);
    assert_eq!(first(Vec::new(), bounds, &[]), None);
}

#[test]
fn marks_decide_before_the_fit() {
    let bounds = [0.2, 0.2, 0.8, 0.8];
    let whole = boxed(bounds, 0.95);
    let part = boxed([0.2, 0.2, 0.8, 0.7], 0.9);
    let both = || vec![whole.clone(), part.clone()];
    let mark = |y, keep| PromptPoint {
        at: v(0.5, y),
        keep,
    };
    let best = |marks: &[PromptPoint]| first(both(), bounds, marks).unwrap();
    assert_eq!(best(&[]), 0.95);
    assert_eq!(best(&[mark(0.75, false)]), 0.9);
    assert_eq!(best(&[mark(0.75, true)]), 0.95);
}

#[test]
fn a_likeness_to_both_neighbours_steadies_the_choice() {
    let offers = [wide(1.0, 0.9), wide(0.8, 0.8)];
    let (all, part) = (&wide(1.0, 1.0).shape, &wide(0.8, 1.0).shape);
    assert!((all.likeness(part) - 0.8).abs() < 0.02);
    let choice = |before, after| steady_choice(&offers, before, after);
    assert_eq!(choice(None, None), Some(0));
    assert_eq!(choice(Some(part), Some(part)), Some(1));
    // One like each: the fit decides.
    assert_eq!(choice(Some(part), Some(all)), Some(0));
    // At the ends of a part there is one neighbour.
    assert_eq!(choice(None, Some(part)), Some(1));
    assert_eq!(choice(Some(all), None), Some(0));
    assert_eq!(steady_choice(&[], Some(all), Some(all)), None);
}

#[test]
fn an_offer_unlike_two_neighbours_that_are_alike_is_a_miss() {
    let stray = [wide(0.3, 0.9)];
    let (all, part) = (&wide(1.0, 1.0).shape, &wide(0.35, 1.0).shape);
    assert_eq!(steady_choice(&stray, Some(all), Some(all)), None);
    // It may be the first of a new look, or one neighbour may be the wrong one.
    assert_eq!(steady_choice(&stray, Some(all), Some(part)), Some(0));
    assert_eq!(steady_choice(&stray, Some(all), None), Some(0));
}

#[test]
fn marks_decide_before_the_neighbours() {
    let marked = Offer {
        agreed: 1,
        ..wide(0.7, 0.6)
    };
    let offers = [wide(1.0, 0.9), marked];
    let all = &wide(1.0, 1.0).shape;
    assert_eq!(steady_choice(&offers, Some(all), Some(all)), Some(1));
}

#[test]
fn shapes_are_compared_where_both_were_seen() {
    let left_half = logits(|x, _| x < 0.5);
    let window = [0.0, 0.0, 1.0, 1.0];
    let inside = Shape::new(&left_half, region(0.5, 0.5, 0.5, 0.5), window);
    // The same object, half of its box beyond the left edge: only its right part is seen.
    let shifted = Shape::new(&logits(|_, _| false), region(0.0, 0.5, 0.5, 0.5), window);
    assert!(inside.inside.iter().all(Option::is_some));
    let unseen = shifted.inside.iter().filter(|i| i.is_none()).count();
    assert_eq!(unseen, SHAPE_SIDE * SHAPE_SIDE / 2);
    assert_eq!(inside.likeness(&shifted), 1.0);
    assert_eq!(inside.likeness(&inside), 1.0);
}

#[test]
fn a_mask_with_unsure_parts_is_less_sure() {
    let ground = |unsure: f32| -> Vec<f32> {
        let of = |i: usize| match i % MASK_SIDE {
            0..100 => 4.0,
            100..150 => unsure,
            _ => -4.0,
        };
        (0..MASK_SIDE * MASK_SIDE).map(of).collect()
    };
    let all = 0..MASK_SIDE;
    let sure = |unsure, rows| sureness(&ground(unsure), &[all.clone(), rows]);
    assert_eq!(sure(-4.0, 0..MASK_SIDE), 1.0);
    assert_eq!(sure(4.0, 0..MASK_SIDE), 1.0);
    assert!((sure(0.5, 0..MASK_SIDE) - 100.0 / 150.0).abs() < 1e-3);
    // Rows beyond the picture repeat its last one and say nothing.
    let mut below = ground(-4.0);
    below[200 * MASK_SIDE..].fill(0.5);
    assert_eq!(sureness(&below, &[all.clone(), 0..200]), 1.0);
    assert_eq!(sureness(&below, &[200..MASK_SIDE, 0..200]), 0.0);
}

#[test]
fn an_unsure_ground_leaves_no_ghost_and_the_edge_stays_in_place() {
    // A straight edge between columns 99 and 100; the ground is a checkerboard around -3.
    let logits: Vec<f32> = (0..MASK_SIDE * MASK_SIDE)
        .map(|i| match (i % MASK_SIDE, i / MASK_SIDE) {
            (0..100, _) => 9.0,
            (x, y) if (x + y) % 2 == 0 => -1.5,
            _ => -5.0,
        })
        .collect();
    let smooth = smooth(&logits, [0..MASK_SIDE, 0..MASK_SIDE]);
    let row: Vec<f32> = smooth[50 * MASK_SIDE..51 * MASK_SIDE]
        .iter()
        .map(|l| opacity(*l))
        .collect();
    assert!(row[..99].iter().all(|a| *a == 1.0));
    assert!(row[99] > 0.6 && row[100] < 0.45, "{:?}", &row[98..102]);
    assert!(row[101..].iter().all(|a| *a == 0.0));
}

#[test]
fn an_object_cut_off_by_the_picture_does_not_fade_at_its_edge() {
    // The model sees nothing below the picture, which ends in row 200.
    let logits: Vec<f32> = (0..MASK_SIDE * MASK_SIDE)
        .map(|i| if i / MASK_SIDE < 200 { 9.0 } else { -9.0 })
        .collect();
    let rows = seen_samples(100.0, 256.0, 300.0);
    assert_eq!(rows, 0..200);
    let smooth = smooth(&logits, [0..MASK_SIDE, rows]);
    assert!(smooth.iter().all(|l| opacity(*l) == 1.0));
    assert_eq!(seen_samples(-51.2, 512.0, 900.0), 26..256);
    assert_eq!(seen_samples(0.2, 0.5, 900.0), 0..MASK_SIDE);
}

// --- Between keyframes ------------------------------------------------------------------------

/// `keys` as `(frame, good)`; the sources of the frames `0..count` once all is known.
fn sources(keys: &[(i64, bool)], count: i64) -> Vec<Source> {
    let keys: Vec<_> = keys.iter().map(|k| (Time(k.0 * FRAME), k.1)).collect();
    let now = Time((count - 1) * FRAME);
    (0..count)
        .map(|t| source(&keys, Time(t * FRAME), now, true).unwrap())
        .collect()
}

#[test]
fn frames_between_good_keyframes_mix_both() {
    let s = sources(&[(0, true), (15, true)], 20);
    assert_eq!(s[0], Source::Key(0));
    assert_eq!(s[3], Source::Between(0, 1, 0.2));
    assert_eq!(s[15], Source::Key(1));
    assert_eq!(
        s[19],
        Source::Key(1),
        "after the last one it is moved along"
    );
}

#[test]
fn one_miss_is_bridged_and_two_are_lost() {
    let s = sources(&[(0, true), (15, false), (30, true)], 31);
    assert_eq!(s[15], Source::Between(0, 2, 0.5));
    let s = sources(&[(0, true), (15, false), (30, false), (45, true)], 46);
    for (t, s) in s.iter().enumerate() {
        let want = match t {
            0..=7 => Source::Key(0),
            8..=37 => Source::Lost,
            _ => Source::Key(3),
        };
        assert_eq!(*s, want, "frame {t}");
    }
    // At the ends of a part there is only one side.
    let s = sources(&[(0, false), (15, true), (30, false)], 40);
    assert_eq!(
        (s[0], s[7], s[8]),
        (Source::Lost, Source::Lost, Source::Key(1))
    );
    assert_eq!(
        (s[22], s[23], s[39]),
        (Source::Key(1), Source::Lost, Source::Lost)
    );
}

#[test]
fn a_decision_never_changes_with_later_keyframes() {
    // Every pattern of eight keyframes: what is decided early is what is decided at the end.
    for pattern in 0..256u32 {
        let all: Vec<_> = (0..8)
            .map(|k| (Time(k * STEP * FRAME), pattern >> k & 1 == 1))
            .collect();
        let end = 8 * STEP;
        for t in 0..end {
            let time = Time(t * FRAME);
            let last = source(&all, time, Time(end * FRAME), true).unwrap();
            for now in t..end {
                let known = &all[..=(now / STEP) as usize];
                if let Some(early) = source(known, time, Time(now * FRAME), false) {
                    assert_eq!(early, last, "pattern {pattern:08b}, frame {t} at {now}");
                }
            }
        }
    }
}

// --- The whole run, with a fake model ---------------------------------------------------------

/// "Segments" the bright pixels of the crop. `calls` counts the runs; those listed in `misses` find
/// nothing. On a ground brighter than usual it prefers a mask without the lowest quarter.
#[derive(Clone, Default)]
struct Fake {
    calls: Arc<Mutex<usize>>,
    misses: Vec<usize>,
}

impl ObjectModel for Fake {
    fn candidates(
        &mut self,
        crop: &RgbPicture,
        prompts: &[Vec<PromptPoint>],
        _cancel: &AtomicBool,
    ) -> Result<Vec<Candidate>, VisionError> {
        assert_eq!((crop.width(), crop.height()), (1024, 1024));
        assert_eq!(prompts.len(), LAYOUTS.len());
        let mut calls = self.calls.lock().unwrap();
        *calls += 1;
        if self.misses.contains(&(*calls - 1)) {
            return Ok(Vec::new());
        }
        let small = crop.scaled(MASK_SIDE as u32, MASK_SIDE as u32);
        let pixels = small.data().as_chunks::<3>().0;
        let logits: Vec<f32> = (pixels.iter())
            .map(|p| (f32::from(p[0]) - 128.0) / 8.0)
            .collect();
        let whole = |iou| Candidate {
            iou,
            logits: logits.clone(),
        };
        if pixels[MASK_SIDE * MASK_SIDE / 2][0] < 40 {
            return Ok(vec![whole(0.95)]);
        }
        let [_, top, _, bottom] = mask_bounds(&logits).unwrap();
        let end = ((bottom - (bottom - top) / 4.0) * MASK_SIDE as f32) as usize;
        let mut part = whole(0.95);
        part.logits[end * MASK_SIDE..].fill(-9.0);
        Ok(vec![whole(0.65), part])
    }
}

const W: u32 = 320;
const H: u32 = 180;

/// A bright disc on a dark ground; `x` is its centre and `r` its radius, in pixels.
fn scene(x: f32, r: f32) -> (RgbPicture, Region) {
    let pixels = (0..H).flat_map(|py| {
        (0..W).map(move |px| {
            let far = (px as f32 + 0.5 - x).hypot(py as f32 + 0.5 - 90.0);
            [(20.0 + 215.0 * (r + 0.5 - far).clamp(0.0, 1.0)) as u8; 3]
        })
    });
    let picture = RgbPicture::new(W, H, pixels.flatten().collect()).unwrap();
    let size = v(2.0 * r / W as f32, 2.0 * r / H as f32);
    let center = v(x / W as f32, 0.5);
    (picture, Region { center, size })
}

/// `frame` on a ground that makes [`Fake`] choose badly.
fn misleading(frame: ObjectFrame) -> ObjectFrame {
    let data = frame.picture.data().iter().map(|v| (*v).max(60)).collect();
    let picture = RgbPicture::new(W, H, data).unwrap();
    ObjectFrame { picture, ..frame }
}

fn frame(t: i64, x: f32, r: f32) -> ObjectFrame {
    let (picture, region) = scene(x, r);
    ObjectFrame {
        time: Time(t * FRAME),
        picture,
        region: Some(region),
        cut: false,
    }
}

fn run(model: Fake, frames: impl IntoIterator<Item = ObjectFrame>) -> Vec<StableMatte> {
    let mut mattes = ObjectMattes::new(model, Vec::new());
    let mut out = Vec::new();
    for frame in frames {
        out.extend(mattes.push(frame, &NEVER).unwrap());
    }
    out.extend(mattes.finish().unwrap());
    out
}

/// Centre (x) and area of a matte.
fn measure(matte: &GreyImage) -> (f32, f32) {
    let (mut sum, mut area) = (0.0, 0.0);
    for (i, a) in matte.data.iter().enumerate() {
        let a = f32::from(*a) / 255.0;
        area += a;
        sum += a * ((i % matte.width as usize) as f32 + 0.5);
    }
    (sum / area, area)
}

#[test]
fn a_moving_growing_object_is_followed_between_keyframes() {
    let place = |t: i64| (60.0 + 3.0 * t as f32, 20.0 + 0.3 * t as f32);
    let model = Fake::default();
    let out = run(
        model.clone(),
        (0..61).map(|t| frame(t, place(t).0, place(t).1)),
    );
    assert_eq!(*model.calls.lock().unwrap(), 5, "frames 0, 15, 30, 45, 60");
    assert_eq!(out.len(), 61);
    for (t, out) in (0..61).zip(&out) {
        assert_eq!(out.time, Time(t * FRAME));
        let (x, r) = place(t);
        let matte = out.matte.as_ref().unwrap();
        assert_eq!((matte.width, matte.height), (W, H));
        let (found, area) = measure(matte);
        assert!((found - x).abs() < 1.0, "frame {t}: {found} instead of {x}");
        let want = std::f32::consts::PI * r * r;
        assert!(
            (area / want - 1.0).abs() < 0.08,
            "frame {t}: {area} of {want}"
        );
    }
}

#[test]
fn cuts_and_the_ends_of_the_track_start_anew() {
    let model = Fake::default();
    let out = run(
        model.clone(),
        (0..40).map(|t| ObjectFrame {
            cut: t == 20,
            region: (t < 30).then(|| scene(100.0, 25.0).1),
            ..frame(t, 100.0, 25.0)
        }),
    );
    assert_eq!(*model.calls.lock().unwrap(), 3, "frames 0, 15, 20");
    for (t, out) in (0..).zip(&out) {
        assert_eq!(out.time, Time(t * FRAME));
        assert_eq!(out.cut, t == 20);
        assert_eq!(out.matte.is_some(), t < 30, "frame {t}");
    }
    // The last shown one is not mixed with nothing.
    let area = |t: usize| measure(out[t].matte.as_ref().unwrap()).1;
    assert!((area(29) / area(25) - 1.0).abs() < 0.01);
}

#[test]
fn a_short_loss_is_bridged_and_a_long_one_is_empty() {
    let shown = |misses: &[usize]| -> Vec<bool> {
        let model = Fake {
            misses: misses.to_vec(),
            ..Fake::default()
        };
        let out = run(model, (0..91).map(|t| frame(t, 100.0, 25.0)));
        assert_eq!(out.len(), 91);
        out.iter().map(|m| m.matte.is_some()).collect()
    };
    assert!(shown(&[2]).iter().all(|s| *s));
    let long = shown(&[2, 3, 4]);
    let lost: Vec<_> = (0..91).filter(|t| !long[*t]).collect();
    assert_eq!(lost, (23..=67).collect::<Vec<_>>());
    assert!(shown(&[0, 1, 2, 3, 4, 5, 6]).iter().all(|s| !*s));
}

#[test]
fn a_mask_much_smaller_than_its_box_is_a_miss() {
    // The bright area shrinks at one keyframe while the box stays.
    let out = run(
        Fake::default(),
        (0..61).map(|t| {
            let steady = scene(160.0, 40.0).1;
            let r = if t == 30 { 21.0 } else { 40.0 };
            ObjectFrame {
                region: Some(steady),
                ..frame(t, 160.0, r)
            }
        }),
    );
    let area = |t: usize| measure(out[t].matte.as_ref().unwrap()).1;
    assert!((area(30) / area(5) - 1.0).abs() < 0.05, "bridged");
}

#[test]
fn one_wrong_keyframe_among_good_ones_changes_nothing() {
    let clip = |bad: &[i64]| {
        let frames = (0..76).map(|t| {
            let frame = frame(t, 100.0 + t as f32, 25.0);
            if bad.contains(&t) {
                misleading(frame)
            } else {
                frame
            }
        });
        let out = run(Fake::default(), frames);
        let area = |m: &StableMatte| measure(m.matte.as_ref().unwrap()).1;
        out.iter().map(area).collect::<Vec<_>>()
    };
    let good = clip(&[]);
    for bad in [&[30][..], &[0], &[75], &[15, 45]] {
        for (t, (a, b)) in clip(bad).iter().zip(&good).enumerate() {
            assert!((a / b - 1.0).abs() < 0.02, "{bad:?}, frame {t}: {a}, {b}");
        }
    }
    // Alone it is what the model prefers.
    let frames = (0..10).map(|t| misleading(frame(t, 100.0, 25.0)));
    let alone = run(Fake::default(), frames);
    let area = measure(alone[5].matte.as_ref().unwrap()).1;
    assert!(area < 0.85 * good[5], "{area} of {}", good[5]);
}

#[test]
fn few_frames_are_held() {
    let mut mattes = ObjectMattes::new(Fake::default(), Vec::new());
    for t in 0..200 {
        mattes.push(frame(t, 100.0, 25.0), &NEVER).unwrap();
        assert!(mattes.waiting.len() <= 48 && mattes.keys.len() <= 4);
    }
    let other = ObjectFrame {
        picture: RgbPicture::new(2, 2, vec![0; 12]).unwrap(),
        ..frame(200, 100.0, 25.0)
    };
    let refused = mattes.push(other, &NEVER);
    assert!(matches!(refused, Err(VisionError::InvalidImage)));
}

#[test]
fn a_run_with_its_margin_equals_the_whole_video() {
    let clip = |range: std::ops::Range<i64>| {
        // The choice hangs on the neighbours in many places; every run starts with a wrong one.
        let start = range.start;
        let frames = range.map(|t| {
            let frame = frame(t, 60.0 + t as f32 * 0.8, 24.0);
            if t == start || [2, 4, 5, 8, 9, 11].contains(&(t / STEP)) {
                misleading(frame)
            } else {
                frame
            }
        });
        run(Fake::default(), frames)
    };
    let whole = clip(0..240);
    let margin = (OBJECT_MARGIN.flicks() as u64).div_ceil(FRAME as u64) as i64;
    for start in (60..130).step_by(7) {
        let part = clip(start - margin..start + 30 + margin);
        let range = |from: i64| from as usize..from as usize + 30;
        assert!(part[range(margin)] == whole[range(start)], "from {start}");
    }
}

#[test]
fn sizes_and_boxes() {
    assert_eq!(object_matte_size(1920, 1080), (960, 540));
    assert_eq!(object_matte_size(1080, 1920), (540, 960));
    assert_eq!(object_matte_size(464, 832), (464, 832));
    let sample = |t: i64, x: f32| app_core::tracking::RegionSample {
        time: Time(t),
        center: v(x, 0.5),
        size: v(0.1, 0.1),
    };
    let track = RegionTrack {
        samples: vec![sample(100, 0.2), sample(200, 0.4)],
    };
    assert_eq!(region_at(&track, Time(99)), None);
    assert_eq!(region_at(&track, Time(201)), None);
    let middle = region_at(&track, Time(150)).unwrap();
    assert!((middle.center.x - 0.3).abs() < 1e-6);
    let empty = RegionTrack {
        samples: Vec::new(),
    };
    assert_eq!(region_at(&empty, Time(0)), None);
}
