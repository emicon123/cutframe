use app_core::captions::NewCaption;
use app_core::command::{AddCaptions, CaptionOrigin};

use super::super::testing::{assert_names, catalog, document};
use super::*;

/// Three captions of a second each, at 1, 3 and 5 s.
fn project() -> ProjectView {
    let (mut doc, _, _) = document();
    let captions = [(1, "one"), (3, "two"), (5, "three")]
        .map(|(start, text)| NewCaption {
            start: Time::from_seconds(start),
            end: Time::from_seconds(start + 1),
            text: text.into(),
            words: Vec::new(),
        })
        .to_vec();
    doc.execute(Box::new(AddCaptions::new(
        captions,
        app_core::TextStyle::default(),
        0.35,
        CaptionOrigin::Import,
    )))
    .unwrap();
    crate::ipc::types::ProjectState::new(
        &doc,
        1,
        None,
        false,
        &Default::default(),
        &catalog(),
        &Default::default(),
    )
    .project
}

fn lines(args: Value) -> Result<Vec<(u64, String)>, String> {
    Ok(segments(&project(), &args)?
        .iter()
        .map(|segment| {
            (
                segment["line"].as_u64().unwrap(),
                segment["text"].as_str().unwrap().to_owned(),
            )
        })
        .collect())
}

#[test]
fn a_line_has_the_same_number_in_every_part() {
    let all = lines(json!({})).unwrap();
    assert_eq!(
        all,
        [(1, "one".into()), (2, "two".into()), (3, "three".into())]
    );
    // Half of a caption is enough; one that only touches the part is left out.
    assert_eq!(
        lines(json!({ "startSec": 2, "endSec": 5 })).unwrap(),
        all[1..2]
    );
    assert_eq!(lines(json!({ "startSec": 3.5 })).unwrap(), all[1..]);
    assert_eq!(lines(json!({ "endSec": 3.5 })).unwrap(), all[..2]);
    assert!(
        lines(json!({ "startSec": 8, "endSec": 9 }))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_part_ends_after_it_starts() {
    for end in [2, 3] {
        assert_names(lines(json!({ "startSec": 3, "endSec": end })), "endSec");
    }
}
