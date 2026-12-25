use proptest::prelude::*;

use super::*;
use crate::command::test_support::{empty, t, video};
use crate::effects::EffectCatalog;
use crate::placement::source_placement;
use crate::props::{CropInsets, Flip};
use crate::tracking::RegionSample;

/// The 5 s 16:9 video on a 9:16 canvas.
fn portrait() -> (Project, Clip) {
    let mut project = empty();
    (project.settings.width, project.settings.height) = (1080, 1920);
    let clip = video(&project, 0.0, 4.0, 0.0);
    (project, clip)
}

/// A subject whose centre is at `at(seconds)`, every tenth of a second.
fn subject(from: f64, to: f64, at: impl Fn(f64) -> (f32, f32)) -> RegionTrack {
    let samples = ((from * 10.0) as i64..=(to * 10.0) as i64)
        .map(|k| {
            let s = k as f64 / 10.0;
            let (x, y) = at(s);
            RegionSample {
                time: t(s),
                center: Vec2 { x, y },
                size: Vec2 { x: 0.1, y: 0.2 },
            }
        })
        .collect();
    RegionTrack { samples }
}

fn scene(from: f64, to: f64, subject: Option<RegionTrack>) -> SubjectScene {
    SubjectScene {
        range: t(from)..t(to),
        subject,
    }
}

/// `clip` with the reframe applied, as `AutoReframe` does.
fn applied(clip: &Clip, reframe: &Reframe) -> Clip {
    let mut clip = clip.clone();
    let visual = clip.visual.as_mut().unwrap();
    let sign = visual.scale.at(Time::ZERO);
    visual.fit = FitMode::Fill;
    visual.scale = Animated::constant(Vec2 {
        x: reframe.scale.copysign(sign.x),
        y: reframe.scale.copysign(sign.y),
    });
    visual.position = reframe.position.clone();
    clip
}

/// Where the source point is on the canvas, as fractions of it.
fn on_canvas(project: &Project, clip: &Clip, seconds: f64, uv: (f32, f32)) -> (f32, f32) {
    let catalog = EffectCatalog::default();
    let placement = source_placement(project, clip, t(seconds), &catalog).unwrap();
    let (x, y) = placement.canvas_point(uv);
    (
        x / project.settings.width as f32,
        y / project.settings.height as f32,
    )
}

#[test]
fn a_moving_subject_stays_in_view() {
    let (project, clip) = portrait();
    let at = |s: f64| (0.2 + 0.15 * s as f32, 0.4);
    let scenes = [scene(0.0, 5.0, Some(subject(0.0, 4.0, at)))];
    let reframe = reframe(&project, &clip, &scenes).unwrap().unwrap();
    assert_eq!(reframe.scale, 1.0);
    let keys = reframe.position.keyframes.len();
    assert!((2..30).contains(&keys), "{keys} keys");
    let clip = applied(&clip, &reframe);
    for k in 0..40 {
        let s = f64::from(k) / 10.0;
        let (x, y) = on_canvas(&project, &clip, s, at(s));
        assert!((x - 0.5).abs() < 0.15, "{s} s: {x}");
        assert!((y - 0.4).abs() < 1e-3, "no room up or down: {y}");
    }
}

#[test]
fn small_movements_do_not_move_the_view() {
    let (project, clip) = portrait();
    let at = |s: f64| (0.6 + 0.01 * (s * 9.0).sin() as f32, 0.5);
    let scenes = [scene(0.0, 5.0, Some(subject(0.0, 4.0, at)))];
    let reframe = reframe(&project, &clip, &scenes).unwrap().unwrap();
    assert!(!reframe.position.is_animated(), "{:?}", reframe.position);
}

#[test]
fn the_view_jumps_between_scenes_and_is_centred_without_a_subject() {
    let (project, clip) = portrait();
    let scenes = [
        scene(0.0, 1.0, Some(subject(0.0, 1.0, |_| (0.3, 0.5)))),
        scene(1.0, 2.0, None),
        scene(2.0, 5.0, Some(subject(2.0, 4.0, |_| (0.95, 0.5)))),
    ];
    let reframe = reframe(&project, &clip, &scenes).unwrap().unwrap();
    let position = |s: f64| reframe.position.at(t(s)).x;
    let steady = |a: f64, b: f64| assert!((position(a) - position(b)).abs() < 1e-6);
    steady(0.0, 0.99);
    steady(1.0, 1.99);
    steady(2.0, 3.99);
    assert_eq!(position(1.5), 0.0);
    assert!(position(0.5) > 0.5);
    // The last subject is at the edge: the picture ends at the canvas edge.
    let clip = applied(&clip, &reframe);
    let (right, _) = on_canvas(&project, &clip, 3.0, (1.0, 0.5));
    assert!((right - 1.0).abs() < 1e-4, "{right}");
}

#[test]
fn a_box_larger_than_the_picture_counts_only_where_it_is_seen() {
    let v = |x, y| Vec2 { x, y };
    let centre = seen_centre((v(0.3, 0.5), v(0.2, 0.4)));
    assert!((centre.x - 0.3).abs() < 1e-6 && (centre.y - 0.5).abs() < 1e-6);
    // From x -0.2 to 1.8, and from y 0.9 on.
    let centre = seen_centre((v(0.8, 1.4), v(2.0, 1.0)));
    assert!((centre.x - 0.5).abs() < 1e-6 && (centre.y - 0.95).abs() < 1e-6);
}

#[test]
fn the_same_ratio_needs_nothing_and_a_photo_is_refused() {
    let project = empty();
    let clip = video(&project, 0.0, 2.0, 0.0);
    let scenes = [scene(0.0, 5.0, Some(subject(0.0, 4.0, |_| (0.2, 0.5))))];
    assert_eq!(reframe(&project, &clip, &scenes), Ok(None));
    let photo = crate::command::test_support::image(&project, 0.0, 1.0);
    assert_eq!(reframe(&project, &photo, &[]), Err(ReframeError::NotVideo));
}

proptest! {
    /// Whatever the crop, flip, mirroring and rotation, the canvas is covered: also between frames
    /// when nothing about the picture changes.
    #[test]
    fn the_canvas_is_always_covered(
        rotation in prop::sample::select(vec![0.0f32, 90.0, 180.0, 5.0, -33.0]),
        turning in any::<bool>(),
        (left, top) in (0.0f32..0.4, 0.0f32..0.4),
        (h, v, mirrored) in (any::<bool>(), any::<bool>(), any::<bool>()),
        points in prop::collection::vec((0.0f32..1.0, 0.0f32..1.0), 41),
        wide in any::<bool>(),
        frame in 0i64..120,
    ) {
        let (mut project, mut clip) = portrait();
        if wide {
            (project.settings.width, project.settings.height) = (2560, 1080);
        }
        let visual = clip.visual.as_mut().unwrap();
        visual.rotation.value = rotation;
        if turning {
            visual.rotation.keyframes = [(0.0, rotation), (4.0, rotation + 50.0)]
                .map(|(s, value)| Keyframe { time: t(s), value, easing: Easing::Linear })
                .to_vec();
        }
        visual.crop.value = CropInsets { left, top, right: 0.1, bottom: 0.0 };
        visual.flip = Flip { horizontal: h, vertical: v };
        if mirrored {
            visual.scale.value.x = -1.0;
        }
        let track = subject(0.0, 4.0, |s| points[(s * 10.0).round() as usize]);
        if let Some(found) = reframe(&project, &clip, &[scene(0.0, 5.0, Some(track))]).unwrap() {
            let clip = applied(&clip, &found);
            let time = Time(frame * project.settings.frame_rate.frame_duration().flicks());
            let placement = source_placement(&project, &clip, time, &EffectCatalog::default()).unwrap();
            let inverse = placement.transform.inverse();
            let (w, hh) = (project.settings.width as f32, project.settings.height as f32);
            for corner in [(0.0, 0.0), (w, 0.0), (0.0, hh), (w, hh)] {
                let (u, v) = inverse.apply(corner);
                prop_assert!((-1e-3..=1.001).contains(&u) && (-1e-3..=1.001).contains(&v), "{u} {v}");
            }
        }
    }
}
