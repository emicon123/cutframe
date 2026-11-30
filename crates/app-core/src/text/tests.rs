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
    let cases: [(Edit, &str); 20] = [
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
            }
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
