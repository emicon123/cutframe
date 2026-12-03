//! Copying and pasting clip attributes (F2.96).

use super::*;
use crate::command::test_support::{MAIN, PushClip, assert_reversible, t, video};
use crate::props::{Easing, Keyframe};

#[test]
fn attributes_carry_transform_and_sound_to_matching_clips() {
    let mut p = crate::command::test_support::empty();
    let source = p.push_clip(MAIN, video(&p, 0.0, 5.0, 0.0));
    let target = p.push_clip(0, video(&p, 0.0, 5.0, 0.0));

    let mut attributes = ClipAttributes::of(p.clip(source).unwrap().1);
    attributes.visual.as_mut().unwrap().opacity.value = 0.25;
    attributes.visual.as_mut().unwrap().scale.value = crate::props::Vec2 { x: 2.0, y: 2.0 };
    attributes.audio.as_mut().unwrap().volume.value = 0.5;

    let mut paste = ApplyClipAttributes::new(target, attributes);
    let after = assert_reversible(&mut paste, &p);
    let clip = after.clip(target).unwrap().1;
    assert_eq!(clip.visual.as_ref().unwrap().opacity.value, 0.25);
    assert_eq!(clip.visual.as_ref().unwrap().scale.value.x, 2.0);
    assert_eq!(clip.audio.as_ref().unwrap().volume.value, 0.5);
    // The source is untouched.
    assert_eq!(
        after
            .clip(source)
            .unwrap()
            .1
            .visual
            .as_ref()
            .unwrap()
            .opacity
            .value,
        1.0
    );
}

#[test]
fn fitting_cuts_keyframes_at_the_target_end_and_clamps_fades() {
    let mut p = crate::command::test_support::empty();
    let source = p.push_clip(MAIN, video(&p, 0.0, 5.0, 0.0));
    let target = p.push_clip(0, video(&p, 0.0, 2.0, 0.0));

    let source_clip = p.clip(source).unwrap().1.clone();
    let mut attributes = ClipAttributes::of(&source_clip);
    attributes.visual.as_mut().unwrap().opacity.keyframes = vec![
        Keyframe {
            time: t(1.0),
            value: 0.5,
            easing: Easing::Linear,
        },
        Keyframe {
            time: t(4.0),
            value: 0.75,
            easing: Easing::Linear,
        },
    ];
    attributes.audio.as_mut().unwrap().fade_in = t(1.0);
    attributes.audio.as_mut().unwrap().fade_out = t(3.0);

    let pasted = attributes.fitted_to(p.clip(target).unwrap().1).unwrap();
    let keyframes = &pasted.visual.as_ref().unwrap().opacity.keyframes;
    // The key at 4 s is past the 2 s target: a boundary key at 2 s keeps the ramp's value there.
    assert_eq!(keyframes.len(), 2);
    assert_eq!(keyframes[0].time, t(1.0));
    assert_eq!(keyframes[1].time, t(2.0));
    assert!((keyframes[1].value - (0.5 + 0.25 / 3.0)).abs() < 1e-6);
    let audio = pasted.audio.as_ref().unwrap();
    assert_eq!(audio.fade_in, t(1.0));
    assert_eq!(audio.fade_out, t(1.0));
}

#[test]
fn a_target_that_makes_no_sound_gets_no_audio_props() {
    use crate::command::test_support::image;

    let mut p = crate::command::test_support::empty();
    let source = p.push_clip(MAIN, video(&p, 0.0, 5.0, 0.0));
    let target = p.push_clip(0, image(&p, 0.0, 5.0));

    let attributes = ClipAttributes::of(p.clip(source).unwrap().1);
    let fitted = attributes.fitted_to(p.clip(target).unwrap().1).unwrap();
    assert!(fitted.visual.is_some());
    assert!(fitted.audio.is_none());

    let mut paste = ApplyClipAttributes::new(target, attributes);
    let after = assert_reversible(&mut paste, &p);
    assert!(after.clip(target).unwrap().1.audio.is_none());
}
