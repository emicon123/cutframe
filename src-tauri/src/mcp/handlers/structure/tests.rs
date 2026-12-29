use super::super::testing::{answer, assert_names, catalog, document, edit};
use super::*;

fn add(
    doc: &mut Document,
    build: impl FnOnce(&Project) -> Result<(Box<dyn Command>, ClipId), String>,
) -> Result<ClipId, String> {
    let mut id = None;
    edit(doc, |project| {
        let (command, clip) = build(project)?;
        id = Some(clip);
        Ok(command)
    })?;
    Ok(id.unwrap())
}

#[test]
fn a_shape_lands_over_the_video_with_its_look() {
    let (mut doc, _, _) = document();
    let args = json!({
        "shape": "ellipse", "startSec": 1, "durationSec": 1.5, "positionX": -0.25,
        "width": 0.2, "height": 0.2, "fill": null, "strokeColor": "#ff0000", "strokeWidth": 0.01
    });
    let id = add(&mut doc, |p| add_shape_edit(p, &args)).unwrap();
    let placed = answer(&placed_answer(doc.project(), id).unwrap());
    assert_eq!(placed["startSec"], 1.0);
    assert_eq!(placed["durationSec"], 1.5);
    assert_ne!(placed["trackId"], json!(doc.project().main_track));
    assert_eq!(
        shape_json(&shape_of(doc.project(), id).unwrap()),
        json!({
            "shape": "ellipse", "width": 0.2, "height": 0.2, "cornerRadius": 0.0,
            "fill": null, "strokeColor": "#ff0000ff", "strokeWidth": 0.01
        })
    );
    let visual = find_clip(doc.project(), id)
        .unwrap()
        .visual
        .clone()
        .unwrap();
    assert_eq!(visual.position.value, Vec2 { x: -0.25, y: 0.0 });
}

#[test]
fn a_shape_style_changes_field_by_field() {
    let (mut doc, card, _) = document();
    let args = json!({ "shape": "rectangle", "startSec": 0 });
    let id = add(&mut doc, |p| add_shape_edit(p, &args)).unwrap();
    let style = |doc: &mut Document, mut args: Value| {
        args["clipIds"] = json!([id]);
        edit(doc, |p| shape_style_edit(p, &args))?;
        Ok::<_, String>(shape_json(&shape_of(doc.project(), id).unwrap()))
    };
    let json = style(&mut doc, json!({ "cornerRadius": 0.25, "width": 0.5 })).unwrap();
    assert_eq!(
        (&json["cornerRadius"], &json["width"]),
        (&json!(0.25), &json!(0.5))
    );
    assert_eq!(
        (&json["height"], &json["fill"]),
        (&json!(0.25), &json!("#ffffffff"))
    );
    // Swapping the fill for an outline, and back, never leaves the shape without paint.
    let json = style(&mut doc, json!({ "fill": null, "strokeColor": "#00ff00" })).unwrap();
    assert_eq!(
        (&json["fill"], &json["strokeColor"]),
        (&Value::Null, &json!("#00ff00ff"))
    );
    let json = style(&mut doc, json!({ "fill": "#0000ff", "strokeColor": null })).unwrap();
    assert_eq!(
        (&json["fill"], &json["strokeColor"]),
        (&json!("#0000ffff"), &Value::Null)
    );

    assert_names(style(&mut doc, json!({ "fill": null })), "fill");
    assert_names(
        style(&mut doc, json!({ "strokeWidth": 0.01 })),
        "strokeColor",
    );
    assert_names(style(&mut doc, json!({ "width": 9 })), "width");
    assert_names(style(&mut doc, json!({ "fill": "blue" })), "fill");
    assert_names(
        shape_style_edit(doc.project(), &json!({ "clipIds": [card], "width": 1 })),
        "not a shape",
    );
    assert_names(
        add_shape_edit(doc.project(), &json!({ "shape": "star", "startSec": 0 })),
        "shape",
    );
}

#[test]
fn a_card_takes_its_length_before_it_is_placed() {
    let (mut doc, _, b) = document();
    let args = json!({ "color": "#101010", "durationSec": 2 });
    let id = add(&mut doc, |p| add_color_edit(p, &args)).unwrap();
    let clip = find_clip(doc.project(), id).unwrap();
    assert_eq!(clip.start, find_clip(doc.project(), b).unwrap().end());
    assert_eq!(clip.duration, Time::from_seconds(2));

    // A 1 s gap on an overlay track fits a 1 s card, though the default 5 s would not.
    let card = |at: f64, length: f64, track: Option<TrackId>| {
        json!({
            "color": "#ffffff", "durationSec": length, "placement": "drop", "atSec": at,
            "trackId": track
        })
    };
    let first = add(&mut doc, |p| add_color_edit(p, &card(0.0, 1.0, None))).unwrap();
    let (track, _) = doc.project().clip(first).unwrap();
    let track = Some(doc.project().tracks[track].id);
    add(&mut doc, |p| add_color_edit(p, &card(2.0, 1.0, track))).unwrap();
    add(&mut doc, |p| add_color_edit(p, &card(1.0, 1.0, track))).unwrap();
    assert_names(
        add(&mut doc, |p| add_color_edit(p, &card(0.5, 1.0, track))),
        "overlap",
    );
    assert_names(
        add_color_edit(
            doc.project(),
            &json!({ "color": "#fff000", "placement": "overlay" }),
        ),
        "atSec",
    );
}

#[test]
fn an_adjustment_layer_carries_its_effect() {
    let (mut doc, _, _) = document();
    let catalog = catalog();
    let args = json!({
        "effectId": "adjust", "params": { "exposure": 0.5 }, "startSec": 1, "durationSec": 3
    });
    let id = add(&mut doc, |p| adjustment_edit(p, &catalog, &args)).unwrap();
    let clip = find_clip(doc.project(), id).unwrap();
    assert_eq!(clip.source, ClipSource::Adjustment {});
    assert_eq!(clip.effects[0].effect.id.as_str(), "adjust");
    assert_eq!(
        (clip.start, clip.duration),
        (Time::from_seconds(1), Time::from_seconds(3))
    );
    for (args, key) in [
        (json!({ "effectId": "adjust" }), "startSec"),
        (json!({ "effectId": "wipe", "startSec": 0 }), "wipe"),
        (
            json!({ "effectId": "adjust", "startSec": 0, "params": { "exposure": 7 } }),
            "exposure",
        ),
    ] {
        assert_names(adjustment_edit(doc.project(), &catalog, &args), key);
    }
}

#[test]
fn used_media_is_refused_by_name() {
    let mut project = Project::new("Media");
    let asset = app_core::media::samples::image(1);
    let (id, name) = (asset.id, asset.file_name().to_owned());
    project.media = vec![asset];
    assert_eq!(check_unused(&project, &[id]), Ok(()));
    let mut doc = Document::new(project);
    let source = NewClipSource::Media { media: id };
    doc.execute(Box::new(AddClips::new(vec![source], Placement::Append)))
        .unwrap();
    assert_names(check_unused(doc.project(), &[id]), &name);
    assert_names(check_unused(doc.project(), &[]), "mediaIds");
    assert_names(
        check_unused(doc.project(), &[MediaId::new()]),
        "not in the project",
    );
}

#[test]
fn track_arguments_name_the_key() {
    let (doc, _, _) = document();
    assert_names(required_track_id(&json!({})), "trackId");
    assert_names(required_track_id(&json!({ "trackId": "main" })), "trackId");
    assert_names(
        find_track(doc.project(), TrackId::new()).map(|_| ()),
        "track",
    );
}
