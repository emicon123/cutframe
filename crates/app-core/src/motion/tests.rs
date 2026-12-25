use proptest::prelude::*;

use super::*;
use crate::command::test_support::{empty, t, video};
use crate::model::ClipFields;
use crate::placement::source_placement;
use crate::props::VisualProps;

const FRAME: i64 = FLICKS_PER_SECOND / 30;

fn step(dx: f32, dy: f32, angle: f32, ln_scale: f32) -> MotionStep {
    MotionStep {
        dx,
        dy,
        angle,
        ln_scale,
    }
}

/// 30 fps frames with these steps.
fn frames(steps: impl IntoIterator<Item = MotionStep>) -> Vec<(Time, MotionStep)> {
    steps
        .into_iter()
        .enumerate()
        .map(|(k, s)| (Time(k as i64 * FRAME), s))
        .collect()
}

fn path(steps: impl IntoIterator<Item = MotionStep>) -> MotionPath {
    let frames = frames(steps);
    let end = Time(frames.len() as i64 * FRAME);
    MotionPath::new(MediaId::new(), end, &frames).unwrap()
}

/// A shaky hand: deterministic, no drift.
fn shake(k: usize) -> MotionStep {
    let wave = |f: f64, a: f64| ((k as f64 * f).sin() - ((k as f64 - 1.0) * f).sin()) * a;
    step(
        wave(1.3, 0.012) as f32,
        wave(0.9, 0.015) as f32,
        wave(1.7, 0.006) as f32,
        wave(0.7, 0.003) as f32,
    )
}

#[test]
fn rounding_never_adds_up_and_the_file_gives_the_same_numbers() {
    let steps: Vec<_> = (0..3000)
        .map(|_| step(1.0e-5, -7.0e-6, 3.0e-6, 0.0))
        .collect();
    let path = path(steps);
    let last = path.samples.as_slice().last().unwrap();
    assert!((last.dx - 2999.0 * 1.0e-5).abs() < 2.0 * UNIT, "{last:?}");
    assert!((last.dy + 2999.0 * 7.0e-6).abs() < 2.0 * UNIT, "{last:?}");
    let text = serde_json::to_string(&path).unwrap();
    assert!(text.len() < 3000 * 16 + 200, "{} bytes", text.len());
    assert_eq!(serde_json::from_str::<MotionPath>(&text).unwrap(), path);
}

#[test]
fn a_long_frame_is_repeated_and_a_wild_step_is_no_motion() {
    let frames = [
        (Time(100), MotionStep::default()),
        (Time(100 + 12 * FLICKS_PER_SECOND), step(0.1, 0.0, 0.0, 0.0)),
        (Time(200 + 12 * FLICKS_PER_SECOND), step(0.7, 0.2, 0.0, 0.0)),
    ];
    let samples = MotionSamples::from_steps(&frames).unwrap();
    let all = samples.as_slice();
    assert_eq!(all.len(), 5, "two still frames in the 12 s one");
    assert_eq!(all[0].time, Time(100));
    assert_eq!(all[2].dx, 0.0);
    assert!((all[3].dx - 0.1).abs() < UNIT && all[4].dx == all[3].dx && all[4].dy == 0.0);
    assert_eq!(all[4].time, frames[2].0);
    assert_eq!(samples.shown_at(Time(0)), 0);
    assert_eq!(samples.shown_at(frames[2].0 - Time(1)), 3);
    assert_eq!(samples.shown_at(Time(i64::MAX)), 4);
}

#[test]
fn frames_out_of_order_and_broken_files_are_refused() {
    let zero = MotionStep::default();
    assert!(MotionSamples::from_steps(&[]).is_none());
    assert!(MotionSamples::from_steps(&[(Time(5), zero), (Time(5), zero)]).is_none());
    assert!(MotionPath::new(MediaId::new(), Time(0), &[(Time(0), zero)]).is_none());
    assert!(MotionSamples::from_packed(Time(0), vec![0; 13]).is_none());
    assert!(MotionSamples::from_packed(Time(0), Vec::new()).is_none());
    assert!(
        MotionSamples::from_packed(Time(0), vec![0; 24]).is_none(),
        "no time passes"
    );
}

#[test]
fn a_steady_pan_is_left_alone() {
    let path = path((0..200).map(|_| step(0.004, -0.002, 0.001, 0.0005)));
    for level in [
        StabilizeLevel::Light,
        StabilizeLevel::Medium,
        StabilizeLevel::Strong,
    ] {
        for index in [0, 1, 50, 199] {
            let c = correction(path.samples.as_slice(), index, level);
            let most = [c.dx, c.dy, c.angle, c.ln_scale]
                .into_iter()
                .fold(0.0f64, |a, b| a.max(b.abs()));
            assert!(most < 4.0 * UNIT, "{level:?} {index}: {c:?}");
        }
        let zoom = zoom_for(&path, &(Time(0)..path.end), level, 16.0 / 9.0);
        assert!(zoom < 1.002, "{zoom}");
    }
}

/// The way the steadied picture still moves, against the raw one: the sum of the second
/// differences.
#[test]
fn shake_is_taken_out_and_a_stronger_level_reaches_slower_sway() {
    let shaky = path((0..300).map(shake));
    let samples = shaky.samples.as_slice();
    let rough = |f: &dyn Fn(usize) -> f64| {
        (101..200)
            .map(|k| (f(k + 1) - 2.0 * f(k) + f(k - 1)).abs())
            .sum::<f64>()
    };
    let raw = rough(&|k| samples[k].dy);
    let light = rough(&|k| samples[k].dy + correction(samples, k, StabilizeLevel::Light).dy);
    assert!(light < raw * 0.05, "{light} of {raw}");

    // A sway of 2.5 s: light leaves most of it, strong takes most of it.
    let slow = path((0..300).map(|k| {
        let at = |k: f64| (k * std::f64::consts::TAU / 75.0).sin() * 0.03;
        step(
            (at(f64::from(k)) - at(f64::from(k) - 1.0)) as f32,
            0.0,
            0.0,
            0.0,
        )
    }));
    let samples = slow.samples.as_slice();
    let left = |level| {
        (100..200)
            .map(|k| (samples[k].dx + correction(samples, k, level).dx).abs())
            .fold(0.0, f64::max)
    };
    let mean = samples.iter().map(|s| s.dx).sum::<f64>() / 300.0;
    assert!(left(StabilizeLevel::Light) > 0.015 + mean.abs());
    assert!(left(StabilizeLevel::Strong) < 0.01 + mean.abs());
}

fn stabilised(path: MotionPath, level: StabilizeLevel, zoom: f32) -> (Project, Clip) {
    let mut project = empty();
    let clip = Clip::from(ClipFields {
        visual: Some(VisualProps {
            stabilize: Some(Stabilize { level, zoom }),
            ..VisualProps::default()
        }),
        ..video(&project, 0.0, 3.0, 0.0).into()
    });
    project.motion_paths.push(MotionPath {
        media: project.media[0].id,
        ..path
    });
    (project, clip)
}

#[test]
fn the_correction_fades_out_past_the_path_and_the_zoom_stays() {
    let (project, clip) = stabilised(path((0..60).map(shake)), StabilizeLevel::Medium, 1.1);
    let map = |t: Time| stabilize_map(&project, &clip, t).unwrap();
    let zoomed = Correction::default().to_source(f64::from(1.1f32), 16.0 / 9.0);
    let off = |t: Time| {
        let (a, b) = (map(t).to_source.apply((0.5, 0.5)), zoomed.apply((0.5, 0.5)));
        (a.0 - b.0).hypot(a.1 - b.1)
    };
    let end = Time(60 * FRAME);
    let last = off(end - Time(1));
    assert!(last > 1e-3, "{last}");
    let half = off(end + t(0.25));
    assert!((half / last - 0.5).abs() < 0.05, "{half} of {last}");
    assert_eq!(map(end + t(0.5)).to_source, zoomed);
    assert_eq!(map(end + t(0.5)).zoom, 1.1);
    // Without any path the picture is only enlarged; without `stabilize` there is no map.
    let mut bare = project.clone();
    bare.motion_paths.clear();
    assert_eq!(
        stabilize_map(&bare, &clip, Time(0)).unwrap().to_source,
        zoomed
    );
    let mut plain = clip.clone();
    plain.visual.as_mut().unwrap().stabilize = None;
    assert_eq!(stabilize_map(&project, &plain, Time(0)), None);
}

#[test]
fn the_path_that_covers_a_clip_is_chosen() {
    let (mut project, clip) = stabilised(path((0..150).map(shake)), StabilizeLevel::Light, 1.0);
    assert!(project.motion_covered(&clip));
    let short = MotionPath {
        media: project.media[0].id,
        ..path((0..30).map(shake))
    };
    project.motion_paths.insert(0, short.clone());
    assert_eq!(project.motion_path(&clip).unwrap().end, Time(150 * FRAME));
    project.motion_paths.truncate(1);
    assert_eq!(project.motion_path(&clip), Some(&short));
    assert!(!project.motion_covered(&clip));
    // A photo has no motion.
    let photo = crate::command::test_support::image(&project, 0.0, 1.0);
    assert!(project.motion_path(&photo).is_none() && !project.motion_covered(&photo));
}

proptest! {
    /// Whatever the motion, no corner of the steadied picture lies outside the source.
    #[test]
    fn no_border_ever_shows(
        steps in prop::collection::vec((-0.2f32..0.2, -0.2f32..0.2, -0.3f32..0.3, -0.1f32..0.1), 2..80),
        level in prop::sample::select(vec![StabilizeLevel::Light, StabilizeLevel::Medium, StabilizeLevel::Strong]),
        at in 0i64..100,
    ) {
        let path = path(steps.into_iter().map(|(a, b, c, d)| step(a, b, c, d)));
        let zoom = zoom_for(&path, &(path.start..path.end), level, 16.0 / 9.0);
        prop_assert!((1.0..=level.max_zoom()).contains(&zoom));
        let (project, clip) = stabilised(path, level, zoom);
        let map = stabilize_map(&project, &clip, Time(at * FRAME)).unwrap();
        for corner in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let (u, v) = map.to_source.apply(corner);
            prop_assert!((-1e-5..=1.0 + 1e-5).contains(&u) && (-1e-5..=1.0 + 1e-5).contains(&v), "{u} {v}");
        }
    }

    /// What the picture shows at a canvas point is what `canvas_point` puts there.
    #[test]
    fn canvas_point_undoes_the_map(u in 0.0f32..1.0, v in 0.0f32..1.0, k in 0i64..60) {
        let (project, clip) = stabilised(path((0..60).map(shake)), StabilizeLevel::Strong, 1.2);
        let time = Time(k * FRAME);
        let catalog = crate::effects::EffectCatalog::default();
        let placement = source_placement(&project, &clip, time, &catalog).unwrap();
        let map = placement.stabilize.unwrap();
        prop_assert_eq!(map, stabilize_map(&project, &clip, clip.frame_sample_time(time, Time(FRAME)).unwrap()).unwrap());
        let shown = placement.transform.apply((u, v));
        let back = placement.canvas_point(map.to_source.apply((u, v)));
        prop_assert!((shown.0 - back.0).hypot(shown.1 - back.1) < 0.02, "{shown:?} {back:?}");
    }
}

/// `cargo test -p app-core --release -- --ignored --nocapture motion_timing`
#[test]
#[ignore = "timing"]
fn motion_timing() {
    // Fifteen minutes at 60 fps, the longest path.
    let steps = (0..MAX_MOTION_SAMPLES).map(|k| (Time(k as i64 * FRAME / 2), shake(k)));
    let frames: Vec<_> = steps.collect();
    let end = Time(MAX_MOTION_SAMPLES as i64 * FRAME / 2);
    let path = MotionPath::new(MediaId::new(), end, &frames).unwrap();
    let started = std::time::Instant::now();
    let zoom = zoom_for(
        &path,
        &(Time::ZERO..end),
        StabilizeLevel::Strong,
        16.0 / 9.0,
    );
    let elapsed = started.elapsed();
    println!(
        "zoom {zoom}: {elapsed:?}, {:?} a frame",
        elapsed / MAX_MOTION_SAMPLES as u32
    );
    let started = std::time::Instant::now();
    assert!(path.check());
    println!("check: {:?}", started.elapsed());
}
