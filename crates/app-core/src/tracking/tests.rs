use proptest::prelude::*;

use super::*;
use crate::model::{ClipId, ClipSource};
use crate::time::{FLICKS_PER_SECOND, Speed};

const S: i64 = FLICKS_PER_SECOND;
const FPS30: FrameRate = FrameRate::FPS_30;

fn t(seconds: f64) -> Time {
    Time((seconds * S as f64).round() as i64)
}

/// A media clip at timeline 10 s, `duration` long, from `source_in`.
fn clip(duration: f64, source_in: f64, percent: u16, reverse: bool) -> Clip {
    let mut clip = Clip::color("c", t(10.0), t(duration), crate::model::Rgba8::BLACK);
    clip.id = ClipId::new();
    clip.source = ClipSource::Media {
        media: crate::media::MediaId::new(),
        source_in: t(source_in),
        speed: Speed::new(percent).unwrap(),
        reverse,
        loop_len: None,
        curve: None,
    };
    clip
}

fn sample(seconds: f64, cx: f32, cy: f32, size: f32) -> RegionSample {
    RegionSample {
        time: t(seconds),
        center: Vec2 { x: cx, y: cy },
        size: Vec2 { x: size, y: size },
    }
}

/// A face moving linearly from x 0.1 to 0.9 over media `from..to` seconds, at analysis rate.
fn linear(from: f64, to: f64) -> RegionTrack {
    let step = ANALYSIS_STEP.flicks();
    let (a, b) = (t(from).flicks(), t(to).flicks());
    let samples = (0..)
        .map(|k| a + k * step)
        .take_while(|&m| m <= b)
        .map(|m| {
            let e = (m - a) as f32 / (b - a) as f32;
            RegionSample {
                time: Time(m),
                center: Vec2 {
                    x: 0.1 + 0.8 * e,
                    y: 0.5,
                },
                size: Vec2 { x: 0.1, y: 0.1 },
            }
        })
        .collect();
    RegionTrack { samples }
}

fn options() -> KeyframeOptions {
    KeyframeOptions::for_rate(FPS30)
}

fn key_times<T>(a: &Animated<T>) -> Vec<Time> {
    a.keyframes.iter().map(|k| k.time).collect()
}

fn assert_well_formed(k: &RegionKeyframes, clip: &Clip) {
    let check = |times: Vec<Time>| {
        assert!(times.windows(2).all(|w| w[0] < w[1]), "{times:?}");
        assert!(times.iter().all(|&x| Time::ZERO <= x && x <= clip.duration));
    };
    check(key_times(&k.center));
    check(key_times(&k.width));
    check(key_times(&k.height));
    check(key_times(&k.visible));
}

#[test]
fn check_validates_the_track_invariant() {
    assert!(linear(0.0, 2.0).check());
    assert!(!RegionTrack { samples: vec![] }.check());
    let unsorted = RegionTrack {
        samples: vec![sample(1.0, 0.5, 0.5, 0.1), sample(0.5, 0.5, 0.5, 0.1)],
    };
    assert!(!unsorted.check());
    let gap = RegionTrack {
        samples: vec![sample(0.0, 0.5, 0.5, 0.1), sample(1.5, 0.5, 0.5, 0.1)],
    };
    assert!(!gap.check());
    let nan = RegionTrack {
        samples: vec![sample(0.0, f32::NAN, 0.5, 0.1)],
    };
    assert!(!nan.check());
    let empty_box = RegionTrack {
        samples: vec![sample(0.0, 0.5, 0.5, 0.0)],
    };
    assert!(!empty_box.check());
}

#[test]
fn identity_clip_reproduces_a_linear_track_with_two_keys() {
    let clip = clip(2.0, 0.0, 100, false);
    let k = region_keyframes(&clip, &linear(0.0, 2.0), &options()).unwrap();
    assert_well_formed(&k, &clip);
    // Linear motion needs only the ends of the run (the last candidate is one frame before 2 s).
    assert_eq!(
        key_times(&k.center),
        vec![Time::ZERO, t(2.0) - FPS30.frame_duration()]
    );
    assert_eq!(k.visible, Animated::constant(1.0));
    let first = k.center.keyframes[0].value;
    assert!((first.x - 0.1).abs() < 1e-6 && (first.y - 0.5).abs() < 1e-6);
    // Padded: 0.1 x (1.5, 1.6).
    assert!((k.width.at(Time::ZERO) - 0.15).abs() < 1e-6);
    assert!((k.height.at(Time::ZERO) - 0.16).abs() < 1e-6);
    // Halfway in clip time is halfway in the track.
    assert!((k.center.at(t(1.0)).x - 0.5).abs() < 0.005);
}

#[test]
fn trimmed_clip_covers_only_the_used_source_range() {
    // Track over media 0..4 s; the clip uses media 1..3 s.
    let clip = clip(2.0, 1.0, 100, false);
    let k = region_keyframes(&clip, &linear(0.0, 4.0), &options()).unwrap();
    assert_well_formed(&k, &clip);
    assert!((k.center.at(Time::ZERO).x - 0.3).abs() < 1e-3);
    assert!((k.center.at(t(1.0)).x - 0.5).abs() < 0.005);
}

#[test]
fn speed_and_reverse_map_through_source_time() {
    // 2x: 1 s of clip shows media 0..2 s.
    let fast = clip(1.0, 0.0, 200, false);
    let k = region_keyframes(&fast, &linear(0.0, 2.0), &options()).unwrap();
    assert_well_formed(&k, &fast);
    assert!((k.center.at(t(0.5)).x - 0.5).abs() < 0.005);
    assert!(k.center.at(t(0.97)).x > 0.85);
    // Reverse: the face moves right to left.
    let back = clip(2.0, 0.0, 100, true);
    let k = region_keyframes(&back, &linear(0.0, 2.0), &options()).unwrap();
    assert_well_formed(&k, &back);
    assert!(k.center.at(Time::ZERO).x > 0.85);
    assert!(k.center.at(t(1.9)).x < 0.2);
}

#[test]
fn single_sample_tracks_and_freeze_clips_give_constants() {
    let photo = RegionTrack {
        samples: vec![sample(0.0, 0.3, 0.4, 0.2)],
    };
    let clip = clip(5.0, 0.0, 100, false);
    let k = region_keyframes(&clip, &photo, &options()).unwrap();
    assert!(!k.center.is_animated() && !k.width.is_animated() && !k.visible.is_animated());
    assert_eq!(k.center.value, Vec2 { x: 0.3, y: 0.4 });
    assert!((k.width.value - 0.3).abs() < 1e-6);

    let mut freeze = clip.clone();
    freeze.source = ClipSource::Freeze {
        media: crate::media::MediaId::new(),
        source_time: t(1.0),
    };
    let k = region_keyframes(&freeze, &linear(0.0, 2.0), &options()).unwrap();
    assert!(!k.center.is_animated() && !k.visible.is_animated());
    assert!((k.center.value.x - 0.5).abs() < 1e-3);
}

#[test]
fn partly_visible_tracks_get_hold_keys_on_visibility() {
    // Track over media 1..2 s on a 3 s identity clip: visible from about 1 s to 2 s.
    let clip = clip(3.0, 0.0, 100, false);
    let k = region_keyframes(&clip, &linear(1.0, 2.0), &options()).unwrap();
    assert_well_formed(&k, &clip);
    let keys: Vec<(Time, f32, Easing)> = k
        .visible
        .keyframes
        .iter()
        .map(|k| (k.time, k.value, k.easing))
        .collect();
    let frame = FPS30.frame_duration();
    // Edge hold of 1/30 s = exactly one frame: the frame before 1 s and the one after 2 s count.
    assert_eq!(
        keys,
        vec![
            (Time::ZERO, 0.0, Easing::Hold),
            (t(1.0) - frame, 1.0, Easing::Hold),
            (t(2.0) + frame + frame, 0.0, Easing::Hold),
        ]
    );
    assert_eq!(k.visible.at(t(0.5)), 0.0);
    assert_eq!(k.visible.at(t(1.5)), 1.0);
    assert_eq!(k.visible.at(t(2.5)), 0.0);
    // No position keys in the invisible stretches.
    assert!(
        key_times(&k.center)
            .iter()
            .all(|&x| x >= t(1.0) - frame && x <= t(2.0) + frame)
    );
}

#[test]
fn tracks_outside_the_clip_give_nothing() {
    let clip = clip(2.0, 0.0, 100, false);
    assert!(region_keyframes(&clip, &linear(5.0, 6.0), &options()).is_none());
    let colour = Clip::color("c", Time::ZERO, t(2.0), crate::model::Rgba8::BLACK);
    assert!(region_keyframes(&colour, &linear(0.0, 2.0), &options()).is_none());
}

/// Task 0776: a box larger than the picture is cut to the picture, so the blur still reaches the
/// edges the object reaches.
#[test]
fn a_box_larger_than_the_picture_covers_its_visible_part() {
    let track = RegionTrack {
        samples: vec![sample(0.0, 0.6, 0.5, 1.4)],
    };
    let options = KeyframeOptions::for_object(FPS30);
    let keys = region_keyframes(&clip(2.0, 0.0, 100, false), &track, &options).unwrap();
    // 0.6 +- 0.77 holds the whole width, 0.5 +- 0.77 the whole height.
    assert_eq!(keys.width.value, 1.0);
    assert!((keys.center.value.x - 0.5).abs() < 1e-6);
    assert!((keys.center.value.y - 0.5).abs() < 1e-6);
    let side = RegionTrack {
        samples: vec![sample(0.0, 0.9, 0.5, 1.2)],
    };
    let keys = region_keyframes(&clip(2.0, 0.0, 100, false), &side, &options).unwrap();
    // 0.9 +- 0.66 is seen from 0.24 to 1.
    assert!((keys.width.value - 0.76).abs() < 1e-5);
    assert!((keys.center.value.x - 0.62).abs() < 1e-5);
}

#[test]
fn sizes_are_padded_and_clamped() {
    let big = RegionTrack {
        samples: vec![sample(0.0, 0.5, 0.5, 0.9)],
    };
    let tiny = RegionTrack {
        samples: vec![sample(0.0, 0.5, 0.5, 0.001)],
    };
    let clip = clip(1.0, 0.0, 100, false);
    let k = region_keyframes(&clip, &big, &options()).unwrap();
    assert_eq!((k.width.value, k.height.value), (1.0, 1.0));
    let k = region_keyframes(&clip, &tiny, &options()).unwrap();
    assert_eq!((k.width.value, k.height.value), (0.02, 0.02));
}

#[test]
fn curved_motion_keeps_more_keys_within_tolerance() {
    // A face on a circle: many keys, every frame within tolerance.
    let step = ANALYSIS_STEP.flicks();
    let samples: Vec<RegionSample> = (0..=45)
        .map(|k| {
            let a = k as f32 / 45.0 * std::f32::consts::TAU;
            RegionSample {
                time: Time(k * step),
                center: Vec2 {
                    x: 0.5 + 0.3 * a.cos(),
                    y: 0.5 + 0.3 * a.sin(),
                },
                size: Vec2 { x: 0.1, y: 0.1 },
            }
        })
        .collect();
    let track = RegionTrack { samples };
    let clip = clip(3.0, 0.0, 100, false);
    let k = region_keyframes(&clip, &track, &options()).unwrap();
    assert_well_formed(&k, &clip);
    assert!(
        k.center.keyframes.len() > 10,
        "{}",
        k.center.keyframes.len()
    );
    assert!(k.center.keyframes.len() < 90);
    for j in 0..90 {
        let local = Time(j * FPS30.frame_duration().flicks());
        let (dense, _) = track.value_at(clip.source_time(clip.start + local).unwrap());
        let v = k.center.at(local);
        assert!((v.x - dense.x).abs() <= 0.004 + 1e-5 && (v.y - dense.y).abs() <= 0.004 + 1e-5);
    }
}

fn arb_track() -> impl Strategy<Value = RegionTrack> {
    (
        0i64..30,
        prop::collection::vec((0.0f32..1.0, 0.0f32..1.0, 0.02f32..0.5, 1i64..10), 1..40),
    )
        .prop_map(|(start, steps)| {
            let mut time = start * ANALYSIS_STEP.flicks();
            let samples = steps
                .into_iter()
                .map(|(x, y, s, gap)| {
                    let sample = RegionSample {
                        time: Time(time),
                        center: Vec2 { x, y },
                        size: Vec2 { x: s, y: s * 1.2 },
                    };
                    time += gap * ANALYSIS_STEP.flicks();
                    sample
                })
                .collect();
            RegionTrack { samples }
        })
}

proptest! {
    #[test]
    fn thinned_keys_stay_within_tolerance_and_visibility_matches(
        track in arb_track(),
        duration_frames in 1i64..120,
        source_in_frames in 0i64..60,
        percent in prop::sample::select(vec![50u16, 100, 150, 200, 300]),
        reverse in any::<bool>(),
    ) {
        prop_assume!(track.check());
        let frame = FPS30.frame_duration();
        let mut clip = clip(1.0, 0.0, percent, reverse);
        clip.duration = Time(duration_frames * frame.flicks());
        if let ClipSource::Media { source_in, .. } = &mut clip.source {
            *source_in = Time(source_in_frames * frame.flicks());
        }
        let opts = options();
        let result = region_keyframes(&clip, &track, &opts);
        let (first, last) = track.span();
        let mut any_visible = false;
        for j in 0..duration_frames {
            let local = Time(j * frame.flicks());
            let media = clip.source_time(clip.start + local).unwrap();
            let visible = track.samples.len() == 1
                || (first - opts.edge_hold <= media && media <= last + opts.edge_hold);
            any_visible |= visible;
            let Some(k) = &result else { continue };
            prop_assert_eq!(k.visible.at(local) == 1.0, visible, "frame {}", j);
            if visible {
                let (center, size) = track.value_at(media);
                let c = k.center.at(local);
                let eps = 1e-4;
                prop_assert!((c.x - center.x).abs() <= opts.center_tolerance + eps);
                prop_assert!((c.y - center.y).abs() <= opts.center_tolerance + eps);
                let w = (size.x * opts.pad.x).clamp(0.02, 1.0);
                let h = (size.y * opts.pad.y).clamp(0.02, 1.0);
                prop_assert!((k.width.at(local) - w).abs() <= opts.size_tolerance + eps);
                prop_assert!((k.height.at(local) - h).abs() <= opts.size_tolerance + eps);
            }
        }
        prop_assert_eq!(result.is_some(), any_visible);
        if let Some(k) = &result {
            assert_well_formed(k, &clip);
        }
    }
}

#[test]
fn thinning_a_dense_linear_track_keeps_its_ends_and_the_gap_rule() {
    let track = linear(0.0, 0.9);
    let thin = track.thinned(STORED_CENTER_TOLERANCE, STORED_SIZE_TOLERANCE);
    assert_eq!(thin.samples.len(), 2);
    assert_eq!(thin.span(), track.span());
    // Longer than MAX_SAMPLE_GAP: intermediate samples are kept so `check` still holds.
    let long = linear(0.0, 5.0);
    let thin = long.thinned(STORED_CENTER_TOLERANCE, STORED_SIZE_TOLERANCE);
    assert!(thin.check(), "{:?}", thin.samples.len());
    assert!(thin.samples.len() >= 6 && thin.samples.len() < 20);
    assert_eq!(
        thin.thinned(STORED_CENTER_TOLERANCE, STORED_SIZE_TOLERANCE),
        thin
    );
}

#[test]
fn object_options_keep_the_region_visible_and_hold_outside_the_span() {
    // A 4 s clip from media 0; the object is tracked over media 1..2 s only.
    let c = clip(4.0, 0.0, 100, false);
    let track = linear(1.0, 2.0);
    let keys = region_keyframes(&c, &track, &KeyframeOptions::for_object(FPS30)).unwrap();
    assert_eq!(keys.visible, Animated::constant(1.0));
    assert_eq!(keys.center.at(t(0.2)).x, 0.1);
    assert!((keys.center.at(t(3.5)).x - 0.9).abs() < 1e-6);
    assert!((keys.width.at(t(1.5)) - 0.11).abs() < 1e-5);
}

fn arb_dense() -> impl Strategy<Value = RegionTrack> {
    (2usize..200, prop::collection::vec(-0.01f32..0.01, 4)).prop_map(|(n, drift)| {
        let step = FLICKS_PER_SECOND / 30;
        let samples = (0..n)
            .map(|k| {
                let f = k as f32;
                RegionSample {
                    time: Time(k as i64 * step),
                    center: Vec2 {
                        x: 0.5 + drift[0] * f + 0.05 * (f * 0.2).sin(),
                        y: 0.5 + drift[1] * f * 0.3,
                    },
                    size: Vec2 {
                        x: 0.1 + (drift[2] * f).abs() * 0.1,
                        y: 0.1 + 0.01 * (f * drift[3] * 10.0).cos(),
                    },
                }
            })
            .collect();
        RegionTrack { samples }
    })
}

proptest! {
    /// Linear interpolation of the thinned track stays within the tolerances of every dropped
    /// sample; `check` holds and thinning is idempotent.
    #[test]
    fn thinning_keeps_the_rdp_bound(track in arb_dense()) {
        let (ct, st) = (STORED_CENTER_TOLERANCE, STORED_SIZE_TOLERANCE);
        let thin = track.thinned(ct, st);
        prop_assert!(thin.check());
        prop_assert_eq!(thin.span(), track.span());
        for s in &track.samples {
            let (c, z) = thin.value_at(s.time);
            prop_assert!((c.x - s.center.x).abs() <= ct * 1.01 + 1e-6);
            prop_assert!((c.y - s.center.y).abs() <= ct * 1.01 + 1e-6);
            prop_assert!((z.x - s.size.x).abs() <= st * 1.01 + 1e-6);
            prop_assert!((z.y - s.size.y).abs() <= st * 1.01 + 1e-6);
        }
        prop_assert_eq!(thin.thinned(ct, st), thin.clone());
    }
}
