use std::collections::HashSet;

use super::*;
use crate::text::{TextCase, TextHighlight};

fn all_styles() -> impl Iterator<Item = (&'static str, &'static TextStyle)> {
    let library = text_library();
    let styles = library.styles.iter().chain(&library.caption_styles);
    styles
        .map(|preset| (preset.id.as_str(), &preset.style))
        .chain(library.templates.iter().map(|t| (t.id.as_str(), &t.style)))
}

#[test]
fn the_file_has_every_style_and_template() {
    let library = text_library();
    assert_eq!(library.styles.len(), 15);
    assert_eq!(library.caption_styles.len(), 5);
    assert_eq!(library.templates.len(), 13);
    let unique = |ids: Vec<&str>| {
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
    };
    unique(library.styles.iter().map(|p| p.id.as_str()).collect());
    unique(
        library
            .caption_styles
            .iter()
            .map(|p| p.id.as_str())
            .collect(),
    );
    unique(library.templates.iter().map(|p| p.id.as_str()).collect());
}

#[test]
fn every_style_is_in_range_and_not_the_default() {
    for (id, style) in all_styles() {
        assert_eq!(style.check(), Ok(()), "{id}");
        assert_ne!(*style, TextStyle::default(), "{id}");
    }
}

#[test]
fn names_and_texts_are_in_both_languages() {
    let library = text_library();
    let names = library
        .styles
        .iter()
        .chain(&library.caption_styles)
        .map(|preset| &preset.name);
    let templates = library.templates.iter().flat_map(|t| [&t.name, &t.text]);
    for text in names.chain(templates) {
        assert!(!text.en.trim().is_empty(), "{text:?}");
        assert!(!text.pl.trim().is_empty(), "{text:?}");
    }
}

#[test]
fn positions_are_inside_the_canvas() {
    for template in &text_library().templates {
        if let Some(Vec2 { x, y }) = template.position {
            assert!(x.abs() < 0.5 && y.abs() < 0.5, "{}", template.id);
        }
    }
}

#[test]
fn a_style_is_the_default_with_its_changes() {
    let library = text_library();
    let pop = &library.caption_styles[4];
    assert_eq!(pop.id, "shortsPop");
    let default = TextStyle::default();
    assert_eq!(pop.style.font.family, "Anton");
    assert_eq!(pop.style.font.weight, default.font.weight);
    assert_eq!(pop.style.case, TextCase::Upper);
    assert_eq!(pop.style.size, 0.075);
    assert_eq!(pop.style.fill, default.fill);
    assert_eq!(pop.style.shadow.distance, default.shadow.distance);
    assert_eq!(
        pop.style.highlight,
        TextHighlight {
            enabled: true,
            color: "#ffffffff".parse().unwrap(),
            box_enabled: true,
            ..default.highlight
        }
    );
}

#[test]
fn a_mistake_in_the_file_is_an_error() {
    let file = |style: &str| {
        parse(&format!(
            r#"{{ "styles": [{{ "id": "a", "name": {{ "en": "A", "pl": "A" }}, "style": {style} }}],
                 "captionStyles": [], "templates": [] }}"#
        ))
    };
    assert!(file(r#"{ "size": 0.1 }"#).is_ok());
    for (style, problem) in [
        (r#"{ "sise": 0.1 }"#, "sise"),
        (r#"{ "stroke": { "on": true } }"#, "on"),
        (r#"{ "stroke": true }"#, "a:"),
        (r#"{ "case": "loud" }"#, "loud"),
    ] {
        let error = file(style).unwrap_err();
        assert!(error.contains(problem), "{error}");
    }
    // Both languages are a must.
    let one_language = r#"{ "styles": [{ "id": "a", "name": { "en": "A" }, "style": {} }],
                            "captionStyles": [], "templates": [] }"#;
    assert!(parse(one_language).unwrap_err().contains("pl"));
}
