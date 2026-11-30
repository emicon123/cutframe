// Tests edit one field of a default style at a time.
#![allow(clippy::field_reassign_with_default)]

use super::*;
use crate::command::test_support::*;
use crate::model::{Clip, Track, TrackKind};
use crate::text::{MAX_TEXT_LEN, TextStroke};
use crate::{Document, EditPhase};

/// A text track above the overlay with two titles, and a colour card on the main track.
fn sample() -> (Project, ClipId, ClipId, ClipId) {
    let mut p = empty();
    p.tracks.insert(0, Track::new(TrackKind::Text, "Text 1"));
    let a = p.push_clip(0, Clip::text("A", t(0.0), t(2.0), "Hello"));
    let b = p.push_clip(0, Clip::text("B", t(2.0), t(2.0), "World"));
    let c = p.push_clip(MAIN + 1, color(0.0, 4.0));
    (p, a, b, c)
}

fn content(project: &Project, id: ClipId) -> &str {
    match &clip(project, id).source {
        ClipSource::Text { content, .. } => content,
        _ => panic!("not a text clip"),
    }
}

fn style(project: &Project, id: ClipId) -> &TextStyle {
    match &clip(project, id).source {
        ClipSource::Text { style, .. } => style,
        _ => panic!("not a text clip"),
    }
}

// ---- SetText ---------------------------------------------------------------------------------

#[test]
fn set_text_replaces_the_content_and_reverts() {
    let (p, a, b, _) = sample();
    let after = assert_reversible(&mut SetText::new(a, "Zażółć\n👋 你好"), &p);
    assert_eq!(content(&after, a), "Zażółć\n👋 你好");
    assert_eq!(content(&after, b), "World");
    // Empty content is allowed.
    let after = assert_reversible(&mut SetText::new(a, ""), &p);
    assert_eq!(content(&after, a), "");
}

#[test]
fn typing_is_one_history_entry_and_cancel_restores() {
    let (p, a, _, _) = sample();
    let mut doc = Document::new(p.clone());
    for typed in ["H", "Hi", "Hi!"] {
        doc.edit(EditPhase::Update, Box::new(SetText::new(a, typed)))
            .unwrap();
        assert_eq!(content(doc.project(), a), typed);
    }
    doc.edit(EditPhase::Commit, Box::new(SetText::new(a, "Hi!")))
        .unwrap();
    assert_eq!(doc.history_len(), 1);
    assert_eq!(doc.undo_label(), Some(HistoryLabel::SetText));
    assert!(doc.undo());
    assert_eq!(content(doc.project(), a), "Hello");

    doc.edit(EditPhase::Update, Box::new(SetText::new(a, "Typo")))
        .unwrap();
    assert!(doc.gesture_cancel());
    assert_eq!(doc.project(), &p);
}

#[test]
fn equal_content_changes_nothing() {
    let (p, a, _, _) = sample();
    assert_eq!(SetText::new(a, "Hello").changes(&p), Ok(false));
    assert_eq!(SetText::new(a, "Hello!").changes(&p), Ok(true));
}

#[test]
fn set_text_rejects_other_clips_locked_tracks_and_long_text() {
    let (mut p, a, _, c) = sample();
    assert_eq!(
        try_apply(&p, SetText::new(c, "x")),
        Err(CommandError::InvalidValue)
    );
    let missing = ClipId::new();
    assert_eq!(
        try_apply(&p, SetText::new(missing, "x")),
        Err(CommandError::ClipNotFound(missing))
    );
    assert_eq!(
        try_apply(&p, SetText::new(a, "a".repeat(MAX_TEXT_LEN + 1))),
        Err(CommandError::InvalidValue)
    );
    assert!(try_apply(&p, SetText::new(a, "a".repeat(MAX_TEXT_LEN))).is_ok());
    p.tracks[0].locked = true;
    assert_eq!(
        try_apply(&p, SetText::new(a, "x")),
        Err(CommandError::TrackLocked(p.tracks[0].id))
    );
}

// ---- SetTextStyle ----------------------------------------------------------------------------

/// Every variant, with a value different from the default.
fn every_value() -> Vec<TextStyleValue> {
    let mut whole = TextStyle::default();
    whole.size = 0.2;
    whole.align = TextAlign::Right;
    let mut fill = TextFill::default();
    fill.gradient.enabled = true;
    vec![
        TextStyleValue::Style(whole),
        TextStyleValue::FontFamily("Anton".into()),
        TextStyleValue::Weight(700),
        TextStyleValue::Italic(true),
        TextStyleValue::Size(0.15),
        TextStyleValue::Fill(fill),
        TextStyleValue::Underline(true),
        TextStyleValue::Case(TextCase::Upper),
        TextStyleValue::Align(TextAlign::Left),
        TextStyleValue::LetterSpacing(0.1),
        TextStyleValue::LineSpacing(2.0),
        TextStyleValue::Wrap(false),
        TextStyleValue::WrapWidth(0.5),
        TextStyleValue::Stroke(TextStroke {
            enabled: true,
            ..TextStroke::default()
        }),
        TextStyleValue::Shadow(TextShadow {
            enabled: true,
            ..TextShadow::default()
        }),
        TextStyleValue::Background(TextBackground {
            enabled: true,
            ..TextBackground::default()
        }),
        TextStyleValue::Glow(TextGlow {
            enabled: true,
            ..TextGlow::default()
        }),
    ]
}

#[test]
fn every_variant_styles_the_titles_and_skips_other_clips() {
    let (p, a, b, c) = sample();
    for value in every_value() {
        let after = assert_reversible(&mut SetTextStyle::new(vec![a, b, c], value.clone()), &p);
        let expected = value.set(&TextStyle::default());
        assert_ne!(expected, TextStyle::default(), "{value:?}");
        assert_eq!(style(&after, a), &expected, "{value:?}");
        assert_eq!(style(&after, b), &expected, "{value:?}");
        assert_eq!(clip(&after, c), clip(&p, c));
    }
}

#[test]
fn font_family_keeps_each_clips_weight_and_italic() {
    let (p, a, b, _) = sample();
    let p = assert_reversible(
        &mut SetTextStyle::new(vec![a], TextStyleValue::Weight(700)),
        &p,
    );
    let after = assert_reversible(
        &mut SetTextStyle::new(vec![a, b], TextStyleValue::FontFamily("Lobster".into())),
        &p,
    );
    assert_eq!(style(&after, a).font.family, "Lobster");
    assert_eq!(style(&after, a).font.weight, 700);
    assert_eq!(style(&after, b).font.weight, 400);
}

#[test]
fn the_whole_style_replaces_every_field() {
    let (p, a, _, _) = sample();
    let p = assert_reversible(
        &mut SetTextStyle::new(vec![a], TextStyleValue::Underline(true)),
        &p,
    );
    let mut preset = TextStyle::default();
    preset.size = 0.3;
    let after = assert_reversible(
        &mut SetTextStyle::new(vec![a], TextStyleValue::Style(preset.clone())),
        &p,
    );
    assert_eq!(style(&after, a), &preset);
}

#[test]
fn out_of_range_values_and_bad_lists_are_invalid() {
    let (p, a, _, c) = sample();
    let mut bad_style = TextStyle::default();
    bad_style.size = 2.0;
    let mut bad_shadow = TextShadow::default();
    bad_shadow.blur = f32::NAN;
    for value in [
        TextStyleValue::Size(0.0),
        TextStyleValue::Size(f32::NAN),
        TextStyleValue::Weight(50),
        TextStyleValue::FontFamily(String::new()),
        TextStyleValue::LetterSpacing(2.0),
        TextStyleValue::LineSpacing(0.1),
        TextStyleValue::WrapWidth(3.0),
        TextStyleValue::Shadow(bad_shadow),
        TextStyleValue::Style(bad_style),
    ] {
        assert_eq!(
            try_apply(&p, SetTextStyle::new(vec![a], value.clone())),
            Err(CommandError::InvalidValue),
            "{value:?}"
        );
    }
    let size = || TextStyleValue::Size(0.1);
    assert_eq!(
        try_apply(&p, SetTextStyle::new(vec![], size())),
        Err(CommandError::InvalidValue)
    );
    assert_eq!(
        try_apply(&p, SetTextStyle::new(vec![c], size())),
        Err(CommandError::InvalidValue),
        "no text clip listed"
    );
    assert_eq!(
        try_apply(&p, SetTextStyle::new(vec![a, ClipId::new()], size())),
        Err(CommandError::InvalidValue),
        "an unknown clip"
    );
}

#[test]
fn locked_titles_fail_and_unchanged_values_record_nothing() {
    let (mut p, a, b, _) = sample();
    let size = TextStyleValue::Size(TextStyle::default().size);
    assert_eq!(SetTextStyle::new(vec![a, b], size).changes(&p), Ok(false));
    assert_eq!(
        SetTextStyle::new(vec![a], TextStyleValue::Size(0.5)).changes(&p),
        Ok(true)
    );
    p.tracks[0].locked = true;
    assert_eq!(
        try_apply(&p, SetTextStyle::new(vec![a], TextStyleValue::Size(0.5))),
        Err(CommandError::TrackLocked(p.tracks[0].id))
    );
}

#[test]
fn a_slider_drag_is_one_style_entry() {
    let (p, a, b, _) = sample();
    let mut doc = Document::new(p);
    for size in [0.1, 0.12, 0.14] {
        doc.edit(
            EditPhase::Update,
            Box::new(SetTextStyle::new(vec![a, b], TextStyleValue::Size(size))),
        )
        .unwrap();
    }
    doc.edit(
        EditPhase::Commit,
        Box::new(SetTextStyle::new(vec![a, b], TextStyleValue::Size(0.14))),
    )
    .unwrap();
    assert_eq!(doc.history_len(), 1);
    assert_eq!(doc.undo_label(), Some(HistoryLabel::SetTextStyle));
    assert_eq!(style(doc.project(), b).size, 0.14);
}
