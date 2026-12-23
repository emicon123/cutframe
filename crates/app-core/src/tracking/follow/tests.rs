use proptest::prelude::*;

use super::*;
use crate::media::samples;
use crate::model::ClipFields;
use crate::model::{ClipId, Rgba8, Track, TrackKind};
use crate::props::{CropInsets, Flip, VisualProps};
use crate::time::{FLICKS_PER_SECOND, Speed};
use crate::tracking::{RegionSample, RegionTrack, TrackedRegionId, TrackedRegionKind};

fn t(seconds: f64) -> Time {
    Time((seconds * FLICKS_PER_SECOND as f64).round() as i64)
}

/// The region moves right from x 0.2 to 0.8 over media 0..5 s at y 0.4, sampled every 1/30 s.
fn region(media: crate::media::MediaId) -> TrackedRegion {
    let step = FLICKS_PER_SECOND / 30;
    let samples = (0..=150)
        .map(|k| RegionSample {
            time: Time(k * step),
            center: Vec2 {
                x: 0.2 + 0.6 * k as f32 / 150.0,
                y: 0.4,
            },
            size: Vec2 { x: 0.1, y: 0.1 },
        })
        .collect();
    TrackedRegion {
        id: TrackedRegionId::new(),
        media,
        kind: TrackedRegionKind::Object,
        number: 1,
        name: None,
        track: RegionTrack { samples },
    }
}

/// The region's centre x at media time `m` seconds.
fn region_x(m: f64) -> f32 {
    0.2 + 0.6 * (m / 5.0) as f32
}

struct Setup {
    project: Project,
    source: Clip,
    follower: Clip,
    region: TrackedRegion,
}

/// A 1920x1080 project; the source: the 5 s video at 0..4 s from media 0; the follower: a title
/// at 1..3 s at position (0.1, 0.2).
fn setup(edit_source: impl FnOnce(&mut Clip), edit_follower: impl FnOnce(&mut Clip)) -> Setup {
    let mut project = Project::new("Follow");
    project.media = vec![samples::video(1)];
    let media = project.media[0].id;
    let mut source = Clip::from(ClipFields {
        id: ClipId::new(),
        source: ClipSource::media_at(media, Time::ZERO),
        ..Clip::color("v", Time::ZERO, t(4.0), Rgba8::BLACK).into()
    });
    edit_source(&mut source);
    let mut follower = Clip::text("title", t(1.0), t(2.0), "Hi");
    follower.visual.as_mut().unwrap().position = Animated::constant(Vec2 { x: 0.1, y: 0.2 });
    edit_follower(&mut follower);
    project
        .tracks
        .insert(0, Track::new(TrackKind::Text, "Text 1"));
    project.tracks[0].clips.push(follower.clone());
    let main = project.main_index().unwrap();
    project.tracks[main].clips.push(source.clone());
    let region = region(media);
    Setup {
        project,
        source,
        follower,
        region,
    }
}

fn follow(s: &Setup, at: Time) -> Result<Animated<Vec2>, FollowError> {
    follow_keyframes(
        &s.project,
        &s.follower,
        &s.source,
        &s.region,
        at,
        &EffectCatalog::default(),
        &FollowOptions::for_rate(s.project.settings.frame_rate),
    )
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.0015
}

#[test]
fn identity_placement_moves_the_follower_with_the_object_keeping_the_anchor_offset() {
    let s = setup(|_| {}, |_| {});
    let keys = follow(&s, t(2.0)).unwrap();
    assert!(keys.keyframes.len() >= 2);
    // At the anchor (local 1 s) the follower stays exactly where it was.
    let anchor = keys.at(t(1.0));
    assert!(close(anchor.x, 0.1) && close(anchor.y, 0.2), "{anchor:?}");
    // Elsewhere it moves by the object's displacement (source time = timeline time).
    for local in [0.0, 0.5, 1.5, 1.9] {
        let p = keys.at(t(local));
        let expected = 0.1 + region_x(1.0 + local) - region_x(2.0);
        assert!(close(p.x, expected), "{local}: {} vs {expected}", p.x);
        assert!(close(p.y, 0.2));
    }
    // A linear path thins to its two ends.
    assert_eq!(keys.keyframes.len(), 2);
    assert!(keys.keyframes.iter().all(|k| k.easing == Easing::Linear));
}

#[test]
fn a_scaled_source_doubles_the_motion() {
    let s = setup(
        |c| c.visual.as_mut().unwrap().scale = Animated::constant(Vec2 { x: 2.0, y: 2.0 }),
        |_| {},
    );
    let keys = follow(&s, t(1.0)).unwrap();
    let moved = keys.at(t(1.5)).x - keys.at(t(0.0)).x;
    assert!(
        close(moved, 2.0 * (region_x(2.5) - region_x(1.0))),
        "{moved}"
    );
}

#[test]
fn a_flipped_source_mirrors_the_motion() {
    let s = setup(
        |c| {
            c.visual.as_mut().unwrap().flip = Flip {
                horizontal: true,
                vertical: false,
            }
        },
        |_| {},
    );
    let keys = follow(&s, t(1.0)).unwrap();
    let moved = keys.at(t(1.5)).x - keys.at(t(0.0)).x;
    assert!(close(moved, -(region_x(2.5) - region_x(1.0))), "{moved}");
}

#[test]
fn a_quarter_turn_turns_horizontal_motion_vertical() {
    let s = setup(
        |c| c.visual.as_mut().unwrap().rotation = Animated::constant(90.0),
        |_| {},
    );
    let keys = follow(&s, t(1.0)).unwrap();
    let (a, b) = (keys.at(t(0.0)), keys.at(t(1.5)));
    assert!(close(b.x - a.x, 0.0), "{a:?} {b:?}");
    // The 1920-wide picture fits the 1080-high canvas as 1920 x 1080; rotated, u runs down.
    let expected = (region_x(2.5) - region_x(1.0)) * 1920.0 / 1080.0;
    assert!(close(b.y - a.y, expected), "{} vs {expected}", b.y - a.y);
}

#[test]
fn a_cropped_source_is_mapped_through_the_crop() {
    let s = setup(
        |c| {
            c.visual.as_mut().unwrap().crop = Animated::constant(CropInsets {
                left: 0.25,
                top: 0.0,
                right: 0.25,
                bottom: 0.0,
            })
        },
        |_| {},
    );
    // The visible 960 x 1080 half fits the canvas at its own size, so one unit of source u is
    // still 1920 px.
    let keys = follow(&s, t(1.0)).unwrap();
    let moved = keys.at(t(1.5)).x - keys.at(t(0.0)).x;
    assert!(close(moved, region_x(2.5) - region_x(1.0)), "{moved}");
}

#[test]
fn speed_and_reverse_map_timeline_to_media_time() {
    let s = setup(
        |c| {
            c.duration = t(2.0);
            if let ClipSource::Media { speed, .. } = &mut c.source {
                *speed = Speed::new(200).unwrap();
            }
        },
        |f| f.start = t(0.0),
    );
    let keys = follow(&s, t(0.0)).unwrap();
    // The follower overlaps 0..2 s; media runs 0..4 s.
    let moved = keys.at(t(1.5)).x - keys.at(t(0.0)).x;
    assert!(close(moved, region_x(3.0) - region_x(0.0)), "{moved}");

    let s = setup(
        |c| {
            if let ClipSource::Media { reverse, .. } = &mut c.source {
                *reverse = true;
            }
        },
        |_| {},
    );
    let keys = follow(&s, t(1.0)).unwrap();
    let moved = keys.at(t(1.5)).x - keys.at(t(0.0)).x;
    // Timeline 1 s shows media ~3 s, 2.5 s shows ~1.5 s: the object moves left.
    assert!(close(moved, region_x(1.5) - region_x(3.0)), "{moved}");
}

#[test]
fn partial_overlap_keys_only_the_overlap_and_holds_outside() {
    // The source starts at 2 s on the timeline (source time = t - 2 s).
    let s = setup(|c| c.start = t(2.0), |_| {});
    let keys = follow(&s, t(2.5)).unwrap();
    let first = keys.keyframes.first().unwrap().time;
    assert!(first >= t(1.0), "{first:?}");
    // Before the overlap the value holds the first key.
    assert_eq!(keys.at(t(0.2)), keys.keyframes[0].value);
}

#[test]
fn no_overlap_no_picture_and_no_visual_are_errors() {
    let s = setup(|c| c.start = t(10.0), |_| {});
    assert_eq!(follow(&s, t(0.0)), Err(FollowError::NoOverlap));
    let mut s = setup(|_| {}, |_| {});
    s.source.source = ClipSource::Color {
        color: Rgba8::BLACK,
    };
    assert_eq!(follow(&s, t(1.0)), Err(FollowError::NotPlaced));
    let mut s = setup(|_| {}, |_| {});
    s.follower.visual = None;
    assert_eq!(follow(&s, t(1.0)), Err(FollowError::NotVisual));
}

#[test]
fn a_single_candidate_gives_a_constant() {
    let frame = FrameRate::FPS_30.frame_duration();
    let s = setup(|_| {}, |f| f.duration = frame);
    let keys = follow(&s, t(1.0)).unwrap();
    assert!(keys.keyframes.is_empty());
    assert!(close(keys.value.x, 0.1));
}

fn arb_visual() -> impl Strategy<Value = VisualProps> {
    (
        (-0.3f32..0.3, -0.3f32..0.3),
        0.3f32..2.5,
        -180.0f32..180.0,
        any::<bool>(),
        0.0f32..0.3,
    )
        .prop_map(|(position, scale, rotation, flip, left)| VisualProps {
            position: Animated::constant(Vec2 {
                x: position.0,
                y: position.1,
            }),
            scale: Animated::constant(Vec2 { x: scale, y: scale }),
            rotation: Animated::constant(rotation),
            crop: Animated::constant(CropInsets {
                left,
                ..CropInsets::default()
            }),
            flip: Flip {
                horizontal: flip,
                vertical: false,
            },
            ..VisualProps::default()
        })
}

proptest! {
    /// Every candidate is within the tolerance of the thinned keys; keys are sorted, unique and
    /// inside the follower; the anchor keeps the follower's position.
    #[test]
    fn keys_stay_within_tolerance_of_the_dense_path(
        visual in arb_visual(),
        wobble in 0.0f32..0.05,
        start in 0.0f64..2.0,
        anchor in 0.0f64..4.0,
    ) {
        let mut s = setup(|c| c.visual = Some(visual.clone()), |f| f.start = t(start));
        for (k, sample) in s.region.track.samples.iter_mut().enumerate() {
            sample.center.y += wobble * ((k as f32) * 0.3).sin();
        }
        let keys = follow(&s, t(anchor)).unwrap();
        let catalog = EffectCatalog::default();
        let step = FrameRate::FPS_30.frame_duration();
        let mut dense = Vec::new();
        let mut local = Time::ZERO;
        while local < s.follower.duration {
            let tt = s.follower.start + local;
            if tt >= s.source.start && tt < s.source.end() {
                let media = s.source.source_time(tt).unwrap();
                let placement = source_placement(&s.project, &s.source, tt, &catalog).unwrap();
                let (c, _) = s.region.track.value_at(media);
                let (x, y) = placement.canvas_point((c.x, c.y));
                dense.push((local, Vec2 { x: x / 1920.0 - 0.5, y: y / 1080.0 - 0.5 }));
            }
            local = local + step;
        }
        prop_assert!(!dense.is_empty());
        // The offset: the follower's position minus the path at the nearest candidate.
        let anchor_local = t(anchor) - s.follower.start;
        let nearest = dense
            .iter()
            .min_by_key(|(l, _)| (*l - anchor_local).flicks().abs())
            .unwrap();
        let offset = Vec2 { x: 0.1 - nearest.1.x, y: 0.2 - nearest.1.y };
        for (l, p) in &dense {
            let got = keys.at(*l);
            prop_assert!((got.x - (p.x + offset.x)).abs() <= 0.0008, "{l:?}");
            prop_assert!((got.y - (p.y + offset.y)).abs() <= 0.0008, "{l:?}");
        }
        for pair in keys.keyframes.windows(2) {
            prop_assert!(pair[0].time < pair[1].time);
        }
        for key in &keys.keyframes {
            prop_assert!(key.time >= Time::ZERO && key.time <= s.follower.duration);
        }
    }
}

/// Budget §9: a 60 s overlap at 30 fps in at most 5 ms (release build).
#[test]
#[ignore = "timing needs a release build: cargo test -p app-core --release -- --ignored follow_timing"]
fn follow_timing() {
    let s = setup(
        |c| c.duration = t(60.0),
        |f| {
            f.start = Time::ZERO;
            f.duration = t(60.0);
        },
    );
    let mut s = s;
    s.project.media[0].info.duration = Some(t(60.0));
    let started = std::time::Instant::now();
    let runs = 20;
    for _ in 0..runs {
        follow(&s, t(10.0)).unwrap();
    }
    let each = started.elapsed() / runs;
    println!("follow_keyframes, 60 s at 30 fps: {each:?}");
    assert!(each <= std::time::Duration::from_millis(5), "{each:?}");
}
