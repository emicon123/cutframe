use std::sync::LazyLock;

use app_core::captions::{CaptionWord, NewCaption};
use app_core::command::{AddCaptions, CaptionOrigin, SetTrackFlag, TrackFlag};
use app_core::text::{SpanStyle, TextCase, TextHighlight};
use app_core::{TextAlign, TrackId};

use super::super::testing::{assert_names, catalog, document, edit};
use super::*;

/// Default canvas height.
const HEIGHT: u32 = 1080;

static FONTS: LazyLock<Fonts> = LazyLock::new(crate::fonts::tests::bundled);

fn parse<'a>(args: &'a Value, own: &[TextPreset]) -> Result<StyleArguments<'a>, String> {
    tauri::async_runtime::block_on(StyleArguments::parse(args, own, &FONTS))
}

/// The style of a new clip with `args`.
fn new_style(args: Value) -> Result<TextStyle, String> {
    parse(&args, &[])?.for_new_clip(HEIGHT)
}

/// `style` with `args` laid over it, as on an existing clip.
fn changed(style: &TextStyle, args: Value) -> TextStyle {
    parse(&args, &[]).unwrap().for_clip(style, HEIGHT).unwrap()
}

fn rgba(color: &str) -> Rgba8 {
    color.parse().unwrap()
}

/// A style with every switch on and nothing at its default.
fn busy() -> TextStyle {
    new_style(json!({
        "fontFamily": "Montserrat", "fontWeight": 700, "italic": true, "underline": true,
        "fontSize": 54, "color": "#ff0000", "gradient": { "to": "#00ff00", "angle": 45 },
        "case": "upper", "align": "left", "letterSpacing": 0.1, "lineSpacing": 1.5,
        "wrapWidth": 0.5, "outline": { "color": "#111111", "width": 0.1 },
        "shadow": { "color": "#22222280", "blur": 0.2, "distance": 0.1, "angle": 90 },
        "background": { "color": "#333333", "padding": 0.5, "cornerRadius": 0.4 },
        "glow": { "color": "#444444", "radius": 0.6 },
        "highlight": { "color": "#555555", "boxColor": "#666666" }, "curve": 0.25,
    }))
    .unwrap()
}

fn add_text(doc: &mut Document, args: Value) -> Result<ClipId, String> {
    let style = parse(&args, &[])?;
    let mut id = None;
    edit(doc, |project| {
        let (command, answer) = add_text_edit(project, &args, &style)?;
        id = Some(ClipId(parse_uuid(
            answer["clipIds"][0].as_str().unwrap(),
            "clipIds",
        )?));
        Ok(command)
    })?;
    Ok(id.unwrap())
}

fn update(doc: &mut Document, args: Value) -> Result<Value, String> {
    update_with(doc, args, &[])
}

fn update_with(doc: &mut Document, args: Value, own: &[TextPreset]) -> Result<Value, String> {
    let style = parse(&args, own)?;
    let mut clips = Vec::new();
    edit(doc, |project| {
        let command;
        (command, clips) = update_text_edit(project, &args, &style)?;
        Ok(command)
    })?;
    update_answer(doc.project(), &clips, &style)
}

fn style_of(doc: &Document, id: ClipId) -> TextStyle {
    text_of(doc.project(), id).unwrap().1.clone()
}

fn spans_of(doc: &Document, id: ClipId) -> Vec<(String, SpanStyle)> {
    let ClipSource::Text { content, spans, .. } = &find_clip(doc.project(), id).unwrap().source
    else {
        panic!("not a text");
    };
    spans
        .iter()
        .map(|span| (content[span.bytes()].to_owned(), span.style))
        .collect()
}

/// `count` captions of a second each; the first `timed` have word times.
fn add_captions(doc: &mut Document, count: i64, timed: i64) -> TrackId {
    let captions = (0..count)
        .map(|i| NewCaption {
            start: Time::from_seconds(i),
            end: Time::from_seconds(i + 1),
            text: "one two".into(),
            words: (i < timed)
                .then(|| CaptionWord {
                    start: Time::ZERO,
                    end: Time::from_seconds(1),
                    byte_start: 0,
                    byte_end: 3,
                })
                .into_iter()
                .collect(),
        })
        .collect();
    let command = AddCaptions::new(captions, TextStyle::default(), 0.35, CaptionOrigin::Import);
    let track = command.track_id();
    doc.execute(Box::new(command)).unwrap();
    track
}

fn captions_of(doc: &Document, track: TrackId) -> Vec<ClipId> {
    let clips = &doc.project().track(track).unwrap().clips;
    clips.iter().map(|clip| clip.id).collect()
}

/// The JSON of a track in the project summary.
fn summary(doc: &Document, track: TrackId) -> Value {
    let project = crate::ipc::types::ProjectState::new(
        doc,
        1,
        None,
        false,
        &Default::default(),
        &catalog(),
        &Default::default(),
    )
    .project;
    let view = project.tracks.iter().find(|t| t.id == track).unwrap();
    track_json(view, &project, &[])
}

fn track_of(doc: &Document, clip: ClipId) -> TrackId {
    let (track, _) = doc.project().clip(clip).unwrap();
    doc.project().tracks[track].id
}

fn own(id: &str, style: TextStyle) -> TextPreset {
    TextPreset {
        id: id.into(),
        name: "Mine".into(),
        style,
    }
}

// ---- The style arguments ----------------------------------------------------------------------

#[test]
fn every_argument_sets_its_field_and_nothing_else() {
    type Edit = fn(&mut TextStyle);
    let cases: Vec<(Value, Edit)> = vec![
        (json!({ "fontFamily": "anton" }), |s| {
            s.font.family = "Anton".into()
        }),
        (json!({ "fontWeight": 300 }), |s| s.font.weight = 300),
        (json!({ "italic": false }), |s| s.font.italic = false),
        (json!({ "underline": false }), |s| s.underline = false),
        (json!({ "fontSize": 108 }), |s| s.size = 0.1),
        // The one range that clamps.
        (json!({ "fontSize": 5000 }), |s| s.size = 1.0),
        (json!({ "fontSize": 1 }), |s| s.size = 0.01),
        (json!({ "color": "#abcdef80" }), |s| {
            s.fill.color = rgba("#abcdef80");
            s.fill.gradient.enabled = false;
        }),
        (json!({ "gradient": { "to": "#abcdef" } }), |s| {
            s.fill.gradient.to = rgba("#abcdefff")
        }),
        (json!({ "gradient": { "angle": -90 } }), |s| {
            s.fill.gradient.angle = -90.0
        }),
        (
            json!({ "color": "#abcdef", "gradient": { "to": "#123456" } }),
            |s| {
                s.fill.color = rgba("#abcdefff");
                s.fill.gradient.to = rgba("#123456ff");
            },
        ),
        (json!({ "case": "title" }), |s| s.case = TextCase::Title),
        (json!({ "align": "right" }), |s| s.align = TextAlign::Right),
        (json!({ "letterSpacing": -0.2 }), |s| {
            s.letter_spacing = -0.2
        }),
        (json!({ "lineSpacing": 3 }), |s| s.line_spacing = 3.0),
        (json!({ "wrapWidth": 0.05 }), |s| s.wrap_width = 0.05),
        (json!({ "wrapWidth": null }), |s| s.wrap = false),
        (json!({ "outline": { "width": 0.3 } }), |s| {
            s.stroke.width = 0.3
        }),
        (json!({ "outline": { "color": "#abcdef" } }), |s| {
            s.stroke.color = rgba("#abcdefff")
        }),
        (
            json!({ "shadow": { "blur": 0, "distance": 0.5, "angle": 180, "color": "#abcdef" } }),
            |s| {
                s.shadow.blur = 0.0;
                s.shadow.distance = 0.5;
                s.shadow.angle = 180.0;
                s.shadow.color = rgba("#abcdefff");
            },
        ),
        (
            json!({ "background": { "padding": 1, "cornerRadius": 0, "color": "#abcdef" } }),
            |s| {
                s.background.padding = 1.0;
                s.background.corner_radius = 0.0;
                s.background.color = rgba("#abcdefff");
            },
        ),
        (
            json!({ "glow": { "radius": 0.01, "color": "#abcdef" } }),
            |s| {
                s.glow.radius = 0.01;
                s.glow.color = rgba("#abcdefff");
            },
        ),
        (json!({ "highlight": { "color": "#abcdef" } }), |s| {
            s.highlight.color = rgba("#abcdefff")
        }),
        (json!({ "highlight": { "boxColor": null } }), |s| {
            s.highlight.box_enabled = false
        }),
        (json!({ "curve": -1 }), |s| s.curve = -1.0),
        // `null` where nothing can be switched off is the same as leaving the key out.
        (
            json!({ "fontSize": null, "color": null, "case": null }),
            |_| {},
        ),
    ];
    for (args, expected) in cases {
        let mut style = busy();
        expected(&mut style);
        assert_eq!(changed(&busy(), args.clone()), style, "{args}");
    }
}

#[test]
fn an_empty_object_switches_on_and_null_off_and_both_keep_the_values() {
    type Enabled = fn(&mut TextStyle) -> &mut bool;
    let cases: [(&str, Enabled); 6] = [
        ("gradient", |s| &mut s.fill.gradient.enabled),
        ("outline", |s| &mut s.stroke.enabled),
        ("shadow", |s| &mut s.shadow.enabled),
        ("background", |s| &mut s.background.enabled),
        ("glow", |s| &mut s.glow.enabled),
        ("highlight", |s| &mut s.highlight.enabled),
    ];
    for (key, enabled) in cases {
        let mut off = busy();
        *enabled(&mut off) = false;
        assert_eq!(changed(&busy(), json!({ key: null })), off, "{key}: null");
        assert_eq!(changed(&off, json!({ key: {} })), busy(), "{key}: {{}}");
        assert_eq!(changed(&off, json!({})), off, "{key} left out");
    }
}

#[test]
fn a_color_alone_is_a_solid_fill() {
    let style = changed(&busy(), json!({ "color": "#ffffff" }));
    assert!(!style.fill.gradient.enabled);
    let both = json!({ "gradient": {}, "color": "#ffffff" });
    assert!(changed(&busy(), both).fill.gradient.enabled);
}

#[test]
fn bad_values_name_the_argument_and_what_it_takes() {
    for (args, problem) in [
        (
            json!({ "fontWeight": 99 }),
            "fontWeight must be within 100..=900, not 99",
        ),
        (json!({ "fontWeight": 70000 }), "fontWeight must be within"),
        (json!({ "fontWeight": 400.5 }), "fontWeight must be a"),
        (json!({ "italic": "yes" }), "italic must be true or false"),
        (json!({ "underline": 1 }), "underline must be"),
        (json!({ "fontSize": "big" }), "fontSize must be a number"),
        (json!({ "color": "red" }), "color: 'red' is not a colour"),
        (
            json!({ "case": "loud" }),
            "case must be asTyped, upper, lower or title, not 'loud'",
        ),
        (
            json!({ "align": "justify" }),
            "align must be left, center or right",
        ),
        (
            json!({ "letterSpacing": 1.1 }),
            "letterSpacing must be within -0.2..=1, not 1.1",
        ),
        (
            json!({ "lineSpacing": 0.4 }),
            "lineSpacing must be within 0.5..=3",
        ),
        (
            json!({ "wrapWidth": 0.04 }),
            "wrapWidth must be within 0.05..=2",
        ),
        (json!({ "wrapWidth": false }), "wrapWidth must be a number"),
        (
            json!({ "outline": { "width": 1 } }),
            "outline.width must be within 0..=0.3, not 1",
        ),
        (
            json!({ "outline": true }),
            "outline must be an object with color, width",
        ),
        (
            json!({ "outline": { "colour": "#fff" } }),
            "unknown key 'colour' in outline: it takes color, width",
        ),
        (
            json!({ "shadow": { "blur": 0.6 } }),
            "shadow.blur must be within 0..=0.5",
        ),
        (
            json!({ "shadow": { "distance": -1 } }),
            "shadow.distance must be within",
        ),
        (
            json!({ "shadow": { "angle": 181 } }),
            "shadow.angle must be within -180..=180",
        ),
        (
            json!({ "gradient": { "angle": 360 } }),
            "gradient.angle must be within",
        ),
        (
            json!({ "gradient": { "to": "blue" } }),
            "gradient.to: 'blue'",
        ),
        (
            json!({ "gradient": { "from": "#fff" } }),
            "unknown key 'from' in gradient",
        ),
        (
            json!({ "background": { "padding": 2 } }),
            "background.padding must be within 0..=1",
        ),
        (
            json!({ "background": { "cornerRadius": -0.1 } }),
            "background.cornerRadius",
        ),
        (
            json!({ "background": { "radius": 1 } }),
            "unknown key 'radius' in background",
        ),
        (
            json!({ "glow": { "radius": 0 } }),
            "glow.radius must be within 0.01..=1",
        ),
        (json!({ "glow": [] }), "glow must be an object"),
        (
            json!({ "highlight": { "boxColor": 5 } }),
            "highlight.boxColor must be a string",
        ),
        (
            json!({ "highlight": { "box": true } }),
            "unknown key 'box' in highlight",
        ),
        (json!({ "curve": 1.5 }), "curve must be within -1..=1"),
        (json!({ "preset": "neonn" }), "preset 'neonn' is unknown"),
        (json!({ "preset": "shortsPop" }), "caption:shortsPop"),
        (json!({ "preset": 3 }), "preset must be a string"),
        (json!({ "fontFamily": 3 }), "fontFamily must be a string"),
    ] {
        let error = new_style(args.clone()).unwrap_err();
        assert!(error.contains(problem), "{args}: {error}");
    }
}

#[test]
fn the_arguments_go_over_the_preset_in_any_order() {
    let json: Value = serde_json::from_str(
        r##"{ "fontSize": 54, "outline": { "width": 0.2 }, "preset": "boldOutline" }"##,
    )
    .unwrap();
    let preset = &text_library().styles[1].style;
    let mut expected = preset.clone();
    expected.size = 0.05;
    expected.stroke.width = 0.2;
    assert_eq!(new_style(json.clone()).unwrap(), expected);
    // On a clip the preset replaces what the clip had.
    let expected = TextStyle {
        highlight: busy().highlight,
        ..expected
    };
    assert_eq!(changed(&busy(), json), expected);
}

#[test]
fn only_a_caption_preset_changes_the_highlight_of_a_clip() {
    let karaoke = TextHighlight {
        enabled: true,
        ..TextHighlight::default()
    };
    let style = TextStyle {
        highlight: karaoke,
        ..TextStyle::default()
    };
    assert!(
        changed(&style, json!({ "preset": "neon" }))
            .highlight
            .enabled
    );
    assert!(
        !changed(&style, json!({ "preset": "caption:clean" }))
            .highlight
            .enabled
    );
    let plain = TextStyle::default();
    let pop = changed(&plain, json!({ "preset": "caption:shortsPop" }));
    assert!(pop.highlight.box_enabled);

    let mine = [own("0192", style.clone())];
    let args = json!({ "preset": "0192" });
    let preset = parse(&args, &mine).unwrap();
    assert_eq!(preset.for_clip(&plain, HEIGHT).unwrap(), plain);
    // A new clip gets the whole style.
    assert_eq!(preset.for_new_clip(HEIGHT).unwrap(), style);
}

#[test]
fn every_preset_can_be_used_and_described() {
    let library = text_library();
    let listed = styles_json(&[own("0192", busy())], HEIGHT);
    for (list, count) in [("styles", 15), ("captionStyles", 5), ("ownStyles", 1)] {
        assert_eq!(listed[list].as_array().unwrap().len(), count, "{list}");
    }
    let bundled = library.styles.iter().chain(&library.caption_styles);
    let entries = listed["styles"].as_array().unwrap().iter();
    let entries = entries.chain(listed["captionStyles"].as_array().unwrap());
    for (entry, preset) in entries.zip(bundled) {
        assert_eq!(entry["name"], preset.name.en);
        let by_id = new_style(json!({ "preset": entry["preset"] })).unwrap();
        assert_eq!(by_id, preset.style, "{}", entry["preset"]);
        // And what it says it sets makes the same picture.
        let by_arguments = new_style(entry["style"].clone()).unwrap();
        assert_eq!(
            style_json(&by_arguments, HEIGHT),
            style_json(&by_id, HEIGHT)
        );
    }
    assert_eq!(listed["ownStyles"][0]["preset"], "0192");
    let templates = listed["templates"].as_array().unwrap();
    assert_eq!(templates.len(), 13);
    assert_eq!(templates[1]["template"], "lowerThird");
    assert_eq!(templates[1]["defaultText"], "Your name\nWhat you do");
    assert_eq!(
        templates[1]["animations"][0],
        json!({ "slot": "in", "effectId": "slide-in-left" })
    );
    assert_eq!(templates[1]["positionX"], -0.25);
    assert_eq!(templates[0]["positionX"], 0.0);
}

#[test]
fn the_arguments_are_those_of_the_schema() {
    let tools = mcp::tools::all_tools();
    let schema = |name: &str| {
        let tool = tools.iter().find(|tool| tool.name == name).unwrap();
        tool.input_schema["properties"].clone()
    };
    let captions = schema("import_subtitles");
    let mut known: Vec<&str> = captions
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .filter(|key| !["path", "positionY"].contains(key))
        .collect();
    let mut handled = STYLE_ARGUMENTS.to_vec();
    known.sort_unstable();
    handled.sort_unstable();
    assert_eq!(handled, known);
    for key in STYLE_ARGUMENTS {
        let kind = &captions[key]["type"];
        let nullable = kind.as_array().is_some_and(|k| k.contains(&json!("null")));
        assert_eq!(nullable, SWITCHES.contains(&key), "{key}");
    }
}

// ---- Fonts ------------------------------------------------------------------------------------

#[test]
fn an_unknown_font_is_an_error_with_near_matches() {
    let family = |name: &str| new_style(json!({ "fontFamily": name })).map(|s| s.font.family);
    assert_eq!(family(" bebas NEUE ").unwrap(), "Bebas Neue");
    assert_eq!(
        family("Monserrat").unwrap_err(),
        "font 'Monserrat' is not installed; similar: Montserrat (bundled). Call list_fonts for \
         all of them"
    );
    assert_eq!(
        family("Papyrus").unwrap_err(),
        "font 'Papyrus' is not installed. Call list_fonts for all of them"
    );
}

#[test]
fn an_own_style_whose_font_is_gone_needs_another_font() {
    let mut style = TextStyle::default();
    style.font.family = "Lobstr".into();
    let mine = [own("0192", style)];
    let gone = json!({ "preset": "0192" });
    assert_names(parse(&gone, &mine), "similar: Lobster (bundled)");
    let other = json!({ "preset": "0192", "fontFamily": "Anton" });
    let style = parse(&other, &mine).unwrap().for_new_clip(HEIGHT).unwrap();
    assert_eq!(style.font.family, "Anton");
}

#[test]
fn fonts_are_listed_bundled_first_and_searched_by_words() {
    let library = FONTS.handle.library();
    let mut families = library.families.clone();
    families.insert(
        0,
        FontFamily {
            family: "Aardvark Neue".into(),
            origin: engine::text::FontOrigin::System,
            styles: vec![engine::text::FontStyle {
                weight: 400,
                italic: false,
            }],
        },
    );
    let list = |args: Value| fonts_json(&families, &args);
    let names = |answer: &Value| -> Vec<String> {
        let fonts = answer["fonts"].as_array().unwrap().iter();
        fonts
            .map(|font| font["family"].as_str().unwrap().to_owned())
            .collect()
    };
    let all = list(json!({})).unwrap();
    assert_eq!(
        names(&all),
        [
            "Anton",
            "Bebas Neue",
            "Lobster",
            "Montserrat",
            "Noto Sans",
            "Aardvark Neue"
        ]
    );
    assert_eq!(all["total"], 6);
    assert!(all.get("note").is_none());
    assert_eq!(
        all["fonts"][4],
        json!({ "family": "Noto Sans", "source": "bundled", "weights": [400, 700],
                "italicWeights": [400, 700] })
    );
    assert!(all["fonts"][0].get("italicWeights").is_none());
    assert_eq!(
        names(&list(json!({ "query": "neue BEB" })).unwrap()),
        ["Bebas Neue"]
    );
    let short = list(json!({ "query": "neue", "limit": 1 })).unwrap();
    assert_eq!(names(&short), ["Bebas Neue"]);
    assert_eq!(short["total"], 2);
    assert!(short["note"].as_str().unwrap().starts_with("1 more"));
    for limit in [0, 501] {
        assert_names(
            list(json!({ "limit": limit })),
            "limit must be within 1..=500",
        );
    }
}

// ---- Adding -----------------------------------------------------------------------------------

#[test]
fn a_new_text_has_its_style_time_and_place() {
    let (mut doc, ..) = document();
    let id = add_text(
        &mut doc,
        json!({ "content": "Tytuł", "startSec": 1, "durationSec": 2, "preset": "fire",
                "positionX": -0.25, "positionY": 0.9 }),
    )
    .unwrap();
    let clip = find_clip(doc.project(), id).unwrap();
    assert_eq!((seconds(clip.start), seconds(clip.duration)), (1.0, 2.0));
    let position = clip.visual.as_ref().unwrap().position.value;
    // Held inside the canvas.
    assert_eq!((position.x, position.y), (-0.25, 0.5));
    assert_eq!(style_of(&doc, id), text_library().styles[11].style);

    let plain = add_text(&mut doc, json!({ "content": "x", "startSec": 6 })).unwrap();
    assert_eq!(style_of(&doc, plain), TextStyle::default());
    assert_eq!(
        seconds(find_clip(doc.project(), plain).unwrap().duration),
        3.0
    );
}

#[test]
fn every_template_makes_its_title() {
    let catalog = catalog();
    for template in &text_library().templates {
        let (mut doc, ..) = document();
        let args = json!({ "template": template.id, "content": "Mój tekst", "startSec": 1,
                           "durationSec": 4 });
        let mut id = None;
        edit(&mut doc, |project| {
            let (command, clip) = template_edit(project, &catalog, &args)?;
            id = Some(clip);
            Ok(command)
        })
        .unwrap();
        let id = id.unwrap();
        let clip = find_clip(doc.project(), id).unwrap();
        let (content, style) = text_of(doc.project(), id).unwrap();
        assert_eq!((content, style), ("Mój tekst", &template.style));
        assert_eq!((seconds(clip.start), seconds(clip.duration)), (1.0, 4.0));
        assert!(!template.animations.is_empty());
        for animation in &template.animations {
            let set = clip.animations.slot(animation.slot).unwrap();
            assert_eq!(set.effect.id, animation.effect, "{}", template.id);
        }
        let position = clip.visual.as_ref().unwrap().position.value;
        assert_eq!(position, template.position.unwrap_or_default());
    }
}

#[test]
fn an_unknown_template_lists_the_right_ones() {
    let (doc, ..) = document();
    let edit = |args: Value| template_edit(doc.project(), &catalog(), &args);
    let error = edit(json!({ "template": "title", "content": "x", "startSec": 0 })).unwrap_err();
    assert!(error.contains("bigTitle, lowerThird"), "{error}");
    assert_names(
        edit(json!({ "template": "quote", "startSec": 0 })),
        "content",
    );
}

// ---- Updating ---------------------------------------------------------------------------------

#[test]
fn one_step_changes_text_style_and_position() {
    let (mut doc, ..) = document();
    let id = add_text(&mut doc, json!({ "content": "a", "startSec": 0 })).unwrap();
    let steps = doc.history_len();
    let answer = update(
        &mut doc,
        json!({ "clipId": id, "content": "Nowy tytuł", "fontFamily": "Anton", "outline": {},
                "positionX": 0.1, "positionY": -0.3 }),
    )
    .unwrap();
    assert_eq!(doc.history_len(), steps + 1);
    assert_eq!(
        answer,
        json!({
            "clipId": id,
            "clips": 1,
            "textStyle": {
                "fontFamily": "Anton",
                "outline": { "color": "#000000ff", "width": 0.08 },
            },
        })
    );
    assert_eq!(text_of(doc.project(), id).unwrap().0, "Nowy tytuł");
    let clip = find_clip(doc.project(), id).unwrap();
    let position = clip.visual.as_ref().unwrap().position.value;
    assert_eq!((position.x, position.y), (0.1, -0.3));
    // The same again changes nothing and adds no step.
    update(&mut doc, json!({ "clipId": id, "fontFamily": "Anton" })).unwrap();
    assert_eq!(doc.history_len(), steps + 1);
}

#[test]
fn the_step_is_named_after_what_changed_first() {
    let (mut doc, ..) = document();
    let id = add_text(&mut doc, json!({ "content": "a b", "startSec": 0 })).unwrap();
    for (args, label) in [
        (
            json!({ "content": "b c", "italic": true }),
            HistoryLabel::SetText,
        ),
        (
            json!({ "italic": false, "positionX": 0.1 }),
            HistoryLabel::SetTextStyle,
        ),
        (json!({ "positionX": 0.2 }), HistoryLabel::SetClipProperty),
        (
            json!({ "parts": [{ "words": [1, 1], "italic": true }] }),
            HistoryLabel::SetTextFormat,
        ),
    ] {
        let mut args = args;
        args["clipId"] = json!(id);
        let style = parse(&args, &[]).unwrap();
        let (command, _) = update_text_edit(doc.project(), &args, &style).unwrap();
        assert_eq!(command.label(), label, "{args}");
        doc.execute(command).unwrap();
    }
}

#[test]
fn a_whole_track_is_restyled_in_one_step_and_keeps_its_differences() {
    let (mut doc, ..) = document();
    let track = add_captions(&mut doc, 300, 200);
    let captions = captions_of(&doc, track);
    update(
        &mut doc,
        json!({ "clipId": captions[7], "color": "#ff0000" }),
    )
    .unwrap();
    let steps = doc.history_len();
    let answer = update(
        &mut doc,
        json!({ "trackId": track, "fontWeight": 700, "highlight": { "color": "#00ff00" } }),
    )
    .unwrap();
    assert_eq!(doc.history_len(), steps + 1);
    assert_eq!(answer, json!({ "clips": 300, "withoutWordTimes": 100 }));
    for &id in &captions {
        let style = style_of(&doc, id);
        assert_eq!(style.font.weight, 700);
        assert!(style.highlight.enabled);
        let red = id == captions[7];
        assert_eq!(style.fill.color == rgba("#ff0000ff"), red);
    }
    // Some of them, each once.
    let some = json!({ "clipIds": [captions[0], captions[1], captions[0]], "curve": 0.5 });
    assert_eq!(update(&mut doc, some).unwrap(), json!({ "clips": 2 }));
    assert_eq!(style_of(&doc, captions[1]).curve, 0.5);
    assert_eq!(style_of(&doc, captions[2]).curve, 0.0);
}

#[test]
fn a_caption_preset_with_a_highlight_counts_captions_without_times() {
    let (mut doc, ..) = document();
    let track = add_captions(&mut doc, 3, 1);
    let args = |preset: &str| json!({ "trackId": track, "preset": preset });
    let answer = update(&mut doc, args("caption:yellowKaraoke")).unwrap();
    assert_eq!(answer, json!({ "clips": 3, "withoutWordTimes": 2 }));
    let answer = update(&mut doc, args("caption:clean")).unwrap();
    assert_eq!(answer, json!({ "clips": 3 }));
}

#[test]
fn a_bad_call_changes_nothing() {
    let (mut doc, color, _) = document();
    let track = add_captions(&mut doc, 2, 0);
    let captions = captions_of(&doc, track);
    let id = captions[0];
    let main = track_of(&doc, color);
    let missing = ClipId::new();
    let before = doc.snapshot();
    for (args, problem) in [
        (
            json!({ "italic": true }),
            "exactly one of clipId, clipIds and trackId",
        ),
        (
            json!({ "clipId": id, "trackId": track, "italic": true }),
            "exactly one of",
        ),
        (
            json!({ "clipIds": [], "italic": true }),
            "clipIds must name at least one clip",
        ),
        (json!({ "clipId": id }), "give content, parts, positionX"),
        (
            json!({ "clipId": id, "color": null }),
            "give content, parts, positionX",
        ),
        (json!({ "clipId": color, "italic": true }), "is not a text"),
        (
            json!({ "clipIds": [id, color], "italic": true }),
            "is not a text",
        ),
        (
            json!({ "clipIds": [id, missing], "italic": true }),
            "is not in the project",
        ),
        (
            json!({ "trackId": main, "italic": true }),
            "has no text clips",
        ),
        (
            json!({ "trackId": TrackId::new(), "italic": true }),
            "is not in the project",
        ),
        (
            json!({ "trackId": track, "content": "x" }),
            "a single clip, not 2",
        ),
        (
            json!({ "trackId": track, "parts": [{ "words": [1, 1], "italic": true }] }),
            "a single clip",
        ),
        (
            json!({ "clipId": id, "content": "x", "fontFamily": "Nope" }),
            "font 'Nope'",
        ),
        (json!({ "clipId": id, "content": "x", "curve": 2 }), "curve"),
        (
            json!({ "clipId": id, "content": "x", "parts": [] }),
            "parts must be an array of 1 to 50",
        ),
    ] {
        let error = update(&mut doc, args.clone()).unwrap_err();
        assert!(error.contains(problem), "{args}: {error}");
        assert_eq!(*doc.snapshot(), *before, "{args}");
    }
    doc.execute(Box::new(SetTrackFlag::new(track, TrackFlag::Locked, true)))
        .unwrap();
    let steps = doc.history_len();
    let locked = update(&mut doc, json!({ "trackId": track, "italic": true }));
    assert_names(locked, "locked");
    assert_eq!(doc.history_len(), steps);
}

#[test]
fn a_position_with_keyframes_is_refused() {
    let (mut doc, ..) = document();
    let id = add_text(&mut doc, json!({ "content": "a", "startSec": 0 })).unwrap();
    doc.execute(Box::new(app_core::command::ToggleKeyframe::new(
        vec![app_core::command::AnimRef {
            clip: id,
            target: app_core::command::AnimTarget::Clip {
                property: PropertyKey::Position,
            },
        }],
        Time::ZERO,
    )))
    .unwrap();
    let error = update(&mut doc, json!({ "clipId": id, "positionX": 0 })).unwrap_err();
    assert!(error.contains("has keyframes"), "{error}");
    update(&mut doc, json!({ "clipId": id, "italic": true })).unwrap();
}

// ---- Parts ------------------------------------------------------------------------------------

#[test]
fn parts_are_words_or_characters_whatever_their_bytes() {
    let (mut doc, ..) = document();
    let id = add_text(
        &mut doc,
        json!({ "content": "Zażółć  gęślą\n🎬 jaźń", "startSec": 0 }),
    )
    .unwrap();
    update(
        &mut doc,
        json!({ "clipId": id, "parts": [
            { "words": [2, 3], "color": "#ff0000", "sizeScale": 1.5 },
            { "chars": [3, 4], "fontWeight": 700, "italic": true, "underline": true },
        ] }),
    )
    .unwrap();
    let spans = spans_of(&doc, id);
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0].0, "żó");
    assert_eq!(
        spans[0].1,
        SpanStyle {
            weight: Some(700),
            italic: Some(true),
            underline: Some(true),
            ..SpanStyle::default()
        }
    );
    assert_eq!(spans[1].0, "gęślą\n🎬");
    assert_eq!(
        spans[1].1,
        SpanStyle {
            color: Some(rgba("#ff0000ff")),
            size: Some(1.5),
            ..SpanStyle::default()
        }
    );
    // The summary speaks of the same characters.
    assert_eq!(
        summary(&doc, track_of(&doc, id))["clips"][0]["textParts"],
        json!([
            { "chars": [3, 4], "text": "żó", "fontWeight": 700, "italic": true, "underline": true },
            { "chars": [9, 15], "text": "gęślą\n🎬", "color": "#ff0000ff", "sizeScale": 1.5 },
        ])
    );

    // `null` takes one value away, `clear` all of them before the rest is set.
    update(
        &mut doc,
        json!({ "clipId": id, "parts": [
            { "words": [2, 3], "color": null },
            { "chars": [3, 4], "clear": true, "italic": true },
        ] }),
    )
    .unwrap();
    let spans = spans_of(&doc, id);
    assert_eq!(spans[0].1.italic, Some(true));
    assert_eq!(spans[0].1.weight, None);
    assert_eq!(spans[1].1.color, None);
    assert_eq!(spans[1].1.size, Some(1.5));
    update(
        &mut doc,
        json!({ "clipId": id, "parts": [{ "chars": [1, 20], "clear": true }] }),
    )
    .unwrap();
    assert!(spans_of(&doc, id).is_empty());
}

#[test]
fn parts_count_in_the_new_content() {
    let (mut doc, ..) = document();
    let id = add_text(&mut doc, json!({ "content": "a", "startSec": 0 })).unwrap();
    let parts = json!([{ "words": [3, 3], "color": "#ff0000" }]);
    update(
        &mut doc,
        json!({ "clipId": id, "content": "raz dwa trzy", "parts": parts }),
    )
    .unwrap();
    assert_eq!(spans_of(&doc, id)[0].0, "trzy");
    // A new style of the clip leaves its parts.
    update(&mut doc, json!({ "clipId": id, "preset": "neon" })).unwrap();
    assert_eq!(spans_of(&doc, id)[0].0, "trzy");
}

#[test]
fn bad_parts_say_what_is_wrong() {
    let parts = |part: Value| part_edits(&json!([part]), "raz dwa");
    for (part, problem) in [
        (
            json!({ "italic": true }),
            "parts[0].words or chars is required",
        ),
        (
            json!({ "words": [1, 1], "chars": [1, 1], "italic": true }),
            "not both",
        ),
        (
            json!({ "words": [1, 3], "italic": true }),
            "parts[0].words: the text has 2 words",
        ),
        (
            json!({ "chars": [8, 8], "italic": true }),
            "parts[0].chars: the text has 7 chars",
        ),
        (json!({ "words": [0, 1], "italic": true }), "counted from 1"),
        (json!({ "words": [1], "italic": true }), "[first, last]"),
        (json!({ "words": 1, "italic": true }), "[first, last]"),
        (
            json!({ "words": [2, 1], "italic": true }),
            "first before last",
        ),
        (json!({ "words": [1, 1] }), "parts[0] changes nothing"),
        (
            json!({ "words": [1, 1], "clear": false }),
            "parts[0] changes nothing",
        ),
        (
            json!({ "words": [1, 1], "bold": true }),
            "unknown key 'bold' in parts[0]",
        ),
        (
            json!({ "words": [1, 1], "sizeScale": 5 }),
            "parts[0].sizeScale must be within 0.25..=4",
        ),
        (
            json!({ "words": [1, 1], "fontWeight": 1000 }),
            "parts[0].fontWeight must be within",
        ),
        (
            json!({ "words": [1, 1], "color": "red" }),
            "parts[0].color: 'red'",
        ),
        (json!("raz"), "parts[0] must be an object"),
    ] {
        assert_names(parts(part), problem);
    }
    let many = vec![json!({ "words": [1, 1], "italic": true }); 51];
    assert_names(part_edits(&json!(many), "raz"), "1 to 50");
}

// ---- Reading ----------------------------------------------------------------------------------

#[test]
fn a_style_that_is_read_makes_the_same_style_again() {
    assert!(style_json(&TextStyle::default(), HEIGHT).is_empty());
    for height in [1080, 1920, 2160, 720] {
        let args = Value::Object(style_json(&busy(), height));
        assert_eq!(args.as_object().unwrap().len(), 18, "all but preset");
        let again = parse(&args, &[]).unwrap().for_new_clip(height).unwrap();
        assert_eq!(again, busy());
    }
    let narrow = TextStyle {
        wrap: false,
        ..TextStyle::default()
    };
    assert_eq!(
        Value::Object(style_json(&narrow, HEIGHT)),
        json!({ "wrapWidth": null })
    );
}

#[test]
fn the_summary_writes_a_shared_style_once() {
    let (mut doc, ..) = document();
    let track = add_captions(&mut doc, 5, 0);
    let captions = captions_of(&doc, track);
    let plain = summary(&doc, track);
    assert!(plain.get("textStyle").is_none());
    assert!(plain["clips"][0].get("textStyle").is_none());

    // One clip: its own style. Two alike: the style of the track.
    update(&mut doc, json!({ "clipId": captions[0], "italic": true })).unwrap();
    let one = summary(&doc, track);
    assert!(one.get("textStyle").is_none());
    assert_eq!(one["clips"][0]["textStyle"], json!({ "italic": true }));

    update(&mut doc, json!({ "clipIds": captions, "italic": true })).unwrap();
    update(&mut doc, json!({ "clipId": captions[1], "italic": false })).unwrap();
    update(
        &mut doc,
        json!({ "clipId": captions[2], "underline": true }),
    )
    .unwrap();
    let all = summary(&doc, track);
    assert_eq!(all["textStyle"], json!({ "italic": true }));
    assert!(all["clips"][0].get("textStyle").is_none());
    assert_eq!(all["clips"][1]["textStyle"], json!({}));
    assert_eq!(
        all["clips"][2]["textStyle"],
        json!({ "italic": true, "underline": true })
    );
}
