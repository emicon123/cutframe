use proptest::prelude::*;

use super::*;
use crate::Document;
use crate::command::test_support::*;
use crate::command::{
    AnimRef, AnimTarget, Batch, ClipboardContent, PasteClips, SplitClips, ToggleKeyframe,
};
use crate::effects::ParamMap;

fn filter(id: &str) -> EffectRef {
    EffectRef {
        id: id.parse().unwrap(),
        version: 1,
    }
}

fn adjust() -> EffectRef {
    filter("adjust")
}

fn filters() -> Vec<EffectId> {
    ["warm-film", "mono-classic", "vivid-pop"]
        .into_iter()
        .map(|id| id.parse().unwrap())
        .collect()
}

fn settings(params: &[(&str, f32)]) -> EffectSettings {
    EffectSettings {
        params: params
            .iter()
            .map(|(k, v)| ((*k).to_owned(), ParamValue::Number(*v)))
            .collect::<ParamMap>(),
        ..EffectSettings::default()
    }
}

/// Main: two colour cards; overlay: a colour card; audio: a song clip.
fn project() -> (Project, [ClipId; 4]) {
    let mut p = empty();
    let a = p.push_clip(MAIN, color(0.0, 5.0));
    let b = p.push_clip(MAIN, color(5.0, 5.0));
    let o = p.push_clip(OVERLAY, color(1.0, 2.0));
    let s = p.push_clip(AUDIO, sound(&p, 0.0, 3.0, 0.0));
    assert_eq!(p.validate(), Ok(()));
    (p, [a, b, o, s])
}

fn with_filter(project: &Project, clip: ClipId, id: &str) -> (Project, EffectInstanceRef) {
    let mut command = AddEffect::new(vec![clip], filter(id), EffectSettings::default());
    let effect = command.instance_id(clip);
    let mut p = project.clone();
    command.apply(&mut p).unwrap();
    (p, EffectInstanceRef { clip, effect })
}

fn mix_target(r: EffectInstanceRef) -> AnimRef {
    AnimRef {
        clip: r.clip,
        target: AnimTarget::Effect {
            effect: r.effect,
            param: MIX_PARAM.into(),
        },
    }
}

#[test]
fn add_effect_appends_and_skips_clips_without_pictures() {
    let (p, [a, _, _, s]) = project();
    let mut command = AddEffect::new(vec![a, s], filter("warm-film"), settings(&[("fade", 0.2)]));
    let id = command.instance_id(a);
    let after = assert_reversible(&mut command, &p);
    let effects = &clip(&after, a).effects;
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0].id, id);
    assert_eq!(effects[0].mix, Animated::constant(1.0));
    assert_eq!(
        effects[0].params["fade"],
        Animated::constant(ParamValue::Number(0.2))
    );
    assert!(
        clip(&after, s).effects.is_empty(),
        "audio clips hold no effects"
    );
    assert_eq!(command.label(), HistoryLabel::AddEffect);

    let only_audio = AddEffect::new(vec![s], filter("warm-film"), EffectSettings::default());
    assert_eq!(
        try_apply(&p, only_audio),
        Err(CommandError::PropertyNotApplicable)
    );
}

#[test]
fn add_effect_replaces_the_instance_of_the_same_kind_in_place() {
    let (p, [a, ..]) = project();
    let (p, _) = with_filter(&p, a, "gaussian-blur");
    let (p, warm) = with_filter(&p, a, "warm-film");
    let (p, _) = with_filter(&p, a, "glitch");
    let mut command = AddEffect::new(vec![a], filter("mono-classic"), EffectSettings::default())
        .replacing(filters());
    let new = command.instance_id(a);
    let after = assert_reversible(&mut command, &p);
    let ids: Vec<_> = clip(&after, a).effects.iter().map(|e| e.id).collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(ids[1], new, "the filter's slot");
    assert!(!ids.contains(&warm.effect));
    // Effects of other kinds are not replaced; `index` places them.
    let mut command =
        AddEffect::new(vec![a], filter("shake"), EffectSettings::default()).at_index(Some(0));
    let after = assert_reversible(&mut command, &after);
    assert_eq!(clip(&after, a).effects[0].effect.id.as_str(), "shake");
}

#[test]
fn add_effect_goes_behind_the_leading_packages_unless_a_place_is_given() {
    let (p, [a, b, ..]) = project();
    let mut p = p;
    for id in ["cutout", "chroma-key", "gaussian-blur", "person-glow"] {
        p = with_filter(&p, a, id).0;
    }
    let leading = || {
        let ids = ["cutout", "chroma-key", "person-glow", "person-outline"];
        Some(ids.map(|id| id.parse().unwrap()).to_vec())
    };
    let add = || {
        AddEffect::new(
            vec![a, b],
            filter("person-outline"),
            EffectSettings::default(),
        )
    };
    let place = |mut command: AddEffect| {
        let after = assert_reversible(&mut command, &p);
        assert_eq!(clip(&after, b).effects.len(), 1, "an empty stack");
        let own = |e: &EffectInstance| e.effect.id.as_str() == "person-outline";
        clip(&after, a).effects.iter().position(own).unwrap()
    };
    // Behind the opening run only: the glow after the blur does not count.
    assert_eq!(place(add().after_leading(leading())), 2);
    assert_eq!(place(add().after_leading(Some(vec![]))), 0);
    assert_eq!(place(add().after_leading(None)), 4);
    assert_eq!(place(add().after_leading(leading()).at_index(Some(3))), 3);
}

#[test]
fn add_effect_checks_settings_and_locks() {
    let (mut p, [a, ..]) = project();
    let lut = EffectSettings {
        lut: Some(LutId::new()),
        ..EffectSettings::default()
    };
    let command = AddEffect::new(vec![a], adjust(), lut);
    assert_eq!(try_apply(&p, command), Err(CommandError::InvalidValue));
    let bad_mix = EffectSettings {
        mix: Some(1.5),
        ..EffectSettings::default()
    };
    let command = AddEffect::new(vec![a], filter("warm-film"), bad_mix);
    assert_eq!(try_apply(&p, command), Err(CommandError::InvalidValue));
    let nan = AddEffect::new(vec![a], adjust(), settings(&[("exposure", f32::NAN)]));
    assert_eq!(try_apply(&p, nan), Err(CommandError::InvalidValue));
    p.tracks[MAIN].locked = true;
    let command = AddEffect::new(vec![a], filter("warm-film"), EffectSettings::default());
    assert_eq!(
        try_apply(&p, command),
        Err(CommandError::TrackLocked(p.tracks[MAIN].id))
    );
}

#[test]
fn remove_enable_and_reset() {
    let (p, [a, b, ..]) = project();
    let (p, warm) = with_filter(&p, a, "warm-film");
    let (p, mono) = with_filter(&p, b, "mono-classic");

    let mut off = SetEffectEnabled::new(vec![warm, mono], false);
    let after = assert_reversible(&mut off, &p);
    assert!(!clip(&after, a).effects[0].enabled && !clip(&after, b).effects[0].enabled);
    assert!(!SetEffectEnabled::new(vec![warm], true).changes(&p).unwrap());

    let mut p2 = p.clone();
    SetEffectParam::new(vec![warm], "fade".into(), ParamValue::Number(0.3), t(1.0))
        .apply(&mut p2)
        .unwrap();
    SetEffectParam::new(
        vec![warm],
        MIX_PARAM.into(),
        ParamValue::Number(0.5),
        t(1.0),
    )
    .apply(&mut p2)
    .unwrap();
    let mut reset = ResetEffect::new(vec![warm]);
    let after = assert_reversible(&mut reset, &p2);
    let instance = &clip(&after, a).effects[0];
    assert!(instance.params.is_empty());
    assert_eq!(instance.mix, Animated::constant(1.0));

    let mut remove = RemoveEffects::new(vec![warm, mono, warm]);
    let after = assert_reversible(&mut remove, &p);
    assert!(clip(&after, a).effects.is_empty() && clip(&after, b).effects.is_empty());

    let missing = EffectInstanceRef {
        clip: a,
        effect: EffectInstanceId::new(),
    };
    assert_eq!(
        try_apply(&p, RemoveEffects::new(vec![missing])),
        Err(CommandError::EffectNotFound(missing.effect))
    );
    assert_eq!(
        try_apply(&p, RemoveEffects::new(vec![])),
        Err(CommandError::NothingToEdit)
    );
}

#[test]
fn set_effect_param_stores_sparse_and_writes_keyframes_at_the_playhead() {
    let (p, [_, b, ..]) = project();
    let (p, adj) = with_filter(&p, b, "adjust");
    let set = |value: f32, at: f64| {
        SetEffectParam::new(
            vec![adj],
            "exposure".into(),
            ParamValue::Number(value),
            t(at),
        )
        .with_default(ParamValue::Number(0.0))
    };
    let mut command = set(0.4, 6.0);
    let after = assert_reversible(&mut command, &p);
    assert_eq!(
        clip(&after, b).effects[0].params["exposure"],
        Animated::constant(ParamValue::Number(0.4))
    );
    // Setting the default removes the entry.
    let mut command = set(0.0, 6.0);
    let back = assert_reversible(&mut command, &after);
    assert!(clip(&back, b).effects[0].params.is_empty());

    // Keyframed: the value lands as a keyframe at the clip-local playhead.
    let mut doc = Document::new(after.clone());
    let target = AnimRef {
        clip: b,
        target: AnimTarget::Effect {
            effect: adj.effect,
            param: "exposure".into(),
        },
    };
    doc.execute(Box::new(ToggleKeyframe::new(vec![target], t(5.0))))
        .unwrap();
    doc.execute(Box::new(set(-0.5, 7.0))).unwrap();
    let animated = &clip(doc.project(), b).effects[0].params["exposure"];
    assert_eq!(animated.keyframes.len(), 2);
    assert_eq!(animated.keyframes[0].value, ParamValue::Number(0.4));
    assert_eq!(animated.keyframes[1].time, t(2.0));
    assert_eq!(animated.keyframes[1].value, ParamValue::Number(-0.5));
    // Outside the clip a keyframed parameter cannot be set.
    assert_eq!(
        doc.execute(Box::new(set(0.1, 12.0))),
        Err(CommandError::KeyframeOutOfRange)
    );
    // The default is not removed while keyframed.
    doc.execute(Box::new(set(0.0, 6.0))).unwrap();
    assert!(
        clip(doc.project(), b).effects[0]
            .params
            .contains_key("exposure")
    );
}

#[test]
fn mix_is_a_number_in_range_and_keyframes_like_a_param() {
    let (p, [a, ..]) = project();
    let (p, warm) = with_filter(&p, a, "warm-film");
    let mix = |value: ParamValue| SetEffectParam::new(vec![warm], MIX_PARAM.into(), value, t(2.0));
    assert_eq!(
        try_apply(&p, mix(ParamValue::Number(1.2))),
        Err(CommandError::InvalidValue)
    );
    assert_eq!(
        try_apply(&p, mix(ParamValue::Bool(true))),
        Err(CommandError::InvalidValue)
    );
    let mut doc = Document::new(p);
    doc.execute(Box::new(ToggleKeyframe::new(
        vec![mix_target(warm)],
        t(0.0),
    )))
    .unwrap();
    doc.execute(Box::new(mix(ParamValue::Number(0.25))))
        .unwrap();
    let instance = &clip(doc.project(), a).effects[0];
    assert_eq!(instance.mix.keyframes.len(), 2);
    assert!((instance.mix_at(t(1.0)) - 0.625).abs() < 1e-6);
    // Toggling again at 2 s removes that keyframe.
    doc.execute(Box::new(ToggleKeyframe::new(
        vec![mix_target(warm)],
        t(2.0),
    )))
    .unwrap();
    assert_eq!(clip(doc.project(), a).effects[0].mix.keyframes.len(), 1);
}

#[test]
fn toggle_keyframe_on_an_unstored_param_starts_from_the_given_default() {
    let (p, [a, ..]) = project();
    let (p, adj) = with_filter(&p, a, "adjust");
    let target = AnimRef {
        clip: a,
        target: AnimTarget::Effect {
            effect: adj.effect,
            param: "contrast".into(),
        },
    };
    let bare = ToggleKeyframe::new(vec![target.clone()], t(1.0));
    assert_eq!(
        try_apply(&p, bare),
        Err(CommandError::PropertyNotApplicable)
    );
    let mut command = ToggleKeyframe::new(vec![target], t(1.0)).with_defaults(vec![(
        adj.effect,
        "contrast".into(),
        ParamValue::Number(0.0),
    )]);
    let after = assert_reversible(&mut command, &p);
    let contrast = &clip(&after, a).effects[0].params["contrast"];
    assert_eq!(contrast.keyframes.len(), 1);
    assert_eq!(contrast.keyframes[0].time, t(1.0));
}

#[test]
fn add_adjustment_clip_on_a_new_top_track_or_a_given_one() {
    let (p, _) = project();
    let mut command = AddAdjustmentClip::new(None, t(1.0), None, adjust(), settings(&[]));
    let id = command.clip_id();
    let after = assert_reversible(&mut command, &p);
    let top = &after.tracks[0];
    assert_eq!(top.kind, TrackKind::Adjustment);
    assert_eq!(top.name, "Adjustment 1");
    let added = &top.clips[0];
    assert_eq!(added.id, id);
    assert_eq!(added.duration, DEFAULT_COLOR_DURATION);
    assert_eq!(added.effects.len(), 1);
    assert_eq!(command.label(), HistoryLabel::AddAdjustmentClip);

    let track = top.id;
    let mut second = AddAdjustmentClip::new(
        Some(track),
        t(6.0),
        Some(t(2.0)),
        filter("mono-classic"),
        settings(&[]),
    );
    let after2 = assert_reversible(&mut second, &after);
    assert_eq!(after2.tracks[0].clips.len(), 2);
    let overlap = AddAdjustmentClip::new(Some(track), t(2.0), None, adjust(), settings(&[]));
    assert_eq!(try_apply(&after, overlap), Err(CommandError::Overlap));
    let wrong = AddAdjustmentClip::new(
        Some(p.tracks[OVERLAY].id),
        t(8.0),
        None,
        adjust(),
        settings(&[]),
    );
    assert_eq!(try_apply(&p, wrong), Err(CommandError::TrackKindMismatch));
}

#[test]
fn adjustment_clips_take_effects_but_not_props_or_other_tracks() {
    let (p, _) = project();
    let mut command = AddAdjustmentClip::new(None, t(0.0), None, adjust(), settings(&[]));
    let id = command.clip_id();
    let p = assert_reversible(&mut command, &p);
    let (p, _) = with_filter(&p, id, "mono-classic");
    assert_eq!(clip(&p, id).effects.len(), 2);
    assert_eq!(p.validate(), Ok(()));
    // A visual on an adjustment clip, or an adjustment clip on a video track, is invalid.
    let mut bad = p.clone();
    bad.tracks[0].clips[0].visual = Some(crate::props::VisualProps::default());
    assert!(bad.validate().is_err());
    let mut moved = p.clone();
    let adjustment = moved.tracks[0].clips.remove(0);
    moved.tracks[1].clips.push(adjustment);
    assert!(moved.validate().is_err());
    // Effects on an audio clip, a duplicate instance id or a missing LUT are invalid too.
    let mut doubled = p.clone();
    let copy = doubled.tracks[0].clips[0].effects[0].clone();
    doubled.tracks[0].clips[0].effects.push(copy);
    assert!(doubled.validate().is_err());
    let mut lut = p.clone();
    lut.tracks[0].clips[0].effects[0].lut = Some(LutId::new());
    assert!(lut.validate().is_err());
}

#[test]
fn apply_to_all_targets_unlocked_video_tracks_only() {
    let (mut p, [a, b, o, s]) = project();
    // A title track, a locked overlay video track with a card, an adjustment clip.
    p.tracks.insert(0, Track::new(TrackKind::Text, "Text 1"));
    let text = p.push_clip(0, Clip::text("t", t(4.0), t(1.0), "hi"));
    let mut locked = Track::new(TrackKind::Video, "Video 3");
    locked.locked = true;
    p.tracks.insert(0, locked);
    let l = p.push_clip(0, color(0.0, 1.0));
    let mut add = AddAdjustmentClip::new(None, t(0.0), None, adjust(), settings(&[]));
    let adjustment = add.clip_id();
    add.apply(&mut p).unwrap();
    assert_eq!(p.validate(), Ok(()));

    let (p, warm) = with_filter(&p, a, "warm-film");
    // The source's value at the playhead is copied, without keyframes.
    let mut doc = Document::new(p.clone());
    doc.execute(Box::new(ToggleKeyframe::new(
        vec![mix_target(warm)],
        t(0.0),
    )))
    .unwrap();
    doc.execute(Box::new(SetEffectParam::new(
        vec![warm],
        MIX_PARAM.into(),
        ParamValue::Number(0.0),
        t(4.0),
    )))
    .unwrap();
    let p = doc.project().clone();

    let mut command = ApplyEffectToAll::new(warm, t(2.0)).replacing(filters());
    let after = assert_reversible(&mut command, &p);
    for id in [b, o] {
        let effects = &clip(&after, id).effects;
        assert_eq!(effects.len(), 1, "{id:?}");
        assert!(effects[0].mix.keyframes.is_empty());
        assert!((effects[0].mix.value - 0.5).abs() < 1e-6);
    }
    for id in [s, text, l] {
        assert!(clip(&after, id).effects.is_empty(), "{id:?} is skipped");
    }
    assert_eq!(
        clip(&after, adjustment).effects.len(),
        1,
        "only its own adjust"
    );
    assert_eq!(
        clip(&after, a).effects,
        clip(&p, a).effects,
        "the source stays"
    );
    assert_eq!(command.label(), HistoryLabel::ApplyEffectToAll);

    let mut doc = Document::new(p.clone());
    doc.execute(Box::new(ApplyEffectToAll::new(warm, t(2.0))))
        .unwrap();
    assert_eq!(doc.undo_label(), Some(HistoryLabel::ApplyEffectToAll));
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
}

#[test]
fn import_lut_batch_is_one_entry_and_undo_removes_the_item() {
    let (p, [a, b, ..]) = project();
    let (p, adj) = with_filter(&p, b, "adjust");
    let path = MediaPath {
        absolute: "C:/Luts/look.cube".into(),
        relative: None,
    };
    let add = AddLut::new("look".into(), path.clone());
    let lut = add.lut_id();
    let set = SetEffectLut::new(vec![a, b], Some(lut), adjust()).labelled(HistoryLabel::ImportLut);
    let mut doc = Document::new(p.clone());
    doc.execute(Box::new(Batch::new(
        HistoryLabel::ImportLut,
        vec![Box::new(add), Box::new(set)],
    )))
    .unwrap();
    let after = doc.project().clone();
    assert_eq!(after.luts.len(), 1);
    assert_eq!(after.luts[0].path, path);
    assert_eq!(
        clip(&after, b).effects[0].id,
        adj.effect,
        "the existing adjust"
    );
    assert_eq!(clip(&after, b).effects[0].lut, Some(lut));
    assert_eq!(clip(&after, a).effects[0].effect.id.as_str(), "adjust");
    assert_eq!(clip(&after, a).effects[0].lut, Some(lut));
    assert_eq!(after.validate(), Ok(()));
    assert_eq!(doc.undo_label(), Some(HistoryLabel::ImportLut));
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
    assert!(doc.redo());
    assert_eq!(doc.project(), &after, "redo recreates the same ids");

    // Clearing keeps the instance; an unknown LUT fails.
    let mut clear = SetEffectLut::new(vec![a], None, adjust());
    let cleared = assert_reversible(&mut clear, &after);
    assert_eq!(clip(&cleared, a).effects[0].lut, None);
    let unknown = SetEffectLut::new(vec![a], Some(LutId::new()), adjust());
    assert_eq!(try_apply(&after, unknown), Err(CommandError::InvalidValue));

    // Relink keeps id and name.
    let other = MediaPath {
        absolute: "D:/look.cube".into(),
        relative: None,
    };
    let mut relink = SetLutPath::new(lut, other.clone());
    let relinked = assert_reversible(&mut relink, &after);
    assert_eq!(relinked.luts[0].path, other);
    assert_eq!(relinked.luts[0].name, "look");
    assert_eq!(relink.label(), HistoryLabel::RelinkLut);
    let nowhere = LutId::new();
    assert_eq!(
        try_apply(&after, SetLutPath::new(nowhere, other)),
        Err(CommandError::LutNotFound(nowhere))
    );
}

/// Every instance id in the project.
fn instance_ids(project: &Project) -> Vec<EffectInstanceId> {
    project
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .flat_map(|c| &c.effects)
        .map(|e| e.id)
        .collect()
}

#[test]
fn split_paste_and_duplicate_give_copies_new_instance_ids() {
    let (p, [a, ..]) = project();
    let (p, warm) = with_filter(&p, a, "warm-film");
    let mut doc = Document::new(p.clone());
    doc.execute(Box::new(SplitClips::new(vec![a], t(2.0))))
        .unwrap();
    let ids = instance_ids(doc.project());
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&warm.effect));
    assert_ne!(ids[0], ids[1], "the right half has a new id");
    let split = doc.project().clone();
    assert!(doc.undo() && doc.redo());
    assert_eq!(doc.project(), &split, "redo recreates the same id");

    let mut doc = Document::new(p.clone());
    doc.execute(Box::new(PasteClips::duplicate(&p, &[a]).unwrap()))
        .unwrap();
    assert_eq!(instance_ids(doc.project()).len(), 2);
    assert_eq!(doc.project().validate(), Ok(()), "unique instance ids");

    let mut doc = Document::new(p.clone());
    let content = ClipboardContent::copy(&p, &[a]).unwrap();
    doc.execute(Box::new(PasteClips::new(content, t(20.0))))
        .unwrap();
    assert_eq!(instance_ids(doc.project()).len(), 2);
    assert_eq!(doc.project().validate(), Ok(()), "unique instance ids");
}

/// Projects for the property test: two clips on main, an instance on each.
fn stacked() -> (Project, Vec<EffectInstanceRef>) {
    let (p, [a, b, ..]) = project();
    let (p, x) = with_filter(&p, a, "adjust");
    let (p, y) = with_filter(&p, b, "warm-film");
    (p, vec![x, y])
}

#[derive(Debug, Clone)]
enum Op {
    Param(usize, f32),
    Mix(usize, f32),
    Enabled(usize, bool),
    Reset(usize),
    Remove(usize),
    Add(usize),
    Key(usize, f64),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0usize..2, -1.0f32..=1.0).prop_map(|(i, v)| Op::Param(i, v)),
        (0usize..2, 0.0f32..=1.0).prop_map(|(i, v)| Op::Mix(i, v)),
        (0usize..2, any::<bool>()).prop_map(|(i, v)| Op::Enabled(i, v)),
        (0usize..2).prop_map(Op::Reset),
        (0usize..2).prop_map(Op::Remove),
        (0usize..2).prop_map(Op::Add),
        (0usize..2, 0.0f64..5.0).prop_map(|(i, v)| Op::Key(i, v)),
    ]
}

proptest! {
    /// Any sequence of effect edits keeps the project valid, and undoing all of them restores
    /// the original exactly.
    #[test]
    fn effect_edits_stay_valid_and_undo_completely(ops in prop::collection::vec(op(), 1..20)) {
        let (p, refs) = stacked();
        let mut doc = Document::new(p.clone());
        let mut done = 0;
        for op in ops {
            let index = match op {
                Op::Param(i, _) | Op::Mix(i, _) | Op::Enabled(i, _) | Op::Reset(i)
                | Op::Remove(i) | Op::Add(i) | Op::Key(i, _) => i,
            };
            let r = refs[index];
            let command: Box<dyn Command> = match op {
                Op::Param(_, v) => Box::new(SetEffectParam::new(
                    vec![r], "exposure".into(), ParamValue::Number(v), t(1.0),
                ).with_default(ParamValue::Number(0.0))),
                Op::Mix(_, v) => Box::new(SetEffectParam::new(
                    vec![r], MIX_PARAM.into(), ParamValue::Number(v), t(1.0),
                )),
                Op::Enabled(_, v) => Box::new(SetEffectEnabled::new(vec![r], v)),
                Op::Reset(_) => Box::new(ResetEffect::new(vec![r])),
                Op::Remove(_) => Box::new(RemoveEffects::new(vec![r])),
                Op::Add(_) => Box::new(AddEffect::new(
                    vec![r.clip], filter("vivid-pop"), EffectSettings::default(),
                ).replacing(filters())),
                Op::Key(_, at) => Box::new(ToggleKeyframe::new(vec![mix_target(r)], t(at))),
            };
            if doc.execute(command).is_ok() {
                done += 1;
                prop_assert_eq!(doc.project().validate(), Ok(()));
            }
        }
        for _ in 0..done {
            prop_assert!(doc.undo());
        }
        prop_assert_eq!(doc.project(), &p);
    }
}

#[test]
fn the_same_effect_stacks_twice_unless_it_replaces_itself() {
    let (p, [a, ..]) = project();
    let (p, first) = with_filter(&p, a, "shake");
    let (p, second) = with_filter(&p, a, "shake");
    assert_ne!(first.effect, second.effect);
    assert_eq!(clip(&p, a).effects.len(), 2, "effects stack (F2.41)");
    let mut single = AddEffect::new(vec![a], filter("shake"), EffectSettings::default())
        .replacing(vec!["shake".parse().unwrap()]);
    let after = assert_reversible(&mut single, &p);
    assert_eq!(
        clip(&after, a).effects.len(),
        2,
        "replaces the first in place"
    );
    assert_eq!(clip(&after, a).effects[1].id, second.effect);
}

#[test]
fn move_effect_reorders_one_stack() {
    let (p, [a, b, ..]) = project();
    let (p, blur) = with_filter(&p, a, "gaussian-blur");
    let (p, shake) = with_filter(&p, a, "shake");
    let (p, vhs) = with_filter(&p, a, "vhs");
    let order = |p: &Project| -> Vec<EffectInstanceId> {
        clip(p, a).effects.iter().map(|e| e.id).collect()
    };

    let mut up = MoveEffect::new(vhs, 0);
    let after = assert_reversible(&mut up, &p);
    assert_eq!(order(&after), [vhs.effect, blur.effect, shake.effect]);
    assert_eq!(up.label(), HistoryLabel::MoveEffect);

    let mut down = MoveEffect::new(blur, 99);
    let after = assert_reversible(&mut down, &p);
    assert_eq!(order(&after), [shake.effect, vhs.effect, blur.effect]);

    assert!(!MoveEffect::new(shake, 1).changes(&p).unwrap());
    let elsewhere = EffectInstanceRef {
        clip: b,
        effect: shake.effect,
    };
    assert_eq!(
        try_apply(&p, MoveEffect::new(elsewhere, 0)),
        Err(CommandError::EffectNotFound(shake.effect))
    );
    let mut locked = p.clone();
    locked.tracks[MAIN].locked = true;
    assert_eq!(
        try_apply(&locked, MoveEffect::new(vhs, 0)),
        Err(CommandError::TrackLocked(locked.tracks[MAIN].id))
    );
}
