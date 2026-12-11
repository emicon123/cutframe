// Tests edit one field of a default style at a time.
#![allow(clippy::field_reassign_with_default)]

use proptest::prelude::*;

use super::*;

#[test]
fn the_default_style_is_in_range() {
    assert_eq!(TextStyle::default().check(), Ok(()));
    assert_eq!(TextStyle::default().font.family, DEFAULT_FONT_FAMILY);
}

#[test]
fn every_range_rejects_values_outside_it() {
    type Edit = fn(&mut TextStyle);
    let cases: [(Edit, &str); 22] = [
        (|s| s.curve = 1.01, "curve"),
        (|s| s.curve = f32::NAN, "curve"),
        (|s| s.font.family = String::new(), "font.family"),
        (|s| s.font.family = "  ".into(), "font.family"),
        (|s| s.font.family = "x".repeat(257), "font.family"),
        (|s| s.font.weight = 0, "font.weight"),
        (|s| s.font.weight = 901, "font.weight"),
        (|s| s.size = 0.0, "size"),
        (|s| s.size = f32::NAN, "size"),
        (|s| s.size = 1.5, "size"),
        (|s| s.fill.gradient.angle = 181.0, "fill.gradient.angle"),
        (|s| s.letter_spacing = -0.3, "letterSpacing"),
        (|s| s.line_spacing = 0.4, "lineSpacing"),
        (|s| s.wrap_width = f32::INFINITY, "wrapWidth"),
        (|s| s.stroke.width = 0.31, "stroke.width"),
        (|s| s.shadow.blur = -0.1, "shadow.blur"),
        (|s| s.shadow.distance = 0.6, "shadow.distance"),
        (|s| s.shadow.angle = -181.0, "shadow.angle"),
        (|s| s.background.padding = 1.1, "background.padding"),
        (
            |s| s.background.corner_radius = -1.0,
            "background.cornerRadius",
        ),
        (|s| s.glow.radius = 0.0, "glow.radius"),
        (|s| s.glow.radius = f32::NAN, "glow.radius"),
    ];
    for (edit, field) in cases {
        let mut style = TextStyle::default();
        edit(&mut style);
        assert_eq!(style.check(), Err(field));
    }
    // Disabled sub-styles are still checked: their values come back when switched on.
    let mut style = TextStyle::default();
    style.stroke.enabled = false;
    style.stroke.width = 1.0;
    assert_eq!(style.check(), Err("stroke.width"));
}

#[test]
fn the_style_serializes_in_camel_case() {
    let value = serde_json::to_value(TextStyle::default()).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "font": { "family": "Noto Sans", "weight": 400, "italic": false },
            "size": 0.08f32,
            "fill": {
                "color": "#ffffffff",
                "gradient": { "enabled": false, "to": "#ffd400ff", "angle": 90.0 }
            },
            "underline": false,
            "case": "asTyped",
            "align": "center",
            "letterSpacing": 0.0,
            "lineSpacing": 1.2f32,
            "wrap": true,
            "wrapWidth": 0.9f32,
            "stroke": { "enabled": false, "color": "#000000ff", "width": 0.08f32 },
            "shadow": {
                "enabled": false, "color": "#00000099", "blur": 0.06f32, "distance": 0.06f32,
                "angle": 45.0
            },
            "background": {
                "enabled": false, "color": "#000000b3", "padding": 0.25, "cornerRadius": 0.2f32
            },
            "glow": { "enabled": false, "color": "#ffffffcc", "radius": 0.3f32 },
            "highlight": {
                "enabled": false, "color": "#ffd400ff", "boxEnabled": false, "boxColor": "#e0245eff"
            },
            "curve": 0.0
        })
    );
}

#[test]
fn as_typed_is_the_identity() {
    let (text, map) = TextCase::AsTyped.apply("Zażółć 👋");
    assert!(matches!(text, Cow::Borrowed("Zażółć 👋")));
    assert_eq!(map.len(), text.len());
    assert_eq!(&map[..3], &[0, 1, 2]);
    // "ż" is two bytes, both mapping to its start.
    assert_eq!(&map[2..4], &[2, 2]);
}

#[test]
fn polish_letters_change_case_both_ways() {
    assert_eq!(
        TextCase::Upper.apply("zażółć gęślą jaźń").0,
        "ZAŻÓŁĆ GĘŚLĄ JAŹŃ"
    );
    assert_eq!(
        TextCase::Lower.apply("ZAŻÓŁĆ GĘŚLĄ JAŹŃ").0,
        "zażółć gęślą jaźń"
    );
    assert_eq!(
        TextCase::Title.apply("zażółć GĘŚLĄ jaźń").0,
        "Zażółć Gęślą Jaźń"
    );
}

#[test]
fn upper_case_may_change_lengths() {
    let (text, map) = TextCase::Upper.apply("ßa");
    assert_eq!(text, "SSA");
    assert_eq!(map, [0, 0, 2]);
}

#[test]
fn title_case_keeps_apostrophes_inside_words() {
    assert_eq!(
        TextCase::Title.apply("don't stop-me now 2nd").0,
        "Don't Stop-Me Now 2nd"
    );
    assert_eq!(TextCase::Title.apply("'quoted'").0, "'Quoted'");
}

proptest! {
    #[test]
    fn the_byte_map_follows_the_output(content in "\\PC{0,40}", case in 0..4u8) {
        let case = [TextCase::AsTyped, TextCase::Upper, TextCase::Lower, TextCase::Title]
            [usize::from(case)];
        let (text, map) = case.apply(&content);
        prop_assert_eq!(map.len(), text.len());
        prop_assert!(map.windows(2).all(|w| w[0] <= w[1]));
        prop_assert!(map.iter().all(|&at| content.is_char_boundary(at as usize)));
        prop_assert!(map.iter().all(|&at| (at as usize) < content.len().max(1)));
    }

    #[test]
    fn styles_round_trip_through_json(
        size in 0.01f32..=1.0,
        weight in 100u16..=900,
        italic: bool,
        spacing in -0.2f32..=1.0,
        angle in -180.0f32..=180.0,
        alpha: u8,
    ) {
        let mut style = TextStyle::default();
        style.size = size;
        style.font.weight = weight;
        style.font.italic = italic;
        style.letter_spacing = spacing;
        style.shadow.angle = angle;
        style.glow.color.a = alpha;
        let json = serde_json::to_string(&style).unwrap();
        let back: TextStyle = serde_json::from_str(&json).unwrap();
        prop_assert_eq!(back, style);
    }
}

// ---- Rich-text spans (design `text-advanced.md` §3.1) ----------------------------------------

fn bold() -> SpanStyle {
    SpanStyle {
        weight: Some(700),
        ..SpanStyle::default()
    }
}

fn red() -> SpanStyle {
    SpanStyle {
        color: Some(Rgba8 {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        }),
        ..SpanStyle::default()
    }
}

fn span(start: u32, end: u32, style: SpanStyle) -> TextSpan {
    TextSpan { start, end, style }
}

#[test]
fn spans_valid_checks_every_invariant() {
    let text = "Zażółć gęślą";
    assert_eq!(spans_valid(text, &[]), Ok(()));
    assert_eq!(
        spans_valid(text, &[span(0, 2, bold()), span(4, 6, red())]),
        Ok(())
    );
    // Adjacent spans with different styles are fine.
    assert_eq!(
        spans_valid(text, &[span(0, 2, bold()), span(2, 4, red())]),
        Ok(())
    );
    let bad: [Vec<TextSpan>; 8] = [
        vec![span(2, 2, bold())],                     // empty
        vec![span(0, 99, bold())],                    // past the end
        vec![span(0, 3, bold())],                     // ends inside "ż"
        vec![span(4, 6, bold()), span(0, 2, red())],  // out of order
        vec![span(0, 4, bold()), span(2, 6, red())],  // overlapping
        vec![span(0, 2, SpanStyle::default())],       // no override
        vec![span(0, 2, bold()), span(2, 4, bold())], // adjacent equal
        vec![span(
            0,
            2,
            SpanStyle {
                size: Some(5.0),
                ..SpanStyle::default()
            },
        )],
    ];
    for spans in bad {
        assert!(spans_valid(text, &spans).is_err(), "{spans:?}");
    }
    let weight = SpanStyle {
        weight: Some(950),
        ..SpanStyle::default()
    };
    assert_eq!(
        spans_valid(text, &[span(0, 2, weight)]),
        Err("spans.weight")
    );
    let many: Vec<TextSpan> = (0..=MAX_TEXT_SPANS as u32)
        .map(|i| span(i, i + 1, if i % 2 == 0 { bold() } else { red() }))
        .collect();
    assert_eq!(spans_valid(&"x".repeat(300), &many), Err("spans"));
}

#[test]
fn normalize_merges_and_drops() {
    let spans = vec![
        span(0, 0, bold()),
        span(0, 2, bold()),
        span(2, 4, bold()),
        span(4, 5, SpanStyle::default()),
        span(6, 8, red()),
    ];
    assert_eq!(
        normalize_spans(spans),
        vec![span(0, 4, bold()), span(6, 8, red())]
    );
}

#[test]
fn set_span_style_splits_fills_gaps_and_removes() {
    // "Hello world": bold on "Hello", red on "world".
    let spans = vec![span(0, 5, bold()), span(6, 11, red())];
    // Italic over "lo wo": splits both spans and fills the space.
    let italic = SpanStyleValue::Italic(Some(true));
    let out = set_span_style(&spans, 3..8, &italic);
    let with_italic = |s: SpanStyle| SpanStyle {
        italic: Some(true),
        ..s
    };
    assert_eq!(
        out,
        vec![
            span(0, 3, bold()),
            span(3, 5, with_italic(bold())),
            span(5, 6, with_italic(SpanStyle::default())),
            span(6, 8, with_italic(red())),
            span(8, 11, red()),
        ]
    );
    // Removing the weight from "Hello" drops the span; clear removes everything in range.
    assert_eq!(
        set_span_style(&spans, 0..5, &SpanStyleValue::Weight(None)),
        vec![span(6, 11, red())]
    );
    assert_eq!(set_span_style(&out, 0..11, &SpanStyleValue::Clear), vec![]);
    // Setting bold on the bold word changes nothing; bold on " " joins it with nothing.
    assert_eq!(
        set_span_style(&spans, 1..3, &SpanStyleValue::Weight(Some(700))),
        spans
    );
    assert_eq!(
        set_span_style(&spans, 5..6, &SpanStyleValue::Weight(Some(700))),
        vec![span(0, 6, bold()), span(6, 11, red())]
    );
}

#[test]
fn span_values_check_their_ranges() {
    assert!(SpanStyleValue::Weight(Some(99)).check().is_err());
    assert!(SpanStyleValue::Size(Some(0.2)).check().is_err());
    assert!(SpanStyleValue::Size(Some(f32::NAN)).check().is_err());
    assert!(SpanStyleValue::Size(Some(4.0)).check().is_ok());
    assert!(SpanStyleValue::Size(None).check().is_ok());
    assert!(SpanStyleValue::Clear.check().is_ok());
}

#[test]
fn remap_follows_typing_inside_before_and_after_a_span() {
    let spans = vec![span(6, 11, bold())]; // "world" in "Hello world"
    // Typing inside the span grows it.
    assert_eq!(
        remap_spans("Hello world", "Hello wo-rld", &spans),
        vec![span(6, 12, bold())]
    );
    // Typing right before it is not styled.
    assert_eq!(
        remap_spans("Hello world", "Hello Xworld", &spans),
        vec![span(7, 12, bold())]
    );
    // Typing right after it continues the format.
    assert_eq!(
        remap_spans("Hello world", "Hello worlds", &spans),
        vec![span(6, 12, bold())]
    );
    // Typing before the whole text shifts it.
    assert_eq!(
        remap_spans("Hello world", "Oh, Hello world", &spans),
        vec![span(10, 15, bold())]
    );
}

#[test]
fn remap_drops_deleted_spans_and_everything_on_replace_all() {
    let spans = vec![span(0, 5, red()), span(6, 11, bold())];
    assert_eq!(
        remap_spans("Hello world", "Hello ", &spans),
        vec![span(0, 5, red())]
    );
    assert_eq!(remap_spans("Hello world", "xyz", &spans), vec![]);
    assert_eq!(remap_spans("Hello world", "", &spans), vec![]);
    // Deleting part of a span shortens it.
    assert_eq!(
        remap_spans("Hello world", "Hello wd", &spans),
        vec![span(0, 5, red()), span(6, 8, bold())]
    );
}

#[test]
fn remap_keeps_a_middle_span_when_typing_at_both_ends() {
    // The decision-3 case: one gesture types at the start and at the end.
    let spans = vec![span(4, 9, bold())]; // "quick" in "The quick fox"
    let out = remap_spans("The quick fox", ">> The quick fox <<", &spans);
    assert_eq!(out, vec![span(7, 12, bold())]);
}

#[test]
fn remap_handles_multibyte_text() {
    // "gęślą" bold in "Zażółć gęślą jaźń".
    let text = "Zażółć gęślą jaźń";
    let start = text.find("gęślą").unwrap() as u32;
    let end = start + "gęślą".len() as u32;
    let spans = vec![span(start, end, bold())];
    let new = "Ź Zażółć gęślą jaźń";
    let out = remap_spans(text, new, &spans);
    let shift = "Ź ".len() as u32;
    assert_eq!(out, vec![span(start + shift, end + shift, bold())]);
    assert_eq!(spans_valid(new, &out), Ok(()));
}

#[test]
fn slices_and_concats_spans() {
    let spans = vec![span(0, 3, bold()), span(4, 9, red())];
    // "abc defgh ij": split at byte 6.
    assert_eq!(
        slice_spans(&spans, 0..6),
        vec![span(0, 3, bold()), span(4, 6, red())]
    );
    assert_eq!(slice_spans(&spans, 6..12), vec![span(0, 3, red())]);
    assert_eq!(
        concat_spans(&[
            (0, &slice_spans(&spans, 0..6)),
            (6, &slice_spans(&spans, 6..12))
        ]),
        spans
    );
}

#[test]
fn reveal_units_count_chars_and_words() {
    assert_eq!(reveal_units("", RevealUnit::Char), Vec::<u32>::new());
    assert_eq!(reveal_units("  \n ", RevealUnit::Word), Vec::<u32>::new());
    assert_eq!(reveal_units("ab c", RevealUnit::Char), vec![0, 1, 3]);
    assert_eq!(reveal_units("ab  c\nd", RevealUnit::Word), vec![0, 4, 6]);
    // Polish letters are one unit each.
    assert_eq!(reveal_units("żó", RevealUnit::Char), vec![0, 2]);
    // A combining mark belongs to the char before it.
    assert_eq!(reveal_units("e\u{301}x", RevealUnit::Char), vec![0, 3]);
    // An emoji is one unit.
    assert_eq!(reveal_units("👋a", RevealUnit::Char), vec![0, 4]);
}

fn any_span_style() -> impl Strategy<Value = SpanStyle> {
    (0..4u8).prop_map(|i| match i {
        0 => bold(),
        1 => red(),
        2 => SpanStyle {
            italic: Some(true),
            ..SpanStyle::default()
        },
        _ => SpanStyle {
            size: Some(1.5),
            ..SpanStyle::default()
        },
    })
}

/// Valid spans over `content`: random char-index cuts, styled pieces, normalised.
fn spans_over(content: &str, cuts: &[usize], styles: &[SpanStyle]) -> Vec<TextSpan> {
    let bounds: Vec<u32> = content
        .char_indices()
        .map(|(at, _)| at as u32)
        .chain(std::iter::once(content.len() as u32))
        .collect();
    let mut cuts: Vec<u32> = cuts.iter().map(|&c| bounds[c % bounds.len()]).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let spans = cuts
        .windows(2)
        .zip(styles.iter().cycle())
        .enumerate()
        .filter(|(i, _)| i % 2 == 0)
        .map(|(_, (w, style))| span(w[0], w[1], *style))
        .collect();
    normalize_spans(spans)
}

proptest! {
    #[test]
    fn remapped_spans_are_always_valid(
        old in "[a-cą ]{0,20}",
        new in "[a-cą ]{0,20}",
        cuts in proptest::collection::vec(0usize..40, 0..8),
        styles in proptest::collection::vec(any_span_style(), 1..4),
    ) {
        let spans = spans_over(&old, &cuts, &styles);
        prop_assert_eq!(spans_valid(&old, &spans), Ok(()));
        prop_assert_eq!(remap_spans(&old, &old, &spans), spans.clone());
        let out = remap_spans(&old, &new, &spans);
        prop_assert_eq!(spans_valid(&new, &out), Ok(()));
    }

    #[test]
    fn set_span_style_keeps_spans_valid(
        content in "[a-cż ]{1,20}",
        cuts in proptest::collection::vec(0usize..40, 0..8),
        styles in proptest::collection::vec(any_span_style(), 1..4),
        a in 0usize..40,
        b in 0usize..40,
        value in 0..4u8,
    ) {
        let spans = spans_over(&content, &cuts, &styles);
        let bounds: Vec<u32> = content
            .char_indices()
            .map(|(at, _)| at as u32)
            .chain(std::iter::once(content.len() as u32))
            .collect();
        let (a, b) = (bounds[a % bounds.len()], bounds[b % bounds.len()]);
        prop_assume!(a != b);
        let range = a.min(b)..a.max(b);
        let value = match value {
            0 => SpanStyleValue::Weight(Some(700)),
            1 => SpanStyleValue::Weight(None),
            2 => SpanStyleValue::Size(Some(2.0)),
            _ => SpanStyleValue::Clear,
        };
        let out = set_span_style(&spans, range, &value);
        prop_assert_eq!(spans_valid(&content, &out), Ok(()));
    }

    #[test]
    fn concatenated_slices_equal_the_original(
        content in "[a-cż ]{1,20}",
        cuts in proptest::collection::vec(0usize..40, 0..8),
        styles in proptest::collection::vec(any_span_style(), 1..4),
        at in 0usize..40,
    ) {
        let spans = spans_over(&content, &cuts, &styles);
        let bounds: Vec<u32> = content
            .char_indices()
            .map(|(at, _)| at as u32)
            .chain(std::iter::once(content.len() as u32))
            .collect();
        let at = bounds[at % bounds.len()];
        let len = content.len() as u32;
        let left = slice_spans(&spans, 0..at);
        let right = slice_spans(&spans, at..len);
        prop_assert_eq!(concat_spans(&[(0, &left), (at, &right)]), spans);
    }
}

/// `remap_spans` on the longest content with one edit stays far below a frame (design §8: about
/// 1 ms). Release builds only: no timing asserts in debug.
#[cfg(not(debug_assertions))]
#[test]
fn remap_is_fast_on_the_longest_text() {
    let old: String = "lorem ipsum dolor "
        .chars()
        .cycle()
        .take(MAX_TEXT_LEN)
        .collect();
    let mut new = old.clone();
    new.insert_str(MAX_TEXT_LEN / 2, "typed");
    let spans: Vec<TextSpan> = (0..100u32)
        .map(|i| span(i * 90, i * 90 + 5, if i % 2 == 0 { bold() } else { red() }))
        .collect();
    let started = std::time::Instant::now();
    let out = remap_spans(&old, &new, &spans);
    let elapsed = started.elapsed();
    assert_eq!(out.len(), spans.len());
    assert!(
        elapsed < std::time::Duration::from_millis(20),
        "{elapsed:?}"
    );
}
