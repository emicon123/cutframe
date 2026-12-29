use std::sync::Arc;

use super::*;
use crate::command::test_support::*;
use crate::command::{RelinkMedia, RemoveMedia};
use crate::media::{MediaId, samples};
use crate::removal::{TilePath, TileStep};
use crate::time::Time;
use crate::tracking::TrackedRegionId;

fn clip_of(p: &mut Project) -> ClipId {
    let clip = video(p, 0.0, 3.0, 0.0);
    p.push_clip(MAIN, clip)
}

fn patch(n: u8) -> MediaAsset {
    let mut asset = samples::video(n);
    asset.id = MediaId::new();
    asset
}

fn removal(p: &Project, patch: &MediaAsset, region: TrackedRegionId) -> ObjectRemoval {
    ObjectRemoval {
        id: ObjectRemovalId::new(),
        media: p.media[0].id,
        source_hash: p.media[0].fingerprint.hash.clone(),
        region,
        name: None,
        number: 1,
        patch: patch.id,
        start: Time::ZERO,
        end: Time::from_seconds(3),
        picture: (1920, 1080),
        tile: (200, 100),
        path: Arc::new(TilePath(vec![
            TileStep {
                time: Time::ZERO,
                x: 16,
                y: 32,
            },
            TileStep {
                time: Time::from_seconds(1),
                x: 32,
                y: 32,
            },
        ])),
    }
}

fn shown(p: &Project) -> Vec<ObjectRemovalId> {
    let clip = &p.tracks[MAIN].clips[0];
    p.removals_of(clip).map(|r| r.id).collect()
}

fn removed() -> (Project, ClipId, ObjectRemoval) {
    let mut p = empty();
    let clip = clip_of(&mut p);
    let patch = patch(40);
    let made = removal(&p, &patch, TrackedRegionId::new());
    let after = assert_reversible(&mut RemoveObject::new(clip, made.clone(), patch), &p);
    (after, clip, made)
}

#[test]
fn a_removal_brings_its_patch_and_is_shown() {
    let (p, _, made) = removed();
    assert_eq!(shown(&p), [made.id]);
    assert!(p.is_patch(made.patch));
    assert_eq!(p.validate(), Ok(()));
    let used = p.media_in(Time::ZERO, Time::from_seconds(1));
    assert_eq!(used, [made.media, made.patch], "an export needs the patch");
    assert_eq!(made.path.at(Time::from_flicks(5)), (16, 32));
    assert_eq!(made.path.at(Time::from_seconds(2)), (32, 32));
}

#[test]
fn removing_the_same_object_again_replaces_it_on_the_clip() {
    let (p, clip, first) = removed();
    let other = patch(41);
    let again = removal(&p, &other, first.region);
    let after = assert_reversible(&mut RemoveObject::new(clip, again.clone(), other), &p);
    assert_eq!(shown(&after), [again.id]);
    let other = patch(42);
    let second = removal(&after, &other, TrackedRegionId::new());
    let both = assert_reversible(&mut RemoveObject::new(clip, second.clone(), other), &after);
    assert_eq!(shown(&both), [again.id, second.id]);
}

#[test]
fn the_object_can_be_shown_and_removed_again() {
    let (p, clip, made) = removed();
    let off = assert_reversible(&mut ShowObjectRemoval::new(clip, made.id, false), &p);
    assert!(shown(&off).is_empty());
    assert!(off.object_removal(made.id).is_some());
    let on = assert_reversible(&mut ShowObjectRemoval::new(clip, made.id, true), &off);
    assert_eq!(shown(&on), [made.id]);
    let same = try_apply(&on, ShowObjectRemoval::new(clip, made.id, true));
    assert_eq!(same, Err(CommandError::NothingToEdit));
    let unknown = ShowObjectRemoval::new(clip, ObjectRemovalId::new(), true);
    assert_eq!(try_apply(&on, unknown), Err(CommandError::InvalidValue));
}

#[test]
fn another_video_file_does_not_get_the_patch() {
    let (p, _, _) = removed();
    let mut asset = p.media[0].clone();
    asset.fingerprint.hash = "ff".repeat(16);
    let after = assert_reversible(&mut RelinkMedia::new(asset), &p);
    assert!(shown(&after).is_empty());
}

#[test]
fn the_patch_goes_only_with_its_video() {
    let (mut p, _, made) = removed();
    let alone = RemoveMedia::new(vec![made.patch]);
    assert_eq!(
        try_apply(&p, alone),
        Err(CommandError::MediaInUse(made.patch))
    );
    p.tracks[MAIN].clips.clear();
    let after = assert_reversible(&mut RemoveMedia::new(vec![made.media]), &p);
    assert!(after.object_removals.is_empty());
    assert!(after.media_asset(made.patch).is_none());
}

#[test]
fn wrong_removals_are_refused() {
    let mut p = empty();
    let clip = clip_of(&mut p);
    let asset = patch(40);
    let good = removal(&p, &asset, TrackedRegionId::new());
    let refused = |change: &dyn Fn(&mut ObjectRemoval)| {
        let mut bad = good.clone();
        change(&mut bad);
        let result = try_apply(&p, RemoveObject::new(clip, bad, asset.clone()));
        assert_eq!(result, Err(CommandError::InvalidValue));
    };
    refused(&|r| r.end = r.start);
    refused(&|r| r.tile = (0, 10));
    refused(&|r| r.tile = (1910, 10));
    refused(&|r| r.path = Arc::new(TilePath(Vec::new())));
    refused(&|r| r.media = p.media[2].id);
    refused(&|r| r.patch = MediaId::new());
}

#[test]
fn a_clip_is_offered_the_newest_removal_of_each_object() {
    let (p, clip, first) = removed();
    let list = |p: &Project| -> Vec<(ObjectRemovalId, bool)> {
        let (_, clip) = p.clip(clip).unwrap();
        let found = p.removals_for(clip);
        found.into_iter().map(|(r, on)| (r.id, on)).collect()
    };
    let other = patch(41);
    let again = removal(&p, &other, first.region);
    let p = assert_reversible(&mut RemoveObject::new(clip, again.clone(), other), &p);
    assert_eq!(list(&p), [(again.id, true)]);
    let off = assert_reversible(&mut ShowObjectRemoval::new(clip, again.id, false), &p);
    assert_eq!(list(&off), [(again.id, false)]);
    let old = assert_reversible(&mut ShowObjectRemoval::new(clip, first.id, true), &off);
    assert_eq!(list(&old), [(first.id, true)], "what shows comes first");
}
