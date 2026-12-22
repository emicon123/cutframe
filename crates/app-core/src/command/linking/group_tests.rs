//! Clip groups across the commands (design `compound-group-speed-curves.md` §2, §9).

use super::*;
use crate::command::test_support::*;
use crate::command::{
    Batch, ClipboardContent, Command, DeleteClips, InsertFreezeFrame, MergeCaptions, MoveClips,
    PasteClips, RemoveClipsOfMedia, RemoveTrack, ReplaceClipMedia, SplitCaption, SplitClips,
    TrackTarget, TrimClip,
};
use crate::time::Time;
use crate::timeline::{added_clips, expand_links};

fn group(project: &mut Project, ids: &[ClipId]) {
    let group = GroupId::new();
    for clip in project.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()) {
        if ids.contains(&clip.id) {
            clip.group = Some(group);
        }
    }
    assert_eq!(project.validate(), Ok(()));
}

fn mv(clips: &[ClipId], anchor: ClipId, start: f64, track: TrackTarget) -> MoveClips {
    MoveClips::new(clips.to_vec(), anchor, t(start), track, true)
}

fn on(project: &Project, index: usize) -> TrackTarget {
    TrackTarget::Existing {
        track: project.tracks[index].id,
    }
}

// ---- Expansion ------------------------------------------------------------------------------

#[test]
fn expansion_follows_links_and_groups_to_a_fixed_point() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 2.0, 0.0));
    let w = p.push_clip(MAIN, video(&p, 2.0, 2.0, 0.0));
    let x = p.push_clip(MAIN, color(4.0, 1.0));
    let o = p.push_clip(OVERLAY, color(0.0, 1.0));
    let far = p.push_clip(OVERLAY, color(6.0, 1.0));
    let s = p.push_clip(AUDIO, sound(&p, 0.0, 2.0, 0.0));
    let r = p.push_clip(AUDIO, sound(&p, 2.0, 2.0, 0.0));
    // s -link- v -group- w -link- r; o -group- far apart from them; x alone.
    link(&mut p, &[v, s]);
    link(&mut p, &[w, r]);
    group(&mut p, &[v, w]);
    group(&mut p, &[o, far]);

    let chain = vec![v, w, s, r];
    for id in &chain {
        assert_eq!(expand_selection(&p, &[*id]).unwrap(), chain);
    }
    assert_eq!(expand_selection(&p, &[x]).unwrap(), [x]);
    assert_eq!(expand_selection(&p, &[far, x]).unwrap(), [o, far, x]);
    assert_eq!(expand_links(&p, &[s]).unwrap(), [v, s], "links only");
    let missing = ClipId::new();
    assert_eq!(
        expand_selection(&p, &[missing]),
        Err(CommandError::ClipNotFound(missing))
    );
}

// ---- Group / ungroup ------------------------------------------------------------------------

#[test]
fn grouping_takes_linked_clips_and_merges_groups() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 2.0, 0.0));
    let w = p.push_clip(MAIN, color(2.0, 2.0));
    let o = p.push_clip(OVERLAY, color(0.0, 1.0));
    let q = p.push_clip(OVERLAY, color(1.0, 1.0));
    let s = p.push_clip(AUDIO, sound(&p, 0.0, 2.0, 0.0));
    link(&mut p, &[v, s]);
    group(&mut p, &[o, q]);
    // Both main clips sit on one track: a link could not do that.
    let after = assert_reversible(&mut GroupClips::new(vec![v, w, o]), &p);
    let id = clip(&after, v).group;
    assert!(id.is_some());
    assert!(after.clips().all(|c| c.group == id));
    assert_ne!(id, clip(&p, o).group);
    assert_eq!(clip(&after, v).link, clip(&p, v).link, "links stay");

    let after = assert_reversible(&mut UngroupClips::new(vec![q]), &after);
    assert!(after.clips().all(|c| c.group.is_none()));
    assert!(clip(&after, v).link.is_some());
}

#[test]
fn group_and_ungroup_reject_what_they_cannot_do() {
    let mut p = empty();
    let a = p.push_clip(MAIN, color(0.0, 1.0));
    let o = p.push_clip(OVERLAY, color(0.0, 1.0));
    let missing = ClipId::new();
    for clips in [vec![], vec![a], vec![a, a]] {
        assert_eq!(
            try_apply(&p, GroupClips::new(clips)),
            Err(CommandError::NothingToEdit)
        );
    }
    assert_eq!(
        try_apply(&p, GroupClips::new(vec![a, missing])),
        Err(CommandError::ClipNotFound(missing))
    );
    assert_eq!(
        try_apply(&p, UngroupClips::new(vec![a, o])),
        Err(CommandError::NothingToEdit)
    );

    p.tracks[OVERLAY].locked = true;
    let locked = Err(CommandError::TrackLocked(p.tracks[OVERLAY].id));
    assert_eq!(try_apply(&p, GroupClips::new(vec![a, o])), locked);
    group(&mut p, &[a, o]);
    assert_eq!(try_apply(&p, UngroupClips::new(vec![a])), locked);
    assert_eq!(try_apply(&p, DeleteClips::new(vec![a], false)), locked);
    assert_eq!(try_apply(&p, mv(&[a], a, 3.0, on(&p, MAIN))), locked);
}

// ---- Delete, split, trim --------------------------------------------------------------------

#[test]
fn deleting_one_member_deletes_the_group() {
    let (mut p, [a, b, c]) = three_on_main();
    let o = p.push_clip(OVERLAY, color(12.0, 1.0));
    group(&mut p, &[a, o]);
    for ripple in [false, true] {
        let after = assert_reversible(&mut DeleteClips::new(vec![o], ripple), &p);
        assert_eq!(after.clips().map(|c| c.id).collect::<Vec<_>>(), [b, c]);
    }
}

#[test]
fn split_right_halves_share_a_new_group_and_delete_apart() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let o = p.push_clip(OVERLAY, color(1.0, 3.0));
    group(&mut p, &[v, o]);
    let old = clip(&p, v).group;
    let split = assert_reversible(&mut SplitClips::new(vec![v, o], t(2.0)), &p);
    let right = added_clips(&p, &split);
    assert_eq!(right.len(), 2);
    let new = clip(&split, right[0]).group;
    assert!(new.is_some() && new != old);
    assert_eq!(clip(&split, right[1]).group, new);
    assert_eq!((clip(&split, v).group, clip(&split, o).group), (old, old));

    let after = try_apply(&split, DeleteClips::new(vec![right[0]], false)).unwrap();
    let mut left: Vec<ClipId> = after.clips().map(|c| c.id).collect();
    left.sort();
    let mut expected = vec![v, o];
    expected.sort();
    assert_eq!(left, expected, "only the right halves went");
}

#[test]
fn a_split_or_trim_touches_the_one_member() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let o = p.push_clip(OVERLAY, color(0.0, 4.0));
    group(&mut p, &[v, o]);
    let old = clip(&p, v).group;
    let after = assert_reversible(&mut SplitClips::new(vec![o], t(2.0)), &p);
    let right = added_clips(&p, &after);
    assert_eq!(right.len(), 1, "the group does not split along");
    assert_eq!(clip(&after, right[0]).group, None);
    assert_eq!((clip(&after, o).group, clip(&after, v).group), (old, old));

    let trim = &mut TrimClip::new(o, crate::command::Edge::End, t(3.0), true);
    let after = assert_reversible(trim, &p);
    assert_eq!(clip(&after, o).duration, t(3.0));
    assert_eq!(clip(&after, v).duration, t(4.0));
}

// ---- Copy, paste, duplicate -----------------------------------------------------------------

#[test]
fn a_paste_or_duplicate_of_a_group_is_a_new_group() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 2.0, 0.0));
    let o = p.push_clip(OVERLAY, color(0.5, 1.0));
    let lone = p.push_clip(OVERLAY, color(1.5, 0.5));
    group(&mut p, &[v, o]);
    let old = clip(&p, v).group;

    let content = ClipboardContent::copy(&p, &[o]).unwrap();
    assert_eq!(content.items.len(), 2, "the copy takes the group");
    let mut first = PasteClips::new(content.clone(), t(2.0));
    let mut second = PasteClips::new(content, t(4.0));
    let once = assert_reversible(&mut first, &p);
    let twice = assert_reversible(&mut second, &once);
    let pasted = |c: &PasteClips| {
        let groups: Vec<_> = c
            .clip_ids()
            .iter()
            .map(|&i| clip(&twice, i).group)
            .collect();
        assert!(groups[0].is_some() && groups[0] == groups[1]);
        groups[0]
    };
    let (a, b) = (pasted(&first), pasted(&second));
    assert!(a != b && a != old && b != old);
    assert_eq!(clip(&twice, v).group, old);

    let mut duplicate = PasteClips::duplicate(&p, &[v, lone]).unwrap();
    let after = assert_reversible(&mut duplicate, &p);
    let groups: Vec<_> = duplicate
        .clip_ids()
        .iter()
        .map(|&i| clip(&after, i).group)
        .collect();
    assert_eq!(groups.len(), 3);
    assert_eq!(groups.iter().filter(|g| g.is_none()).count(), 1);
    assert!(!groups.contains(&old));
}

// ---- Move -----------------------------------------------------------------------------------

/// A, B, C of 5 s on the main track; a title over A and one over B, each linked to a sound.
/// Everything but C and the sounds is one group.
fn block() -> (Project, [ClipId; 3], [ClipId; 4]) {
    let (mut p, main) = three_on_main();
    let over_a = p.push_clip(OVERLAY, color(1.0, 1.0));
    let over_b = p.push_clip(OVERLAY, color(6.0, 1.0));
    let under_a = p.push_clip(AUDIO, sound(&p, 1.5, 1.0, 0.0));
    let under_b = p.push_clip(AUDIO, sound(&p, 6.5, 1.0, 0.0));
    link(&mut p, &[over_a, under_a]);
    link(&mut p, &[over_b, under_b]);
    group(&mut p, &[main[0], main[1], over_a, over_b]);
    (p, main, [over_a, over_b, under_a, under_b])
}

#[test]
fn a_magnetic_move_keeps_the_offsets_from_either_anchor() {
    let (p, [a, b, c], others) = block();
    // Dragged by the main clip and by the overlay, both somewhere past C: the block snaps behind
    // C (a shift of 5 s), whatever the pointer said, and everything above and below goes along.
    for (anchor, start) in [(a, 13.3), (b, 13.3), (others[0], 14.3), (others[2], 14.8)] {
        let track = on(&p, track_of(&p, anchor));
        let after = assert_reversible(&mut mv(&[anchor], anchor, start, track), &p);
        assert_eq!(ids(&after.tracks[MAIN]), [c, a, b]);
        for id in [a, b].iter().chain(&others) {
            assert_eq!(clip(&after, *id).start - clip(&p, *id).start, t(5.0));
        }
    }
}

#[test]
fn a_split_up_group_closes_up_and_overlays_go_with_its_first_main_clip() {
    let (mut p, [a, b, c]) = three_on_main();
    let o = p.push_clip(OVERLAY, color(11.0, 1.0));
    let s = p.push_clip(AUDIO, sound(&p, 11.0, 1.0, 0.0));
    link(&mut p, &[c, s]);
    group(&mut p, &[a, c, o]);
    let after = assert_reversible(&mut mv(&[a], a, 8.0, on(&p, MAIN)), &p);
    assert_eq!(ids(&after.tracks[MAIN]), [b, a, c], "B stays behind");
    assert_eq!(clip(&after, o).start, t(16.0), "A moved by 5 s");
    assert_eq!(clip(&after, s).start, t(11.0), "a link wins: C stayed");
}

#[test]
fn a_group_over_several_tracks_moves_in_time_only() {
    let mut p = empty();
    p.magnetic = false;
    let v = p.push_clip(MAIN, color(2.0, 2.0));
    let o = p.push_clip(OVERLAY, color(1.0, 1.0));
    group(&mut p, &[v, o]);
    // Only the anchor is listed; the group still holds it on its track.
    let after = assert_reversible(&mut mv(&[o], o, 4.0, on(&p, MAIN)), &p);
    assert_eq!(track_of(&after, o), OVERLAY);
    assert_eq!(
        (clip(&after, o).start, clip(&after, v).start),
        (t(4.0), t(5.0))
    );
    assert_eq!(
        try_apply(&p, mv(&[v], v, 0.5, on(&p, MAIN))),
        Err(CommandError::Overlap),
        "the overlay would start before 0"
    );

    // All on one track: the group changes tracks together.
    let mut p = empty();
    p.magnetic = false;
    let x = p.push_clip(OVERLAY, color(1.0, 1.0));
    let y = p.push_clip(OVERLAY, color(3.0, 1.0));
    group(&mut p, &[x, y]);
    let target = on(&p, MAIN);
    let after = assert_reversible(&mut mv(&[x], x, 2.0, target), &p);
    let main = after.main().unwrap();
    assert_eq!(
        (ids(main), starts(main)),
        (vec![x, y], vec![t(2.0), t(4.0)])
    );
}

#[test]
fn followers_ignore_groups() {
    let (mut p, [a, b, _]) = three_on_main();
    let over_a = p.push_clip(OVERLAY, color(1.0, 1.0));
    let over_b = p.push_clip(OVERLAY, color(6.0, 1.0));
    group(&mut p, &[over_a, over_b]);
    let trim = &mut TrimClip::new(a, crate::command::Edge::End, t(3.0), true);
    let after = assert_reversible(trim, &p);
    assert_eq!(clip(&after, b).start, t(3.0));
    assert_eq!(clip(&after, over_a).start, t(1.0));
    assert_eq!(clip(&after, over_b).start, t(4.0), "follows its own moment");
}

// ---- Commands that make or remove single clips ----------------------------------------------

#[test]
fn new_clips_made_from_a_member_are_not_in_its_group() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let o = p.push_clip(OVERLAY, color(0.0, 1.0));
    group(&mut p, &[v, o]);
    let old = clip(&p, v).group;

    let after = assert_reversible(&mut DetachAudio::new(vec![v]), &p);
    let sound = added_clips(&p, &after)[0];
    assert_eq!(
        (clip(&after, v).group, clip(&after, sound).group),
        (old, None)
    );

    let after = assert_reversible(&mut InsertFreezeFrame::new(Some(v), t(2.0), t(1.0)), &p);
    let added = added_clips(&p, &after);
    assert_eq!(added.len(), 2, "the freeze and the right half");
    assert!(added.iter().all(|&i| clip(&after, i).group.is_none()));
    assert_eq!(clip(&after, v).group, old);

    let photo = p.media[2].id;
    let after = assert_reversible(&mut ReplaceClipMedia::new(v, photo), &p);
    assert_eq!(clip(&after, v).group, old);
}

#[test]
fn removing_a_track_or_media_clears_companions_left_alone() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 2.0, 0.0));
    let o = p.push_clip(OVERLAY, color(0.0, 1.0));
    let s = p.push_clip(AUDIO, sound(&p, 0.0, 2.0, 0.0));
    link(&mut p, &[v, s]);
    group(&mut p, &[v, o]);
    let after = assert_reversible(&mut RemoveTrack::new(p.tracks[OVERLAY].id), &p);
    assert_eq!(clip(&after, v).group, None);
    let after = assert_reversible(&mut RemoveTrack::new(p.tracks[AUDIO].id), &p);
    assert_eq!(clip(&after, v).link, None);
    assert!(clip(&after, v).group.is_some());

    let media = p.media[0].id;
    let after = assert_reversible(&mut RemoveClipsOfMedia::new(media), &p);
    assert_eq!(after.clips().map(|c| c.id).collect::<Vec<_>>(), [o]);
    assert_eq!(clip(&after, o).group, None);

    // As one of several steps in an entry.
    let label = HistoryLabel::RemoveTrack;
    let steps: Vec<Box<dyn Command>> = vec![
        Box::new(UngroupClips::new(vec![v])),
        Box::new(RemoveTrack::new(p.tracks[AUDIO].id)),
    ];
    assert_reversible(&mut Batch::new(label, steps), &p);
}

#[test]
fn caption_split_and_merge_keep_groups_valid() {
    let mut p = empty();
    p.tracks
        .insert(0, Track::new(TrackKind::Caption, "Captions 1"));
    let a = p.push_clip(0, Clip::text("a", Time::ZERO, t(2.0), "one two"));
    let b = p.push_clip(0, Clip::text("b", t(2.0), t(2.0), "three"));
    group(&mut p, &[a, b]);
    let after = assert_reversible(&mut SplitCaption::new(a, 4), &p);
    let right = added_clips(&p, &after);
    assert_eq!(clip(&after, right[0]).group, None);
    assert_eq!(clip(&after, a).group, clip(&after, b).group);

    let after = assert_reversible(&mut MergeCaptions::new(vec![a, b]), &p);
    assert_eq!(clip(&after, a).group, None, "a group of one is dissolved");
}
