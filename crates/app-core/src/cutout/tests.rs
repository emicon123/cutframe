use super::*;
use crate::command::test_support::*;
use crate::command::{AddTrackedRegion, CombineClips, Command};
use crate::media::samples;
use crate::model::ClipId;
use crate::time::Time;
use crate::tracking::{RegionSample, RegionTrack, TrackedRegion};
use crate::validate::ValidationError;

fn mark(x: f32, y: f32) -> CutoutMark {
    CutoutMark {
        at: Vec2 { x, y },
        keep: true,
    }
}

fn region(project: &Project, kind: TrackedRegionKind) -> TrackedRegion {
    let sample = |k| RegionSample {
        time: Time(k * S),
        center: Vec2 { x: 0.5, y: 0.5 },
        size: Vec2 { x: 0.2, y: 0.4 },
    };
    TrackedRegion {
        id: TrackedRegionId::new(),
        media: project.media[0].id,
        kind,
        number: 0,
        name: None,
        track: RegionTrack {
            samples: (0..5).map(sample).collect(),
        },
    }
}

/// Main: the 5 s video at 0..4 s that cuts out the returned region.
fn project() -> (Project, ClipId, TrackedRegionId) {
    let mut p = empty();
    let clip = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let region = region(&p, TrackedRegionKind::Object);
    let id = region.id;
    AddTrackedRegion::new(region).apply(&mut p).unwrap();
    set(&mut p, object(id, vec![mark(0.5, 0.5)]));
    assert_eq!(p.validate(), Ok(()));
    (p, clip, id)
}

fn object(region: TrackedRegionId, marks: Vec<CutoutMark>) -> CutoutSubject {
    CutoutSubject::Object { region, marks }
}

/// Sets the subject of the first main clip without checks.
fn set(project: &mut Project, subject: CutoutSubject) {
    let clip = &mut project.tracks[MAIN].clips[0];
    clip.visual.as_mut().unwrap().cutout = subject;
}

#[test]
fn people_are_left_out_of_the_file_and_objects_are_tagged() {
    let json = |s: &CutoutSubject| serde_json::to_value(s).unwrap();
    let props = serde_json::to_value(crate::VisualProps::default()).unwrap();
    assert!(props.get("cutout").is_none());
    let id = TrackedRegionId::NIL;
    assert_eq!(
        json(&object(id, vec![])),
        serde_json::json!({ "kind": "object", "region": id })
    );
    let subject = object(id, vec![mark(0.5, -0.25)]);
    assert_eq!(
        json(&subject)["marks"],
        serde_json::json!([{ "at": { "x": 0.5, "y": -0.25 }, "keep": true }])
    );
    let read: CutoutSubject = serde_json::from_value(json(&subject)).unwrap();
    assert_eq!(read, subject);
    let people: CutoutSubject =
        serde_json::from_value(serde_json::json!({ "kind": "people" })).unwrap();
    assert!(people.is_people());
}

#[test]
fn validate_rejects_each_broken_cutout_invariant() {
    let (p, clip, id) = project();
    type Break = Box<dyn Fn(&mut Project)>;
    let broken: Vec<(&str, Break)> = vec![
        (
            "unknown region",
            Box::new(|p| set(p, object(TrackedRegionId::new(), vec![]))),
        ),
        (
            "a face",
            Box::new(|p| p.tracked_regions[0].kind = TrackedRegionKind::Face),
        ),
        (
            "a region of another video",
            Box::new(|p| {
                let other = samples::video(7);
                p.tracked_regions[0].media = other.id;
                p.media.push(other);
            }),
        ),
        (
            "too many marks",
            Box::new(move |p| set(p, object(id, vec![mark(0.0, 0.0); MAX_CUTOUT_MARKS + 1]))),
        ),
        (
            "a mark too far away",
            Box::new(move |p| set(p, object(id, vec![mark(2.01, 0.0)]))),
        ),
        (
            "a mark that is not a number",
            Box::new(move |p| set(p, object(id, vec![mark(0.0, f32::NAN)]))),
        ),
        (
            "a colour card",
            Box::new(|p| {
                let card = &mut p.tracks[MAIN].clips[0];
                card.source = color(0.0, 1.0).source.clone();
                card.audio = None;
            }),
        ),
        (
            "a looping sticker",
            Box::new(|p| {
                p.media[0].info.animated = true;
                p.media[0].info.audio.clear();
                let clip = &mut p.tracks[MAIN].clips[0];
                clip.audio = None;
                if let ClipSource::Media { loop_len, .. } = &mut clip.source {
                    *loop_len = Some(t(1.0));
                }
            }),
        ),
    ];
    for (name, edit) in broken {
        let mut q = p.clone();
        edit(&mut q);
        assert_eq!(q.validate(), Err(ValidationError::Cutout(clip)), "{name}");
    }

    let mut limits = p.clone();
    let corners = [mark(-1.0, -1.0), mark(2.0, 2.0)];
    set(
        &mut limits,
        object(id, corners.repeat(MAX_CUTOUT_MARKS / 2)),
    );
    assert_eq!(limits.validate(), Ok(()));
    // A freeze frame of the video may show the object too.
    let freeze = &mut limits.tracks[MAIN].clips[0];
    freeze.audio = None;
    freeze.source = ClipSource::Freeze {
        media: p.media[0].id,
        source_time: t(1.0),
    };
    assert_eq!(limits.validate(), Ok(()));
}

#[test]
fn a_region_used_inside_a_compound_is_in_use_and_its_cutout_is_checked() {
    let (mut p, clip, id) = project();
    assert!(p.region_in_use(id));
    assert!(!p.region_in_use(TrackedRegionId::new()));
    CombineClips::new(vec![clip], "Compound")
        .apply(&mut p)
        .unwrap();
    assert_eq!(p.validate(), Ok(()));
    assert!(p.clips().all(|c| c.cutout_region().is_none()));
    assert!(p.region_in_use(id));
    p.tracked_regions.clear();
    assert_eq!(p.validate(), Err(ValidationError::Cutout(clip)));
}
