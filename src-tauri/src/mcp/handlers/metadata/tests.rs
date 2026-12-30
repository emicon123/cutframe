use app_core::command::SetProjectMetadata;

use super::super::testing::{assert_names, document, edit};
use super::*;

fn set(doc: &mut Document, args: &Value) -> Result<Value, String> {
    let patch = metadata_patch(args)?;
    edit(doc, |_| Ok(Box::new(SetProjectMetadata::new(patch))))?;
    Ok(metadata_json(&MetadataView::new(doc.root())))
}

#[test]
fn an_ai_client_writes_and_revises_the_texts() {
    let (mut doc, _, _) = document();
    assert_eq!(summary_json(&MetadataView::new(doc.root())), None);
    let answer = set(
        &mut doc,
        &json!({
            "title": "Weekend w Tatrach",
            "description": "Dwa dni w górach.",
            "hashtags": ["#tatry", "góry"],
            "chapters": [{ "startSec": 4.5, "title": "Szlak" }, { "startSec": 0, "title": "Wyjazd" }],
        }),
    )
    .unwrap();
    assert_eq!(answer["hashtags"], json!(["tatry", "góry"]));
    assert_eq!(answer["chapters"][1]["startSec"], 4.5);
    assert_eq!(
        answer["uploadText"],
        "Dwa dni w górach.\n\n00:00 Wyjazd\n00:04 Szlak\n\n#tatry #góry"
    );
    // The video is 10 s long.
    assert_eq!(answer["issues"].as_array().unwrap().len(), 2);

    let answer = set(&mut doc, &json!({ "title": "Tatry", "chapters": [] })).unwrap();
    assert_eq!(answer["title"], "Tatry");
    assert_eq!(answer["description"], "Dwa dni w górach.");
    assert_eq!(answer["issues"], json!([]));
    let summary = summary_json(&MetadataView::new(doc.root())).unwrap();
    assert_eq!(summary["title"], "Tatry");
    assert_eq!(summary.get("uploadText"), None);
}

#[test]
fn a_chapter_keeps_its_second_at_every_frame_rate() {
    let (mut doc, _, _) = document();
    let chapters: Vec<Value> = (0..100)
        .map(|n| json!({ "startSec": n * 7, "title": "c" }))
        .collect();
    set(&mut doc, &json!({ "chapters": chapters })).unwrap();
    for (n, chapter) in doc.root().metadata.chapters.iter().enumerate() {
        assert_eq!(chapter.start, Time::from_seconds(n as i64 * 7));
    }
}

#[test]
fn bad_arguments_are_named() {
    let (mut doc, _, _) = document();
    let mut refused = |args: Value, key: &str| assert_names(set(&mut doc, &args), key);
    refused(json!({}), "title");
    refused(json!({ "title": 5 }), "title");
    refused(json!({ "hashtags": "#a" }), "hashtags");
    refused(json!({ "chapters": "00:00 Intro" }), "chapters");
    refused(
        json!({ "chapters": [{ "startSec": 0, "title": "a" }, { "title": "b" }] }),
        "chapters[1]",
    );
    refused(json!({ "chapters": [{ "startSec": 0 }] }), "title");
    refused(json!({ "title": "x".repeat(101) }), "100");
}
