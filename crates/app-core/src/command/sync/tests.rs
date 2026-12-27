use super::*;
use crate::command::test_support::*;
use crate::model::TrackKind;

/// The camera's clip on the main track from 0, a recording of it on the audio track.
fn scene(recording_at: f64) -> (Project, ClipId, ClipId) {
    let mut p = empty();
    let camera = video(&p, 0.0, 5.0, 0.0);
    let camera = p.push_clip(MAIN, camera);
    let recording = sound(&p, recording_at, 5.0, 0.0);
    let recording = p.push_clip(AUDIO, recording);
    (p, camera, recording)
}

fn to(clip: ClipId, fixed: ClipId, offset: f64) -> SyncTo {
    SyncTo {
        clip,
        fixed,
        offset: t(offset),
    }
}

#[test]
fn a_clip_goes_to_its_offset_from_the_one_that_stays() {
    let (p, camera, recording) = scene(20.0);
    let next = assert_reversible(&mut SyncClips::new(vec![to(recording, camera, 1.25)]), &p);
    let clip = next.clip(recording).unwrap().1;
    assert_eq!((clip.start, clip.duration), (t(1.25), t(5.0)));
    assert_eq!(next.tracks[MAIN], p.tracks[MAIN]);
}

#[test]
fn a_recording_that_began_first_loses_what_lies_before_the_timeline() {
    let (mut p, camera, recording) = scene(20.0);
    p.tracks[AUDIO].clips[0].audio.as_mut().unwrap().fade_in = t(4.0);
    let next = assert_reversible(&mut SyncClips::new(vec![to(recording, camera, -1.5)]), &p);
    let clip = next.clip(recording).unwrap().1;
    assert_eq!((clip.start, clip.duration), (Time::ZERO, t(3.5)));
    assert_eq!(clip.source_in(), t(1.5));
    assert_eq!(clip.audio.as_ref().unwrap().fade_in, t(3.5));
}

#[test]
fn linked_clips_move_along_and_nothing_ends_before_the_timeline() {
    let (mut p, camera, recording) = scene(20.0);
    let overlay = p.push_clip(OVERLAY, color(18.0, 1.0));
    link(&mut p, &[recording, overlay]);
    let next = assert_reversible(&mut SyncClips::new(vec![to(recording, camera, 2.0)]), &p);
    assert_eq!(next.clip(overlay).unwrap().1.start, Time::ZERO);
    let gone = try_apply(&p, SyncClips::new(vec![to(recording, camera, 1.0)]));
    assert_eq!(gone, Err(CommandError::InvalidValue));
}

#[test]
fn a_clip_without_room_goes_to_a_new_track() {
    let (mut p, camera, recording) = scene(20.0);
    let music = sound(&p, 0.0, 5.0, 0.0);
    let music = p.push_clip(AUDIO, music);
    let next = assert_reversible(&mut SyncClips::new(vec![to(recording, camera, 0.5)]), &p);
    assert_eq!(next.tracks.len(), p.tracks.len() + 1);
    let (track, clip) = next.clip(recording).unwrap();
    assert_eq!(next.tracks[track].kind, TrackKind::Audio);
    assert_eq!(clip.start, t(0.5));
    assert_eq!(next.clip(music).unwrap().1.start, Time::ZERO);
}

#[test]
fn two_takes_that_change_places_need_no_new_track() {
    let (mut p, camera, first) = scene(20.0);
    let second = sound(&p, 30.0, 5.0, 0.0);
    let second = p.push_clip(AUDIO, second);
    let places = vec![to(first, camera, 30.0), to(second, camera, 20.0)];
    let next = assert_reversible(&mut SyncClips::new(places), &p);
    assert_eq!(next.tracks.len(), p.tracks.len());
    assert_eq!(next.tracks[AUDIO].clips[0].id, second);
}

#[test]
fn clips_in_sync_and_locked_ones_stay() {
    let (mut p, camera, recording) = scene(20.0);
    let there = SyncClips::new(vec![to(recording, camera, 20.0002)]);
    assert_eq!(try_apply(&p, there), Err(CommandError::NothingToEdit));
    p.tracks[AUDIO].locked = true;
    let locked = try_apply(&p, SyncClips::new(vec![to(recording, camera, 1.0)]));
    assert_eq!(locked, Err(CommandError::TrackLocked(p.tracks[AUDIO].id)));
}

#[test]
fn main_track_clips_stay_and_the_rest_moves() {
    let (mut p, camera, recording) = scene(20.0);
    let plan = SyncPlan {
        fixed: vec![camera],
        moving: vec![recording],
    };
    assert_eq!(sync_plan(&p, &[recording, camera]), Ok(plan.clone()));
    // A silent clip in the selection does not matter.
    let card = p.push_clip(OVERLAY, color(0.0, 1.0));
    assert_eq!(sync_plan(&p, &[card, recording, camera]), Ok(plan));
    let silent = sync_plan(&p, &[card, camera]);
    assert_eq!(silent, Err(CommandError::NothingToEdit));
}

#[test]
fn a_camera_with_detached_sound_stays_and_is_heard_through_it() {
    let (mut p, camera, recording) = scene(20.0);
    let detached = sound(&p, 0.0, 5.0, 0.0);
    let detached = p.push_clip(AUDIO, detached);
    p.tracks[MAIN].clips[0].audio = None;
    link(&mut p, &[camera, detached]);
    let plan = sync_plan(&p, &[camera, recording]).unwrap();
    assert_eq!((plan.fixed, plan.moving), (vec![detached], vec![recording]));
    // On its own it has nothing to be in sync with.
    let alone = sync_plan(&p, &[camera, detached]);
    assert_eq!(alone, Err(CommandError::NothingToEdit));
}

#[test]
fn off_the_main_track_a_locked_clip_stays_else_the_longest() {
    let mut p = empty();
    let long = video(&p, 0.0, 5.0, 0.0);
    let long = p.push_clip(OVERLAY, long);
    let short = sound(&p, 9.0, 3.0, 0.0);
    let short = p.push_clip(AUDIO, short);
    let plan = |p: &Project| {
        let plan = sync_plan(p, &[short, long]).unwrap();
        (plan.fixed, plan.moving)
    };
    assert_eq!(plan(&p), (vec![long], vec![short]));
    p.tracks[AUDIO].locked = true;
    assert_eq!(plan(&p), (vec![short], vec![long]));
    p.tracks[OVERLAY].locked = true;
    let both = sync_plan(&p, &[short, long]);
    assert_eq!(both, Err(CommandError::NothingToEdit));
}
