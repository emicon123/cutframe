use super::super::testing::{assert_names, document, edit};
use super::*;

fn add(doc: &mut Document, markers: Value) -> Result<Vec<Marker>, String> {
    let mut added = Vec::new();
    edit(doc, |project| {
        let (command, markers) = add_edit(project, &json!({ "markers": markers }))?;
        added = markers;
        Ok(command)
    })?;
    Ok(added)
}

/// Removes markers as the tool does, in one undo step.
fn clear(doc: &mut Document, args: Value) -> Result<(), String> {
    edit(doc, |project| {
        let ids = markers_to_clear(project, &args)?;
        Ok(clear_edit(&ids).expect("markers to remove"))
    })
    .map(drop)
}

fn labels(doc: &Document) -> Vec<&str> {
    let markers = &doc.project().markers;
    markers.iter().map(|m| m.label.as_str()).collect()
}

#[test]
fn a_list_of_markers_is_one_step_in_time_order() {
    let (mut doc, _, _) = document();
    let added = add(
        &mut doc,
        json!([
            { "atSec": 7.5, "label": " Short 1 end ", "color": "#22c55e" },
            { "atSec": 2.51, "label": "Short 1" },
            { "atSec": 10, "label": "The end" }
        ]),
    )
    .unwrap();
    assert_eq!(labels(&doc), ["Short 1", "Short 1 end", "The end"]);
    // The answer keeps the client's order; times are on frames.
    let answer = markers_json(&added);
    assert_eq!(answer["markers"][0]["label"], "Short 1 end");
    assert_eq!(answer["markers"][0]["color"], "#22c55eff");
    assert_eq!(answer["markers"][1]["atSec"], 2.5);
    assert_eq!(answer["markers"][1]["color"], "#f59e0bff");
    assert_eq!(answer["markers"][2]["atSec"], 10.0);
}

#[test]
fn a_bad_marker_is_named_and_none_is_added() {
    let (mut doc, _, _) = document();
    let good = json!({ "atSec": 1, "label": "ok" });
    assert_names(add(&mut doc, json!([])), "at least one");
    assert_names(add(&mut doc, json!("1 s")), "at least one");
    assert_names(add(&mut doc, json!([good, { "label": "x" }])), "markers[1]");
    assert_names(add(&mut doc, json!([{ "atSec": 1 }])), "label");
    for at in [-1.0, 10.5] {
        let late = json!([good, { "atSec": at, "label": "x" }]);
        assert_names(add(&mut doc, late), "outside the timeline (0 to 10 s)");
    }
    let red = json!([{ "atSec": 1, "label": "x", "color": "red" }]);
    assert_names(add(&mut doc, red), "colour");
    assert!(doc.project().markers.is_empty());
}

#[test]
fn clearing_takes_the_named_markers_or_all() {
    let (mut doc, _, _) = document();
    let added = add(
        &mut doc,
        json!([
            { "atSec": 1, "label": "a" }, { "atSec": 2, "label": "b" }, { "atSec": 3, "label": "c" }
        ]),
    )
    .unwrap();
    let id = added[1].id;
    clear(&mut doc, json!({ "markerIds": [id, id] })).unwrap();
    assert_eq!(labels(&doc), ["a", "c"]);

    assert_names(clear(&mut doc, json!({ "markerIds": [id] })), "not on");
    assert_names(clear(&mut doc, json!({ "markerIds": [] })), "leave it out");
    assert_eq!(labels(&doc), ["a", "c"]);

    clear(&mut doc, json!({})).unwrap();
    assert!(doc.project().markers.is_empty());
    // Nothing left: no edit.
    let none = markers_to_clear(doc.project(), &json!({})).unwrap();
    assert!(clear_edit(&none).is_none());
}
