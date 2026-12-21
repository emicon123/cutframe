use super::*;
use crate::command::test_support::*;
use crate::command::{DeleteClips, SplitClips};
use crate::model::{Track, TrackKind};

#[test]
fn set_track_flag_sets_each_flag_and_reverts() {
    let p = empty();
    let id = p.tracks[AUDIO].id;
    for flag in [TrackFlag::Muted, TrackFlag::Hidden, TrackFlag::Locked] {
        let mut command = SetTrackFlag::new(id, flag, true);
        assert_eq!(command.changes(&p), Ok(true));
        let after = assert_reversible(&mut command, &p);
        let track = after.track(id).unwrap();
        let (muted, hidden, locked) = (track.muted, track.hidden, track.locked);
        assert_eq!(
            (muted, hidden, locked),
            (
                flag == TrackFlag::Muted,
                flag == TrackFlag::Hidden,
                flag == TrackFlag::Locked
            )
        );
        assert_eq!(SetTrackFlag::new(id, flag, true).changes(&after), Ok(false));
    }
}

#[test]
fn set_track_flag_labels_name_the_flag() {
    let id = TrackId::new();
    let label = |flag| SetTrackFlag::new(id, flag, true).label();
    assert_eq!(label(TrackFlag::Muted), HistoryLabel::SetTrackMuted);
    assert_eq!(label(TrackFlag::Hidden), HistoryLabel::SetTrackHidden);
    assert_eq!(label(TrackFlag::Locked), HistoryLabel::SetTrackLocked);
}

#[test]
fn set_track_flag_rejects_unknown_tracks() {
    let p = empty();
    let missing = TrackId::new();
    let command = SetTrackFlag::new(missing, TrackFlag::Muted, true);
    assert_eq!(
        command.changes(&p),
        Err(CommandError::TrackNotFound(missing))
    );
    assert_eq!(
        try_apply(&p, command),
        Err(CommandError::TrackNotFound(missing))
    );
}

#[test]
fn a_track_locked_by_command_rejects_edits_until_unlocked() {
    let mut p = empty();
    let o = p.push_clip(OVERLAY, color(0.0, 1.0));
    let id = p.tracks[OVERLAY].id;
    let locked = try_apply(&p, SetTrackFlag::new(id, TrackFlag::Locked, true)).unwrap();
    assert_eq!(
        try_apply(&locked, DeleteClips::new(vec![o], false)),
        Err(CommandError::TrackLocked(id))
    );
    let unlocked = try_apply(&locked, SetTrackFlag::new(id, TrackFlag::Locked, false)).unwrap();
    assert!(try_apply(&unlocked, DeleteClips::new(vec![o], false)).is_ok());
}

#[test]
fn muted_and_hidden_tracks_still_edit() {
    let mut p = empty();
    let o = p.push_clip(OVERLAY, color(0.0, 2.0));
    p.tracks[OVERLAY].muted = true;
    p.tracks[OVERLAY].hidden = true;
    assert!(try_apply(&p, SplitClips::new(vec![o], t(1.0))).is_ok());
}

/// Tracks: overlays V3, V2 (index 0, 1), main (2), audio A1, A2, A3 (3, 4, 5).
fn sections() -> Project {
    let mut p = empty();
    p.tracks.insert(0, Track::new(TrackKind::Text, "Text 1"));
    p.tracks.push(Track::new(TrackKind::Audio, "Audio 2"));
    p.tracks.push(Track::new(TrackKind::Audio, "Audio 3"));
    assert_eq!(p.main_index(), Some(2));
    assert_eq!(p.validate(), Ok(()));
    p
}

fn names(p: &Project) -> Vec<&str> {
    p.tracks.iter().map(|t| t.name.as_str()).collect()
}

#[test]
fn move_track_reorders_within_the_overlay_section() {
    let mut p = sections();
    p.push_clip(1, color(0.0, 1.0));
    let id = p.tracks[1].id;
    let after = assert_reversible(&mut MoveTrack::new(id, 0), &p);
    assert_eq!(
        names(&after),
        [
            "Video 2", "Text 1", "Video 1", "Audio 1", "Audio 2", "Audio 3"
        ]
    );
    assert_eq!(after.tracks[0].clips, p.tracks[1].clips);
    // Past the main track it stays directly above it.
    let top = p.tracks[0].id;
    let after = assert_reversible(&mut MoveTrack::new(top, 5), &p);
    assert_eq!(
        names(&after),
        [
            "Video 2", "Text 1", "Video 1", "Audio 1", "Audio 2", "Audio 3"
        ]
    );
}

#[test]
fn move_track_reorders_within_the_audio_section() {
    let p = sections();
    let last = p.tracks[5].id;
    let after = assert_reversible(&mut MoveTrack::new(last, 0), &p);
    assert_eq!(
        names(&after),
        [
            "Text 1", "Video 2", "Video 1", "Audio 3", "Audio 1", "Audio 2"
        ]
    );
    let first = p.tracks[3].id;
    let after = assert_reversible(&mut MoveTrack::new(first, 4), &p);
    assert_eq!(
        names(&after),
        [
            "Text 1", "Video 2", "Video 1", "Audio 2", "Audio 1", "Audio 3"
        ]
    );
    let after = assert_reversible(&mut MoveTrack::new(first, 99), &p);
    assert_eq!(
        names(&after),
        [
            "Text 1", "Video 2", "Video 1", "Audio 2", "Audio 3", "Audio 1"
        ]
    );
}

#[test]
fn move_track_to_its_own_place_changes_nothing() {
    let p = sections();
    let id = p.tracks[4].id;
    assert_eq!(MoveTrack::new(id, 4).changes(&p), Ok(false));
    assert_eq!(MoveTrack::new(id, 5).changes(&p), Ok(true));
    // Clamped back to where it is.
    let top = p.tracks[0].id;
    assert_eq!(MoveTrack::new(top, 0).changes(&p), Ok(false));
}

#[test]
fn locked_tracks_still_reorder() {
    let mut p = sections();
    p.tracks[3].locked = true;
    let id = p.tracks[3].id;
    let after = assert_reversible(&mut MoveTrack::new(id, 5), &p);
    assert_eq!(after.tracks[5].id, id);
}

#[test]
fn the_main_track_does_not_move() {
    let p = sections();
    assert_eq!(
        try_apply(&p, MoveTrack::new(p.main_track, 0)),
        Err(CommandError::MainTrack)
    );
    let missing = TrackId::new();
    assert_eq!(
        try_apply(&p, MoveTrack::new(missing, 0)),
        Err(CommandError::TrackNotFound(missing))
    );
}

#[test]
fn set_track_volume_is_reversible_and_works_on_locked_tracks() {
    let mut p = empty();
    p.tracks[AUDIO].locked = true;
    let id = p.tracks[AUDIO].id;
    let mut command = SetTrackVolume::new(id, 0.5);
    assert_eq!(command.label(), HistoryLabel::SetTrackVolume);
    assert_eq!(command.changes(&p), Ok(true));
    let after = assert_reversible(&mut command, &p);
    assert_eq!(after.track(id).unwrap().volume, 0.5);
    assert_eq!(SetTrackVolume::new(id, 0.5).changes(&after), Ok(false));
    // The main track too.
    let main = assert_reversible(&mut SetTrackVolume::new(p.main_track, 4.0), &p);
    assert_eq!(main.main().unwrap().volume, 4.0);
}

#[test]
fn set_track_volume_rejects_bad_values_and_unknown_tracks() {
    let p = empty();
    let id = p.tracks[AUDIO].id;
    for bad in [-0.01, 4.01, f32::NAN, f32::INFINITY] {
        assert_eq!(
            SetTrackVolume::new(id, bad).changes(&p),
            Err(CommandError::InvalidValue),
            "{bad}"
        );
        assert_eq!(
            try_apply(&p, SetTrackVolume::new(id, bad)),
            Err(CommandError::InvalidValue)
        );
    }
    let missing = TrackId::new();
    assert_eq!(
        try_apply(&p, SetTrackVolume::new(missing, 1.0)),
        Err(CommandError::TrackNotFound(missing))
    );
    assert!(try_apply(&p, SetTrackVolume::new(id, 0.0)).is_ok());
}

#[test]
fn set_master_volume_is_reversible_and_checks_its_range() {
    let p = empty();
    let mut command = SetMasterVolume::new(0.8);
    assert_eq!(command.label(), HistoryLabel::SetMasterVolume);
    assert_eq!(command.changes(&p), Ok(true));
    let after = assert_reversible(&mut command, &p);
    assert_eq!(after.master_volume, 0.8);
    assert_eq!(SetMasterVolume::new(1.0).changes(&p), Ok(false));
    for bad in [-1.0, 4.5, f32::NAN] {
        assert_eq!(
            try_apply(&p, SetMasterVolume::new(bad)),
            Err(CommandError::InvalidValue)
        );
    }
}

#[test]
fn volume_drags_are_one_history_entry() {
    use crate::{Document, EditPhase};

    let p = empty();
    let id = p.tracks[AUDIO].id;
    let mut doc = Document::new(p.clone());
    for volume in [0.9, 0.7, 0.5] {
        doc.edit(EditPhase::Update, Box::new(SetTrackVolume::new(id, volume)))
            .unwrap();
    }
    doc.edit(EditPhase::Commit, Box::new(SetTrackVolume::new(id, 0.4)))
        .unwrap();
    for volume in [1.5, 2.0] {
        doc.edit(EditPhase::Update, Box::new(SetMasterVolume::new(volume)))
            .unwrap();
    }
    doc.edit(EditPhase::Commit, Box::new(SetMasterVolume::new(2.0)))
        .unwrap();
    assert_eq!(doc.history_len(), 2);
    assert_eq!(doc.project().track(id).unwrap().volume, 0.4);
    assert_eq!(doc.project().master_volume, 2.0);
    assert!(doc.undo());
    assert_eq!(doc.project().master_volume, 1.0);
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
}

#[test]
fn set_master_limiter_toggles_and_reverts() {
    let p = empty();
    assert!(p.master_limiter);
    let mut command = SetMasterLimiter::new(false);
    assert_eq!(command.label(), HistoryLabel::SetMasterLimiter);
    assert!(command.changes(&p));
    let after = assert_reversible(&mut command, &p);
    assert!(!after.master_limiter);
    assert!(!SetMasterLimiter::new(true).changes(&p));
}
