use super::*;
use crate::Document;
use crate::command::RemoveMedia;
use crate::command::test_support::*;
use crate::model::{Clip, ClipSource};
use crate::tracking::{RegionSample, RegionTrack};

/// A track of the 5 s video's region moving right over media `from..to` seconds.
fn track(from: f64, to: f64) -> RegionTrack {
    let step = S / 30;
    let (a, b) = (t(from).flicks(), t(to).flicks());
    RegionTrack {
        samples: (0..)
            .map(|k| a + k * step)
            .take_while(|&m| m <= b)
            .map(|m| RegionSample {
                time: Time(m),
                center: Vec2 {
                    x: 0.2 + 0.6 * (m - a) as f32 / (b - a) as f32,
                    y: 0.5,
                },
                size: Vec2 { x: 0.1, y: 0.1 },
            })
            .collect(),
    }
}

fn region(project: &Project, from: f64, to: f64) -> TrackedRegion {
    TrackedRegion {
        id: TrackedRegionId::new(),
        media: project.media[0].id,
        kind: TrackedRegionKind::Object,
        number: 0,
        name: None,
        track: track(from, to).thinned(0.0005, 0.002),
    }
}

/// Main: the 5 s video at 0..4 s; overlay: a colour card (the follower) at 1..3 s.
fn project() -> (Project, ClipId, ClipId) {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let f = p.push_clip(OVERLAY, color(1.0, 2.0));
    assert_eq!(p.validate(), Ok(()));
    (p, v, f)
}

fn with_region(p: &Project, from: f64, to: f64) -> (Project, TrackedRegionId) {
    let region = region(p, from, to);
    let id = region.id;
    let mut command = AddTrackedRegion::new(region);
    let after = assert_reversible(&mut command, p);
    (after, id)
}

#[test]
fn add_assigns_numbers_per_media_and_kind_and_undoes() {
    let (p, _, _) = project();
    let mut doc = Document::new(p.clone());
    let first = region(&p, 0.0, 4.0);
    let second = region(&p, 1.0, 2.0);
    doc.execute(Box::new(AddTrackedRegion::new(first.clone())))
        .unwrap();
    assert_eq!(doc.undo_label(), Some(HistoryLabel::TrackObject));
    doc.execute(Box::new(AddTrackedRegion::new(second.clone())))
        .unwrap();
    let numbers: Vec<u32> = doc
        .project()
        .tracked_regions
        .iter()
        .map(|r| r.number)
        .collect();
    assert_eq!(numbers, [1, 2]);
    assert_eq!(doc.project().validate(), Ok(()));
    assert!(doc.undo());
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
    assert!(doc.redo());
    assert_eq!(doc.project().tracked_regions[0].id, first.id);
    assert_eq!(doc.project().tracked_regions[0].number, 1);
}

#[test]
fn add_rejects_bad_media_tracks_and_duplicates() {
    let (p, _, _) = project();
    let mut bad = region(&p, 0.0, 1.0);
    bad.track.samples.clear();
    assert_eq!(
        try_apply(&p, AddTrackedRegion::new(bad)).unwrap_err(),
        CommandError::InvalidValue
    );
    let mut audio = region(&p, 0.0, 1.0);
    audio.media = p.media[1].id;
    assert_eq!(
        try_apply(&p, AddTrackedRegion::new(audio)).unwrap_err(),
        CommandError::InvalidValue
    );
    let mut unknown = region(&p, 0.0, 1.0);
    unknown.media = crate::media::MediaId::new();
    assert!(matches!(
        try_apply(&p, AddTrackedRegion::new(unknown)).unwrap_err(),
        CommandError::MediaNotFound(_)
    ));
    let (with, id) = with_region(&p, 0.0, 1.0);
    let again = TrackedRegion {
        id,
        ..region(&p, 0.0, 1.0)
    };
    assert_eq!(
        try_apply(&with, AddTrackedRegion::new(again)).unwrap_err(),
        CommandError::InvalidValue
    );
}

#[test]
fn rename_trims_resets_and_rejects() {
    let (p, _, _) = project();
    let (p, id) = with_region(&p, 0.0, 4.0);
    let renamed = assert_reversible(
        &mut RenameTrackedRegion::new(id, Some("  Plate ".into())),
        &p,
    );
    assert_eq!(renamed.tracked_regions[0].name.as_deref(), Some("Plate"));
    let reset = assert_reversible(
        &mut RenameTrackedRegion::new(id, Some("  ".into())),
        &renamed,
    );
    assert_eq!(reset.tracked_regions[0].name, None);
    assert_eq!(
        try_apply(&p, RenameTrackedRegion::new(id, None)).unwrap_err(),
        CommandError::NothingToEdit
    );
    assert_eq!(
        try_apply(&p, RenameTrackedRegion::new(id, Some("x".repeat(101)))).unwrap_err(),
        CommandError::InvalidValue
    );
    assert_eq!(
        try_apply(
            &p,
            RenameTrackedRegion::new(TrackedRegionId::new(), Some("a".into()))
        )
        .unwrap_err(),
        CommandError::InvalidValue
    );
}

#[test]
fn remove_restores_the_region_at_its_index() {
    let (p, _, _) = project();
    let (p, a) = with_region(&p, 0.0, 4.0);
    let (p, b) = with_region(&p, 1.0, 2.0);
    let removed = assert_reversible(&mut RemoveTrackedRegion::new(a), &p);
    assert_eq!(removed.tracked_regions.len(), 1);
    assert_eq!(removed.tracked_regions[0].id, b);
    assert_eq!(
        try_apply(&p, RemoveTrackedRegion::new(TrackedRegionId::new())).unwrap_err(),
        CommandError::InvalidValue
    );
}

#[test]
fn remove_media_takes_its_regions_and_undo_brings_them_back() {
    let mut p = empty();
    // A region of the video while no clip uses it.
    let (with, _) = with_region(&p, 0.0, 4.0);
    p = with;
    let removed = assert_reversible(&mut RemoveMedia::new(vec![p.media[0].id]), &p);
    assert!(removed.tracked_regions.is_empty());
}

#[test]
fn regions_of_clip_intersect_the_used_source_range() {
    let (p, v, _) = project();
    let (p, inside) = with_region(&p, 1.0, 2.0);
    let (p, _after) = with_region(&p, 4.5, 5.0);
    let clip = crate::command::test_support::clip(&p, v);
    let ids: Vec<TrackedRegionId> = p.regions_of_clip(clip).map(|r| r.id).collect();
    assert_eq!(ids, [inside]);
}

#[test]
fn follow_keys_the_followers_position_in_one_undoable_step() {
    let (p, v, f) = project();
    let (p, id) = with_region(&p, 0.0, 4.0);
    let catalog = Arc::new(EffectCatalog::default());
    let mut command = FollowTrackedRegion::new(f, v, id, t(2.0), Arc::clone(&catalog));
    assert_eq!(command.label(), HistoryLabel::FollowObject);
    let after = assert_reversible(&mut command, &p);
    let position = &clip(&after, f).visual.as_ref().unwrap().position;
    assert!(position.keyframes.len() >= 2);
    // The anchor keeps the position (0, 0) at the playhead (local 1 s).
    let anchor = position.at(t(1.0));
    assert!(
        anchor.x.abs() < 0.002 && anchor.y.abs() < 0.002,
        "{anchor:?}"
    );
    let first = position.keyframes.first().unwrap().value;
    let last = position.keyframes.last().unwrap().value;
    assert!(last.x > first.x + 0.2, "{first:?} {last:?}");
}

#[test]
fn follow_errors_leave_the_project_unchanged() {
    let (p, v, f) = project();
    let (mut p, id) = with_region(&p, 0.0, 4.0);
    let catalog = Arc::new(EffectCatalog::default());
    let follow = |follower, source, region| {
        FollowTrackedRegion::new(follower, source, region, t(2.0), Arc::clone(&catalog))
    };
    assert_eq!(
        try_apply(&p, follow(v, v, id)).unwrap_err(),
        CommandError::InvalidValue
    );
    assert_eq!(
        try_apply(&p, follow(f, v, TrackedRegionId::new())).unwrap_err(),
        CommandError::InvalidValue
    );
    assert!(matches!(
        try_apply(&p, follow(ClipId::new(), v, id)).unwrap_err(),
        CommandError::ClipNotFound(_)
    ));
    // The follower is the colour card; the source a card has no regions.
    assert_eq!(
        try_apply(&p, follow(v, f, id)).unwrap_err(),
        CommandError::InvalidValue
    );
    p.tracks[OVERLAY].locked = true;
    assert!(matches!(
        try_apply(&p, follow(f, v, id)).unwrap_err(),
        CommandError::TrackLocked(_)
    ));
}

#[test]
fn validate_rejects_each_broken_region_invariant() {
    let (p, _, _) = project();
    let (p, _) = with_region(&p, 0.0, 4.0);
    let broken: Vec<fn(&mut Project)> = vec![
        |p| p.tracked_regions[0].number = 0,
        |p| p.tracked_regions[0].name = Some(" padded".into()),
        |p| p.tracked_regions[0].name = Some(String::new()),
        |p| p.tracked_regions[0].media = p.media[2].id,
        |p| p.tracked_regions[0].track.samples.clear(),
        |p| {
            let copy = p.tracked_regions[0].clone();
            p.tracked_regions.push(copy);
        },
        |p| {
            let mut copy = p.tracked_regions[0].clone();
            copy.id = TrackedRegionId::new();
            p.tracked_regions.push(copy);
        },
    ];
    for (i, edit) in broken.into_iter().enumerate() {
        let mut q = p.clone();
        edit(&mut q);
        assert!(
            matches!(
                q.validate(),
                Err(crate::validate::ValidationError::TrackedRegion(_))
            ),
            "case {i}"
        );
    }
}

#[test]
fn a_freeze_frame_has_no_regions() {
    let (p, v, _) = project();
    let (p, _) = with_region(&p, 0.0, 4.0);
    let mut freeze: Clip = clip(&p, v).clone();
    freeze.source = crate::model::ClipSource::Freeze {
        media: p.media[0].id,
        source_time: t(1.0),
    };
    assert_eq!(p.regions_of_clip(&freeze).count(), 0);
}

fn found(p: &Project, tracks: Vec<RegionTrack>) -> AddFoundFaces {
    AddFoundFaces::new(p.media[0].id, tracks)
}

/// `track` at another height.
fn at_y(mut track: RegionTrack, y: f32) -> RegionTrack {
    for sample in &mut track.samples {
        sample.center.y = y;
    }
    track
}

#[test]
fn found_faces_are_stored_once_in_one_step_and_keep_their_names() {
    let (p, v, _) = project();
    let faces = vec![at_y(track(0.0, 4.0), 0.3), at_y(track(1.0, 3.0), 0.8)];
    let mut command = found(&p, faces.clone());
    let outcome = command.outcome(&p);
    assert_eq!((outcome.regions.len(), outcome.added), (2, 2));
    let mut p = assert_reversible(&mut command, &p);
    assert_eq!(p.validate(), Ok(()));
    let ids: Vec<_> = p.tracked_regions.iter().map(|r| r.id).collect();
    assert_eq!(ids, outcome.regions, "the ids of the report");
    assert_eq!(
        p.tracked_regions
            .iter()
            .map(|r| r.number)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(p.regions_of_clip(clip(&p, v)).count(), 2);

    // Again: nothing to store, the same regions reported, the name kept.
    p.tracked_regions[1].name = Some("Ola".into());
    let again = found(&p, faces);
    assert_eq!(again.outcome(&p).regions, ids);
    assert_eq!(
        try_apply(&p, again).unwrap_err(),
        CommandError::NothingToEdit
    );

    // A longer look at the second face and a third one: one grows, one is added.
    let more = vec![at_y(track(1.0, 3.0), 0.8), at_y(track(0.0, 2.0), 0.55)];
    let mut longer = more.clone();
    let mut tail = longer[0].samples.clone();
    for s in &mut tail {
        s.time = s.time + t(2.0) + Time(S / 30);
    }
    longer[0].samples.extend(tail);
    let after = assert_reversible(&mut found(&p, longer), &p);
    assert_eq!(after.validate(), Ok(()));
    assert_eq!(after.tracked_regions.len(), 3);
    let ola = &after.tracked_regions[1];
    assert_eq!((ola.name.as_deref(), ola.number), (Some("Ola"), 2));
    assert!(ola.track.span().1 > t(4.9));
    assert_eq!(after.tracked_regions[2].number, 3);
}

#[test]
fn found_faces_stop_at_the_project_limit() {
    let (mut p, _, _) = project();
    for n in 1..MAX_TRACKED_REGIONS as u32 {
        p.tracked_regions.push(TrackedRegion {
            number: n,
            ..region(&p, 0.0, 1.0)
        });
    }
    let command = found(
        &p,
        vec![at_y(track(0.0, 4.0), 0.3), at_y(track(1.0, 3.0), 0.8)],
    );
    let outcome = command.outcome(&p);
    assert_eq!((outcome.added, outcome.skipped), (1, 1));
    let after = try_apply(&p, command).unwrap();
    assert_eq!(after.validate(), Ok(()));
}

#[test]
fn faces_belong_to_photos_and_freeze_frames_but_one_frame_faces_not_to_videos() {
    let (mut p, v, _) = project();
    let one = |time: f64| RegionTrack {
        samples: vec![RegionSample {
            time: t(time),
            center: Vec2 { x: 0.5, y: 0.5 },
            size: Vec2 { x: 0.1, y: 0.1 },
        }],
    };
    found(&p, vec![at_y(track(0.0, 2.0), 0.3), one(3.0)])
        .apply(&mut p)
        .unwrap();
    let ids: Vec<_> = p.tracked_regions.iter().map(|r| r.id).collect();
    let of = |p: &Project, c: &Clip| p.regions_of_clip(c).map(|r| r.id).collect::<Vec<_>>();
    assert_eq!(of(&p, clip(&p, v)), [ids[0]], "not the one-frame face");
    let mut freeze = clip(&p, v).clone();
    for (seconds, expected) in [(1.0, vec![ids[0]]), (3.02, vec![ids[1]]), (2.5, vec![])] {
        freeze.source = ClipSource::Freeze {
            media: p.media[0].id,
            source_time: t(seconds),
        };
        assert_eq!(of(&p, &freeze), expected, "{seconds}");
    }

    let photo = crate::media::samples::image(2);
    let id = photo.id;
    p.media.push(photo);
    AddFoundFaces::new(id, vec![one(0.0)])
        .apply(&mut p)
        .unwrap();
    assert_eq!(p.validate(), Ok(()));
    let mut still = clip(&p, v).clone();
    still.source = ClipSource::media_at(id, Time::ZERO);
    assert_eq!(of(&p, &still).len(), 1);
}
