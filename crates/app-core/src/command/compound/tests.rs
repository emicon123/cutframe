use std::sync::Arc;

use super::super::test_support::*;
use super::super::*;
use super::*;
use crate::model::{ClipSource, MAX_COMPOUND_DEPTH, Rgba8};
use crate::validate::ValidationError;
use crate::{Document, EditPhase, MediaId};

/// Main: A (0-2 s), B (2-4, video), C (4-6). Overlay: title card (1.5-5 s, over A, B and C).
/// Audio: B's sound, linked to it. Returns the project and A, B, C, the card and the sound.
fn scene() -> (Project, [ClipId; 5]) {
    let mut p = empty();
    let a = p.push_clip(MAIN, color(0.0, 2.0));
    let b = p.push_clip(MAIN, video(&p, 2.0, 2.0, 0.5));
    let c = p.push_clip(MAIN, color(4.0, 2.0));
    let card = p.push_clip(OVERLAY, color(1.5, 3.5));
    let s = p.push_clip(AUDIO, sound(&p, 2.0, 2.0, 0.5));
    link(&mut p, &[b, s]);
    assert_eq!(p.validate(), Ok(()));
    (p, [a, b, c, card, s])
}

/// A document with `clips` combined, and the compound.
fn combined(project: Project, clips: &[ClipId]) -> (Document, ClipId) {
    let mut doc = Document::new(project);
    let command = CombineClips::new(clips.to_vec(), "Compound 1");
    let id = command.clip_id();
    doc.execute(Box::new(command)).expect("combine");
    (doc, id)
}

/// Main: a 1 s card, a compound of one 2 s and one 1 s card, a 1 s card. Overlay: a card over the
/// last one. Returns the document, the compound and the clips inside.
fn cards(magnetic: bool) -> (Document, ClipId, [ClipId; 2]) {
    let mut p = empty();
    p.magnetic = magnetic;
    p.push_clip(MAIN, color(0.0, 1.0));
    let x = p.push_clip(MAIN, color(1.0, 2.0));
    let y = p.push_clip(MAIN, color(3.0, 1.0));
    p.push_clip(MAIN, color(4.0, 1.0));
    p.push_clip(OVERLAY, color(4.25, 0.5));
    let (doc, id) = combined(p, &[x, y]);
    (doc, id, [x, y])
}

fn span(project: &Project, id: ClipId) -> (Time, Time) {
    let c = clip(project, id);
    (c.start, c.duration)
}

fn trim_end(id: ClipId, at: f64) -> Box<dyn Command> {
    Box::new(TrimClip::new(id, Edge::End, t(at), true))
}

fn delete(id: ClipId) -> Box<dyn Command> {
    Box::new(DeleteClips::new(vec![id], false))
}

fn undo_all(doc: &mut Document) {
    while doc.undo() {}
}

// ---- Combine and uncombine --------------------------------------------------------------------

#[test]
fn combining_main_clips_takes_their_place_and_uncombining_restores_the_scene() {
    let (p, [a, b, c, card, s]) = scene();
    let mut command = CombineClips::new(vec![a, b, c, card], "  Compound 1 ");
    let id = command.clip_id();
    let after = assert_reversible(&mut command, &p);
    let compound = clip(&after, id);
    assert_eq!(compound.name, "Compound 1");
    assert_eq!((compound.start, compound.duration), (t(0.0), t(6.0)));
    assert!(compound.visual.is_some() && compound.audio.is_some());
    assert_eq!(track_of(&after, id), after.main_index().unwrap());
    // The overlay is empty now and gone; the audio track lost its linked sound too.
    assert_eq!(after.tracks.len(), 1);
    let inside = compound.source.timeline().unwrap();
    let names: Vec<&str> = inside.tracks.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Video 2", "Video 1", "Audio 1"]);
    assert_eq!(inside.main_track, inside.tracks[1].id);
    assert!(inside.magnetic);
    assert_eq!(ids(&inside.tracks[1]), [a, b, c], "clips keep their ids");
    assert!(inside.tracks.iter().all(|t| p.track(t.id).is_none()));

    let back = assert_reversible(&mut UncombineClip::new(id), &after);
    let names: Vec<&str> = back.tracks.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Video 2", "Video 1", "Audio 1"]);
    for (track, old) in back.tracks.iter().zip(&p.tracks) {
        assert_eq!(track.clips, old.clips);
    }
    assert!(clip(&back, s).link.is_some());
}

/// On the magnetic main track an overlay that sticks out makes the compound longer than the main
/// clips: the rest of the timeline moves with its content, and back.
#[test]
fn what_sticks_out_ripples_and_uncombining_moves_it_back() {
    let (mut p, [a, b, c, card, _]) = scene();
    let follower = p.push_clip(OVERLAY, color(5.5, 0.25));
    let (mut doc, id) = combined(p.clone(), &[b, card]);
    let q = doc.project().clone();
    assert_eq!(span(&q, a), (t(0.0), t(2.0)));
    // From the card's start (1.5) to its end (5).
    assert_eq!(span(&q, id), (t(2.0), t(3.5)));
    assert_eq!(span(&q, c), (t(5.5), t(2.0)));
    assert_eq!(clip(&q, follower).start, t(7.0), "still 1.5 s into C");
    let inside = clip(&q, id).source.timeline().unwrap();
    assert!(!inside.magnetic, "B starts 0.5 s into it");

    doc.execute(Box::new(UncombineClip::new(id))).unwrap();
    for clip in p.clips() {
        let (_, now) = doc.project().clip(clip.id).expect("the clip is back");
        assert_eq!((now.start, now.duration), (clip.start, clip.duration));
    }
    undo_all(&mut doc);
    assert_eq!(doc.root(), &p);
}

#[test]
fn off_the_magnetic_main_track_the_whole_range_must_be_free() {
    let (mut p, [_, b, _, card, _]) = scene();
    p.magnetic = false;
    let combine = |clips| CombineClips::new(clips, "C");
    assert_eq!(
        try_apply(&p, combine(vec![b, card])),
        Err(CommandError::Overlap)
    );
    assert!(try_apply(&p, combine(vec![b])).is_ok());
}

#[test]
fn overlays_combine_on_their_lowest_track_or_on_a_new_one() {
    let mut p = empty();
    p.tracks.insert(0, Track::new(TrackKind::Text, "Text 1"));
    let title = p.push_clip(0, Clip::text("t", t(1.0), t(2.0), "Hi"));
    let low = p.push_clip(1, color(2.0, 2.0));
    let (doc, id) = combined(p.clone(), &[title, low]);
    let q = doc.project();
    assert_eq!(q.tracks[track_of(q, id)].id, p.tracks[1].id);
    assert_eq!(span(q, id), (t(1.0), t(3.0)));
    let inside = clip(q, id).source.timeline().unwrap();
    assert_eq!(
        inside.view().main_index(),
        Some(1),
        "the lowest video track"
    );

    // Occupied by another clip, or muted: a new track above it.
    p.push_clip(1, color(1.0, 0.5));
    let (doc, id) = combined(p.clone(), &[title, low]);
    let q = doc.project();
    let at = track_of(q, id);
    assert!(p.track(q.tracks[at].id).is_none());
    assert_eq!(q.tracks[at + 1].id, p.tracks[1].id);

    // A title alone: a compound track in its place, with an empty main track inside.
    let (doc, id) = combined(p.clone(), &[title]);
    let q = doc.project();
    let compound = clip(q, id);
    assert_eq!(q.tracks[track_of(q, id)].kind, TrackKind::Video);
    let inside = compound.source.timeline().unwrap();
    assert_eq!(inside.tracks.len(), 2);
    assert!(inside.tracks[1].clips.is_empty());
    let back = try_apply(q, UncombineClip::new(id)).unwrap();
    assert_eq!(back.tracks[track_of(&back, title)].kind, TrackKind::Text);
    assert_eq!(span(&back, title), (t(1.0), t(2.0)));
}

/// The outer track applies its own volume, so the copy inside must not apply it again.
#[test]
fn the_copy_of_the_track_the_compound_is_on_is_neutral() {
    let (mut p, [_, b, ..]) = scene();
    p.tracks[MAIN].volume = 0.5;
    p.tracks[AUDIO].volume = 2.0;
    let (doc, id) = combined(p, &[b]);
    let inside = clip(doc.project(), id).source.timeline().unwrap();
    let volumes: Vec<f32> = inside.tracks.iter().map(|t| t.volume).collect();
    assert_eq!(volumes, [1.0, 2.0]);
}

#[test]
fn what_cannot_be_combined_or_uncombined_is_refused() {
    let (mut p, [a, b, c, card, s]) = scene();
    let combine = |p: &Project, clips: &[ClipId], name| {
        try_apply(p, CombineClips::new(clips.to_vec(), name)).map(|_| ())
    };
    assert_eq!(combine(&p, &[], "C"), Err(CommandError::NothingToEdit));
    assert_eq!(combine(&p, &[a], " "), Err(CommandError::EmptyName));
    assert_eq!(combine(&p, &[a, c], "C"), Err(CommandError::NotCombinable));
    let audio = p.tracks[AUDIO].id;
    let mut unlinked = p.clone();
    for clip in unlinked.tracks.iter_mut().flat_map(|t| &mut t.clips) {
        clip.link = None;
    }
    assert_eq!(
        combine(&unlinked, &[s], "C"),
        Err(CommandError::NotCombinable),
        "sounds alone"
    );
    p.tracks[AUDIO].locked = true;
    assert_eq!(
        combine(&p, &[b], "C"),
        Err(CommandError::TrackLocked(audio))
    );
    p.tracks[AUDIO].locked = false;

    let uncombine = |p: &Project, id| try_apply(p, UncombineClip::new(id)).map(|_| ());
    assert_eq!(uncombine(&p, a), Err(CommandError::PropertyNotApplicable));
    let (mut doc, id) = combined(p, &[a, card]);
    doc.execute(Box::new(SetClipSpeed::new(vec![id], speed(200))))
        .unwrap();
    assert_eq!(
        uncombine(doc.project(), id),
        Err(CommandError::CompoundRetimed)
    );
}

/// The transition out of the last clip moves out to the compound and back.
#[test]
fn the_transition_at_the_end_moves_with_the_cut() {
    let (mut p, [a, b, c]) = three_on_main();
    let choice = TransitionChoice {
        effect: crate::effects::EffectRef {
            id: "cross-dissolve".parse().unwrap(),
            version: 1,
        },
        default_duration: t(0.5),
        params: None,
    };
    SetTransition::new(vec![a, b], Some(choice), None)
        .apply(&mut p)
        .unwrap();
    let (mut doc, id) = combined(p.clone(), &[b]);
    let q = doc.project();
    assert!(clip(q, a).transition.is_some(), "into the compound");
    assert_eq!(clip(q, id).transition, clip(&p, b).transition);
    let (nested, _) = (clip(q, id).source.timeline().unwrap(), c);
    assert_eq!(nested.view().clips().next().unwrap().transition, None);
    doc.execute(Box::new(UncombineClip::new(id))).unwrap();
    assert_eq!(doc.project().tracks[MAIN], p.tracks[MAIN]);
}

/// A trimmed compound gives back only what it shows.
#[test]
fn uncombining_a_trimmed_compound_trims_the_clips() {
    let (p, [a, b, c, card, _]) = scene();
    let (mut doc, id) = combined(p, &[a, b, c, card]);
    doc.execute(Box::new(TrimClip::new(id, Edge::Start, t(3.0), true)))
        .unwrap();
    doc.execute(Box::new(UncombineClip::new(id))).unwrap();
    let q = doc.project();
    assert!(q.clip(a).is_none());
    assert_eq!(span(q, b), (t(0.0), t(1.0)));
    assert_eq!(clip(q, b).source_in(), t(1.5));
    assert_eq!(span(q, c), (t(1.0), t(2.0)));
    assert_eq!(span(q, card), (t(0.0), t(2.0)));
}

/// A compound that shows an overlay before its main clips, moved to the start of the timeline.
#[test]
fn clips_that_would_start_before_zero_move_on_together() {
    let (p, [a, b, _, card, _]) = scene();
    let (mut doc, id) = combined(p, &[b, card]);
    doc.execute(delete(a)).unwrap();
    assert_eq!(clip(doc.project(), id).start, t(0.0));
    doc.execute(Box::new(UncombineClip::new(id))).unwrap();
    assert_eq!(span(doc.project(), b), (t(0.0), t(2.0)));
    assert_eq!(span(doc.project(), card), (t(0.0), t(3.5)));
}

// ---- The open timeline ------------------------------------------------------------------------

#[test]
fn without_an_open_compound_the_view_is_the_root_itself() {
    let (mut doc, id, [x, _]) = cards(true);
    let same = |doc: &Document| {
        let snapshot = doc.snapshot();
        assert!(Arc::ptr_eq(&snapshot, &doc.root_snapshot()));
        assert!(Arc::ptr_eq(&doc.committed(), &doc.root_committed()));
        assert_eq!(Arc::strong_count(&snapshot), 2, "no hidden second copy");
    };
    same(&doc);
    assert!(doc.set_open_path(vec![id]).unwrap());
    assert!(!doc.set_open_path(vec![id]).unwrap(), "already open");
    assert_eq!(doc.project().tracks[0].clips[0].id, x);
    assert_eq!(doc.project().media, doc.root().media);
    assert!(doc.set_open_path(vec![]).unwrap());
    same(&doc);
    doc.undo();
    same(&doc);
}

#[test]
fn a_path_must_lead_to_compounds_and_waits_for_gestures() {
    let (mut doc, id, [x, _]) = cards(true);
    for path in [vec![x], vec![id, x], vec![ClipId::new()]] {
        let last = *path.last().unwrap();
        assert_eq!(
            doc.set_open_path(path),
            Err(CommandError::ClipNotFound(last))
        );
    }
    doc.edit(EditPhase::Update, trim_end(id, 3.0)).unwrap();
    assert_eq!(
        doc.set_open_path(vec![id]),
        Err(CommandError::GestureInProgress)
    );
    assert_eq!(
        doc.at_path(&[id], |_| Ok(())),
        Err(CommandError::GestureInProgress)
    );
}

#[test]
fn undo_and_redo_open_the_timeline_of_the_edit() {
    let (mut doc, id, [x, _]) = cards(true);
    let before = doc.root().clone();
    doc.set_open_path(vec![id]).unwrap();
    doc.execute(trim_end(x, 1.0)).unwrap();
    let after = doc.root().clone();
    doc.set_open_path(vec![]).unwrap();
    assert!(doc.undo());
    assert_eq!((doc.open_path(), doc.root()), (&[id][..], &before));
    // Undoing the combine takes the open compound away.
    assert!(doc.undo());
    assert!(doc.open_path().is_empty());
    assert!(doc.jump_to(2).unwrap());
    assert_eq!((doc.open_path(), doc.root()), (&[id][..], &after));
    assert_eq!(
        doc.history_labels().collect::<Vec<_>>(),
        [HistoryLabel::CombineClips, HistoryLabel::TrimClip]
    );
}

#[test]
fn a_job_edits_its_own_timeline_and_leaves_the_users_open() {
    let (mut doc, id, [x, y]) = cards(true);
    let rename = |id| Box::new(RenameClip::new(id, "job".to_owned())) as Box<dyn Command>;
    doc.at_path(&[id], |doc| doc.execute(rename(x))).unwrap();
    assert!(doc.open_path().is_empty());
    let (_, compound) = doc.project().clip(id).unwrap();
    let names: Vec<_> = compound.with_nested().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Compound 1", "job", "card"]);
    doc.set_open_path(vec![id]).unwrap();
    let failed = doc.at_path(&[], |doc| doc.execute(rename(y)));
    assert_eq!(failed, Err(CommandError::ClipNotFound(y)));
    assert_eq!(doc.open_path(), [id]);
}

/// Every update of a drag inside starts from the gesture's base, the lengths outside included.
#[test]
fn gestures_run_inside_a_compound() {
    let (mut doc, id, [x, y]) = cards(true);
    let base = doc.root().clone();
    doc.set_open_path(vec![id]).unwrap();
    for at in [1.0, 5.0, 1.5] {
        doc.edit(EditPhase::Update, trim_end(x, at)).unwrap();
        assert_eq!(span(doc.project(), x), (t(0.0), t(at)));
        assert_eq!(span(doc.root(), id), (t(1.0), t(at + 1.0)));
        assert_eq!(*doc.root_committed(), base);
        assert_eq!(*doc.committed(), base.opened_at(&[id]).unwrap());
    }
    assert!(doc.gesture_cancel());
    assert_eq!(doc.root(), &base);
    assert_eq!(doc.project(), &base.opened_at(&[id]).unwrap());

    let entries = doc.history_len();
    doc.edit(EditPhase::Update, trim_end(x, 1.0)).unwrap();
    doc.edit(EditPhase::Commit, trim_end(x, 0.5)).unwrap();
    assert_eq!(doc.history_len(), entries + 1);
    assert_eq!(span(doc.project(), y), (t(0.5), t(1.0)));
    assert_eq!(span(doc.root(), id), (t(1.0), t(1.5)));
    let after = doc.root().clone();
    assert!(doc.undo());
    assert_eq!(doc.root(), &base);
    assert!(doc.redo());
    assert_eq!(doc.root(), &after);
}

// ---- Length -----------------------------------------------------------------------------------

#[test]
fn on_the_magnetic_main_track_the_rest_follows_the_content() {
    let (mut doc, id, [x, y]) = cards(true);
    doc.set_open_path(vec![id]).unwrap();
    doc.execute(trim_end(x, 4.0)).unwrap();
    let starts_of = |doc: &Document| {
        let main = starts(doc.root().main().unwrap());
        (main, doc.root().tracks[OVERLAY].clips[0].start)
    };
    assert_eq!(span(doc.root(), id), (t(1.0), t(5.0)));
    assert_eq!(starts_of(&doc), (vec![t(0.0), t(1.0), t(6.0)], t(6.25)));
    doc.execute(delete(x)).unwrap();
    assert_eq!(span(doc.root(), id), (t(1.0), t(1.0)));
    assert_eq!(starts_of(&doc), (vec![t(0.0), t(1.0), t(2.0)], t(2.25)));
    // Nothing left to show: the clip stays.
    doc.execute(delete(y)).unwrap();
    assert_eq!(span(doc.root(), id), (t(1.0), t(1.0)));
}

#[test]
fn elsewhere_growth_stops_at_the_next_clip() {
    let mut p = empty();
    let x = p.push_clip(OVERLAY, color(1.0, 2.0));
    let next = p.push_clip(OVERLAY, color(4.0, 1.0));
    let (mut doc, id) = combined(p, &[x]);
    doc.set_open_path(vec![id]).unwrap();
    doc.execute(trim_end(x, 1.0)).unwrap();
    assert_eq!(span(doc.root(), id), (t(1.0), t(1.0)));
    doc.execute(trim_end(x, 5.0)).unwrap();
    assert_eq!(span(doc.root(), id), (t(1.0), t(3.0)));
    assert_eq!(span(doc.root(), next), (t(4.0), t(1.0)));
}

#[test]
fn a_compound_that_hides_its_end_or_is_locked_keeps_its_length() {
    let (mut doc, id, [x, _]) = cards(true);
    doc.execute(trim_end(id, 3.0)).unwrap();
    doc.set_open_path(vec![id]).unwrap();
    doc.execute(trim_end(x, 4.0)).unwrap();
    assert_eq!(span(doc.root(), id), (t(1.0), t(2.0)));

    let (mut doc, id, [x, _]) = cards(true);
    let main = doc.root().main_track;
    doc.execute(Box::new(SetTrackFlag::new(main, TrackFlag::Locked, true)))
        .unwrap();
    doc.set_open_path(vec![id]).unwrap();
    doc.execute(trim_end(x, 4.0)).unwrap();
    assert_eq!(span(doc.root(), id), (t(1.0), t(3.0)));
}

/// With a speed the clip's length follows by that speed, reversed too, over and over.
#[test]
fn retimed_compounds_follow_at_their_speed() {
    for (percent, reverse) in [(200, false), (300, true), (70, true)] {
        let (mut doc, id, [x, _]) = cards(true);
        doc.execute(Box::new(SetClipSpeed::new(vec![id], speed(percent))))
            .unwrap();
        if reverse {
            doc.execute(Box::new(SetClipReverse::new(vec![id], true)))
                .unwrap();
        }
        doc.set_open_path(vec![id]).unwrap();
        for content in [5.0, 2.5, 7.0] {
            doc.execute(trim_end(x, content - 1.0)).unwrap();
            let compound = clip(doc.root(), id);
            let wanted = speed(percent).timeline_floor(t(content));
            assert_eq!(compound.duration, wanted, "{percent} % {reverse}");
            assert_eq!(compound.source_in(), Time::ZERO);
        }
    }
    // A curve: the used range ends within a few flicks of the content.
    let (mut doc, id, [x, _]) = cards(true);
    let choice = crate::SpeedCurveChoice::Preset {
        preset: crate::SpeedCurvePreset::ALL[0],
    };
    doc.execute(Box::new(SetSpeedCurve::new(vec![id], &choice).unwrap()))
        .unwrap();
    doc.set_open_path(vec![id]).unwrap();
    for content in [5.0, 2.5] {
        doc.execute(trim_end(x, content - 1.0)).unwrap();
        let end = clip(doc.root(), id).source_end().unwrap();
        assert!(end <= t(content) && t(content) - end < Time(20), "{end:?}");
    }
}

#[test]
fn every_compound_around_an_edit_follows() {
    let (mut doc, inner, [x, _]) = cards(true);
    let all: Vec<ClipId> = doc.project().clips().map(|c| c.id).collect();
    let command = CombineClips::new(all, "Outer");
    let outer = command.clip_id();
    doc.execute(Box::new(command)).unwrap();
    let base = doc.root().clone();
    assert_eq!(span(&base, outer), (t(0.0), t(5.0)));
    doc.set_open_path(vec![outer, inner]).unwrap();
    doc.execute(trim_end(x, 3.0)).unwrap();
    assert_eq!(span(doc.root(), outer), (t(0.0), t(6.0)));
    let parent = doc.root().opened_at(&[outer]).unwrap();
    assert_eq!(span(&parent, inner), (t(1.0), t(4.0)));
    assert!(doc.undo());
    assert_eq!(doc.root(), &base);
}

// ---- Project-wide -----------------------------------------------------------------------------

#[test]
fn media_used_only_inside_a_compound_is_used_and_removed_there() {
    let (p, [a, b, c, ..]) = scene();
    let media = p.media[0].id;
    let (mut doc, id) = combined(p, &[a, b, c]);
    let base = doc.root().clone();
    assert_eq!(base.media_users(media), 2, "the video and its sound");
    let remove = || Box::new(RemoveMedia::new(vec![media])) as Box<dyn Command>;
    let everything = |media: MediaId| {
        let clips = Box::new(RemoveClipsOfMedia::new(media));
        Box::new(Batch::new(
            HistoryLabel::RemoveMedia,
            vec![clips, Box::new(RemoveMedia::new(vec![media]))],
        ))
    };
    // From the main timeline and from another compound's inside alike.
    for path in [vec![], vec![id]] {
        doc.set_open_path(path.clone()).unwrap();
        assert_eq!(doc.execute(remove()), Err(CommandError::MediaInUse(media)));
        doc.execute(everything(media)).unwrap();
        assert_eq!(doc.open_path(), path);
        assert_eq!(doc.root().validate(), Ok(()));
        assert!(doc.root().media_asset(media).is_none());
        assert_eq!(span(doc.root(), id), (t(0.0), t(4.0)));
        let left: Vec<ClipId> = doc.root().all_clips().map(|c| c.id).collect();
        assert!(!left.contains(&b) && left.contains(&c));
        assert!(doc.undo());
        assert_eq!(doc.root(), &base);
        assert!(doc.redo());
        assert!(doc.undo());
        assert_eq!(doc.root(), &base);
    }

    doc.set_open_path(vec![id]).unwrap();
    let audio = doc.project().tracks.last().unwrap().id;
    doc.execute(Box::new(SetTrackFlag::new(audio, TrackFlag::Locked, true)))
        .unwrap();
    let locked = doc.root().clone();
    assert_eq!(
        doc.execute(everything(media)),
        Err(CommandError::TrackLocked(audio))
    );
    assert_eq!(doc.root(), &locked);
}

/// Duplicating, pasting and splitting copy the content: every id is new, and the same after redo.
#[test]
fn copies_of_a_compound_share_no_id() {
    let (mut p, [a, b, c, card, _]) = scene();
    AddMarker::new(
        MarkerTarget::Clip { clip: b },
        crate::model::Marker::new(t(0.5), "m", Rgba8::BLACK),
    )
    .apply(&mut p)
    .unwrap();
    let (mut doc, id) = combined(p, &[b]);
    // A compound in a compound.
    let command = CombineClips::new(vec![a, id, c, card], "Outer");
    let outer = command.clip_id();
    doc.execute(Box::new(command)).unwrap();
    let clips = doc.root().all_clips().count();

    doc.execute(Box::new(
        PasteClips::duplicate(doc.project(), &[outer]).unwrap(),
    ))
    .unwrap();
    let content = ClipboardContent::copy(doc.project(), &[outer]).unwrap();
    doc.execute(Box::new(PasteClips::new(content.clone(), t(0.0))))
        .unwrap();
    doc.execute(Box::new(PasteClips::new(content, t(0.0))))
        .unwrap();
    doc.execute(Box::new(SplitClips::new(vec![outer], t(15.0))))
        .unwrap();
    assert_eq!(doc.root().all_clips().count(), 5 * clips);
    assert_eq!(doc.root().validate(), Ok(()), "every id is unique");
    let copies: Vec<&Clip> = doc.root().clips().collect();
    assert_eq!(copies.len(), 5);
    for copy in &copies {
        let nested = copy.source.timeline().unwrap();
        assert!(nested.tracks.iter().any(|t| t.id == nested.main_track));
        assert_eq!(copy.with_nested().count(), clips);
    }

    let end = doc.root().clone();
    undo_all(&mut doc);
    while doc.redo() {}
    assert_eq!(doc.root(), &end, "redo gives the same ids");
}

#[test]
fn compounds_nest_only_so_deep() {
    let mut p = empty();
    let mut id = p.push_clip(MAIN, color(0.0, 1.0));
    let mut doc = Document::new(p);
    let mut path = Vec::new();
    for _ in 0..MAX_COMPOUND_DEPTH {
        let command = CombineClips::new(vec![id], "C");
        id = command.clip_id();
        path.insert(0, id);
        doc.execute(Box::new(command)).unwrap();
    }
    let too_deep = |result| {
        assert!(matches!(
            result,
            Err(CommandError::InvalidResult(
                ValidationError::CompoundTooDeep { .. }
            ))
        ));
    };
    let base = doc.root().clone();
    too_deep(doc.execute(Box::new(CombineClips::new(vec![id], "C"))));
    // The outer compound pasted into itself: a copy, too deep by one level already.
    let content = ClipboardContent::copy(doc.project(), &[id]).unwrap();
    for depth in 1..=path.len() {
        doc.set_open_path(path[..depth].to_vec()).unwrap();
        too_deep(doc.execute(Box::new(PasteClips::new(content.clone(), t(0.0)))));
        assert_eq!(doc.root(), &base);
    }
}

#[test]
fn a_compound_refuses_what_needs_a_file() {
    let (mut p, [_, b, ..]) = scene();
    let media = p.media[0].id;
    let track = p.tracks[MAIN].id;
    p.magnetic = false;
    let (doc, id) = combined(p, &[b]);
    let p = doc.project();
    let refused = Err(CommandError::PropertyNotApplicable);
    let run = |command: Box<dyn Command>| Document::new(p.clone()).execute(command);
    assert_eq!(run(Box::new(ReplaceClipMedia::new(id, media))), refused);
    let freeze = InsertFreezeFrame::new(None, t(3.0), t(1.0));
    assert_eq!(run(Box::new(freeze)), refused);
    assert_eq!(
        run(Box::new(DetachAudio::new(vec![id]))),
        Err(CommandError::NothingToEdit)
    );
    assert_eq!(p.tracks[track_of(p, id)].id, track);
    // Volume, speed, layouts and trims work: it is a clip with a source of its own.
    assert!(run(Box::new(SetClipReverse::new(vec![id], true))).is_ok());
    assert!(
        run(Box::new(SetClipProperty::new(
            vec![id],
            PropertyValue::Volume(0.5)
        )))
        .is_ok()
    );
    let q = try_apply(p, TrimClip::new(id, Edge::End, t(99.0), true)).unwrap();
    assert_eq!(clip(&q, id).end(), t(4.0), "the content ends there");
}

#[test]
fn the_timing_of_a_compound_is_validated() {
    let (p, [_, b, ..]) = scene();
    let (doc, id) = combined(p, &[b]);
    let broken = |edit: &dyn Fn(&mut Clip)| {
        let mut p = doc.project().clone();
        edit(clip_mut(&mut p, id).unwrap());
        p.validate().unwrap_err()
    };
    let source = |edit: fn(&mut crate::model::TimingMut<'_>)| {
        broken(&|c: &mut Clip| edit(&mut c.source.timing_mut().unwrap()))
    };
    assert_eq!(
        source(|t| *t.source_in = Time(-1)),
        ValidationError::SourceRange { clip: id }
    );
    assert!(matches!(
        broken(&|c| c.audio = None),
        ValidationError::ClipTrackMismatch { .. }
    ));
    let nested =
        |edit: fn(&mut Timeline)| broken(&|c: &mut Clip| edit(c.source.timeline_mut().unwrap()));
    assert!(matches!(
        nested(|t| t.main_track = TrackId::new()),
        ValidationError::MainTrack(_)
    ));
    assert!(matches!(
        nested(|t| t.tracks[0].clips[0].start = Time(5)),
        ValidationError::MainTrackNotContiguous { .. }
    ));
    let twice = broken(&|c| {
        let id = c.id;
        c.source.timeline_mut().unwrap().tracks[0].clips[0].id = id;
    });
    assert_eq!(twice, ValidationError::DuplicateId(id.0));
    // More than the content is fine: the rest is empty.
    let mut longer = doc.project().clone();
    let main = longer.main_index().unwrap();
    longer.magnetic = false;
    longer.tracks[main].clips.truncate(2);
    longer.tracks[main].clips[1].duration = t(9.0);
    assert_eq!(longer.validate(), Ok(()));
    assert!(matches!(
        clip(&longer, id).source,
        ClipSource::Compound { .. }
    ));
}
