use proptest::prelude::*;

use super::*;

fn key<T>(time: i64, value: T, easing: Easing) -> Keyframe<T> {
    Keyframe {
        time: Time(time),
        value,
        easing,
    }
}

fn animated(keys: Vec<Keyframe<f32>>) -> Animated<f32> {
    Animated {
        value: -1.0,
        keyframes: keys,
    }
}

const NAMED: [Easing; 5] = [
    Easing::Linear,
    Easing::EaseIn,
    Easing::EaseOut,
    Easing::EaseInOut,
    Easing::Hold,
];

#[test]
fn no_keyframes_is_the_value_and_edges_hold() {
    assert_eq!(Animated::constant(0.25_f32).at(Time(123)), 0.25);
    let a = animated(vec![
        key(100, 1.0, Easing::Linear),
        key(200, 3.0, Easing::Linear),
    ]);
    assert_eq!(a.at(Time(-5)), 1.0);
    assert_eq!(a.at(Time(100)), 1.0);
    assert_eq!(a.at(Time(150)), 2.0);
    assert_eq!(a.at(Time(200)), 3.0);
    assert_eq!(a.at(Time(10_000)), 3.0);
}

#[test]
fn hold_keeps_the_value_until_the_next_keyframe() {
    let a = animated(vec![
        key(0, 1.0, Easing::Hold),
        key(10, 5.0, Easing::Linear),
    ]);
    assert_eq!(a.at(Time(9)), 1.0);
    assert_eq!(a.at(Time(10)), 5.0);
}

#[test]
fn named_curves_match_the_css_reference_values() {
    // CSS cubic-bezier timing functions at s = 0.25 / 0.5 / 0.75 (reference: 200-step
    // bisection of x(u) = s in double precision).
    let cases = [
        (Easing::EaseIn, [0.093_465, 0.315_357, 0.621_862]),
        (Easing::EaseOut, [0.378_138, 0.684_643, 0.906_535]),
        (Easing::EaseInOut, [0.129_162, 0.5, 0.870_838]),
    ];
    for (easing, expected) in cases {
        for (s, e) in [0.25, 0.5, 0.75].into_iter().zip(expected) {
            let got = easing.ease(s);
            assert!((got - e).abs() < 1e-6, "{easing:?} at {s}: {got} vs {e}");
        }
    }
}

#[test]
fn every_curve_starts_at_0_and_ends_at_1() {
    let custom = Easing::Bezier {
        x1: 0.3,
        y1: -0.8,
        x2: 0.7,
        y2: 1.9,
    };
    for easing in NAMED.into_iter().chain([custom]) {
        assert_eq!(easing.ease(0.0), 0.0, "{easing:?}");
        if easing != Easing::Hold {
            assert_eq!(easing.ease(1.0), 1.0, "{easing:?}");
        }
    }
}

#[test]
fn bezier_ranges_are_validated() {
    let b = |x1, y1, x2, y2| Easing::Bezier { x1, y1, x2, y2 }.is_valid();
    assert!(b(0.0, -1.0, 1.0, 2.0));
    assert!(!b(-0.01, 0.0, 1.0, 1.0));
    assert!(!b(0.0, 0.0, 1.01, 1.0));
    assert!(!b(0.5, 2.01, 0.5, 1.0));
    assert!(!b(0.5, f32::NAN, 0.5, 1.0));
    let mut props = VisualProps::default();
    props.opacity.keyframes = vec![key(
        0,
        0.5,
        Easing::Bezier {
            x1: 2.0,
            y1: 0.0,
            x2: 0.0,
            y2: 0.0,
        },
    )];
    assert_eq!(props.check(Time(10)), Err("opacity"));
}

#[test]
fn colours_and_vectors_interpolate_per_component() {
    let a = Rgba8 {
        r: 0,
        g: 100,
        b: 255,
        a: 255,
    };
    let b = Rgba8 {
        r: 255,
        g: 101,
        b: 0,
        a: 0,
    };
    assert_eq!(
        Rgba8::lerp(&a, &b, 0.5),
        Rgba8 {
            r: 128,
            g: 101,
            b: 128,
            a: 128
        }
    );
    assert_eq!(Rgba8::lerp(&a, &b, 2.0).r, 255, "overshoot clamps");
    let v = Vec2::lerp(&Vec2 { x: 0.0, y: 1.0 }, &Vec2 { x: 2.0, y: -1.0 }, 0.25);
    assert_eq!(v, Vec2 { x: 0.5, y: 0.5 });
}

#[test]
fn overshoot_is_clamped_by_consumers() {
    let mut props = VisualProps::default();
    props.opacity.keyframes = vec![
        key(
            0,
            0.0,
            Easing::Bezier {
                x1: 0.5,
                y1: 2.0,
                x2: 0.5,
                y2: 2.0,
            },
        ),
        key(100, 1.0, Easing::Linear),
    ];
    props.scale.keyframes = vec![
        key(0, Vec2::ONE, Easing::Linear),
        key(100, Vec2 { x: -1.0, y: 1.0 }, Easing::Linear),
    ];
    assert!(props.opacity.at(Time(50)) > 1.0);
    let values = props.values_at(Time(50));
    assert_eq!(values.opacity, 1.0);
    assert_eq!(
        values.scale.x, MIN_SCALE,
        "crossing zero stays at the minimum"
    );
    let mut audio = AudioProps::default();
    audio.volume.value = 9.0;
    assert_eq!(audio.volume_at(Time::ZERO), MAX_VOLUME);
}

#[test]
fn set_at_writes_the_static_value_or_a_keyframe() {
    let mut a = Animated::constant(0.5_f32);
    a.set_at(Time(10), 0.75);
    assert_eq!(a, Animated::constant(0.75));
    a.add_key(Time(10));
    assert_eq!(a.keyframes, vec![key(10, 0.75, Easing::Linear)]);
    a.set_at(Time(20), 1.0);
    a.set_at(Time(10), 0.25);
    assert_eq!(
        a.keyframes,
        vec![key(10, 0.25, Easing::Linear), key(20, 1.0, Easing::Linear)]
    );
}

#[test]
fn removing_the_last_keyframe_keeps_its_value() {
    let mut a = Animated::constant(0.5_f32);
    a.add_key(Time(10));
    a.set_at(Time(10), 0.9);
    assert!(a.remove_key(Time(10)));
    assert_eq!(a, Animated::constant(0.9));
    assert!(!a.remove_key(Time(10)));
}

#[test]
fn clear_keeps_the_value_at_the_playhead() {
    let mut a = animated(vec![
        key(0, 0.0, Easing::Linear),
        key(100, 1.0, Easing::Linear),
    ]);
    a.clear(Time(25));
    assert_eq!(a, Animated::constant(0.25));
}

#[test]
fn speed_scaling_keeps_keyframes_on_their_content() {
    let mut a = animated(vec![
        key(0, 0.0, Easing::Linear),
        key(300, 1.0, Easing::Linear),
        key(1000, 2.0, Easing::Linear),
    ]);
    // 2x: the clip halves.
    a.scale_times(Time(1000), Time(500));
    let times: Vec<i64> = a.keyframes.iter().map(|k| k.time.flicks()).collect();
    assert_eq!(times, [0, 150, 500]);
    // Collisions after rounding keep the first.
    let mut b = animated(vec![
        key(0, 0.0, Easing::Linear),
        key(1, 1.0, Easing::Linear),
    ]);
    b.scale_times(Time(1000), Time(10));
    assert_eq!(b.keyframes, vec![key(0, 0.0, Easing::Linear)]);
}

#[test]
fn window_inserts_boundary_keyframes_only_where_keys_are_dropped() {
    let mut a = animated(vec![
        key(10, 0.0, Easing::Linear),
        key(20, 1.0, Easing::Linear),
    ]);
    // Nothing dropped: shifted only.
    a.window(Time(5), Time(30));
    assert_eq!(
        a.keyframes,
        vec![key(5, 0.0, Easing::Linear), key(15, 1.0, Easing::Linear)]
    );
    // Both sides dropped: keys at both new edges.
    a.window(Time(7), Time(13));
    assert_eq!(a.keyframes.len(), 2);
    assert_eq!(a.keyframes[0].time, Time(0));
    assert_eq!(a.keyframes[1].time, Time(6));
    assert!((a.keyframes[0].value - 0.2).abs() < 1e-6);
    assert!((a.keyframes[1].value - 0.8).abs() < 1e-6);
}

#[test]
fn a_split_eased_segment_runs_exactly_like_the_original() {
    let original = animated(vec![
        key(0, 0.0, Easing::EaseInOut),
        key(1000, 1.0, Easing::Linear),
    ]);
    let mut left = original.clone();
    left.window(Time(0), Time(300));
    let mut right = original.clone();
    right.window(Time(300), Time(1000));
    assert!(matches!(left.keyframes[0].easing, Easing::Bezier { .. }));
    for t in (0..=1000).step_by(10) {
        let want = original.at(Time(t));
        let got = if t <= 300 {
            left.at(Time(t))
        } else {
            right.at(Time(t - 300))
        };
        assert!((want - got).abs() < 1e-4, "at {t}: {want} vs {got}");
    }
}

fn easing() -> impl Strategy<Value = Easing> {
    prop_oneof![
        Just(Easing::Linear),
        Just(Easing::EaseIn),
        Just(Easing::EaseOut),
        Just(Easing::EaseInOut),
        Just(Easing::Hold),
        (0.0f32..=1.0, -1.0f32..=2.0, 0.0f32..=1.0, -1.0f32..=2.0)
            .prop_map(|(x1, y1, x2, y2)| Easing::Bezier { x1, y1, x2, y2 }),
    ]
}

/// Sorted, unique keyframe times in `0..=10_000` with values and easings.
fn keys(easings: impl Strategy<Value = Easing>) -> impl Strategy<Value = Vec<Keyframe<f32>>> {
    prop::collection::btree_map(0i64..=10_000, (-10.0f32..10.0, easings), 1..6).prop_map(|m| {
        m.into_iter()
            .map(|(t, (value, easing))| key(t, value, easing))
            .collect()
    })
}

proptest! {
    /// The value at a keyframe time is exactly that keyframe's value.
    #[test]
    fn keyframe_times_evaluate_exactly(keys in keys(easing())) {
        let a = animated(keys.clone());
        for k in &keys {
            prop_assert_eq!(a.at(k.time), k.value);
        }
    }

    /// Curves that do not overshoot (named, and Béziers with y in 0..=1) stay between the
    /// neighbouring keyframe values and are monotonic in time.
    #[test]
    fn non_overshooting_curves_stay_between_neighbours_and_are_monotonic(
        a in -5.0f32..5.0,
        b in -5.0f32..5.0,
        easing in prop_oneof![
            Just(Easing::Linear), Just(Easing::EaseIn), Just(Easing::EaseOut),
            Just(Easing::EaseInOut), Just(Easing::Hold),
            (0.0f32..=1.0, 0.0f32..=1.0, 0.0f32..=1.0, 0.0f32..=1.0)
                .prop_map(|(x1, y1, x2, y2)| Easing::Bezier { x1, y1, x2, y2 }),
        ],
    ) {
        let anim = animated(vec![key(0, a, easing), key(1000, b, Easing::Linear)]);
        let (lo, hi) = (a.min(b), a.max(b));
        let mut previous = anim.at(Time(0));
        for t in (0..=1000).step_by(7) {
            let v = anim.at(Time(t));
            prop_assert!(v.is_finite());
            prop_assert!(v >= lo - 1e-4 && v <= hi + 1e-4, "{} outside {}..{}", v, lo, hi);
            let step = if b >= a { v - previous } else { previous - v };
            prop_assert!(step >= -1e-4, "not monotonic at {}", t);
            previous = v;
        }
    }

    #[test]
    fn every_valid_curve_evaluates_finite(easing in easing(), s in 0.0f64..=1.0) {
        prop_assert!(easing.ease(s).is_finite());
    }

    /// Windowing (a trim or a split half) keeps the animation inside the window: `at` there
    /// equals the original `at` (exactly for linear and hold, within float error for split
    /// curves). Custom curves are drawn with a linear x (x1 = 1/3, x2 = 2/3) and a rising y in
    /// 0..=1, whose pieces are always representable; other custom curves can have pieces whose
    /// control points need clamping (see `Easing::split`), checked by the next test.
    #[test]
    fn window_keeps_the_values_inside(
        keys in keys(prop_oneof![
            Just(Easing::Linear), Just(Easing::EaseIn), Just(Easing::EaseOut),
            Just(Easing::EaseInOut), Just(Easing::Hold),
            (0.0f32..=1.0, 0.0f32..=1.0).prop_map(|(a, b)| Easing::Bezier {
                x1: 1.0 / 3.0, y1: a.min(b), x2: 2.0 / 3.0, y2: a.max(b),
            }),
        ]),
        from in 0i64..=10_000,
        len in 1i64..=10_000,
    ) {
        let original = animated(keys);
        let to = from + len;
        let mut cut = original.clone();
        cut.window(Time(from), Time(to));
        for t in (from..=to).step_by((len as usize / 37).max(1)) {
            let want = original.at(Time(t));
            let got = cut.at(Time(t - from));
            let tolerance = 1e-2 * (1.0 + want.abs());
            prop_assert!((want - got).abs() <= tolerance, "at {}: {} vs {}", t, want, got);
        }
    }

    /// For every valid curve, windowing keeps the keyframes inside the window with valid curves,
    /// and the values at both edges exactly.
    #[test]
    fn window_keeps_the_edge_values_exactly(
        keys in keys(easing()),
        from in 0i64..=10_000,
        len in 1i64..=10_000,
    ) {
        let original = animated(keys);
        let to = from + len;
        let mut cut = original.clone();
        cut.window(Time(from), Time(to));
        for k in &cut.keyframes {
            prop_assert!(Time::ZERO <= k.time && k.time <= Time(len));
            prop_assert!(k.easing.is_valid());
        }
        for t in (0..=len).step_by((len as usize / 37).max(1)) {
            prop_assert!(cut.at(Time(t)).is_finite());
        }
        prop_assert!((cut.at(Time::ZERO) - original.at(Time(from))).abs() <= 1e-5);
        prop_assert!((cut.at(Time(len)) - original.at(Time(to))).abs() <= 1e-5);
    }
}
