use super::*;
use crate::command::test_support::*;
use crate::command::{AddTrackedRegion, CommandError};
use crate::effects::{EffectInstance, EffectInstanceId, EffectRef, EffectSettings};
use crate::model::ClipId;
use crate::props::Vec2;
use crate::time::Time;
use crate::tracking::TrackedRegionKind;
use crate::tracking::{RegionSample, RegionTrack, TrackedRegion};

fn instance(effect: &str) -> EffectInstance {
    EffectInstance::new(
        EffectInstanceId::new(),
        EffectRef {
            id: effect.parse().unwrap(),
            version: 1,
        },
        &EffectSettings::default(),
    )
}

/// Main: the 5 s video at 0..4 s with a privacy-blur, a mask and a fisheye; a region moving
/// right over media 1..3 s.
fn project() -> (Project, ClipId, [EffectInstanceId; 3], TrackedRegionId) {
    let mut p = empty();
    let mut v = video(&p, 0.0, 4.0, 0.0);
    let effects = [instance(PRIVACY_BLUR), instance(MASK), instance("fisheye")];
    let ids = effects.clone().map(|e| e.id);
    v.effects.extend(effects);
    let v = p.push_clip(MAIN, v);
    let step = S / 30;
    let samples = (0..=60)
        .map(|k| RegionSample {
            time: Time(t(1.0).flicks() + k * step),
            center: Vec2 {
                x: 0.2 + 0.01 * k as f32,
                y: 0.5,
            },
            size: Vec2 { x: 0.1, y: 0.2 },
        })
        .collect();
    let region = TrackedRegion {
        id: TrackedRegionId::new(),
        media: p.media[0].id,
        kind: TrackedRegionKind::Object,
        number: 0,
        name: None,
        track: RegionTrack { samples },
    };
    let id = region.id;
    AddTrackedRegion::new(region).apply(&mut p).unwrap();
    assert_eq!(p.validate(), Ok(()));
    (p, v, ids, id)
}

fn target(clip: ClipId, effect: EffectInstanceId) -> EffectInstanceRef {
    EffectInstanceRef { clip, effect }
}

fn params(p: &Project, clip_id: ClipId, effect: EffectInstanceId) -> &EffectInstance {
    clip(p, clip_id)
        .effects
        .iter()
        .find(|e| e.id == effect)
        .unwrap()
}

#[test]
fn a_privacy_blur_follows_centre_and_size_and_stays_visible() {
    let (p, v, [blur, _, _], region) = project();
    let mut command = AttachTrackedRegion::new(target(v, blur), region, AttachParams::PrivacyBlur);
    assert_eq!(command.label(), HistoryLabel::FollowObject);
    let after = assert_reversible(&mut command, &p);
    let instance = params(&after, v, blur);
    let center = &instance.params["center"];
    assert!(center.keyframes.len() >= 2);
    // Outside the tracked span the value holds; the blur never switches off.
    assert_eq!(instance.mix, crate::props::Animated::constant(1.0));
    let ParamValue::Number(w) = instance.params["width"].at(t(2.0)) else {
        panic!("a number");
    };
    assert!((w - 0.11).abs() < 0.002, "{w}");
}

#[test]
fn a_mask_and_a_body_box_measure_their_width_in_input_heights() {
    for effect in [MASK, BODY_RESHAPE] {
        follows_in_input_heights(effect);
    }
}

fn follows_in_input_heights(effect: &str) {
    let (mut p, v, [_, mask, _], region) = project();
    let clips = p.tracks[MAIN].clips.iter_mut();
    let mut stack = clips.flat_map(|clip| &mut clip.effects);
    stack.find(|e| e.id == mask).unwrap().effect = instance(effect).effect;
    let after = assert_reversible(
        &mut AttachTrackedRegion::new(target(v, mask), region, AttachParams::Mask),
        &p,
    );
    let instance = params(&after, v, mask);
    let number = |key: &str| match instance.params[key].at(t(2.0)) {
        ParamValue::Number(n) => n,
        _ => panic!("a number"),
    };
    // 0.1 x 1.1 of the width, times 16:9.
    assert!((number("width") - 0.11 * 16.0 / 9.0).abs() < 0.003);
    assert!((number("height") - 0.22).abs() < 0.003);
}

#[test]
fn other_effects_get_their_point_only() {
    let (p, v, [_, _, fisheye], region) = project();
    let after = assert_reversible(
        &mut AttachTrackedRegion::new(
            target(v, fisheye),
            region,
            AttachParams::Point("center".into()),
        ),
        &p,
    );
    let instance = params(&after, v, fisheye);
    assert_eq!(instance.params.len(), 1);
    assert!(instance.params["center"].keyframes.len() >= 2);
}

#[test]
fn mismatches_unknown_ids_and_locks_are_errors() {
    let (mut p, v, [blur, mask, _], region) = project();
    let attach =
        |instance, region, params| AttachTrackedRegion::new(target(v, instance), region, params);
    assert_eq!(
        try_apply(&p, attach(blur, region, AttachParams::Mask)).unwrap_err(),
        CommandError::InvalidValue
    );
    assert_eq!(
        try_apply(
            &p,
            attach(mask, region, AttachParams::Point("center".into()))
        )
        .unwrap_err(),
        CommandError::InvalidValue
    );
    assert_eq!(
        try_apply(
            &p,
            attach(blur, TrackedRegionId::new(), AttachParams::PrivacyBlur)
        )
        .unwrap_err(),
        CommandError::InvalidValue
    );
    assert!(matches!(
        try_apply(
            &p,
            attach(EffectInstanceId::new(), region, AttachParams::PrivacyBlur)
        )
        .unwrap_err(),
        CommandError::EffectNotFound(_)
    ));
    p.tracks[MAIN].locked = true;
    assert!(matches!(
        try_apply(&p, attach(blur, region, AttachParams::PrivacyBlur)).unwrap_err(),
        CommandError::TrackLocked(_)
    ));
}
