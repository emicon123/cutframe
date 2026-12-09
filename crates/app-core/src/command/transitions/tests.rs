use std::collections::BTreeMap;

use super::*;
use crate::command::test_support::*;
use crate::command::{
    DeleteClips, Edge, MoveClips, PasteClips, SetClipSpeed, SplitClips, TrackTarget, TrimClip,
};
use crate::document::Document;
use crate::time::FrameRate;

const RATE: FrameRate = FrameRate::FPS_30;

fn frames(n: i64) -> Time {
    Time::from_frames(n, RATE)
}

fn effect(id: &str) -> EffectRef {
    EffectRef {
        id: id.parse().unwrap(),
        version: 1,
    }
}

fn dissolve() -> Option<TransitionChoice> {
    Some(TransitionChoice {
        effect: effect("cross-dissolve"),
        default_duration: t(0.5),
        params: None,
    })
}

fn wipe() -> Option<TransitionChoice> {
    Some(TransitionChoice {
        effect: effect("wipe"),
        default_duration: t(1.0),
        params: None,
    })
}

fn transition_of(project: &Project, id: ClipId) -> Option<&Transition> {
    clip(project, id).transition.as_ref()
}

fn duration_of(project: &Project, id: ClipId) -> Option<Time> {
    transition_of(project, id).map(|t| t.duration)
}

/// Main track A, B, C (5 s cards) with a 0.5 s dissolve on A → B.
fn with_dissolve() -> (Project, [ClipId; 3]) {
    let (mut p, [a, b, c]) = three_on_main();
    let mut set = SetTransition::new(vec![a], dissolve(), None);
    set.apply(&mut p).unwrap();
    (p, [a, b, c])
}

#[test]
fn set_transition_uses_the_default_duration_and_is_reversible() {
    let (p, [a, b, c]) = three_on_main();
    let mut doc = Document::new(p.clone());
    doc.execute(Box::new(SetTransition::new(vec![a], dissolve(), None)))
        .unwrap();
    assert_eq!(doc.undo_label(), Some(HistoryLabel::SetTransition));
    let edited = doc.project().clone();
    assert_eq!(duration_of(&edited, a), Some(frames(15)));
    assert_eq!(
        transition_of(&edited, a).unwrap().effect,
        effect("cross-dissolve")
    );
    assert_eq!(duration_of(&edited, b), None);
    assert_eq!(duration_of(&edited, c), None);
    assert_eq!(edited.validate(), Ok(()));
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);

    let mut set = SetTransition::new(vec![a], dissolve(), Some(t(0.3)));
    let after = assert_reversible(&mut set, &p);
    assert_eq!(duration_of(&after, a), Some(frames(9)));
}

#[test]
fn apply_to_all_cuts_skips_the_last_clip_and_is_one_entry() {
    let (p, [a, b, c]) = three_on_main();
    let mut doc = Document::new(p);
    doc.execute(Box::new(SetTransition::new(
        vec![a, b, c],
        dissolve(),
        None,
    )))
    .unwrap();
    let edited = doc.project();
    assert_eq!(duration_of(edited, a), Some(frames(15)));
    assert_eq!(duration_of(edited, b), Some(frames(15)));
    assert_eq!(duration_of(edited, c), None, "no next clip");
    assert!(doc.undo());
    assert!(doc.project().clips().all(|c| c.transition.is_none()));
    assert!(!doc.can_undo(), "one history entry");
}

#[test]
fn set_transition_fails_when_no_listed_clip_has_a_cut() {
    let (mut p, [_, _, c]) = three_on_main();
    let gap = p.push_clip(OVERLAY, color(0.0, 1.0));
    p.push_clip(OVERLAY, color(2.0, 1.0));
    for clips in [vec![c], vec![gap]] {
        assert_eq!(
            try_apply(&p, SetTransition::new(clips, dissolve(), None)),
            Err(CommandError::PropertyNotApplicable)
        );
    }
    assert_eq!(
        try_apply(&p, SetTransition::new(vec![], dissolve(), None)),
        Err(CommandError::NothingToEdit)
    );
    assert_eq!(
        try_apply(&p, SetTransition::new(vec![c], None, None)),
        Err(CommandError::PropertyNotApplicable),
        "nothing to remove"
    );
}

#[test]
fn set_transition_on_audio_tracks_does_not_apply() {
    let mut p = empty();
    let x = p.push_clip(AUDIO, sound(&p, 0.0, 1.0, 0.0));
    p.push_clip(AUDIO, sound(&p, 1.0, 1.0, 1.0));
    assert_eq!(
        try_apply(&p, SetTransition::new(vec![x], dissolve(), None)),
        Err(CommandError::PropertyNotApplicable)
    );
}

#[test]
fn replacing_keeps_the_duration_and_same_package_params() {
    let (mut p, [a, ..]) = with_dissolve();
    let mut params = BTreeMap::new();
    params.insert("softness".to_owned(), ParamValue::Number(0.3));
    p.tracks[MAIN].clips[0].transition.as_mut().unwrap().params = params.clone();
    p.tracks[MAIN].clips[0]
        .transition
        .as_mut()
        .unwrap()
        .duration = frames(20);

    let mut same = SetTransition::new(vec![a], dissolve(), None);
    assert!(!same.changes(&p).unwrap(), "same package, same duration");
    let mut other = SetTransition::new(vec![a], wipe(), None);
    let after = assert_reversible(&mut other, &p);
    let replaced = transition_of(&after, a).unwrap();
    assert_eq!(replaced.effect, effect("wipe"));
    assert_eq!(replaced.duration, frames(20), "duration kept");
    assert!(
        replaced.params.is_empty(),
        "another package starts from defaults"
    );
    let mut longer = SetTransition::new(vec![a], dissolve(), Some(t(1.0)));
    let after = assert_reversible(&mut longer, &p);
    assert_eq!(transition_of(&after, a).unwrap().params, params);
    assert_eq!(duration_of(&after, a), Some(frames(30)));
    assert!(same.apply(&mut p.clone()).is_ok());
}

#[test]
fn given_params_replace_the_stored_ones_on_every_cut_in_one_entry() {
    // "Apply to all cuts": A → B has a softened wipe, B → C a dissolve with its own params.
    let (mut p, [a, b, c]) = three_on_main();
    let mut source = BTreeMap::new();
    source.insert("softness".to_owned(), ParamValue::Number(0.4));
    p.tracks[MAIN].clips[0].transition = Some(Transition {
        effect: effect("wipe"),
        duration: frames(12),
        params: source.clone(),
    });
    let mut stale = BTreeMap::new();
    stale.insert("direction".to_owned(), ParamValue::Choice("up".to_owned()));
    p.tracks[MAIN].clips[1].transition = Some(Transition {
        effect: effect("wipe"),
        duration: frames(6),
        params: stale,
    });

    let mut doc = Document::new(p.clone());
    let choice = TransitionChoice {
        params: Some(source.clone()),
        ..wipe().unwrap()
    };
    doc.execute(Box::new(SetTransition::new(
        vec![a, b, c],
        Some(choice.clone()),
        Some(frames(12)),
    )))
    .unwrap();
    for id in [a, b] {
        let transition = transition_of(doc.project(), id).unwrap();
        assert_eq!(transition.params, source, "params replaced, not kept");
        assert_eq!(transition.duration, frames(12));
    }
    assert_eq!(transition_of(doc.project(), c), None, "no cut after C");
    assert!(doc.undo());
    assert_eq!(doc.project(), &p, "one history entry restores both cuts");

    // An empty map clears same-package params; a non-finite value is rejected.
    let clear = TransitionChoice {
        params: Some(BTreeMap::new()),
        ..wipe().unwrap()
    };
    let after = assert_reversible(&mut SetTransition::new(vec![a], Some(clear), None), &p);
    assert!(transition_of(&after, a).unwrap().params.is_empty());
    let mut nan = BTreeMap::new();
    nan.insert("softness".to_owned(), ParamValue::Number(f32::NAN));
    let bad = TransitionChoice {
        params: Some(nan),
        ..wipe().unwrap()
    };
    assert!(matches!(
        SetTransition::new(vec![a], Some(bad), None).apply(&mut p.clone()),
        Err(CommandError::InvalidValue)
    ));
}

#[test]
fn removing_a_transition_is_reversible() {
    let (p, [a, b, _]) = with_dissolve();
    let mut remove = SetTransition::new(vec![a, b], None, None);
    let after = assert_reversible(&mut remove, &p);
    assert!(after.clips().all(|c| c.transition.is_none()));
}

#[test]
fn durations_clamp_to_the_clips_and_the_neighbours() {
    let mut p = empty();
    let a = p.push_clip(MAIN, color(0.0, 1.0));
    let b = p.push_clip(MAIN, color(1.0, 0.5));
    let c = p.push_clip(MAIN, color(1.5, 1.0));
    // Too long for B (b <= 0.5 s): 1 s at most.
    let mut set = SetTransition::new(vec![a], dissolve(), Some(t(3.0)));
    let after = assert_reversible(&mut set, &p);
    assert_eq!(duration_of(&after, a), Some(t(1.0)));
    // Apply to all: A → B takes the whole of B, B → C gets nothing and is skipped.
    let mut all = SetTransition::new(vec![b, a], dissolve(), Some(t(3.0)));
    let after = assert_reversible(&mut all, &p);
    assert_eq!(duration_of(&after, a), Some(t(1.0)));
    assert_eq!(duration_of(&after, b), None);
    // With default durations both fit: 0.25 s + 0.25 s of B.
    let mut all = SetTransition::new(vec![a, b, c], dissolve(), None);
    let after = assert_reversible(&mut all, &p);
    assert_eq!(duration_of(&after, a), Some(frames(15)));
    assert_eq!(duration_of(&after, b), Some(frames(15)));
}

#[test]
fn transition_commands_respect_locked_tracks() {
    let (mut p, [a, ..]) = with_dissolve();
    p.tracks[MAIN].locked = true;
    let locked = Err(CommandError::TrackLocked(p.tracks[MAIN].id));
    assert_eq!(
        try_apply(&p, SetTransition::new(vec![a], wipe(), None)).map(|_| ()),
        locked
    );
    assert_eq!(
        try_apply(&p, SetTransitionDuration::new(a, t(1.0))).map(|_| ()),
        locked
    );
    assert_eq!(
        try_apply(
            &p,
            SetTransitionParam::new(vec![a], "softness".into(), ParamValue::Number(0.5))
        )
        .map(|_| ()),
        locked
    );
}

#[test]
fn set_transition_duration_snaps_clamps_and_is_one_gesture_entry() {
    let (p, [a, b, _]) = with_dissolve();
    let mut longer = SetTransitionDuration::new(a, t(1.01));
    let after = assert_reversible(&mut longer, &p);
    assert_eq!(duration_of(&after, a), Some(frames(30)));
    let mut huge = SetTransitionDuration::new(a, t(60.0));
    let after = assert_reversible(&mut huge, &p);
    assert_eq!(
        duration_of(&after, a),
        Some(t(10.0)),
        "a <= 5 s and b <= 5 s"
    );
    let mut tiny = SetTransitionDuration::new(a, Time(1));
    let after = assert_reversible(&mut tiny, &p);
    assert_eq!(duration_of(&after, a), Some(frames(2)));
    assert_eq!(
        try_apply(&p, SetTransitionDuration::new(b, t(1.0))).map(|_| ()),
        Err(CommandError::PropertyNotApplicable)
    );
    assert_eq!(
        try_apply(&p, SetTransitionDuration::new(a, Time::ZERO)).map(|_| ()),
        Err(CommandError::InvalidValue)
    );

    // A drag is one history entry.
    let mut doc = Document::new(p.clone());
    for seconds in [0.6, 0.8, 1.0] {
        doc.edit(
            crate::EditPhase::Update,
            Box::new(SetTransitionDuration::new(a, t(seconds))),
        )
        .unwrap();
    }
    doc.edit(
        crate::EditPhase::Commit,
        Box::new(SetTransitionDuration::new(a, t(1.2))),
    )
    .unwrap();
    assert_eq!(duration_of(doc.project(), a), Some(frames(36)));
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
}

#[test]
fn set_transition_duration_leaves_room_for_the_other_transition_of_a_clip() {
    let mut p = empty();
    let a = p.push_clip(MAIN, color(0.0, 1.0));
    let b = p.push_clip(MAIN, color(1.0, 1.0));
    p.push_clip(MAIN, color(2.0, 1.0));
    SetTransition::new(vec![a, b], dissolve(), Some(t(1.0)))
        .apply(&mut p)
        .unwrap();
    // B spends 0.5 s on each transition, so A → B cannot grow.
    let mut grow = SetTransitionDuration::new(a, t(1.5));
    assert!(!grow.changes(&p).unwrap());
    assert!(grow.apply(&mut p.clone()).is_ok());
    // Shrinking B → C makes room.
    SetTransitionDuration::new(b, t(0.2)).apply(&mut p).unwrap();
    let after = assert_reversible(&mut SetTransitionDuration::new(a, t(1.5)), &p);
    // B → C is 6 frames (3 before its cut), so A → B may take up to 2 x 27 frames.
    assert_eq!(duration_of(&after, a), Some(t(1.5)));
    let after = assert_reversible(&mut SetTransitionDuration::new(a, t(5.0)), &p);
    assert_eq!(duration_of(&after, a), Some(frames(54)));
    assert_eq!(after.validate(), Ok(()));
}

#[test]
fn set_transition_param_is_sparse_and_skips_clips_without_one() {
    let (p, [a, b, _]) = with_dissolve();
    let mut defaults = BTreeMap::new();
    defaults.insert(effect("cross-dissolve").id, ParamValue::Number(0.0));
    let mut set = SetTransitionParam::new(vec![a, b], "softness".into(), ParamValue::Number(0.4))
        .with_defaults(defaults.clone());
    let after = assert_reversible(&mut set, &p);
    assert_eq!(
        transition_of(&after, a).unwrap().params["softness"],
        ParamValue::Number(0.4)
    );
    let mut reset = SetTransitionParam::new(vec![a], "softness".into(), ParamValue::Number(0.0))
        .with_defaults(defaults);
    let back = assert_reversible(&mut reset, &after);
    assert!(transition_of(&back, a).unwrap().params.is_empty());
    assert_eq!(
        try_apply(
            &p,
            SetTransitionParam::new(vec![b], "softness".into(), ParamValue::Number(0.4))
        )
        .map(|_| ()),
        Err(CommandError::PropertyNotApplicable)
    );
    assert_eq!(
        try_apply(
            &p,
            SetTransitionParam::new(vec![a], "softness".into(), ParamValue::Number(f32::NAN))
        )
        .map(|_| ()),
        Err(CommandError::InvalidValue)
    );
}

// ---- Other commands keep transitions consistent (design §4.4) ----

#[test]
fn split_gives_the_transition_to_the_right_half() {
    let (p, [a, b, _]) = with_dissolve();
    let mut split = SplitClips::new(vec![a], t(2.0));
    let after = assert_reversible(&mut split, &p);
    let main = &after.tracks[MAIN];
    assert_eq!(main.clips.len(), 4);
    assert!(main.clips[0].transition.is_none(), "the left half has none");
    assert_eq!(
        main.clips[1].transition.as_ref().map(|t| t.duration),
        Some(frames(15))
    );
    assert_eq!(main.clips[2].id, b);
}

#[test]
fn split_shortens_the_transition_when_the_right_half_is_short() {
    let (mut p, [a, ..]) = three_on_main();
    SetTransition::new(vec![a], dissolve(), Some(t(4.0)))
        .apply(&mut p)
        .unwrap();
    let after = assert_reversible(&mut SplitClips::new(vec![a], t(4.5)), &p);
    // The right half is 0.5 s long: a <= 0.5 s, so at most 1 s (+1 flick, whole frames).
    assert_eq!(
        after.tracks[MAIN].clips[1]
            .transition
            .as_ref()
            .map(|t| t.duration),
        Some(t(1.0))
    );
}

#[test]
fn deleting_the_next_clip_drops_or_keeps_the_transition() {
    let (mut p, [a, b, c]) = with_dissolve();
    // Magnetic: C closes up to A, so A keeps a transition into C.
    let after = assert_reversible(&mut DeleteClips::new(vec![b], false), &p);
    assert_eq!(duration_of(&after, a), Some(frames(15)));
    assert_eq!(clip(&after, c).start, t(5.0));
    // Not magnetic, no ripple: a gap, the transition goes.
    p.magnetic = false;
    let after = assert_reversible(&mut DeleteClips::new(vec![b], false), &p);
    assert_eq!(duration_of(&after, a), None);
    // Deleting the left clip takes its transition with it.
    let after = assert_reversible(&mut DeleteClips::new(vec![a], false), &p);
    assert!(after.clips().all(|c| c.transition.is_none()));
}

#[test]
fn moving_or_trimming_away_from_the_cut_drops_the_transition() {
    let (mut p, [a, b, _]) = with_dissolve();
    p.magnetic = false;
    let main = p.tracks[MAIN].id;
    let mut move_b = MoveClips::new(
        vec![b],
        b,
        t(20.0),
        TrackTarget::Existing { track: main },
        false,
    );
    let after = assert_reversible(&mut move_b, &p);
    assert_eq!(duration_of(&after, a), None);
    let mut trim = TrimClip::new(a, Edge::End, t(4.0), false);
    let after = assert_reversible(&mut trim, &p);
    assert_eq!(duration_of(&after, a), None);
}

#[test]
fn trimming_on_the_magnetic_track_shortens_the_transition() {
    let (mut p, [a, b, _]) = three_on_main();
    SetTransition::new(vec![a], dissolve(), Some(t(4.0)))
        .apply(&mut p)
        .unwrap();
    // B's start trims to 4.5 s in: B is 0.5 s long, so b <= 0.5 s and d <= 1 s.
    let after = assert_reversible(&mut TrimClip::new(b, Edge::Start, t(9.5), false), &p);
    assert_eq!(clip(&after, b).duration, t(0.5));
    assert_eq!(duration_of(&after, a), Some(t(1.0)));
    assert_eq!(after.validate(), Ok(()));
}

#[test]
fn a_speed_change_shortens_the_transition() {
    let mut p = empty();
    let x = p.push_clip(MAIN, video(&p, 0.0, 2.0, 0.0));
    let y = p.push_clip(MAIN, video(&p, 2.0, 1.0, 2.0));
    SetTransition::new(vec![x], dissolve(), Some(t(2.0)))
        .apply(&mut p)
        .unwrap();
    assert_eq!(duration_of(&p, x), Some(t(2.0)));
    // Y at 4x lasts 0.25 s: b <= 0.25 s.
    let after = assert_reversible(&mut SetClipSpeed::new(vec![y], speed(400)), &p);
    assert_eq!(clip(&after, y).duration, t(0.25));
    assert_eq!(duration_of(&after, x), Some(t(0.5)));
}

#[test]
fn duplicates_keep_a_transition_only_where_a_cut_follows() {
    let (mut p, [a, b, _]) = with_dissolve();
    // Magnetic: the copy of A goes right after A, before B; A now dissolves into the copy and
    // the copy into B.
    let mut dup = PasteClips::duplicate(&p, &[a]).unwrap();
    let copy = dup.clip_ids()[0];
    let after = assert_reversible(&mut dup, &p);
    assert_eq!(ids(&after.tracks[MAIN])[..3], [a, copy, b]);
    assert_eq!(duration_of(&after, a), Some(frames(15)));
    assert_eq!(duration_of(&after, copy), Some(frames(15)));
    // Not magnetic: B occupies the paste point, so the copy lands elsewhere with no cut after it.
    p.magnetic = false;
    let mut dup = PasteClips::duplicate(&p, &[a]).unwrap();
    let copy = dup.clip_ids()[0];
    let after = assert_reversible(&mut dup, &p);
    assert_eq!(duration_of(&after, a), Some(frames(15)));
    assert_eq!(duration_of(&after, copy), None);
}
