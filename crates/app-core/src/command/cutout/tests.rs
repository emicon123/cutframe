use proptest::prelude::*;

use super::*;
use crate::Document;
use crate::command::test_support::*;
use crate::command::{
    AddEffect, AddTrackedRegion, ApplyClipAttributes, ClipAttributes, ClipboardContent,
    CombineClips, DeleteClips, InsertFreezeFrame, PasteClips, RemoveTrackedRegion,
    ReplaceClipMedia, SplitClips,
};
use crate::effects::CUTOUT;
use crate::tracking::{
    RegionSample, RegionTrack, TrackedRegion, TrackedRegionId, TrackedRegionKind,
};

fn cutout_effect() -> EffectRef {
    EffectRef {
        id: CUTOUT.parse().unwrap(),
        version: 1,
    }
}

/// An object of the 5 s video that moves right from x 0.2 to 0.6 over media 0..4 s; its box is
/// 0.2 x 0.4.
fn region(project: &Project) -> TrackedRegion {
    let sample = |k: i64| RegionSample {
        time: Time(k * S),
        center: Vec2 {
            x: 0.2 + 0.1 * k as f32,
            y: 0.5,
        },
        size: Vec2 { x: 0.2, y: 0.4 },
    };
    TrackedRegion {
        id: TrackedRegionId::new(),
        media: project.media[0].id,
        kind: TrackedRegionKind::Object,
        number: 0,
        name: None,
        track: RegionTrack {
            samples: (0..5).map(sample).collect(),
        },
    }
}

/// Main: the 5 s video at 0..5 s; overlay: a colour card at 1..3 s. One tracked region.
fn project() -> (Project, ClipId, ClipId, TrackedRegionId) {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 5.0, 0.0));
    let card = p.push_clip(OVERLAY, color(1.0, 2.0));
    let region = region(&p);
    let id = region.id;
    AddTrackedRegion::new(region).apply(&mut p).unwrap();
    assert_eq!(p.validate(), Ok(()));
    (p, v, card, id)
}

fn object(region: TrackedRegionId) -> CutoutSubject {
    CutoutSubject::Object {
        region,
        marks: Vec::new(),
    }
}

/// [`project`] with the video cutting out the object.
fn with_object() -> (Project, ClipId, ClipId, TrackedRegionId) {
    let (p, v, card, id) = project();
    let p = try_apply(&p, SetCutoutSubject::new(v, object(id), None)).unwrap();
    (p, v, card, id)
}

fn subject(project: &Project, id: ClipId) -> &CutoutSubject {
    clip(project, id).cutout().unwrap()
}

const POINT: Vec2 = Vec2 { x: 0.3, y: 0.5 };

fn stroke(clip: ClipId, seconds: f64) -> AddCutoutMarks {
    AddCutoutMarks::new(clip, t(seconds), vec![POINT], true)
}

#[test]
fn the_subject_and_background_removal_are_one_step() {
    let (p, v, _, id) = project();
    let blur = EffectRef {
        id: "gaussian-blur".parse().unwrap(),
        version: 1,
    };
    let add = AddEffect::new(vec![v], blur, EffectSettings::default());
    let p = try_apply(&p, add).unwrap();

    let mut command = SetCutoutSubject::new(v, object(id), Some(cutout_effect()));
    assert_eq!(command.label(), HistoryLabel::SetCutout);
    let after = assert_reversible(&mut command, &p);
    assert_eq!(subject(&after, v), &object(id));
    let effects = &clip(&after, v).effects;
    let ids: Vec<&str> = effects.iter().map(|e| e.effect.id.as_str()).collect();
    assert_eq!(ids, [CUTOUT, "gaussian-blur"], "first in the stack");
    assert_eq!(effects[0].id, command.instance_id());

    // Again: the instance is there, so only the subject can change.
    let again = SetCutoutSubject::new(v, object(id), Some(cutout_effect()));
    assert_eq!(try_apply(&after, again), Err(CommandError::NothingToEdit));
    let mut people = SetCutoutSubject::new(v, CutoutSubject::People, Some(cutout_effect()));
    let people = assert_reversible(&mut people, &after);
    assert!(subject(&people, v).is_people());
    assert_eq!(&clip(&people, v).effects, effects);
    // One that is switched off goes on again in the same step, also when the subject stays.
    let mut off = after.clone();
    clip_mut(&mut off, v).unwrap().effects[0].enabled = false;
    for subject in [CutoutSubject::People, object(id)] {
        let mut on = SetCutoutSubject::new(v, subject, Some(cutout_effect()));
        let on = assert_reversible(&mut on, &off);
        assert_eq!(&clip(&on, v).effects, effects);
    }
    let subject_only = SetCutoutSubject::new(v, CutoutSubject::People, None);
    let subject_only = try_apply(&off, subject_only).unwrap();
    assert!(!clip(&subject_only, v).effects[0].enabled);
    // Without the effect, the stack is left alone.
    let mut plain = SetCutoutSubject::new(v, object(id), None);
    let plain = assert_reversible(&mut plain, &p);
    assert_eq!(clip(&plain, v).effects, clip(&p, v).effects);
}

#[test]
fn a_subject_the_clip_cannot_have_is_refused() {
    let (p, v, card, id) = project();
    let set = |clip, subject| SetCutoutSubject::new(clip, subject, None);
    let unknown = object(TrackedRegionId::new());
    for (clip, subject, error) in [
        (v, unknown, CommandError::InvalidValue),
        (card, object(id), CommandError::InvalidValue),
        (v, CutoutSubject::People, CommandError::NothingToEdit),
    ] {
        assert_eq!(try_apply(&p, set(clip, subject)), Err(error));
    }
    let bad = EffectRef {
        version: 0,
        ..cutout_effect()
    };
    assert_eq!(
        try_apply(&p, SetCutoutSubject::new(v, object(id), Some(bad))),
        Err(CommandError::InvalidValue)
    );
    let mut q = p.clone();
    let song = q.push_clip(AUDIO, sound(&p, 0.0, 1.0, 0.0));
    assert_eq!(
        try_apply(&q, set(song, CutoutSubject::People)),
        Err(CommandError::PropertyNotApplicable)
    );
}

#[test]
fn every_command_checks_the_clip_and_the_lock() {
    let (mut p, v, _, _) = with_object();
    p = try_apply(&p, stroke(v, 1.0)).unwrap();
    let commands = |clip| -> [Box<dyn Command>; 3] {
        [
            Box::new(SetCutoutSubject::new(clip, CutoutSubject::People, None)),
            Box::new(stroke(clip, 1.0)),
            Box::new(ClearCutoutMarks::new(clip)),
        ]
    };
    let missing = ClipId::new();
    for command in commands(missing) {
        let result = Document::new(p.clone()).execute(command);
        assert_eq!(result, Err(CommandError::ClipNotFound(missing)));
    }
    p.tracks[MAIN].locked = true;
    for command in commands(v) {
        let result = Document::new(p.clone()).execute(command);
        assert_eq!(result, Err(CommandError::TrackLocked(p.tracks[MAIN].id)));
    }
}

#[test]
fn marks_are_stored_in_the_box_of_the_frame_on_screen() {
    let (p, v, _, _) = with_object();
    // The frame at 2 s is sampled at its centre: the box is a little right of x 0.4.
    let half_frame = p.settings.frame_rate.frame_duration().flicks() as f32 / 2.0 / S as f32;
    let left = 0.4 + 0.1 * half_frame - 0.1;
    let points = vec![Vec2 { x: left, y: 0.3 }, Vec2 { x: 0.5, y: 0.7 }];
    let mut command = AddCutoutMarks::new(v, t(2.0), points, false);
    assert_eq!(command.label(), HistoryLabel::CutoutMarks);
    let after = assert_reversible(&mut command, &p);
    let marks = subject(&after, v).marks();
    assert_eq!(marks.len(), 2);
    let near = |a: Vec2, x: f32, y: f32| (a.x - x).abs() < 1e-4 && (a.y - y).abs() < 1e-4;
    assert!(near(marks[0].at, 0.0, 0.0), "the top left: {marks:?}");
    let x = (0.5 - left) / 0.2;
    assert!(near(marks[1].at, x, 1.0), "{marks:?}");
    assert!(marks.iter().all(|m| !m.keep));

    // The next stroke goes behind them, and clearing removes all in one step.
    let more = assert_reversible(&mut stroke(v, 1.0), &after);
    assert_eq!(subject(&more, v).marks()[..2], marks[..]);
    assert!(subject(&more, v).marks()[2].keep);
    let mut clear = ClearCutoutMarks::new(v);
    assert_eq!(clear.label(), HistoryLabel::CutoutMarks);
    let cleared = assert_reversible(&mut clear, &more);
    assert_eq!(cleared, p);
    assert_eq!(
        try_apply(&p, ClearCutoutMarks::new(v)),
        Err(CommandError::NothingToEdit)
    );
}

#[test]
fn marks_follow_reverse_playback() {
    let (mut p, v, ..) = with_object();
    let main = &mut p.tracks[MAIN].clips[0];
    *main = with_speed(main.clone(), 100, true);
    // Backwards, 4 s on the timeline shows about 1 s of the media, where the box is at x 0.3.
    let after = try_apply(&p, stroke(v, 4.0)).unwrap();
    let mark = subject(&after, v).marks()[0].at;
    assert!((mark.x - 0.5).abs() < 0.02, "{mark:?}");
}

#[test]
fn strokes_that_cannot_be_stored_are_refused() {
    let (p, v, card, _) = with_object();
    let points = |points| AddCutoutMarks::new(v, t(1.0), points, true);
    let invalid = Err(CommandError::InvalidValue);
    assert_eq!(try_apply(&p, stroke(card, 1.5)), invalid, "people");
    assert_eq!(try_apply(&p, stroke(v, 5.0)), invalid, "after the clip");
    assert_eq!(try_apply(&p, stroke(v, 4.5)), invalid, "object not tracked");
    assert!(
        try_apply(
            &p,
            AddCutoutMarks::new(v, t(4.0), vec![Vec2 { x: 0.6, y: 0.5 }], true)
        )
        .is_ok(),
        "the last tracked frame"
    );
    let far = vec![POINT, Vec2 { x: 0.95, y: 0.5 }];
    assert_eq!(try_apply(&p, points(far)), invalid, "too far from the box");
    let nan = vec![Vec2 {
        x: f32::NAN,
        y: 0.5,
    }];
    assert_eq!(try_apply(&p, points(nan)), invalid);
    assert_eq!(
        try_apply(&p, points(Vec::new())),
        Err(CommandError::NothingToEdit)
    );

    let full = try_apply(&p, points(vec![POINT; MAX_CUTOUT_MARKS])).unwrap();
    assert_eq!(try_apply(&full, stroke(v, 1.0)), invalid, "too many");
}

#[test]
fn a_region_a_cutout_uses_cannot_be_removed() {
    let (p, v, _, id) = with_object();
    let remove = || RemoveTrackedRegion::new(id);
    assert_eq!(try_apply(&p, remove()), Err(CommandError::RegionInUse(id)));
    let people = SetCutoutSubject::new(v, CutoutSubject::People, None);
    let free = try_apply(&p, people).unwrap();
    assert!(
        assert_reversible(&mut remove(), &free)
            .tracked_regions
            .is_empty()
    );

    // From inside a compound that does not use it, too.
    let mut p = p;
    let card = p.tracks[OVERLAY].clips[0].id;
    let mut combine = CombineClips::new(vec![card], "Compound");
    let compound = combine.clip_id();
    combine.apply(&mut p).unwrap();
    let mut doc = Document::new(p.clone());
    doc.set_open_path(vec![compound]).unwrap();
    assert_eq!(
        doc.execute(Box::new(remove())),
        Err(CommandError::RegionInUse(id))
    );
    assert_eq!(doc.root(), &p);
}

#[test]
fn copies_of_a_clip_share_its_subject() {
    let (p, v, _, id) = with_object();
    let split = try_apply(&p, SplitClips::new(vec![v], t(2.0))).unwrap();
    let subjects = |p: &Project| -> Vec<Option<TrackedRegionId>> {
        let clips = p.tracks[MAIN].clips.iter();
        clips.map(Clip::cutout_region).collect()
    };
    assert_eq!(subjects(&split), [Some(id); 2]);
    let freeze = InsertFreezeFrame::new(Some(v), t(2.0), t(1.0));
    assert_eq!(subjects(&try_apply(&p, freeze).unwrap()), [Some(id); 3]);
    let twice = PasteClips::duplicate(&p, &[v]).unwrap();
    assert_eq!(subjects(&try_apply(&p, twice).unwrap()), [Some(id); 2]);
}

#[test]
fn a_pasted_clip_without_its_region_shows_people() {
    let (p, v, _, id) = with_object();
    let p = try_apply(&p, stroke(v, 1.0)).unwrap();
    let mut combined = p.clone();
    let mut combine = CombineClips::new(vec![v], "Compound");
    let compound = combine.clip_id();
    combine.apply(&mut combined).unwrap();

    for (p, copied) in [(p, v), (combined, compound)] {
        let content = ClipboardContent::copy(&p, &[copied]).unwrap();
        let paste = || PasteClips::new(content.clone(), t(20.0));
        let regions = |p: &Project, id: ClipId| -> Vec<Option<TrackedRegionId>> {
            let clips = clip(p, id).with_nested();
            let subjects = clips.filter_map(Clip::cutout);
            subjects.map(CutoutSubject::region).collect()
        };
        let mut kept = paste();
        let after = assert_reversible(&mut kept, &p);
        assert!(regions(&after, kept.clip_ids()[0]).contains(&Some(id)));

        let gone = try_apply(&p, DeleteClips::new(vec![copied], false)).unwrap();
        let gone = try_apply(&gone, RemoveTrackedRegion::new(id)).unwrap();
        let mut dropped = paste();
        let after = assert_reversible(&mut dropped, &gone);
        let regions = regions(&after, dropped.clip_ids()[0]);
        assert!(regions.iter().all(Option::is_none), "{regions:?}");
    }
}

#[test]
fn pasted_attributes_keep_the_targets_own_subject() {
    let (p, v, card, _) = with_object();
    let of = |id| ClipAttributes::of(clip(&p, id));
    let after = try_apply(&p, ApplyClipAttributes::new(card, of(v))).unwrap();
    assert!(subject(&after, card).is_people());
    let mut look = of(card);
    look.visual.as_mut().unwrap().opacity.value = 0.5;
    let after = try_apply(&p, ApplyClipAttributes::new(v, look)).unwrap();
    assert_eq!(subject(&after, v), subject(&p, v));
    assert_eq!(clip(&after, v).visual.as_ref().unwrap().opacity.value, 0.5);
}

#[test]
fn other_media_gets_a_people_cutout_and_the_same_media_keeps_its_object() {
    let (mut p, v, ..) = with_object();
    let mut other = crate::media::samples::video(7);
    other.info.duration = p.media[0].info.duration;
    let (same, other_id) = (p.media[0].id, other.id);
    p.media.push(other);
    let after = assert_reversible(&mut ReplaceClipMedia::new(v, other_id), &p);
    assert!(subject(&after, v).is_people());
    let after = assert_reversible(&mut ReplaceClipMedia::new(v, same), &p);
    assert_eq!(subject(&after, v), subject(&p, v));
}

#[derive(Debug, Clone)]
enum Op {
    Subject {
        clip: usize,
        region: Option<usize>,
        effect: bool,
    },
    Marks {
        clip: usize,
        ms: i64,
        points: Vec<(f32, f32)>,
    },
    Clear(usize),
    AddRegion,
    RemoveRegion(usize),
    Split(i64),
    Paste(usize),
    Replace(usize, usize),
    Undo,
    Redo,
}

fn op() -> impl Strategy<Value = Op> {
    let point = (0.0f32..=1.0, 0.0f32..=1.0);
    prop_oneof![
        3 => (0..8usize, prop::option::weighted(0.8, 0..4usize), any::<bool>())
            .prop_map(|(clip, region, effect)| Op::Subject { clip, region, effect }),
        4 => (0..8usize, 0..12_000i64, prop::collection::vec(point, 0..12))
            .prop_map(|(clip, ms, points)| Op::Marks { clip, ms, points }),
        1 => (0..8usize).prop_map(Op::Clear),
        1 => Just(Op::AddRegion),
        2 => (0..4usize).prop_map(Op::RemoveRegion),
        1 => (0..12_000i64).prop_map(Op::Split),
        1 => (0..8usize).prop_map(Op::Paste),
        1 => (0..8usize, 0..3usize).prop_map(|(clip, media)| Op::Replace(clip, media)),
        2 => Just(Op::Undo),
        1 => Just(Op::Redo),
    ]
}

proptest! {
    /// Any sequence of cutout edits, with edits that copy clips, change their media or remove
    /// regions between them, keeps the project valid; undoing everything restores the start and
    /// redoing it the end.
    #[test]
    fn cutout_edits_stay_valid_and_undo_completely(ops in prop::collection::vec(op(), 1..40)) {
        let (start, v, ..) = with_object();
        let clipboard = ClipboardContent::copy(&start, &[v]).unwrap();
        let mut doc = Document::new(start.clone());
        for op in ops {
            let p = doc.project().clone();
            let clips: Vec<ClipId> = p.clips().map(|c| c.id).collect();
            let pick = |i: usize| clips[i % clips.len()];
            let regions: Vec<TrackedRegionId> = p.tracked_regions.iter().map(|r| r.id).collect();
            let time = |ms: i64| Time(ms * S / 1000);
            let command: Box<dyn Command> = match op {
                Op::Subject { clip, region, effect } => {
                    let region = region.map(|i| {
                        regions.get(i).copied().unwrap_or_else(TrackedRegionId::new)
                    });
                    let subject = region.map_or(CutoutSubject::People, object);
                    let effect = effect.then(cutout_effect);
                    Box::new(SetCutoutSubject::new(pick(clip), subject, effect))
                }
                Op::Marks { clip, ms, points } => {
                    let points = points.into_iter().map(|(x, y)| Vec2 { x, y }).collect();
                    Box::new(AddCutoutMarks::new(pick(clip), time(ms), points, ms % 2 == 0))
                }
                Op::Clear(clip) => Box::new(ClearCutoutMarks::new(pick(clip))),
                Op::AddRegion => Box::new(AddTrackedRegion::new(region(&p))),
                Op::RemoveRegion(i) => match regions.get(i) {
                    Some(&id) => Box::new(RemoveTrackedRegion::new(id)),
                    None => continue,
                },
                Op::Split(ms) => Box::new(SplitClips::new(vec![], time(ms))),
                Op::Paste(i) => Box::new(PasteClips::new(clipboard.clone(), t(i as f64))),
                Op::Replace(clip, media) => {
                    Box::new(ReplaceClipMedia::new(pick(clip), p.media[media].id))
                }
                Op::Undo => {
                    doc.undo();
                    continue;
                }
                Op::Redo => {
                    doc.redo();
                    continue;
                }
            };
            if doc.execute(command).is_err() {
                prop_assert_eq!(doc.project(), &p, "a failed edit changes nothing");
            }
            prop_assert_eq!(doc.project().validate(), Ok(()));
        }
        while doc.redo() {}
        let end = doc.project().clone();
        prop_assert_eq!(end.validate(), Ok(()));
        while doc.undo() {}
        prop_assert_eq!(doc.project(), &start);
        while doc.redo() {}
        prop_assert_eq!(doc.project(), &end);
    }
}
