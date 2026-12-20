use super::*;
use crate::command::test_support::*;
use crate::command::{
    Edge, InsertFreezeFrame, PropertyValue, SetClipProperty, SetClipSpeed, SplitClips, TrimClip,
};
use crate::props::{Keyframe, Vec2};
use crate::{Document, EditPhase};

const FRAME: i64 = S / 30;

fn target(clip: ClipId, property: PropertyKey) -> AnimRef {
    AnimRef {
        clip,
        target: AnimTarget::Clip { property },
    }
}

fn key_ref(clip: ClipId, property: PropertyKey, time: Time) -> KeyframeRef {
    KeyframeRef {
        clip,
        target: AnimTarget::Clip { property },
        time,
    }
}

fn opacity(project: &Project, id: ClipId) -> &crate::props::Animated<f32> {
    &clip(project, id).visual.as_ref().unwrap().opacity
}

fn times<T>(animated: &crate::props::Animated<T>) -> Vec<Time> {
    animated.keyframes.iter().map(|k| k.time).collect()
}

/// Main: a 4 s video with sound at 0; a 2 s colour card after it.
fn sample() -> (Project, ClipId, ClipId) {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let c = p.push_clip(MAIN, color(4.0, 2.0));
    (p, v, c)
}

/// `sample` with the card's opacity keyed 0 at 0 s and 1 at 1 s (linear).
fn animated_card() -> (Project, ClipId) {
    let (mut p, _, c) = sample();
    let card = p.tracks[MAIN].clips.iter_mut().find(|x| x.id == c).unwrap();
    card.visual.as_mut().unwrap().opacity.keyframes = vec![
        Keyframe {
            time: Time::ZERO,
            value: 0.0,
            easing: Easing::Linear,
        },
        Keyframe {
            time: t(1.0),
            value: 1.0,
            easing: Easing::Linear,
        },
    ];
    assert_eq!(p.validate(), Ok(()));
    (p, c)
}

#[test]
fn toggle_adds_the_current_value_then_removes_it() {
    let (p, v, _) = sample();
    let at = t(1.0) + Time(FRAME / 2); // snapped down to the frame at 1 s
    let mut toggle = ToggleKeyframe::new(vec![target(v, PropertyKey::Opacity)], at);
    let after = assert_reversible(&mut toggle, &p);
    let o = opacity(&after, v);
    assert_eq!(times(o), [t(1.0)]);
    assert_eq!(o.keyframes[0].value, 1.0);

    let mut again = ToggleKeyframe::new(vec![target(v, PropertyKey::Opacity)], at);
    let back = assert_reversible(&mut again, &after);
    assert_eq!(opacity(&back, v), opacity(&p, v));
}

#[test]
fn toggle_in_the_middle_inserts_the_evaluated_value() {
    let (p, c) = animated_card();
    let at = t(4.5);
    let after = assert_reversible(
        &mut ToggleKeyframe::new(vec![target(c, PropertyKey::Opacity)], at),
        &p,
    );
    let o = opacity(&after, c);
    assert_eq!(times(o), [Time::ZERO, t(0.5), t(1.0)]);
    assert!((o.keyframes[1].value - 0.5).abs() < 1e-6);
}

#[test]
fn toggle_fails_outside_the_clip_and_for_static_only_properties() {
    let (p, v, c) = sample();
    assert_eq!(
        try_apply(
            &p,
            ToggleKeyframe::new(vec![target(c, PropertyKey::Opacity)], t(1.0))
        ),
        Err(CommandError::KeyframeOutOfRange)
    );
    assert_eq!(
        try_apply(
            &p,
            ToggleKeyframe::new(vec![target(v, PropertyKey::Flip)], t(1.0))
        ),
        Err(CommandError::PropertyNotApplicable)
    );
    assert_eq!(
        try_apply(
            &p,
            ToggleKeyframe::new(vec![target(c, PropertyKey::Volume)], t(4.5))
        ),
        Err(CommandError::PropertyNotApplicable)
    );
    assert_eq!(
        try_apply(&p, ToggleKeyframe::new(vec![], t(1.0))),
        Err(CommandError::NothingToEdit)
    );
    let mut locked = p.clone();
    locked.tracks[MAIN].locked = true;
    assert!(matches!(
        try_apply(
            &locked,
            ToggleKeyframe::new(vec![target(v, PropertyKey::Opacity)], t(1.0))
        ),
        Err(CommandError::TrackLocked(_))
    ));
}

#[test]
fn volume_and_text_transform_are_animatable() {
    let mut p = empty();
    let mut title = crate::model::Clip::text("T", Time::ZERO, t(2.0), "Hi");
    title.id = ClipId::new();
    let text_id = title.id;
    let mut text_track = crate::model::Track::new(crate::model::TrackKind::Text, "Text 1");
    text_track.clips.push(title);
    p.tracks.insert(0, text_track);
    let v = p.push_clip(MAIN + 1, video(&p, 0.0, 4.0, 0.0));
    let after = assert_reversible(
        &mut ToggleKeyframe::new(
            vec![
                target(text_id, PropertyKey::Position),
                target(text_id, PropertyKey::Rotation),
                target(v, PropertyKey::Volume),
            ],
            t(1.0),
        ),
        &p,
    );
    let title = clip(&after, text_id).visual.as_ref().unwrap();
    assert_eq!(times(&title.position), [t(1.0)]);
    assert_eq!(times(&title.rotation), [t(1.0)]);
    assert_eq!(
        times(&clip(&after, v).audio.as_ref().unwrap().volume),
        [t(1.0)]
    );
}

#[test]
fn set_property_at_writes_a_keyframe_on_animated_properties_only() {
    let (p, c) = animated_card();
    let v = p.tracks[MAIN].clips[0].id;
    // Animated card: a new keyframe at 0.5 s; static video: the plain value.
    let mut set = SetClipProperty::new(vec![v, c], PropertyValue::Opacity(0.25)).at(Some(t(4.5)));
    let after = assert_reversible(&mut set, &p);
    let o = opacity(&after, c);
    assert_eq!(times(o), [Time::ZERO, t(0.5), t(1.0)]);
    assert_eq!(o.keyframes[1].value, 0.25);
    assert_eq!(
        o.value,
        opacity(&p, c).value,
        "the static value is untouched"
    );
    assert_eq!(opacity(&after, v).value, 0.25);
    assert!(opacity(&after, v).keyframes.is_empty());

    // An existing keyframe is overwritten.
    let mut set = SetClipProperty::new(vec![c], PropertyValue::Opacity(0.5)).at(Some(t(5.0)));
    let after = assert_reversible(&mut set, &p);
    assert_eq!(opacity(&after, c).keyframes[1].value, 0.5);

    // Outside the animated clip it fails; without `at` the static value changes.
    assert_eq!(
        try_apply(
            &p,
            SetClipProperty::new(vec![c], PropertyValue::Opacity(0.5)).at(Some(t(1.0)))
        ),
        Err(CommandError::KeyframeOutOfRange)
    );
    let after = try_apply(
        &p,
        SetClipProperty::new(vec![c], PropertyValue::Opacity(0.5)),
    )
    .unwrap();
    assert_eq!(opacity(&after, c).value, 0.5);
    assert_eq!(opacity(&after, c).keyframes, opacity(&p, c).keyframes);
}

#[test]
fn field_values_edit_the_value_evaluated_at_the_playhead() {
    let (mut p, c) = animated_card();
    let card = &mut p.tracks[MAIN].clips[1];
    card.visual.as_mut().unwrap().position.keyframes = vec![
        Keyframe {
            time: Time::ZERO,
            value: Vec2 { x: 0.0, y: 0.0 },
            easing: Easing::Linear,
        },
        Keyframe {
            time: t(1.0),
            value: Vec2 { x: 1.0, y: 1.0 },
            easing: Easing::Linear,
        },
    ];
    let mut set = SetClipProperty::new(vec![c], PropertyValue::PositionX(-0.5)).at(Some(t(4.5)));
    let after = assert_reversible(&mut set, &p);
    let position = &clip(&after, c).visual.as_ref().unwrap().position;
    assert_eq!(position.keyframes[1].time, t(0.5));
    assert_eq!(position.keyframes[1].value.x, -0.5);
    assert!(
        (position.keyframes[1].value.y - 0.5).abs() < 1e-6,
        "y as evaluated"
    );
}

#[test]
fn moving_keyframes_is_one_gesture_with_frame_snapping_and_clamping() {
    let (p, c) = animated_card();
    let mut doc = Document::new(p.clone());
    let keys = vec![key_ref(c, PropertyKey::Opacity, t(1.0))];
    for offset in [t(0.1), t(0.3) + Time(FRAME / 3)] {
        doc.edit(
            EditPhase::Update,
            Box::new(MoveKeyframes::new(keys.clone(), offset)),
        )
        .unwrap();
    }
    doc.edit(
        EditPhase::Commit,
        Box::new(MoveKeyframes::new(keys.clone(), t(0.5) + Time(FRAME / 3))),
    )
    .unwrap();
    assert_eq!(doc.history_len(), 1);
    assert_eq!(times(opacity(doc.project(), c)), [Time::ZERO, t(1.5)]);
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);

    // Clamped into the clip (2 s long).
    let after = assert_reversible(&mut MoveKeyframes::new(keys.clone(), t(5.0)), &p);
    assert_eq!(times(opacity(&after, c)), [Time::ZERO, t(2.0)]);
    // Landing on the keyframe at 0 collides.
    assert_eq!(
        try_apply(&p, MoveKeyframes::new(keys, t(-1.0))),
        Err(CommandError::KeyframeCollision)
    );
    assert!(matches!(
        try_apply(
            &p,
            MoveKeyframes::new(vec![key_ref(c, PropertyKey::Opacity, t(0.5))], t(0.1))
        ),
        Err(CommandError::KeyframeNotFound { .. })
    ));
    // Moving both together never collides.
    let both = vec![
        key_ref(c, PropertyKey::Opacity, Time::ZERO),
        key_ref(c, PropertyKey::Opacity, t(1.0)),
    ];
    let after = assert_reversible(&mut MoveKeyframes::new(both, t(0.5)), &p);
    assert_eq!(times(opacity(&after, c)), [t(0.5), t(1.5)]);
}

#[test]
fn easing_is_set_and_custom_curves_are_checked() {
    let (p, c) = animated_card();
    let keys = vec![key_ref(c, PropertyKey::Opacity, Time::ZERO)];
    let curve = Easing::Bezier {
        x1: 0.2,
        y1: -0.4,
        x2: 0.8,
        y2: 1.4,
    };
    let after = assert_reversible(&mut SetKeyframeEasing::new(keys.clone(), curve), &p);
    assert_eq!(opacity(&after, c).keyframes[0].easing, curve);
    let bad = Easing::Bezier {
        x1: 1.5,
        y1: 0.0,
        x2: 0.5,
        y2: 1.0,
    };
    assert_eq!(
        try_apply(&p, SetKeyframeEasing::new(keys, bad)),
        Err(CommandError::InvalidValue)
    );
}

#[test]
fn removing_every_keyframe_keeps_the_earliest_value() {
    let (p, c) = animated_card();
    let one = vec![key_ref(c, PropertyKey::Opacity, t(1.0))];
    let after = assert_reversible(&mut RemoveKeyframes::new(one), &p);
    assert_eq!(times(opacity(&after, c)), [Time::ZERO]);
    let all = vec![
        key_ref(c, PropertyKey::Opacity, Time::ZERO),
        key_ref(c, PropertyKey::Opacity, t(1.0)),
    ];
    let after = assert_reversible(&mut RemoveKeyframes::new(all), &p);
    assert_eq!(*opacity(&after, c), crate::props::Animated::constant(0.0));
}

#[test]
fn clear_animation_keeps_the_value_at_the_playhead() {
    let (p, c) = animated_card();
    let mut clear = ClearAnimation::new(vec![target(c, PropertyKey::Opacity)], t(4.5));
    let after = assert_reversible(&mut clear, &p);
    let o = opacity(&after, c);
    assert!(o.keyframes.is_empty());
    assert!((o.value - 0.5).abs() < 1e-6);
    // Nothing to clear: no change.
    let clear = ClearAnimation::new(vec![target(c, PropertyKey::Scale)], t(4.5));
    assert!(!clear.changes(&p).unwrap());
}

#[test]
fn split_and_trim_keep_the_animation_with_boundary_keyframes() {
    let (p, c) = animated_card();
    let card = clip(&p, c).clone();
    // Split at 4.5 s: halves at 0..0.5 and 0.5..2 of the card.
    let after = assert_reversible(&mut SplitClips::new(vec![c], t(4.5)), &p);
    let left = opacity(&after, c);
    let right_id = after.tracks[MAIN].clips[2].id;
    let right = opacity(&after, right_id);
    assert_eq!(times(left), [Time::ZERO, t(0.5)]);
    assert_eq!(times(right), [Time::ZERO, t(0.5)]);
    for ms in (0..2000).step_by(50) {
        let local = t(ms as f64 / 1000.0);
        let want = card.visual.as_ref().unwrap().opacity.at(local);
        let got = if local <= t(0.5) {
            left.at(local)
        } else {
            right.at(local - t(0.5))
        };
        assert!((want - got).abs() < 1e-5, "at {ms} ms: {want} vs {got}");
    }

    // Trimming the start by 0.25 s keeps the ramp from 0.25.
    let mut trim = TrimClip::new(c, Edge::Start, t(4.25), false);
    let after = assert_reversible(&mut trim, &p);
    let trimmed = after.tracks[MAIN].clips.iter().find(|x| x.id == c).unwrap();
    let o = &trimmed.visual.as_ref().unwrap().opacity;
    assert_eq!(times(o), [Time::ZERO, t(0.75)]);
    assert!((o.keyframes[0].value - 0.25).abs() < 1e-6);
}

#[test]
fn a_speed_change_scales_keyframes_onto_the_same_content() {
    let (mut p, v, _) = sample();
    let video = &mut p.tracks[MAIN].clips[0];
    video.visual.as_mut().unwrap().opacity.keyframes = vec![
        Keyframe {
            time: Time::ZERO,
            value: 0.0,
            easing: Easing::Linear,
        },
        Keyframe {
            time: t(2.0),
            value: 1.0,
            easing: Easing::Linear,
        },
    ];
    let after = assert_reversible(&mut SetClipSpeed::new(vec![v], speed(200)), &p);
    assert_eq!(clip(&after, v).duration, t(2.0));
    assert_eq!(times(opacity(&after, v)), [Time::ZERO, t(1.0)]);
}

#[test]
fn a_freeze_frame_holds_the_animated_values_of_its_moment() {
    let (mut p, v, _) = sample();
    p.tracks[MAIN].clips[0]
        .visual
        .as_mut()
        .unwrap()
        .opacity
        .keyframes = vec![
        Keyframe {
            time: Time::ZERO,
            value: 0.0,
            easing: Easing::Linear,
        },
        Keyframe {
            time: t(4.0),
            value: 1.0,
            easing: Easing::Linear,
        },
    ];
    let mut freeze = InsertFreezeFrame::new(Some(v), t(2.0), t(1.0));
    let after = assert_reversible(&mut freeze, &p);
    let frozen = after.tracks[MAIN]
        .clips
        .iter()
        .find(|c| matches!(c.source, crate::model::ClipSource::Freeze { .. }))
        .unwrap();
    let o = &frozen.visual.as_ref().unwrap().opacity;
    assert!(o.keyframes.is_empty());
    assert!((o.value - 0.5).abs() < 1e-6);
}

/// `sample` with the video's volume keyed 1 at 0 s (ease-in) and 0.5 at 2 s (linear), its
/// clip starting at 0.5 s (so the frame grid of the timeline is not the clip's), on the
/// non-magnetic main track.
fn keyed_volume() -> (Project, ClipId) {
    let (mut p, v, _) = sample();
    p.magnetic = false;
    let video = p.tracks[MAIN].clips.iter_mut().find(|x| x.id == v).unwrap();
    video.start = t(0.5);
    video.audio.as_mut().unwrap().volume.keyframes = vec![
        Keyframe {
            time: Time::ZERO,
            value: 1.0,
            easing: Easing::EaseIn,
        },
        Keyframe {
            time: t(2.0),
            value: 0.5,
            easing: Easing::Linear,
        },
    ];
    p.tracks[MAIN].clips.retain(|x| x.id == v);
    assert_eq!(p.validate(), Ok(()));
    (p, v)
}

fn volume(project: &Project, id: ClipId) -> &crate::props::Animated<f32> {
    &clip(project, id).audio.as_ref().unwrap().volume
}

#[test]
fn set_volume_keyframe_moves_time_and_value_in_one_step_keeping_the_easing() {
    let (p, v) = keyed_volume();
    let mut command = SetVolumeKeyframe::new(v, Time::ZERO, t(1.0), 2.0);
    assert_eq!(command.label(), HistoryLabel::MoveKeyframes);
    let after = assert_reversible(&mut command, &p);
    let keys = &volume(&after, v).keyframes;
    assert_eq!(times(volume(&after, v)), [t(1.0), t(2.0)]);
    assert_eq!((keys[0].value, keys[0].easing), (2.0, Easing::EaseIn));
    // Past the other keyframe: the list stays sorted.
    let after = try_apply(&p, SetVolumeKeyframe::new(v, Time::ZERO, t(3.0), 0.0)).unwrap();
    assert_eq!(times(volume(&after, v)), [t(2.0), t(3.0)]);
    assert_eq!(volume(&after, v).keyframes[1].easing, Easing::EaseIn);
}

#[test]
fn set_volume_keyframe_rounds_to_timeline_frames_and_clamps_into_the_clip() {
    let (p, v) = keyed_volume();
    // The clip starts at 0.5 s (frame 15): local 1.4 frames + a bit is timeline frame 16.4 → 16.
    let local = Time(FRAME + FRAME * 2 / 5);
    let after = try_apply(&p, SetVolumeKeyframe::new(v, t(2.0), local, 1.0)).unwrap();
    assert_eq!(times(volume(&after, v)), [Time::ZERO, Time(FRAME)]);
    // Half a frame rounds up.
    let after = try_apply(&p, SetVolumeKeyframe::new(v, t(2.0), Time(FRAME / 2), 1.0)).unwrap();
    assert_eq!(times(volume(&after, v)), [Time::ZERO, Time(FRAME)]);
    // Before the clip and past its end: clamped.
    let after = try_apply(&p, SetVolumeKeyframe::new(v, Time::ZERO, t(-1.0), 1.0)).unwrap();
    assert_eq!(times(volume(&after, v)), [Time::ZERO, t(2.0)]);
    let after = try_apply(&p, SetVolumeKeyframe::new(v, t(2.0), t(9.0), 1.0)).unwrap();
    assert_eq!(times(volume(&after, v)), [Time::ZERO, t(4.0)]);
}

#[test]
fn set_volume_keyframe_fails_cleanly() {
    let (p, v) = keyed_volume();
    assert_eq!(
        try_apply(&p, SetVolumeKeyframe::new(v, Time::ZERO, t(2.0), 1.0)),
        Err(CommandError::KeyframeCollision)
    );
    assert!(matches!(
        try_apply(&p, SetVolumeKeyframe::new(v, t(1.0), t(1.5), 1.0)),
        Err(CommandError::KeyframeNotFound { .. })
    ));
    for bad in [-0.1, 4.5, f32::NAN] {
        assert_eq!(
            try_apply(&p, SetVolumeKeyframe::new(v, Time::ZERO, t(1.0), bad)),
            Err(CommandError::InvalidValue)
        );
    }
    let missing = ClipId::new();
    assert_eq!(
        try_apply(&p, SetVolumeKeyframe::new(missing, Time::ZERO, t(1.0), 1.0)),
        Err(CommandError::ClipNotFound(missing))
    );
    let mut locked = p.clone();
    locked.tracks[MAIN].locked = true;
    assert_eq!(
        try_apply(&locked, SetVolumeKeyframe::new(v, Time::ZERO, t(1.0), 1.0)),
        Err(CommandError::TrackLocked(locked.tracks[MAIN].id))
    );
    let (p, _, c) = sample();
    assert_eq!(
        try_apply(&p, SetVolumeKeyframe::new(c, Time::ZERO, t(1.0), 1.0)),
        Err(CommandError::PropertyNotApplicable)
    );
}

#[test]
fn a_volume_point_drag_is_one_entry_from_the_base() {
    let (p, v) = keyed_volume();
    let mut doc = Document::new(p.clone());
    for (time, value) in [(0.5, 1.5), (1.0, 2.0), (1.5, 0.25)] {
        doc.edit(
            EditPhase::Update,
            Box::new(SetVolumeKeyframe::new(v, Time::ZERO, t(time), value)),
        )
        .unwrap();
    }
    // A failed update (a collision) keeps the last valid state.
    assert!(
        doc.edit(
            EditPhase::Update,
            Box::new(SetVolumeKeyframe::new(v, Time::ZERO, t(2.0), 1.0)),
        )
        .is_err()
    );
    assert_eq!(times(volume(doc.project(), v)), [t(1.5), t(2.0)]);
    doc.edit(
        EditPhase::Commit,
        Box::new(SetVolumeKeyframe::new(v, Time::ZERO, t(1.0), 0.75)),
    )
    .unwrap();
    assert_eq!(doc.history_len(), 1);
    assert_eq!(times(volume(doc.project(), v)), [t(1.0), t(2.0)]);
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
}

proptest::proptest! {
    /// Any drag keeps the volume keyframes sorted, unique and inside the clip, or fails without
    /// a change.
    #[test]
    fn volume_point_drags_keep_the_list_sorted_and_inside_the_clip(
        key in 0usize..2,
        ms in -2_000i64..8_000,
        value in 0.0f32..=4.0,
    ) {
        let (p, v) = keyed_volume();
        let key = volume(&p, v).keyframes[key].time;
        let mut edited = p.clone();
        let mut command = SetVolumeKeyframe::new(v, key, Time(ms * S / 1000), value);
        match command.apply(&mut edited) {
            Ok(()) => {
                proptest::prop_assert_eq!(edited.validate(), Ok(()));
                let duration = clip(&edited, v).duration;
                let keys = times(volume(&edited, v));
                proptest::prop_assert!(keys.windows(2).all(|w| w[0] < w[1]));
                proptest::prop_assert!(keys.iter().all(|k| *k >= Time::ZERO && *k <= duration));
                command.revert(&mut edited);
                proptest::prop_assert_eq!(&edited, &p);
            }
            Err(err) => {
                proptest::prop_assert_eq!(err, CommandError::KeyframeCollision);
                proptest::prop_assert_eq!(&edited, &p);
            }
        }
    }
}
