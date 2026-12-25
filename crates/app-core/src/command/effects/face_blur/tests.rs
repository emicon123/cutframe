use super::*;
use crate::Document;
use crate::command::test_support::*;
use crate::props::Vec2;
use crate::time::{FrameRate, Time};
use crate::tracking::{ANALYSIS_STEP, RegionSample};

fn blur() -> EffectRef {
    EffectRef {
        id: PRIVACY_BLUR.parse().unwrap(),
        version: 1,
    }
}

fn mosaic() -> EffectSettings {
    EffectSettings {
        params: [
            ("mode".to_owned(), ParamValue::Choice("mosaic".to_owned())),
            ("strength".to_owned(), ParamValue::Number(0.06)),
        ]
        .into_iter()
        .collect(),
        ..EffectSettings::default()
    }
}

/// A face moving right over media `from..to` seconds.
fn face(from: f64, to: f64, y: f32) -> RegionTrack {
    let step = ANALYSIS_STEP.flicks();
    let (a, b) = (t(from).flicks(), t(to).flicks());
    RegionTrack {
        samples: (0..)
            .map(|k| a + k * step)
            .take_while(|&m| m <= b)
            .map(|m| RegionSample {
                time: Time(m),
                center: Vec2 {
                    x: 0.2 + 0.6 * (m - a) as f32 / (b - a) as f32,
                    y,
                },
                size: Vec2 { x: 0.1, y: 0.12 },
            })
            .collect(),
    }
}

fn options() -> KeyframeOptions {
    KeyframeOptions::for_rate(FrameRate::FPS_30)
}

/// Main: a 4 s clip of the 5 s video (media 0..4 s) and a colour card; an existing filter on the
/// video clip.
fn project() -> (Project, ClipId, ClipId) {
    let mut p = empty();
    let mut v = video(&p, 0.0, 4.0, 0.0);
    v.effects.push(EffectInstance::new(
        EffectInstanceId::new(),
        EffectRef {
            id: "warm-film".parse().unwrap(),
            version: 1,
        },
        &EffectSettings::default(),
    ));
    let v = p.push_clip(MAIN, v);
    let c = p.push_clip(MAIN, color(4.0, 2.0));
    assert_eq!(p.validate(), Ok(()));
    (p, v, c)
}

#[test]
fn apply_appends_one_keyframed_instance_per_visible_face() {
    let (p, v, _) = project();
    // Two faces in range, one entirely after the used source range (media 4..5 s).
    let tracks = vec![
        face(0.0, 4.0, 0.3),
        face(4.5, 5.0, 0.5),
        face(1.0, 2.0, 0.7),
    ];
    let mut command = AddFaceBlurs::new(v, blur(), mosaic(), tracks, options());
    let ids = command.instance_ids(&p);
    assert_eq!(ids.len(), 2);
    let after = assert_reversible(&mut command, &p);
    let effects = &clip(&after, v).effects;
    assert_eq!(effects.len(), 3, "the filter stays first");
    assert_eq!(effects[1].id, ids[0]);
    assert_eq!(effects[2].id, ids[1]);
    let first = &effects[1];
    assert_eq!(first.effect, blur());
    assert_eq!(
        first.params["mode"],
        Animated::constant(ParamValue::Choice("mosaic".into()))
    );
    assert!(first.params["center"].is_animated());
    assert!(first.params["width"].value == ParamValue::Number(0.15));
    assert_eq!(
        first.mix,
        Animated::constant(1.0),
        "visible over the whole clip"
    );
    // The second face is visible 1..2 s only: hold keys on mix.
    let second = &effects[2];
    assert!(second.mix.is_animated());
    assert_eq!(second.mix_at(t(0.5)), 0.0);
    assert_eq!(second.mix_at(t(1.5)), 1.0);
    assert_eq!(second.mix_at(t(3.0)), 0.0);
    match second.params["center"].at(t(1.5)) {
        ParamValue::Point(p) => assert!((p.x - 0.5).abs() < 0.01 && (p.y - 0.7).abs() < 1e-4),
        other => panic!("{other:?}"),
    }
}

#[test]
fn one_history_entry_and_redo_recreates_the_same_ids() {
    let (p, v, _) = project();
    let command = AddFaceBlurs::new(v, blur(), mosaic(), vec![face(0.0, 4.0, 0.3)], options());
    let ids = command.instance_ids(&p);
    let mut doc = Document::new(p.clone());
    doc.execute(Box::new(command)).unwrap();
    assert_eq!(doc.undo_label(), Some(HistoryLabel::BlurFaces));
    assert_eq!(doc.history_labels().count(), 1);
    let applied = doc.project().clone();
    assert_eq!(clip(&applied, v).effects[1].id, ids[0]);
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
    assert!(doc.redo());
    assert_eq!(doc.project(), &applied);
}

#[test]
fn errors_leave_the_project_unchanged() {
    let (mut p, v, c) = project();
    let tracks = || vec![face(0.0, 4.0, 0.3)];
    let run = |p: &Project, clip, tracks| {
        try_apply(
            p,
            AddFaceBlurs::new(clip, blur(), mosaic(), tracks, options()),
        )
    };
    let missing = ClipId::new();
    assert_eq!(
        run(&p, missing, tracks()).unwrap_err(),
        CommandError::ClipNotFound(missing)
    );
    assert_eq!(
        run(&p, c, tracks()).unwrap_err(),
        CommandError::InvalidValue
    );
    let broken = RegionTrack { samples: vec![] };
    assert_eq!(
        run(&p, v, vec![broken]).unwrap_err(),
        CommandError::InvalidValue
    );
    assert_eq!(
        run(&p, v, vec![face(4.5, 5.0, 0.5)]).unwrap_err(),
        CommandError::NothingToEdit
    );
    assert_eq!(run(&p, v, vec![]).unwrap_err(), CommandError::NothingToEdit);
    let other = EffectRef {
        id: "blur".parse().unwrap(),
        version: 1,
    };
    assert_eq!(
        try_apply(
            &p,
            AddFaceBlurs::new(v, other, mosaic(), tracks(), options())
        )
        .unwrap_err(),
        CommandError::InvalidValue
    );
    let nan = EffectSettings {
        params: [("strength".to_owned(), ParamValue::Number(f32::NAN))]
            .into_iter()
            .collect(),
        ..EffectSettings::default()
    };
    assert_eq!(
        try_apply(&p, AddFaceBlurs::new(v, blur(), nan, tracks(), options())).unwrap_err(),
        CommandError::InvalidValue
    );
    p.tracks[MAIN].locked = true;
    let main = p.tracks[MAIN].id;
    assert_eq!(
        run(&p, v, tracks()).unwrap_err(),
        CommandError::TrackLocked(main)
    );
}

#[test]
fn audio_only_and_photo_clips() {
    let mut p = empty();
    let s = p.push_clip(AUDIO, sound(&p, 0.0, 2.0, 0.0));
    let i = p.push_clip(MAIN, image(&p, 0.0, 3.0));
    let still = RegionTrack {
        samples: vec![RegionSample {
            time: Time::ZERO,
            center: Vec2 { x: 0.4, y: 0.4 },
            size: Vec2 { x: 0.2, y: 0.2 },
        }],
    };
    let run = |clip| {
        try_apply(
            &p,
            AddFaceBlurs::new(clip, blur(), mosaic(), vec![still.clone()], options()),
        )
    };
    assert_eq!(run(s).unwrap_err(), CommandError::InvalidValue);
    let after = run(i).unwrap();
    let instance = &clip(&after, i).effects[0];
    assert!(!instance.params["center"].is_animated());
    assert_eq!(
        instance.params["center"].value,
        ParamValue::Point(Vec2 { x: 0.4, y: 0.4 })
    );
}

#[test]
fn a_project_with_face_blurs_round_trips_through_json() {
    let (p, v, _) = project();
    let mut command = AddFaceBlurs::new(v, blur(), mosaic(), vec![face(1.0, 2.0, 0.3)], options());
    let mut after = p.clone();
    command.apply(&mut after).unwrap();
    let json = crate::serialization::to_json(&after);
    assert_eq!(crate::serialization::from_json(&json).unwrap(), after);
}

fn stored(p: &Project, kind: TrackedRegionKind, number: u32, y: f32) -> TrackedRegion {
    TrackedRegion {
        id: TrackedRegionId::new(),
        media: p.media[0].id,
        kind,
        number,
        name: None,
        track: face(1.0, 2.0, y),
    }
}

#[test]
fn chosen_regions_are_keyed_as_their_kind_asks_and_named() {
    let (p, v, _) = project();
    let one = stored(&p, TrackedRegionKind::Face, 1, 0.3);
    let object = stored(&p, TrackedRegionKind::Object, 1, 0.7);
    let blurs = |regions: &[&TrackedRegion]| {
        AddFaceBlurs::for_regions(v, blur(), mosaic(), regions, FrameRate::FPS_30)
    };
    assert_eq!(blurs(&[&one]).label(), HistoryLabel::BlurFaces);
    assert_eq!(
        blurs(&[&one, &object]).label(),
        HistoryLabel::BlurTrackedObject
    );
    let after = assert_reversible(&mut blurs(&[&one, &object]), &p);
    let effects = &clip(&after, v).effects;
    assert_eq!(effects.len(), 3);
    assert_eq!(effects[1].region, Some(one.id));
    // A face: the wide pad, and off while the face is not there.
    assert_eq!(effects[1].params["width"].value, ParamValue::Number(0.15));
    assert_eq!(effects[1].mix_at(t(3.0)), 0.0);
    // An object: the small pad, and held.
    match effects[2].params["width"].value {
        ParamValue::Number(w) => assert!((w - 0.11).abs() < 1e-5),
        ref other => panic!("{other:?}"),
    }
    assert_eq!(effects[2].mix_at(t(3.0)), 1.0);
}

#[test]
fn blurring_a_face_again_rewrites_its_blur() {
    let (p, v, _) = project();
    let one = stored(&p, TrackedRegionKind::Face, 1, 0.3);
    let two = stored(&p, TrackedRegionKind::Face, 2, 0.6);
    let run = |settings, regions: &[&TrackedRegion]| {
        AddFaceBlurs::for_regions(v, blur(), settings, regions, FrameRate::FPS_30)
    };
    let mut p = try_apply(&p, run(mosaic(), &[&one])).unwrap();
    let id = clip(&p, v).effects[1].id;
    for track in &mut p.tracks {
        for c in &mut track.clips {
            if let Some(effect) = c.effects.get_mut(1) {
                effect.enabled = false;
                effect.params.insert(
                    "feather".into(),
                    Animated::constant(ParamValue::Number(0.4)),
                );
            }
        }
    }
    let mut strong = mosaic();
    strong
        .params
        .insert("strength".into(), ParamValue::Number(0.1));
    let mut command = run(strong, &[&two, &one]);
    let ids = command.instance_ids(&p);
    let after = assert_reversible(&mut command, &p);
    let effects = &clip(&after, v).effects;
    assert_eq!(effects.len(), 3, "one new blur, one rewritten");
    assert_eq!((effects[1].id, ids[1]), (id, id));
    assert!(effects[1].enabled);
    assert_eq!(effects[1].params["strength"].value, ParamValue::Number(0.1));
    assert_eq!(effects[1].params["feather"].value, ParamValue::Number(0.4));
}

#[test]
fn more_than_eight_chosen_regions_are_refused() {
    let (p, v, _) = project();
    let regions: Vec<_> = (0..9)
        .map(|n| stored(&p, TrackedRegionKind::Face, n + 1, 0.1 * n as f32))
        .collect();
    let refs: Vec<&TrackedRegion> = regions.iter().collect();
    let run = |r: &[&TrackedRegion]| {
        try_apply(
            &p,
            AddFaceBlurs::for_regions(v, blur(), mosaic(), r, FrameRate::FPS_30),
        )
    };
    assert_eq!(run(&refs).unwrap_err(), CommandError::InvalidValue);
    assert!(run(&refs[..8]).is_ok());
}
