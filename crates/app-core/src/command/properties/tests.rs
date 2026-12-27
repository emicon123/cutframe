use super::*;
use crate::command::test_support::*;
use crate::{Document, EditPhase};

/// Main: a video with sound and a colour card; the video's detached-style sound on Audio 1.
fn sample() -> (Project, ClipId, ClipId, ClipId) {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let c = p.push_clip(MAIN, color(4.0, 2.0));
    let s = p.push_clip(AUDIO, sound(&p, 0.0, 3.0, 0.0));
    (p, v, c, s)
}

fn set(clips: Vec<ClipId>, value: PropertyValue) -> SetClipProperty {
    SetClipProperty::new(clips, value)
}

#[test]
fn audio_properties_go_to_clips_that_sound_and_skip_the_others() {
    let (p, v, c, s) = sample();
    let after = assert_reversible(&mut set(vec![v, c, s], PropertyValue::Volume(2.5)), &p);
    assert_eq!(clip(&after, v).audio.as_ref().unwrap().volume.value, 2.5);
    assert_eq!(clip(&after, s).audio.as_ref().unwrap().volume.value, 2.5);
    assert_eq!(clip(&after, c), clip(&p, c));

    let after = assert_reversible(&mut set(vec![s], PropertyValue::PreservePitch(false)), &p);
    assert!(!clip(&after, s).audio.as_ref().unwrap().preserve_pitch);
}

#[test]
fn visual_properties_go_to_clips_that_draw() {
    let (p, v, c, s) = sample();
    let after = assert_reversible(&mut set(vec![v, c, s], PropertyValue::Opacity(0.25)), &p);
    assert_eq!(clip(&after, v).visual.as_ref().unwrap().opacity.value, 0.25);
    assert_eq!(clip(&after, c).visual.as_ref().unwrap().opacity.value, 0.25);
    assert_eq!(clip(&after, s), clip(&p, s));
    let fit = PropertyValue::Fit(crate::props::FitMode::Fill);
    let after = assert_reversible(&mut set(vec![c], fit), &p);
    assert_eq!(
        clip(&after, c).visual.as_ref().unwrap().fit,
        crate::props::FitMode::Fill
    );
}

#[test]
fn no_clip_with_the_property_is_not_applicable() {
    let (p, _, c, s) = sample();
    assert_eq!(
        try_apply(&p, set(vec![c], PropertyValue::FadeIn(t(1.0)))),
        Err(CommandError::PropertyNotApplicable)
    );
    assert_eq!(
        try_apply(&p, set(vec![s], PropertyValue::Rotation(10.0))),
        Err(CommandError::PropertyNotApplicable)
    );
    assert_eq!(
        try_apply(&p, set(vec![], PropertyValue::Rotation(10.0))),
        Err(CommandError::NothingToEdit)
    );
    let missing = ClipId::new();
    assert_eq!(
        try_apply(&p, set(vec![missing], PropertyValue::Rotation(1.0))),
        Err(CommandError::ClipNotFound(missing))
    );
}

#[test]
fn out_of_range_values_are_invalid() {
    let (p, v, c, _) = sample();
    let cases = [
        PropertyValue::Volume(4.5),
        PropertyValue::Volume(f32::NAN),
        PropertyValue::Opacity(1.5),
        PropertyValue::Rotation(f32::INFINITY),
        PropertyValue::Scale(crate::props::Vec2 { x: 0.0, y: 1.0 }),
        PropertyValue::FadeIn(Time(-1)),
        PropertyValue::FadeOut(Time(-1)),
        PropertyValue::Crop(crate::props::CropInsets {
            left: 0.5,
            right: 0.5,
            ..Default::default()
        }),
    ];
    for value in cases {
        assert_eq!(
            try_apply(&p, set(vec![v, c], value)),
            Err(CommandError::InvalidValue),
            "{value:?}"
        );
    }
    assert!(try_apply(&p, set(vec![v], PropertyValue::Volume(4.0))).is_ok());
    assert!(try_apply(&p, set(vec![v], PropertyValue::Volume(0.0))).is_ok());
}

#[test]
fn fades_clamp_to_the_room_the_other_fade_leaves() {
    let (mut p, v, _, s) = sample();
    p.tracks[MAIN].clips[0].audio.as_mut().unwrap().fade_out = t(1.0);
    let after = assert_reversible(&mut set(vec![v, s], PropertyValue::FadeIn(t(10.0))), &p);
    // 4 s clip with a 1 s fade-out; 3 s clip without one.
    assert_eq!(clip(&after, v).audio.as_ref().unwrap().fade_in, t(3.0));
    assert_eq!(clip(&after, s).audio.as_ref().unwrap().fade_in, t(3.0));
    let after = assert_reversible(&mut set(vec![v], PropertyValue::FadeOut(t(10.0))), &after);
    assert_eq!(clip(&after, v).audio.as_ref().unwrap().fade_out, t(1.0));
}

#[test]
fn only_clips_that_have_the_property_must_be_unlocked() {
    let (mut p, v, c, s) = sample();
    p.tracks[AUDIO].locked = true;
    assert_eq!(
        try_apply(&p, set(vec![v, s], PropertyValue::Volume(0.5))),
        Err(CommandError::TrackLocked(p.tracks[AUDIO].id))
    );
    // The sound has no opacity, so its lock does not matter.
    let after = try_apply(&p, set(vec![c, s], PropertyValue::Opacity(0.5))).unwrap();
    assert_eq!(clip(&after, c).visual.as_ref().unwrap().opacity.value, 0.5);
}

#[test]
fn an_unchanged_value_changes_nothing() {
    let (p, v, c, _) = sample();
    assert!(
        !set(vec![v, c], PropertyValue::Opacity(1.0))
            .changes(&p)
            .unwrap()
    );
    assert!(
        set(vec![v, c], PropertyValue::Opacity(0.9))
            .changes(&p)
            .unwrap()
    );
    assert_eq!(
        set(vec![c], PropertyValue::Volume(1.0)).changes(&p),
        Err(CommandError::PropertyNotApplicable)
    );
}

#[test]
fn a_slider_drag_is_one_history_entry() {
    let (p, v, _, _) = sample();
    let mut doc = Document::new(p.clone());
    for volume in [1.5, 2.0, 3.0] {
        doc.edit(
            EditPhase::Update,
            Box::new(set(vec![v], PropertyValue::Volume(volume))),
        )
        .unwrap();
        assert_eq!(
            clip(doc.project(), v).audio.as_ref().unwrap().volume.value,
            volume
        );
    }
    // A rejected update keeps the last valid value.
    assert!(
        doc.edit(
            EditPhase::Update,
            Box::new(set(vec![v], PropertyValue::Volume(9.0)))
        )
        .is_err()
    );
    assert_eq!(
        clip(doc.project(), v).audio.as_ref().unwrap().volume.value,
        3.0
    );
    doc.edit(
        EditPhase::Commit,
        Box::new(set(vec![v], PropertyValue::Volume(2.0))),
    )
    .unwrap();
    assert_eq!(doc.history_len(), 1);
    assert_eq!(doc.undo_label(), Some(HistoryLabel::SetClipProperty));
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
    // Cancel restores the base.
    doc.edit(
        EditPhase::Update,
        Box::new(set(vec![v], PropertyValue::Volume(0.5))),
    )
    .unwrap();
    assert!(doc.gesture_cancel());
    assert_eq!(doc.project(), &p);
}

/// `sample()` with every property of the video changed and the colour card rotated.
fn edited() -> (Project, ClipId, ClipId, ClipId) {
    use crate::props::{CropInsets, Easing, FitMode, Flip, Keyframe, Vec2};
    let (mut p, v, c, s) = sample();
    let main = &mut p.tracks[MAIN].clips;
    let visual = main[0].visual.as_mut().unwrap();
    visual.position.value = Vec2 { x: 0.25, y: -0.1 };
    visual.scale.value = Vec2 { x: 2.0, y: 0.5 };
    visual.rotation.value = 45.0;
    visual.rotation.keyframes.push(Keyframe {
        time: Time::ZERO,
        value: 10.0,
        easing: Easing::Linear,
    });
    visual.opacity.value = 0.5;
    visual.crop.value = CropInsets {
        left: 0.1,
        top: 0.2,
        right: 0.0,
        bottom: 0.1,
    };
    visual.flip = Flip {
        horizontal: true,
        vertical: false,
    };
    visual.fit = FitMode::Fill;
    let audio = main[0].audio.as_mut().unwrap();
    audio.volume.value = 2.0;
    audio.fade_in = t(1.0);
    audio.fade_out = t(0.5);
    audio.preserve_pitch = false;
    main[1].visual.as_mut().unwrap().rotation.value = 90.0;
    p.tracks[AUDIO].clips[0]
        .audio
        .as_mut()
        .unwrap()
        .volume
        .value = 0.5;
    assert_eq!(p.validate(), Ok(()));
    (p, v, c, s)
}

fn reset(clips: Vec<ClipId>, keys: Option<Vec<PropertyKey>>) -> ResetClipProperties {
    ResetClipProperties::new(clips, keys)
}

#[test]
fn reset_all_restores_every_default_including_preserve_pitch() {
    let (p, v, c, s) = edited();
    let after = assert_reversible(&mut reset(vec![v, c, s], None), &p);
    for id in [v, c] {
        assert_eq!(clip(&after, id).visual, Some(VisualProps::default()));
    }
    for id in [v, s] {
        assert_eq!(clip(&after, id).audio, Some(AudioProps::default()));
    }
    assert!(clip(&after, v).audio.as_ref().unwrap().preserve_pitch);
    // Everything else stays.
    assert_eq!(clip(&after, v).start, clip(&p, v).start);
    assert_eq!(clip(&after, v).source, clip(&p, v).source);
}

#[test]
fn reset_listed_keys_only_and_drops_keyframes() {
    let (p, v, c, _) = edited();
    let keys = vec![PropertyKey::Rotation, PropertyKey::Volume];
    let after = assert_reversible(&mut reset(vec![v, c], Some(keys)), &p);
    let visual = clip(&after, v).visual.clone().unwrap();
    assert_eq!(visual.rotation, crate::props::Animated::constant(0.0));
    assert_eq!(visual.scale, clip(&p, v).visual.as_ref().unwrap().scale);
    assert_eq!(visual.fit, crate::props::FitMode::Fill);
    let audio = clip(&after, v).audio.clone().unwrap();
    assert_eq!(audio.volume.value, 1.0);
    assert_eq!(audio.fade_in, t(1.0));
    assert!(!audio.preserve_pitch);
    assert_eq!(clip(&after, c).visual.as_ref().unwrap().rotation.value, 0.0);

    let after = assert_reversible(
        &mut reset(vec![v], Some(vec![PropertyKey::PreservePitch])),
        &p,
    );
    assert!(clip(&after, v).audio.as_ref().unwrap().preserve_pitch);
}

#[test]
fn reset_fails_when_nothing_applies_and_records_nothing_at_defaults() {
    let (p, v, c, s) = edited();
    assert_eq!(
        try_apply(&p, reset(vec![c], Some(vec![PropertyKey::Volume]))),
        Err(CommandError::PropertyNotApplicable)
    );
    assert_eq!(
        try_apply(&p, reset(vec![s], Some(vec![PropertyKey::Crop]))),
        Err(CommandError::PropertyNotApplicable)
    );
    assert_eq!(
        try_apply(&p, reset(vec![], None)),
        Err(CommandError::NothingToEdit)
    );
    assert_eq!(
        try_apply(&p, reset(vec![v], Some(vec![]))),
        Err(CommandError::NothingToEdit)
    );
    let missing = ClipId::new();
    assert_eq!(
        try_apply(&p, reset(vec![missing], None)),
        Err(CommandError::ClipNotFound(missing))
    );
    // The untouched sample is at the defaults: nothing to change.
    assert!(reset(vec![v], None).changes(&p).unwrap());
    let (fresh, v, c, s) = sample();
    assert!(!reset(vec![v, c, s], None).changes(&fresh).unwrap());
}

#[test]
fn reset_checks_locks_of_clips_that_have_the_keys() {
    let (mut p, v, _, s) = edited();
    p.tracks[AUDIO].locked = true;
    assert_eq!(
        try_apply(&p, reset(vec![v, s], None)),
        Err(CommandError::TrackLocked(p.tracks[AUDIO].id))
    );
    // The sound has no crop, so its lock does not matter.
    let after = try_apply(&p, reset(vec![v, s], Some(vec![PropertyKey::Crop]))).unwrap();
    assert_eq!(
        clip(&after, v).visual.as_ref().unwrap().crop.value,
        Default::default()
    );
}

#[test]
fn reset_is_one_history_entry() {
    let (p, v, c, s) = edited();
    let mut doc = Document::new(p.clone());
    doc.execute(Box::new(reset(vec![v, c, s], None))).unwrap();
    assert_eq!(doc.history_len(), 1);
    assert_eq!(doc.undo_label(), Some(HistoryLabel::ResetClipProperties));
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
    assert!(doc.redo());
    assert_eq!(clip(doc.project(), v).visual, Some(VisualProps::default()));
}

/// `sample()` with the video and the colour card set apart in every visual property.
fn differing() -> (Project, ClipId, ClipId, ClipId) {
    use crate::props::{CropInsets, Flip, Vec2};
    let (mut p, v, c, s) = sample();
    let main = &mut p.tracks[MAIN].clips;
    let video = main[0].visual.as_mut().unwrap();
    video.position.value = Vec2 { x: 0.1, y: 0.2 };
    video.scale.value = Vec2 { x: 2.0, y: 1.0 };
    video.rotation.value = 30.0;
    video.crop.value = CropInsets {
        left: 0.1,
        top: 0.2,
        right: 0.3,
        bottom: 0.0,
    };
    video.flip = Flip {
        horizontal: false,
        vertical: true,
    };
    let card = main[1].visual.as_mut().unwrap();
    card.position.value = Vec2 { x: -0.4, y: 0.3 };
    card.scale.value = Vec2 { x: -1.0, y: 0.5 };
    card.rotation.value = 300.0;
    card.crop.value = CropInsets {
        left: 0.0,
        top: 0.0,
        right: 0.6,
        bottom: 0.5,
    };
    assert_eq!(p.validate(), Ok(()));
    (p, v, c, s)
}

fn visual(p: &Project, id: ClipId) -> VisualProps {
    clip(p, id).visual.clone().unwrap()
}

#[test]
fn a_position_axis_keeps_the_other_axis_of_each_clip() {
    use crate::props::Vec2;
    let (p, v, c, s) = differing();
    let after = assert_reversible(&mut set(vec![v, c, s], PropertyValue::PositionX(0.5)), &p);
    assert_eq!(visual(&after, v).position.value, Vec2 { x: 0.5, y: 0.2 });
    assert_eq!(visual(&after, c).position.value, Vec2 { x: 0.5, y: 0.3 });
    // Nothing else changed.
    let mut expected = p.clone();
    for clip in &mut expected.tracks[MAIN].clips {
        clip.visual.as_mut().unwrap().position.value.x = 0.5;
    }
    assert_eq!(after, expected);

    let after = assert_reversible(&mut set(vec![v, c], PropertyValue::PositionY(-0.25)), &p);
    assert_eq!(visual(&after, v).position.value, Vec2 { x: 0.1, y: -0.25 });
    assert_eq!(visual(&after, c).position.value, Vec2 { x: -0.4, y: -0.25 });
    assert_eq!(
        try_apply(&p, set(vec![v], PropertyValue::PositionX(f32::NAN))),
        Err(CommandError::InvalidValue)
    );
}

#[test]
fn a_scale_axis_keeps_the_other_axis_or_the_ratio_of_each_clip() {
    use crate::props::{MAX_SCALE, Vec2};
    let (p, v, c, _) = differing();
    let after = assert_reversible(&mut set(vec![v, c], PropertyValue::ScaleX(1.5)), &p);
    assert_eq!(visual(&after, v).scale.value, Vec2 { x: 1.5, y: 1.0 });
    // The given sign is set: the card's mirrored x is not mirrored any more.
    assert_eq!(visual(&after, c).scale.value, Vec2 { x: 1.5, y: 0.5 });
    let after = assert_reversible(&mut set(vec![v, c], PropertyValue::ScaleY(3.0)), &p);
    assert_eq!(visual(&after, v).scale.value, Vec2 { x: 2.0, y: 3.0 });
    assert_eq!(visual(&after, c).scale.value, Vec2 { x: -1.0, y: 3.0 });

    // The aspect lock: each clip keeps its own ratio (and the mirroring of the other axis).
    let after = assert_reversible(
        &mut set(vec![v, c], PropertyValue::ScaleXKeepRatio(4.0)),
        &p,
    );
    assert_eq!(visual(&after, v).scale.value, Vec2 { x: 4.0, y: 2.0 });
    assert_eq!(visual(&after, c).scale.value, Vec2 { x: 4.0, y: -2.0 });
    let after = assert_reversible(
        &mut set(vec![v, c], PropertyValue::ScaleYKeepRatio(2.0)),
        &p,
    );
    assert_eq!(visual(&after, v).scale.value, Vec2 { x: 4.0, y: 2.0 });
    assert_eq!(visual(&after, c).scale.value, Vec2 { x: -4.0, y: 2.0 });
    // The derived axis is clamped into the range; the given one is checked.
    let after = try_apply(&p, set(vec![v], PropertyValue::ScaleYKeepRatio(80.0))).unwrap();
    assert_eq!(
        visual(&after, v).scale.value,
        Vec2 {
            x: MAX_SCALE,
            y: 80.0
        }
    );
    for value in [
        PropertyValue::ScaleX(0.0),
        PropertyValue::ScaleY(101.0),
        PropertyValue::ScaleXKeepRatio(f32::NAN),
        PropertyValue::ScaleYKeepRatio(0.001),
    ] {
        assert_eq!(
            try_apply(&p, set(vec![v, c], value)),
            Err(CommandError::InvalidValue),
            "{value:?}"
        );
    }
}

#[test]
fn rotate_by_adds_to_the_rotation_of_each_clip_and_wraps_whole_turns() {
    let (p, v, c, s) = differing();
    let after = assert_reversible(&mut set(vec![v, c, s], PropertyValue::RotateBy(90.0)), &p);
    assert_eq!(visual(&after, v).rotation.value, 120.0);
    // 300 + 90 = 390, one turn too many.
    assert_eq!(visual(&after, c).rotation.value, 30.0);
    let after = try_apply(&p, set(vec![c], PropertyValue::RotateBy(60.0))).unwrap();
    assert_eq!(visual(&after, c).rotation.value, 360.0);
    let after = try_apply(&p, set(vec![v], PropertyValue::RotateBy(-480.0))).unwrap();
    assert_eq!(visual(&after, v).rotation.value, -90.0);
    let after = try_apply(&p, set(vec![v], PropertyValue::RotateBy(690.0))).unwrap();
    assert_eq!(visual(&after, v).rotation.value, 360.0);
    assert_eq!(
        try_apply(&p, set(vec![v], PropertyValue::RotateBy(f32::INFINITY))),
        Err(CommandError::InvalidValue)
    );
    assert!(
        !set(vec![v, c], PropertyValue::RotateBy(0.0))
            .changes(&p)
            .unwrap()
    );
    assert_eq!(
        try_apply(&p, set(vec![s], PropertyValue::RotateBy(90.0))),
        Err(CommandError::PropertyNotApplicable)
    );
}

#[test]
fn rotate_by_in_a_gesture_is_relative_to_the_base() {
    let (p, v, c, _) = differing();
    let mut doc = Document::new(p.clone());
    let rotate = |by| Box::new(set(vec![v, c], PropertyValue::RotateBy(by)));
    for by in [10.0, 20.0, 45.0] {
        doc.edit(EditPhase::Update, rotate(by)).unwrap();
        assert_eq!(visual(doc.project(), v).rotation.value, 30.0 + by);
        assert_eq!(visual(doc.project(), c).rotation.value, 300.0 + by);
    }
    doc.edit(EditPhase::Commit, rotate(40.0)).unwrap();
    assert_eq!(visual(doc.project(), v).rotation.value, 70.0);
    assert_eq!(visual(doc.project(), c).rotation.value, 340.0);
    assert_eq!(doc.history_len(), 1);
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
}

#[test]
fn a_crop_edge_keeps_the_other_insets_and_clamps_per_clip() {
    use crate::props::CropInsets;
    let (p, v, c, _) = differing();
    let after = assert_reversible(&mut set(vec![v, c], PropertyValue::CropLeft(0.5)), &p);
    // The video has 0.3 on the right, so 0.5 fits; the card's 0.6 leaves room for 0.39.
    assert_eq!(
        visual(&after, v).crop.value,
        CropInsets {
            left: 0.5,
            top: 0.2,
            right: 0.3,
            bottom: 0.0
        }
    );
    let card = visual(&after, c).crop.value;
    assert!((card.left - 0.39).abs() < 1e-6, "{card:?}");
    assert_eq!((card.top, card.right, card.bottom), (0.0, 0.6, 0.5));
    assert_eq!(after.validate(), Ok(()));

    let after = assert_reversible(&mut set(vec![v, c], PropertyValue::CropTop(0.1)), &p);
    assert_eq!(visual(&after, v).crop.value.top, 0.1);
    assert_eq!(visual(&after, c).crop.value.top, 0.1);
    assert_eq!(visual(&after, c).crop.value.bottom, 0.5);
    let after = assert_reversible(&mut set(vec![v, c], PropertyValue::CropRight(2.0)), &p);
    assert!((visual(&after, v).crop.value.right - 0.89).abs() < 1e-6);
    assert!((visual(&after, c).crop.value.right - 0.99).abs() < 1e-6);
    let after = assert_reversible(&mut set(vec![v, c], PropertyValue::CropBottom(0.25)), &p);
    assert_eq!(visual(&after, v).crop.value.bottom, 0.25);
    assert_eq!(visual(&after, c).crop.value.bottom, 0.25);
    assert_eq!(visual(&after, c).crop.value.right, 0.6);

    for value in [
        PropertyValue::CropLeft(-0.1),
        PropertyValue::CropTop(f32::NAN),
        PropertyValue::CropRight(f32::INFINITY),
        PropertyValue::CropBottom(-0.0001),
    ] {
        assert_eq!(
            try_apply(&p, set(vec![v, c], value)),
            Err(CommandError::InvalidValue),
            "{value:?}"
        );
    }
}

#[test]
fn a_flip_axis_keeps_the_other_axis_of_each_clip() {
    use crate::props::Flip;
    let (p, v, c, _) = differing();
    let after = assert_reversible(
        &mut set(vec![v, c], PropertyValue::FlipHorizontal(true)),
        &p,
    );
    let both = Flip {
        horizontal: true,
        vertical: true,
    };
    let horizontal = Flip {
        horizontal: true,
        vertical: false,
    };
    assert_eq!(visual(&after, v).flip, both);
    assert_eq!(visual(&after, c).flip, horizontal);
    // Only the video is flipped vertically, so only it changes.
    let mut command = set(vec![v, c], PropertyValue::FlipVertical(false));
    let after = assert_reversible(&mut command, &p);
    assert_eq!(visual(&after, v).flip, Flip::default());
    assert_eq!(visual(&after, c).flip, Flip::default());
    let mut command = set(vec![v, c], PropertyValue::FlipVertical(false));
    command.apply(&mut p.clone()).unwrap();
    assert_eq!(command.previous.len(), 1);
}

#[test]
fn a_field_edit_on_many_clips_is_one_history_entry() {
    let (p, v, c, _) = differing();
    let mut doc = Document::new(p.clone());
    for x in [0.2, 0.3, 0.4] {
        doc.edit(
            EditPhase::Update,
            Box::new(set(vec![v, c], PropertyValue::PositionX(x))),
        )
        .unwrap();
    }
    doc.edit(
        EditPhase::Commit,
        Box::new(set(vec![v, c], PropertyValue::PositionX(0.45))),
    )
    .unwrap();
    assert_eq!(visual(doc.project(), v).position.value.y, 0.2);
    assert_eq!(visual(doc.project(), c).position.value.y, 0.3);
    assert_eq!(doc.history_len(), 1);
    assert_eq!(doc.undo_label(), Some(HistoryLabel::SetClipProperty));
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
    assert!(doc.redo());
    assert_eq!(visual(doc.project(), c).position.value.x, 0.45);
}

#[test]
fn field_edits_check_locks_like_whole_values() {
    let (mut p, v, c, s) = differing();
    p.tracks[MAIN].locked = true;
    let main = p.tracks[MAIN].id;
    for value in [
        PropertyValue::PositionX(0.0),
        PropertyValue::ScaleXKeepRatio(1.0),
        PropertyValue::RotateBy(90.0),
        PropertyValue::CropLeft(0.0),
        PropertyValue::FlipHorizontal(true),
    ] {
        assert_eq!(
            try_apply(&p, set(vec![v, c], value)),
            Err(CommandError::TrackLocked(main)),
            "{value:?}"
        );
    }
    // The sound has no picture, so the edit does not apply to it at all.
    assert_eq!(
        try_apply(&p, set(vec![s], PropertyValue::FlipVertical(true))),
        Err(CommandError::PropertyNotApplicable)
    );
}

#[test]
fn field_variants_map_to_their_property_key_and_serialize_by_name() {
    assert_eq!(PropertyValue::PositionY(0.0).key(), PropertyKey::Position);
    assert_eq!(
        PropertyValue::ScaleYKeepRatio(1.0).key(),
        PropertyKey::Scale
    );
    assert_eq!(PropertyValue::RotateBy(90.0).key(), PropertyKey::Rotation);
    assert_eq!(PropertyValue::CropBottom(0.0).key(), PropertyKey::Crop);
    assert_eq!(PropertyValue::FlipVertical(true).key(), PropertyKey::Flip);
    assert_eq!(
        serde_json::to_value(PropertyValue::ScaleXKeepRatio(2.0)).unwrap(),
        serde_json::json!({ "property": "scaleXKeepRatio", "value": 2.0 })
    );
    assert_eq!(
        serde_json::to_value(PropertyValue::FlipHorizontal(true)).unwrap(),
        serde_json::json!({ "property": "flipHorizontal", "value": true })
    );
}

#[test]
fn blend_mode_is_set_and_reset_like_fit() {
    use crate::props::BlendMode;
    let (p, v, c, s) = sample();
    let after = assert_reversible(
        &mut set(vec![v, c, s], PropertyValue::Blend(BlendMode::Multiply)),
        &p,
    );
    assert_eq!(visual(&after, v).blend, BlendMode::Multiply);
    assert_eq!(visual(&after, c).blend, BlendMode::Multiply);
    assert_eq!(clip(&after, s), clip(&p, s));
    let reset = assert_reversible(
        &mut ResetClipProperties::new(vec![v], Some(vec![PropertyKey::Blend])),
        &after,
    );
    assert_eq!(visual(&reset, v).blend, BlendMode::Normal);
    assert_eq!(visual(&reset, c).blend, BlendMode::Multiply);
}

#[test]
fn frame_effects_are_set_checked_and_reset() {
    use crate::frame_fx::FrameInterpolation;
    let (p, v, c, s) = sample();
    let mut now = p.clone();
    for value in [
        PropertyValue::FrameInterpolation(FrameInterpolation::Flow),
        PropertyValue::MotionBlur(0.5),
        PropertyValue::VideoDenoise(0.25),
    ] {
        // Not animatable: a time is ignored.
        now = assert_reversible(&mut set(vec![v, s], value).at(Some(t(1.0))), &now);
        assert_eq!(set(vec![v], value).changes(&now), Ok(false));
    }
    let fx = visual(&now, v).frame_fx;
    assert_eq!(fx.interpolation, FrameInterpolation::Flow);
    assert_eq!((fx.motion_blur, fx.denoise), (0.5, 0.25));
    assert_eq!(clip(&now, c), clip(&p, c));
    for bad in [-0.01, 1.01, f32::NAN] {
        for value in [
            PropertyValue::MotionBlur(bad),
            PropertyValue::VideoDenoise(bad),
        ] {
            assert_eq!(
                set(vec![v], value).changes(&now),
                Err(CommandError::InvalidValue)
            );
        }
    }
    let one = assert_reversible(
        &mut ResetClipProperties::new(vec![v], Some(vec![PropertyKey::MotionBlur])),
        &now,
    );
    assert_eq!(visual(&one, v).frame_fx.motion_blur, 0.0);
    assert_eq!(visual(&one, v).frame_fx.denoise, 0.25);
    let all = assert_reversible(&mut ResetClipProperties::new(vec![v], None), &now);
    assert!(visual(&all, v).frame_fx.is_default());
}

#[test]
fn pan_goes_to_clips_that_sound_and_is_range_checked_not_clamped() {
    let (p, v, c, s) = sample();
    let mut command = set(vec![v, c, s], PropertyValue::Pan(-0.75)).at(Some(t(1.0)));
    assert_eq!(command.changes(&p), Ok(true));
    let after = assert_reversible(&mut command, &p);
    assert_eq!(clip(&after, v).audio.as_ref().unwrap().pan, -0.75);
    assert_eq!(clip(&after, s).audio.as_ref().unwrap().pan, -0.75);
    assert_eq!(clip(&after, c), clip(&p, c));
    assert_eq!(
        set(vec![s], PropertyValue::Pan(-0.75)).changes(&after),
        Ok(false)
    );
    for bad in [-1.01, 1.5, f32::NAN, f32::INFINITY] {
        assert_eq!(
            try_apply(&p, set(vec![s], PropertyValue::Pan(bad))),
            Err(CommandError::InvalidValue),
            "{bad}"
        );
    }
    assert_eq!(
        try_apply(&p, set(vec![c], PropertyValue::Pan(0.5))),
        Err(CommandError::PropertyNotApplicable)
    );
    let mut locked = p.clone();
    locked.tracks[AUDIO].locked = true;
    assert_eq!(
        try_apply(&locked, set(vec![s], PropertyValue::Pan(0.5))),
        Err(CommandError::TrackLocked(locked.tracks[AUDIO].id))
    );
}

#[test]
fn pan_resets_alone_and_with_everything() {
    let (p, v, _, s) = sample();
    let panned = try_apply(&p, set(vec![v, s], PropertyValue::Pan(1.0))).unwrap();
    let after = assert_reversible(
        &mut ResetClipProperties::new(vec![s], Some(vec![PropertyKey::Pan])),
        &panned,
    );
    assert_eq!(clip(&after, s).audio.as_ref().unwrap().pan, 0.0);
    assert_eq!(clip(&after, v).audio.as_ref().unwrap().pan, 1.0);
    let after = assert_reversible(&mut ResetClipProperties::new(vec![v], None), &panned);
    assert_eq!(clip(&after, v).audio.as_ref().unwrap().pan, 0.0);
}

#[test]
fn pan_travels_with_detach_audio_and_pasted_attributes() {
    use crate::command::{ApplyClipAttributes, ClipAttributes, DetachAudio};

    let (p, v, _, s) = sample();
    let panned = try_apply(&p, set(vec![v], PropertyValue::Pan(-1.0))).unwrap();
    let detached = try_apply(&panned, DetachAudio::new(vec![v])).unwrap();
    let sound = detached
        .clips()
        .find(|c| c.visual.is_none() && c.id != s)
        .unwrap();
    assert_eq!(sound.audio.as_ref().unwrap().pan, -1.0);

    let attributes = ClipAttributes::of(clip(&panned, v));
    let pasted = try_apply(&panned, ApplyClipAttributes::new(s, attributes)).unwrap();
    assert_eq!(clip(&pasted, s).audio.as_ref().unwrap().pan, -1.0);
}

#[test]
fn channels_go_to_clips_that_sound_reset_and_travel() {
    use crate::command::{ApplyClipAttributes, ClipAttributes, DetachAudio};
    use crate::props::ChannelMode;

    let (p, v, c, s) = sample();
    let mut command =
        set(vec![v, c, s], PropertyValue::Channels(ChannelMode::Left)).at(Some(t(1.0)));
    assert_eq!(command.changes(&p), Ok(true));
    let after = assert_reversible(&mut command, &p);
    assert_eq!(
        clip(&after, v).audio.as_ref().unwrap().channels,
        ChannelMode::Left
    );
    assert_eq!(
        clip(&after, s).audio.as_ref().unwrap().channels,
        ChannelMode::Left
    );
    assert_eq!(clip(&after, c), clip(&p, c));
    assert_eq!(
        set(vec![v, s], PropertyValue::Channels(ChannelMode::Left)).changes(&after),
        Ok(false)
    );
    assert_eq!(
        try_apply(&p, set(vec![c], PropertyValue::Channels(ChannelMode::Mono))),
        Err(CommandError::PropertyNotApplicable)
    );

    let reset = assert_reversible(
        &mut ResetClipProperties::new(vec![s], Some(vec![PropertyKey::Channels])),
        &after,
    );
    assert_eq!(
        clip(&reset, s).audio.as_ref().unwrap().channels,
        ChannelMode::Stereo
    );
    assert_eq!(
        clip(&reset, v).audio.as_ref().unwrap().channels,
        ChannelMode::Left
    );
    let reset = assert_reversible(&mut ResetClipProperties::new(vec![v], None), &after);
    assert_eq!(
        clip(&reset, v).audio.as_ref().unwrap().channels,
        ChannelMode::Stereo
    );

    let detached = try_apply(&after, DetachAudio::new(vec![v])).unwrap();
    let sound = detached
        .clips()
        .find(|c| c.visual.is_none() && c.id != s)
        .unwrap();
    assert_eq!(sound.audio.as_ref().unwrap().channels, ChannelMode::Left);
    let attributes = ClipAttributes::of(clip(&after, v));
    let pasted = try_apply(&p, ApplyClipAttributes::new(s, attributes)).unwrap();
    assert_eq!(
        clip(&pasted, s).audio.as_ref().unwrap().channels,
        ChannelMode::Left
    );
}

#[test]
fn pan_gains_follow_the_capped_equal_power_law() {
    let gains = |pan: f32| {
        crate::props::AudioProps {
            pan,
            ..crate::props::AudioProps::default()
        }
        .pan_gains()
    };
    let close = |(l, r): (f32, f32), (el, er): (f32, f32)| {
        assert!((l - el).abs() < 1e-5 && (r - er).abs() < 1e-5, "{l},{r}")
    };
    let sqrt2 = std::f32::consts::SQRT_2;
    let eighth = std::f32::consts::FRAC_PI_8;
    close(gains(-1.0), (1.0, 0.0));
    close(gains(-0.5), (1.0, sqrt2 * eighth.sin()));
    close(gains(0.0), (1.0, 1.0));
    close(gains(0.5), (sqrt2 * eighth.sin(), 1.0));
    close(gains(1.0), (0.0, 1.0));
}

use proptest::prelude::*;

proptest! {
    /// Gains stay in `0..=1` and the near side is at unity.
    #[test]
    fn pan_gains_are_at_most_unity_with_the_near_side_at_one(pan in prop_oneof![Just(0.0f32), Just(-1.0), Just(1.0), -1.0f32..=1.0]) {
        let (l, r) = crate::props::AudioProps { pan, ..crate::props::AudioProps::default() }.pan_gains();
        proptest::prop_assert!((0.0..=1.0).contains(&l) && (0.0..=1.0).contains(&r));
        let near = if pan <= 0.0 { l } else { r };
        proptest::prop_assert_eq!(near, 1.0);
    }
}
