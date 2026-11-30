//! Marker, clip name and clip colour commands (F2.88, F2.89, F2.92).

use super::*;
use crate::command::test_support::{MAIN, PushClip, assert_reversible, color, t, try_apply};

fn marker(seconds: f64, label: &str) -> Marker {
    Marker::new(t(seconds), label, Rgba8::rgb(0xff, 0xcc, 0))
}

#[test]
fn project_markers_are_inserted_in_time_order_and_revert() {
    let p = crate::command::test_support::empty();
    for seconds in [5.0, 1.0, 3.0] {
        let mut add = AddMarker::new(MarkerTarget::Project, marker(seconds, "m"));
        assert_reversible(&mut add, &p);
    }

    let mut p = p;
    for seconds in [5.0, 1.0, 3.0] {
        let command = AddMarker::new(MarkerTarget::Project, marker(seconds, "m"));
        let mut doc = crate::Document::new(p);
        doc.execute(Box::new(command)).expect("add");
        p = doc.project().clone();
    }
    let times: Vec<_> = p.markers.iter().map(|m| m.time.flicks()).collect();
    assert_eq!(times, [t(1.0).flicks(), t(3.0).flicks(), t(5.0).flicks()]);
}

#[test]
fn clip_markers_stay_inside_the_clip() {
    let mut p = crate::command::test_support::empty();
    let clip = p.push_clip(MAIN, color(0.0, 5.0));

    let too_late = try_apply(
        &p,
        AddMarker::new(MarkerTarget::Clip { clip }, marker(6.0, "x")),
    );
    assert_eq!(too_late.unwrap_err(), CommandError::MarkerOutOfRange);

    let mut add = AddMarker::new(MarkerTarget::Clip { clip }, marker(2.0, "beat"));
    let after = assert_reversible(&mut add, &p);
    let clip = &after.clip(clip).unwrap().1;
    assert_eq!(clip.markers.len(), 1);
    assert_eq!(clip.markers[0].time, t(2.0));
}

#[test]
fn updating_a_marker_can_move_it_and_reorders_the_list() {
    let mut p = crate::command::test_support::empty();
    let first = p.push_clip(MAIN, color(0.0, 5.0));
    let markers = [
        Marker::new(t(1.0), "a", Rgba8::rgb(1, 2, 3)),
        Marker::new(t(2.0), "b", Rgba8::rgb(4, 5, 6)),
    ];
    for marker in markers.clone() {
        let mut doc = crate::Document::new(p);
        doc.execute(Box::new(AddMarker::new(
            MarkerTarget::Clip { clip: first },
            marker,
        )))
        .expect("add");
        p = doc.project().clone();
    }

    let mut update = UpdateMarker::new(MarkerTarget::Clip { clip: first }, markers[0].id)
        .time(t(3.0))
        .label("moved")
        .color(Rgba8::rgb(9, 9, 9));
    let after = assert_reversible(&mut update, &p);
    let list = &after.clip(first).unwrap().1.markers;
    assert_eq!(list[0].id, markers[1].id);
    assert_eq!(list[1].id, markers[0].id);
    assert_eq!(list[1].time, t(3.0));
    assert_eq!(list[1].label, "moved");
    assert_eq!(list[1].color, Rgba8::rgb(9, 9, 9));
}

#[test]
fn removing_an_unknown_marker_fails_and_changes_nothing() {
    let p = crate::command::test_support::empty();
    let result = try_apply(
        &p,
        RemoveMarker::new(MarkerTarget::Project, MarkerId::new()),
    );
    assert!(matches!(result, Err(CommandError::MarkerNotFound(_))));
}

#[test]
fn clip_marker_edits_need_an_unlocked_track() {
    let mut p = crate::command::test_support::empty();
    let clip = p.push_clip(MAIN, color(0.0, 5.0));
    p.tracks[MAIN].locked = true;
    let result = try_apply(
        &p,
        AddMarker::new(MarkerTarget::Clip { clip }, marker(1.0, "x")),
    );
    assert_eq!(
        result.unwrap_err(),
        CommandError::TrackLocked(p.tracks[MAIN].id)
    );
}

#[test]
fn renaming_a_clip_trims_the_name_and_rejects_an_empty_one() {
    let mut p = crate::command::test_support::empty();
    let clip = p.push_clip(MAIN, color(0.0, 5.0));
    let mut rename = RenameClip::new(clip, "  Introduction  ");
    let after = assert_reversible(&mut rename, &p);
    assert_eq!(after.clip(clip).unwrap().1.name, "Introduction");

    let result = try_apply(&p, RenameClip::new(clip, "   "));
    assert_eq!(result.unwrap_err(), CommandError::EmptyName);
}

#[test]
fn setting_and_clearing_a_clip_colour_reverts() {
    let mut p = crate::command::test_support::empty();
    let clip = p.push_clip(MAIN, color(0.0, 5.0));
    let mut set = SetClipColor::new(clip, Some(Rgba8::rgb(0x12, 0x34, 0x56)));
    assert!(set.changes(&p).unwrap());
    let after = assert_reversible(&mut set, &p);
    assert_eq!(
        after.clip(clip).unwrap().1.color,
        Some(Rgba8::rgb(0x12, 0x34, 0x56))
    );

    let mut clear = SetClipColor::new(clip, None);
    assert!(clear.changes(&after).unwrap());
    let cleared = assert_reversible(&mut clear, &after);
    assert_eq!(cleared.clip(clip).unwrap().1.color, None);
}
