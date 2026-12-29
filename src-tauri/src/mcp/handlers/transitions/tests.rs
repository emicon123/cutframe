use super::super::testing::{assert_names, catalog, document, edit};
use super::*;

/// Sets a transition as the tool does; returns which clips it applied to.
fn set(doc: &mut Document, clips: &[ClipId], args: Value) -> Result<Targets, String> {
    let catalog = catalog();
    let mut targets = Targets::default();
    edit_document(doc, |project| {
        let (command, split) = transition_edit(project, &catalog, clips.to_vec(), &args)?;
        targets = split;
        Ok(command)
    })?;
    Ok(targets)
}

fn after(doc: &Document, clip: ClipId) -> Value {
    transition_json(transition_of(doc.project(), clip).unwrap())
}

#[test]
fn a_transition_goes_on_the_cut_and_the_last_clip_is_skipped() {
    let (mut doc, a, b) = document();
    let args = json!({ "effectId": "cross-dissolve", "durationSec": 1 });
    let targets = set(&mut doc, &[a, b], args).unwrap();
    assert_eq!(
        targets,
        Targets {
            applied: vec![a],
            skipped: vec![b]
        }
    );
    assert_eq!(
        after(&doc, a),
        json!({ "effectId": "cross-dissolve", "durationSec": 1.0, "params": {} })
    );
    // Nothing to do is an answer, not an error, and not an undo step.
    let steps = doc.history_len();
    let targets = set(&mut doc, &[b], json!({ "effectId": "cross-dissolve" })).unwrap();
    assert_eq!((targets.applied.len(), targets.skipped), (0, vec![b]));
    assert_eq!(doc.history_len(), steps);

    let targets = set(&mut doc, &[a, b], json!({ "effectId": null })).unwrap();
    assert_eq!(targets.applied, [a]);
    assert_names(transition_of(doc.project(), a).map(|_| ()), "no transition");
}

#[test]
fn length_and_parameters_change_one_by_one() {
    let (mut doc, a, _) = document();
    let args = json!({ "effectId": "glitch", "params": { "strength": 0.25 } });
    set(&mut doc, &[a], args).unwrap();
    assert_eq!(after(&doc, a)["params"], json!({ "strength": 0.25 }));

    let catalog = catalog();
    let param = json!({ "param": "strength", "value": 0.75 });
    edit(&mut doc, |p| param_edit(p, &catalog, a, &param)).unwrap();
    assert_eq!(after(&doc, a)["params"], json!({ "strength": 0.75 }));
    for (args, key) in [
        (json!({ "param": "strength", "value": "much" }), "strength"),
        (json!({ "param": "strength", "value": 900 }), "strength"),
        (json!({ "param": "colour", "value": 1 }), "colour"),
        (json!({ "param": "strength" }), "value"),
    ] {
        assert_names(param_edit(doc.project(), &catalog, a, &args), key);
    }
}

#[test]
fn transition_errors_name_the_key() {
    let (mut doc, a, _) = document();
    for (args, key) in [
        (json!({}), "effectId"),
        (json!({ "effectId": "glow" }), "glow"),
        (
            json!({ "effectId": "wipe", "durationSec": 0 }),
            "durationSec",
        ),
        (json!({ "effectId": null, "params": {} }), "params"),
        (json!({ "effectId": "wipe", "params": { "x": 1 } }), "x"),
    ] {
        assert_names(set(&mut doc, &[a], args), key);
    }
    assert_names(
        set(&mut doc, &[ClipId::new()], json!({ "effectId": "wipe" })),
        "not in the project",
    );
}

#[test]
fn all_cuts_of_a_track_are_one_step() {
    let (mut doc, a, b) = document();
    edit(&mut doc, |project| {
        structure_card(project, json!({ "color": "#00ff00" }))
    })
    .unwrap();
    let clips = clips_before_cuts(doc.project(), &json!({})).unwrap();
    assert_eq!(clips, [a, b]);
    let steps = doc.history_len();
    set(&mut doc, &clips, json!({ "effectId": "fade-black" })).unwrap();
    assert_eq!(doc.history_len(), steps + 1);
    assert_eq!(after(&doc, a), after(&doc, b));

    let audio = doc
        .project()
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Audio)
        .unwrap();
    assert_names(
        clips_before_cuts(doc.project(), &json!({ "trackId": audio.id })),
        "no cuts",
    );
}

fn structure_card(project: &Project, args: Value) -> Result<Box<dyn Command>, String> {
    super::super::structure::add_color_edit(project, &args).map(|(command, _)| command)
}
