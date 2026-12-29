use super::super::testing::{answer, assert_names, catalog, document, edit};
use super::*;

fn look(doc: &Document, id: ClipId) -> Value {
    let answer = answer(&clips_answer(doc.project(), &json!({ "clipIds": [id] })).unwrap());
    answer["clips"][0].clone()
}

#[test]
fn a_property_without_a_time_holds_for_the_whole_clip() {
    let (mut doc, a, b) = document();
    let args = json!({
        "clipIds": [a], "positionX": 0.25, "scale": 1.5, "opacity": 0.5, "rotation": -90,
        "cropLeft": 0.1
    });
    assert!(edit(&mut doc, |p| set_property_edit(p, &args)).unwrap());
    assert_eq!(
        look(&doc, a),
        json!({ "clipId": a, "transform": {
            "positionX": 0.25, "scale": 1.5, "opacity": 0.5, "rotation": -90.0, "cropLeft": 0.1
        } })
    );
    assert_eq!(
        look(&doc, b),
        json!({ "clipId": b }),
        "defaults are left out"
    );
    // The same values again change nothing and record nothing.
    assert!(!edit(&mut doc, |p| set_property_edit(p, &args)).unwrap());
}

#[test]
fn values_with_a_time_become_keyframes() {
    let (mut doc, a, _) = document();
    let set = |doc: &mut Document, args: Value| edit(doc, |p| set_property_edit(p, &args));
    set(
        &mut doc,
        json!({ "clipIds": [a], "scale": 1, "positionY": 0, "atSec": 0, "easing": "easeInOut" }),
    )
    .unwrap();
    // 1.033 s is what the tools print for frame 31 of 30 fps.
    set(
        &mut doc,
        json!({ "clipIds": [a], "scale": 1.5, "positionY": 0.1, "atSec": 1.033 }),
    )
    .unwrap();
    // The second keyframe has no easing of its own, so it takes the one before it, as in the editor.
    assert_eq!(
        look(&doc, a)["keyframes"],
        json!({
            "scale": [
                { "atSec": 0.0, "scale": 1.0, "easing": "easeInOut" },
                { "atSec": 1.033, "scale": 1.5, "easing": "easeInOut" }
            ],
            "position": [
                { "atSec": 0.0, "positionX": 0.0, "positionY": 0.0, "easing": "easeInOut" },
                { "atSec": 1.033, "positionX": 0.0, "positionY": 0.1, "easing": "easeInOut" }
            ]
        })
    );
    let clip = find_clip(doc.project(), a).unwrap();
    let rate = doc.project().settings.frame_rate;
    assert_eq!(
        keyframe_times(clip, PropertyKey::Scale).unwrap(),
        [Time::ZERO, Time::from_frames(31, rate)]
    );
    // A static value would not be seen, so it is refused.
    assert_names(
        set(&mut doc, json!({ "clipIds": [a], "scale": 2 })),
        "atSec",
    );
}

#[test]
fn a_value_equal_to_the_curve_still_pins_a_keyframe() {
    let (mut doc, a, _) = document();
    for at in [0, 2] {
        let args = json!({ "clipIds": [a], "opacity": 1, "atSec": at });
        assert!(edit(&mut doc, |p| set_property_edit(p, &args)).unwrap());
    }
    let keys = look(&doc, a)["keyframes"]["opacity"].clone();
    assert_eq!(keys.as_array().unwrap().len(), 2);
}

#[test]
fn keyframes_reach_the_end_of_the_clip_and_no_further() {
    let (mut doc, a, _) = document();
    let at = |at: f64| json!({ "clipIds": [a], "opacity": 0, "atSec": at });
    assert!(edit(&mut doc, |p| set_property_edit(p, &at(5.0))).unwrap());
    assert_names(edit(&mut doc, |p| set_property_edit(p, &at(5.2))), "atSec");
}

#[test]
fn property_errors_name_the_key() {
    let (doc, a, _) = document();
    let try_set = |mut args: Value| {
        args["clipIds"] = json!([a]);
        set_property_edit(doc.project(), &args)
    };
    assert_names(try_set(json!({ "opacity": 1.5 })), "opacity");
    assert_names(try_set(json!({ "scale": 0 })), "scale");
    assert_names(try_set(json!({ "cropTop": "10%" })), "cropTop");
    assert_names(try_set(json!({ "scale": 1, "scaleX": 1 })), "scaleX");
    assert_names(try_set(json!({ "positionX": 1e300 })), "positionX");
    assert_names(
        try_set(json!({ "opacity": 1, "easing": "easeIn" })),
        "atSec",
    );
    assert_names(
        try_set(json!({ "opacity": 1, "atSec": 0, "easing": "bouncy" })),
        "easing",
    );
    assert_names(try_set(json!({ "atSec": 1 })), "positionX");
    assert_names(
        set_property_edit(doc.project(), &json!({ "opacity": 1 })),
        "clipIds",
    );
}

#[test]
fn keyframes_toggle_ease_and_go_away() {
    let (mut doc, a, _) = document();
    let args = |extra: Value| {
        let mut args = json!({ "clipIds": [a], "properties": ["rotation", "volume"] });
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        args
    };
    // A colour card has no volume: the property is skipped, not an error.
    for at in [1, 2] {
        let args = args(json!({ "atSec": at }));
        edit(&mut doc, |p| toggle_keyframe_edit(p, &args)).unwrap();
    }
    let easings = |doc: &Document| {
        look(doc, a)["keyframes"]["rotation"]
            .as_array()
            .unwrap()
            .iter()
            .map(|key| key["easing"].clone())
            .collect::<Vec<_>>()
    };
    edit(&mut doc, |p| {
        easing_edit(p, &args(json!({ "easing": "hold" })))
    })
    .unwrap();
    assert_eq!(easings(&doc), [json!("hold"), json!("hold")]);
    let bezier = json!({ "bezier": { "x1": 0.5, "y1": 0.0, "x2": 0.5, "y2": 1.0 } });
    let one = args(json!({ "atSec": 1, "easing": bezier }));
    edit(&mut doc, |p| easing_edit(p, &one)).unwrap();
    assert_eq!(easings(&doc), [bezier, json!("hold")]);

    assert_names(
        remove_keyframes_edit(doc.project(), &args(json!({ "atSec": 1.5 }))),
        "atSec",
    );
    let second = args(json!({ "atSec": 2 }));
    edit(&mut doc, |p| remove_keyframes_edit(p, &second)).unwrap();
    assert_eq!(easings(&doc).len(), 1);

    let all = json!({ "clipIds": [a] });
    edit(&mut doc, |p| clear_animation_edit(p, &all, Time::ZERO)).unwrap();
    assert_eq!(look(&doc, a), json!({ "clipId": a }));
    assert_names(
        clear_animation_edit(doc.project(), &all, Time::ZERO),
        "keyframes",
    );
    assert_names(
        toggle_keyframe_edit(
            doc.project(),
            &json!({ "clipIds": [a], "properties": ["blur"], "atSec": 0 }),
        ),
        "properties",
    );
}

#[test]
fn clip_animations_are_set_resized_and_cleared() {
    let (mut doc, a, _) = document();
    let catalog = catalog();
    let set =
        |doc: &mut Document, args: Value| edit(doc, |p| clip_animation_edit(p, &catalog, &args));
    set(
        &mut doc,
        json!({ "clipIds": [a], "slot": "in", "effectId": "fade-in", "durationSec": 0.4 }),
    )
    .unwrap();
    assert_eq!(
        look(&doc, a)["animations"],
        json!({ "in": { "effectId": "fade-in", "durationSec": 0.4 } })
    );
    let longer = json!({ "clipIds": [a], "slot": "in", "durationSec": 1 });
    edit(&mut doc, |_| animation_duration_edit(&longer)).unwrap();
    assert_eq!(look(&doc, a)["animations"]["in"]["durationSec"], 1.0);

    let clear = json!({ "clipIds": [a], "slot": "in" });
    assert_names(set(&mut doc, clear), "effectId");
    set(
        &mut doc,
        json!({ "clipIds": [a], "slot": "in", "effectId": null }),
    )
    .unwrap();
    assert_eq!(look(&doc, a), json!({ "clipId": a }));

    for (args, key) in [
        (json!({ "slot": "middle", "effectId": null }), "slot"),
        (json!({ "slot": "in", "effectId": "glow" }), "glow"),
        (
            json!({ "slot": "in", "effectId": "spin-out" }),
            "the in slot, only in: out",
        ),
        (json!({ "slot": "in", "effectId": "Fade In" }), "effectId"),
        (
            json!({ "slot": "in", "effectId": "fade-in", "durationSec": 0 }),
            "durationSec",
        ),
    ] {
        let mut args = args;
        args["clipIds"] = json!([a]);
        assert_names(set(&mut doc, args), key);
    }
}

#[test]
fn the_schema_offers_the_properties_there_are() {
    let tools = mcp::tools::all_tools();
    let tool = tools.iter().find(|t| t.name == "toggle_keyframe").unwrap();
    assert_eq!(
        tool.input_schema["properties"]["properties"]["items"]["enum"],
        json!(PROPERTIES.map(|(name, _)| name))
    );
}
