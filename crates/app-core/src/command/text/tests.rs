// Tests edit one field of a default style at a time.
#![allow(clippy::field_reassign_with_default)]

use super::*;
use crate::command::test_support::*;
use crate::model::{Clip, Track, TrackKind};
use crate::text::{MAX_TEXT_LEN, SpanStyleValue, TextSpan, TextStroke};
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
        TextStyleValue::Curve(0.5),
        TextStyleValue::Preset(TextStyle {
            size: 0.25,
            ..TextStyle::default()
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
        TextStyleValue::Style(bad_style.clone()),
        TextStyleValue::Preset(bad_style),
        TextStyleValue::Curve(1.5),
        TextStyleValue::Curve(f32::NAN),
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

#[test]
fn a_preset_keeps_the_karaoke_highlight() {
    let (p, a, _, _) = sample();
    let mut highlight = TextHighlight::default();
    highlight.enabled = true;
    let p = assert_reversible(
        &mut SetTextStyle::new(vec![a], TextStyleValue::Highlight(highlight)),
        &p,
    );
    let mut preset = TextStyle::default();
    preset.size = 0.3;
    preset.curve = -0.4;
    let after = assert_reversible(
        &mut SetTextStyle::new(vec![a], TextStyleValue::Preset(preset.clone())),
        &p,
    );
    assert_eq!(
        style(&after, a),
        &TextStyle {
            highlight,
            ..preset
        }
    );
}

// ---- Rich-text spans (design `text-advanced.md` §3.3) ----------------------------------------

fn spans(project: &Project, id: ClipId) -> &[TextSpan] {
    match &clip(project, id).source {
        ClipSource::Text { spans, .. } => spans,
        _ => panic!("not a text clip"),
    }
}

fn bold() -> SpanStyleValue {
    SpanStyleValue::Weight(Some(700))
}

fn bold_span(start: u32, end: u32) -> TextSpan {
    TextSpan {
        start,
        end,
        style: crate::text::SpanStyle {
            weight: Some(700),
            ..Default::default()
        },
    }
}

#[test]
fn span_style_formats_a_range_and_reverts() {
    let (p, a, b, _) = sample();
    let after = assert_reversible(&mut SetTextSpanStyle::new(a, 1..3, bold()), &p);
    assert_eq!(spans(&after, a), &[bold_span(1, 3)]);
    assert!(spans(&after, b).is_empty());
    assert_eq!(
        SetTextSpanStyle::new(a, 1..3, bold()).label(),
        HistoryLabel::SetTextFormat
    );
    // Clearing removes it again.
    let cleared = assert_reversible(
        &mut SetTextSpanStyle::new(a, 0..5, SpanStyleValue::Clear),
        &after,
    );
    assert!(spans(&cleared, a).is_empty());
}

#[test]
fn an_unchanged_span_style_changes_nothing() {
    let (p, a, _, _) = sample();
    assert_eq!(
        SetTextSpanStyle::new(a, 0..2, SpanStyleValue::Weight(None)).changes(&p),
        Ok(false)
    );
    assert_eq!(SetTextSpanStyle::new(a, 0..2, bold()).changes(&p), Ok(true));
}

#[test]
fn span_style_rejects_bad_ranges_values_and_clips() {
    let (mut p, a, _, c) = sample();
    if let ClipSource::Text { content, .. } = &mut p.tracks[0].clips[0].source {
        *content = "Zażółć".into();
    }
    let missing = ClipId::new();
    for (command, error) in [
        (
            SetTextSpanStyle::new(c, 0..1, bold()),
            CommandError::InvalidValue,
        ),
        (
            SetTextSpanStyle::new(missing, 0..1, bold()),
            CommandError::ClipNotFound(missing),
        ),
        (
            SetTextSpanStyle::new(a, 2..2, bold()),
            CommandError::InvalidValue,
        ),
        (
            #[allow(clippy::reversed_empty_ranges)]
            SetTextSpanStyle::new(a, 3..1, bold()),
            CommandError::InvalidValue,
        ),
        (
            SetTextSpanStyle::new(a, 0..99, bold()),
            CommandError::InvalidValue,
        ),
        // Byte 3 is inside "ż".
        (
            SetTextSpanStyle::new(a, 0..3, bold()),
            CommandError::InvalidValue,
        ),
        (
            SetTextSpanStyle::new(a, 0..2, SpanStyleValue::Size(Some(9.0))),
            CommandError::InvalidValue,
        ),
        (
            SetTextSpanStyle::new(a, 0..2, SpanStyleValue::Weight(Some(1000))),
            CommandError::InvalidValue,
        ),
    ] {
        assert_eq!(try_apply(&p, command), Err(error));
    }
    p.tracks[0].locked = true;
    assert_eq!(
        try_apply(&p, SetTextSpanStyle::new(a, 0..2, bold())),
        Err(CommandError::TrackLocked(p.tracks[0].id))
    );
}

#[test]
fn span_style_rejects_too_many_spans() {
    let (mut p, a, _, _) = sample();
    let content = "x".repeat(2 * crate::text::MAX_TEXT_SPANS + 2);
    if let ClipSource::Text {
        content: text,
        spans,
        ..
    } = &mut p.tracks[0].clips[0].source
    {
        *text = content;
        *spans = (0..crate::text::MAX_TEXT_SPANS as u32)
            .map(|i| bold_span(2 * i, 2 * i + 1))
            .collect();
    }
    let at = 2 * crate::text::MAX_TEXT_SPANS as u32;
    assert_eq!(
        try_apply(&p, SetTextSpanStyle::new(a, at..at + 1, bold())),
        Err(CommandError::InvalidValue)
    );
}

#[test]
fn a_colour_drag_is_one_format_entry() {
    let (p, a, _, _) = sample();
    let mut doc = Document::new(p.clone());
    for r in [10, 20, 30] {
        let colour = crate::model::Rgba8 {
            r,
            g: 0,
            b: 0,
            a: 255,
        };
        doc.edit(
            EditPhase::Update,
            Box::new(SetTextSpanStyle::new(
                a,
                0..5,
                SpanStyleValue::Color(Some(colour)),
            )),
        )
        .unwrap();
    }
    let colour = crate::model::Rgba8 {
        r: 30,
        g: 0,
        b: 0,
        a: 255,
    };
    doc.edit(
        EditPhase::Commit,
        Box::new(SetTextSpanStyle::new(
            a,
            0..5,
            SpanStyleValue::Color(Some(colour)),
        )),
    )
    .unwrap();
    assert_eq!(doc.history_len(), 1);
    assert_eq!(doc.undo_label(), Some(HistoryLabel::SetTextFormat));
    assert_eq!(spans(doc.project(), a)[0].style.color, Some(colour));
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
}

#[test]
fn set_text_remaps_spans_and_reverts_them() {
    let (p, a, _, _) = sample();
    let p = assert_reversible(&mut SetTextSpanStyle::new(a, 0..5, bold()), &p);
    let after = assert_reversible(&mut SetText::new(a, "Oh Hello!"), &p);
    assert_eq!(spans(&after, a), &[bold_span(3, 9)]);
    // Typing session: updates apply to the base, so typing at both ends keeps the span; the
    // char typed right after it continues the format.
    let mut doc = Document::new(p.clone());
    for typed in [">Hello", ">Hello<"] {
        doc.edit(EditPhase::Update, Box::new(SetText::new(a, typed)))
            .unwrap();
    }
    doc.edit(EditPhase::Commit, Box::new(SetText::new(a, ">Hello<")))
        .unwrap();
    assert_eq!(spans(doc.project(), a), &[bold_span(1, 7)]);
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
}

proptest::proptest! {
    /// Formatting and typing in any order keeps the project valid, and undo restores it.
    #[test]
    fn formatting_and_typing_keep_the_project_valid(
        edits in proptest::collection::vec(
            (0..3u8, "[a-ząż ]{0,12}", 0usize..16, 0usize..16),
            1..12,
        ),
    ) {
        let (p, a, _, _) = sample();
        let mut doc = Document::new(p.clone());
        for (kind, text, x, y) in edits {
            let current = content(doc.project(), a).to_owned();
            let bounds: Vec<u32> = current
                .char_indices()
                .map(|(at, _)| at as u32)
                .chain(std::iter::once(current.len() as u32))
                .collect();
            let (x, y) = (bounds[x % bounds.len()], bounds[y % bounds.len()]);
            let command: Box<dyn Command> = match kind {
                0 => Box::new(SetText::new(a, text)),
                1 => Box::new(SetTextSpanStyle::new(a, x.min(y)..x.max(y), bold())),
                _ => Box::new(SetTextSpanStyle::new(
                    a,
                    x.min(y)..x.max(y),
                    SpanStyleValue::Size(Some(2.0)),
                )),
            };
            // Empty ranges and no-op edits are rejected or record nothing.
            let _ = doc.execute(command);
            proptest::prop_assert_eq!(doc.project().validate(), Ok(()));
        }
        while doc.undo() {}
        proptest::prop_assert_eq!(doc.project(), &p);
    }
}
