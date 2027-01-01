//! Fonts, text styles, templates and the tools that make and change texts (design `mcp-server.md`
//! §6.8, task 1006).

use std::ops::{Range, RangeInclusive};

use app_core::command::{PropertyKey, SetTextSpanStyle};
use app_core::text::{
    ANGLE_RANGE, BACKGROUND_LENGTH_RANGE, CURVE_RANGE, FONT_WEIGHT_RANGE, GLOW_RADIUS_RANGE,
    LETTER_SPACING_RANGE, LINE_SPACING_RANGE, SHADOW_LENGTH_RANGE, SPAN_SIZE_RANGE,
    STROKE_WIDTH_RANGE, SpanStyleValue, StylePreset, TEXT_SIZE_RANGE, TemplatePreset, TextSpan,
    WRAP_WIDTH_RANGE, text_library,
};
use app_core::{ClipSource, Rgba8, TextStyle};
use engine::text::{FontFamily, FontLibrary};
use serde::de::DeserializeOwned;
use serde_json::Map;

use super::structure::{find_track, place};
use super::*;
use crate::fonts::{Fonts, origin_name, similar_families};
use crate::ipc::commands::text_template_command;
use crate::ipc::types::{TextTemplate, TrackView};
use crate::presets::TextPreset;

/// Families `list_fonts` gives without a `limit`.
const DEFAULT_FONT_LIMIT: u32 = 60;
const MAX_FONT_LIMIT: u32 = 500;
/// Most `parts` of one `update_text`.
const MAX_PARTS: usize = 50;
/// What the id of a caption style starts with: both lists have a `boldOutline`.
const CAPTION_PREFIX: &str = "caption:";

// ---- Tools ------------------------------------------------------------------------------------

pub(super) async fn list_fonts(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let fonts = app.state::<AppState>().fonts.clone();
    let library = fonts.full().await.map_err(|err| err.to_string())?;
    Ok(ToolOutcome::json(&fonts_json(&library.families, args)?))
}

pub(super) fn list_text_styles(app: &AppHandle) -> ToolOutcome {
    let state = app.state::<AppState>();
    let height = state.snapshot().settings.height;
    ToolOutcome::json(&styles_json(&state.presets.list_text(), height))
}

pub(super) async fn add_text(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let style = StyleArguments::read(app, args).await?;
    let mut answer = None;
    run_edit(app, |project| {
        let (command, added) = add_text_edit(project, args, &style)?;
        answer = Some(added);
        Ok(Some(command))
    })?;
    Ok(ToolOutcome::json(&json!(answer)))
}

pub(super) async fn update_text(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let style = StyleArguments::read(app, args).await?;
    let mut clips = Vec::new();
    let project = run_edit(app, |project| {
        let command;
        (command, clips) = update_text_edit(project, args, &style)?;
        Ok(Some(command))
    })?;
    Ok(ToolOutcome::json(&update_answer(&project, &clips, &style)?))
}

pub(super) fn add_text_template(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let catalog = Arc::clone(&app.state::<AppState>().effects);
    place(app, |project| template_edit(project, &catalog, args))
}

// ---- Fonts and styles to choose from ----------------------------------------------------------

/// `families` bundled first, then imported, then system, each by name.
fn fonts_json(families: &[FontFamily], args: &Value) -> Result<Value, String> {
    let limit = opt_u32(args, "limit")?.unwrap_or(DEFAULT_FONT_LIMIT);
    if !(1..=MAX_FONT_LIMIT).contains(&limit) {
        return Err(format!(
            "limit must be within 1..={MAX_FONT_LIMIT}, not {limit}"
        ));
    }
    let query = opt_str(args, "query")?.unwrap_or("").to_lowercase();
    let mut found: Vec<&FontFamily> = families
        .iter()
        .filter(|family| {
            let name = family.family.to_lowercase();
            query.split_whitespace().all(|word| name.contains(word))
        })
        .collect();
    // Stable: the library is sorted by name.
    found.sort_by_key(|family| family.origin);
    let listed = found.iter().take(limit as usize).map(|family| {
        let weights = |italic: bool| -> Vec<u16> {
            let styles = family.styles.iter();
            styles
                .filter(|style| style.italic == italic)
                .map(|style| style.weight)
                .collect()
        };
        let mut json = json!({
            "family": family.family,
            "source": origin_name(family.origin),
            "weights": weights(false),
        });
        let italic = weights(true);
        if !italic.is_empty() {
            json["italicWeights"] = json!(italic);
        }
        json
    });
    let mut answer = json!({ "fonts": listed.collect::<Vec<_>>(), "total": found.len() });
    let left_out = found.len().saturating_sub(limit as usize);
    if left_out > 0 {
        answer["note"] = json!(format!(
            "{left_out} more families are not listed; give query, or a limit up to {MAX_FONT_LIMIT}"
        ));
    }
    Ok(answer)
}

fn styles_json(own: &[TextPreset], canvas_height: u32) -> Value {
    let library = text_library();
    let entry = |preset: String, name: &str, style: &TextStyle| json!({ "preset": preset, "name": name, "style": style_json(style, canvas_height) });
    let bundled = |presets: &[StylePreset], prefix: &str| -> Vec<Value> {
        let presets = presets.iter();
        presets
            .map(|p| entry(format!("{prefix}{}", p.id), &p.name.en, &p.style))
            .collect()
    };
    let own = own.iter().map(|p| entry(p.id.clone(), &p.name, &p.style));
    let template = |template: &TemplatePreset| {
        let position = template.position.unwrap_or_default();
        let animations = template.animations.iter();
        json!({
            "template": template.id,
            "name": template.name.en,
            "defaultText": template.text.en,
            "style": style_json(&template.style, canvas_height),
            "animations": animations
                .map(|a| json!({ "slot": a.slot, "effectId": a.effect }))
                .collect::<Vec<_>>(),
            "positionX": number(position.x),
            "positionY": number(position.y),
        })
    };
    json!({
        "styles": bundled(&library.styles, ""),
        "captionStyles": bundled(&library.caption_styles, CAPTION_PREFIX),
        "ownStyles": own.collect::<Vec<_>>(),
        "templates": library.templates.iter().map(template).collect::<Vec<_>>(),
    })
}

// ---- The style arguments ----------------------------------------------------------------------

/// The style arguments of a tool (`text_style_properties` in `crates/mcp`).
const STYLE_ARGUMENTS: [&str; 19] = [
    "preset",
    "fontFamily",
    "fontWeight",
    "italic",
    "underline",
    "fontSize",
    "color",
    "gradient",
    "case",
    "align",
    "letterSpacing",
    "lineSpacing",
    "wrapWidth",
    "outline",
    "shadow",
    "background",
    "glow",
    "highlight",
    "curve",
];
/// Those where `null` switches something off; elsewhere it is the same as leaving the key out.
const SWITCHES: [&str; 7] = [
    "gradient",
    "wrapWidth",
    "outline",
    "shadow",
    "background",
    "glow",
    "highlight",
];

/// The style arguments of one call, checked: laying them over a style cannot fail because of them.
#[derive(Debug)]
pub(super) struct StyleArguments<'a> {
    args: &'a Value,
    preset: Option<Preset>,
    /// The font of `fontFamily`, or of an own preset, as the library spells it.
    family: Option<String>,
}

#[derive(Debug, Clone)]
struct Preset {
    style: TextStyle,
    kind: PresetKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PresetKind {
    Title,
    Caption,
    Own,
}

impl<'a> StyleArguments<'a> {
    /// Checks every argument, the preset and the font, before anything is edited or started.
    pub(super) async fn read(app: &AppHandle, args: &'a Value) -> Result<Self, String> {
        let state = app.state::<AppState>();
        let (own, fonts) = (state.presets.list_text(), state.fonts.clone());
        Self::parse(args, &own, &fonts).await
    }

    async fn parse(args: &'a Value, own: &[TextPreset], fonts: &Fonts) -> Result<Self, String> {
        let preset = opt_str(args, "preset")?
            .map(|id| find_preset(id, own))
            .transpose()?;
        let mut style = Self {
            args,
            preset,
            family: None,
        };
        style.for_new_clip(app_core::ProjectSettings::default().height)?;
        let own_font = style
            .preset
            .as_ref()
            .filter(|preset| preset.kind == PresetKind::Own)
            .map(|preset| preset.style.font.family.as_str());
        if let Some(name) = opt_str(args, "fontFamily")?.or(own_font) {
            style.family = Some(installed_font(fonts, name).await?);
        }
        Ok(style)
    }

    /// Whether the call has any style argument.
    fn given(&self) -> bool {
        STYLE_ARGUMENTS.iter().any(|key| {
            let value = self.args.get(key);
            value.is_some_and(|value| !value.is_null() || SWITCHES.contains(key))
        })
    }

    /// Whether the call switches the karaoke highlight on.
    fn highlights(&self) -> bool {
        match self.args.get("highlight") {
            Some(value) => value.is_object(),
            None => self.preset.as_ref().is_some_and(|preset| {
                preset.kind == PresetKind::Caption && preset.style.highlight.enabled
            }),
        }
    }

    /// The style of a new clip: the default or the whole preset, with the arguments over it.
    pub(super) fn for_new_clip(&self, canvas_height: u32) -> Result<TextStyle, String> {
        let base = self.preset.as_ref().map(|preset| preset.style.clone());
        self.over(base.unwrap_or_default(), canvas_height)
    }

    /// The new style of a clip that has `style`. A title or own preset leaves the karaoke highlight
    /// alone, as a click in the editor does.
    fn for_clip(&self, style: &TextStyle, canvas_height: u32) -> Result<TextStyle, String> {
        let base = match &self.preset {
            None => style.clone(),
            Some(preset) if preset.kind == PresetKind::Caption => preset.style.clone(),
            Some(preset) => TextStyle {
                highlight: style.highlight,
                ..preset.style.clone()
            },
        };
        self.over(base, canvas_height)
    }

    fn over(&self, mut style: TextStyle, canvas_height: u32) -> Result<TextStyle, String> {
        if let Some(family) = &self.family {
            style.font.family.clone_from(family);
        }
        set_font_and_lines(&mut style, self.args, canvas_height)?;
        set_decorations(&mut style, self.args)?;
        Ok(style)
    }
}

/// `id` as `list_text_styles` gives it.
fn find_preset(id: &str, own: &[TextPreset]) -> Result<Preset, String> {
    let library = text_library();
    let bundled = |presets: &[StylePreset], id: &str, kind| {
        let preset = presets.iter().find(|preset| preset.id == id)?;
        Some(Preset {
            style: preset.style.clone(),
            kind,
        })
    };
    let found = match id.strip_prefix(CAPTION_PREFIX) {
        Some(id) => bundled(&library.caption_styles, id, PresetKind::Caption),
        None => bundled(&library.styles, id, PresetKind::Title).or_else(|| {
            let preset = own.iter().find(|preset| preset.id == id)?;
            Some(Preset {
                style: preset.style.clone(),
                kind: PresetKind::Own,
            })
        }),
    };
    found.ok_or_else(|| {
        let titles = library.styles.iter().map(|preset| preset.id.clone());
        let captions = library.caption_styles.iter();
        let captions = captions.map(|preset| format!("{CAPTION_PREFIX}{}", preset.id));
        format!(
            "preset '{id}' is unknown; it is one of {}, or the id of an own style from \
             list_text_styles",
            titles.chain(captions).collect::<Vec<_>>().join(", ")
        )
    })
}

/// `name` as the library spells it. A family that is there already is taken at once; otherwise the
/// start-up load is waited for. One that is not installed is an error: drawing another font
/// silently would look like success.
async fn installed_font(fonts: &Fonts, name: &str) -> Result<String, String> {
    let name = name.trim();
    let family = |library: &FontLibrary| library.family(name).map(str::to_owned);
    if let Some(family) = family(&fonts.handle.library()) {
        return Ok(family);
    }
    let library = fonts.full().await.map_err(|err| err.to_string())?;
    family(&library).ok_or_else(|| {
        let similar = similar_families(&library.families, name)
            .iter()
            .map(|family| format!("{} ({})", family.family, origin_name(family.origin)))
            .collect::<Vec<_>>();
        let similar = if similar.is_empty() {
            String::new()
        } else {
            format!("; similar: {}", similar.join(", "))
        };
        format!("font '{name}' is not installed{similar}. Call list_fonts for all of them")
    })
}

fn set_font_and_lines(
    style: &mut TextStyle,
    args: &Value,
    canvas_height: u32,
) -> Result<(), String> {
    if let Some(weight) = font_weight(args, "fontWeight")? {
        style.font.weight = weight;
    }
    if let Some(italic) = opt_bool(args, "italic")? {
        style.font.italic = italic;
    }
    if let Some(underline) = opt_bool(args, "underline")? {
        style.underline = underline;
    }
    if let Some(size) = opt_f64(args, "fontSize")? {
        let size = (size / f64::from(canvas_height.max(1))) as f32;
        style.size = size.clamp(*TEXT_SIZE_RANGE.start(), *TEXT_SIZE_RANGE.end());
    }
    if let Some(case) = named(args, "case", "asTyped, upper, lower or title")? {
        style.case = case;
    }
    if let Some(align) = named(args, "align", "left, center or right")? {
        style.align = align;
    }
    set_number(
        args,
        "letterSpacing",
        &LETTER_SPACING_RANGE,
        &mut style.letter_spacing,
    )?;
    set_number(
        args,
        "lineSpacing",
        &LINE_SPACING_RANGE,
        &mut style.line_spacing,
    )?;
    if let Some(width) = args.get("wrapWidth") {
        style.wrap = !width.is_null();
        set_number(args, "wrapWidth", &WRAP_WIDTH_RANGE, &mut style.wrap_width)?;
    }
    set_number(args, "curve", &CURVE_RANGE, &mut style.curve)
}

fn set_decorations(style: &mut TextStyle, args: &Value) -> Result<(), String> {
    let fill = &mut style.fill;
    if set_color(args, "color", &mut fill.color)? {
        // A colour alone is a solid fill; `gradient` below switches it on again.
        fill.gradient.enabled = false;
    }
    switch(
        args,
        "gradient",
        &["to", "angle"],
        &mut fill.gradient.enabled,
        |part| {
            set_color(part, "to", &mut fill.gradient.to)?;
            set_number(part, "angle", &ANGLE_RANGE, &mut fill.gradient.angle)
        },
    )?;
    let stroke = &mut style.stroke;
    switch(
        args,
        "outline",
        &["color", "width"],
        &mut stroke.enabled,
        |part| {
            set_color(part, "color", &mut stroke.color)?;
            set_number(part, "width", &STROKE_WIDTH_RANGE, &mut stroke.width)
        },
    )?;
    let shadow = &mut style.shadow;
    switch(
        args,
        "shadow",
        &["color", "blur", "distance", "angle"],
        &mut shadow.enabled,
        |part| {
            set_color(part, "color", &mut shadow.color)?;
            set_number(part, "blur", &SHADOW_LENGTH_RANGE, &mut shadow.blur)?;
            set_number(part, "distance", &SHADOW_LENGTH_RANGE, &mut shadow.distance)?;
            set_number(part, "angle", &ANGLE_RANGE, &mut shadow.angle)
        },
    )?;
    let background = &mut style.background;
    let (padding, radius) = (&mut background.padding, &mut background.corner_radius);
    switch(
        args,
        "background",
        &["color", "padding", "cornerRadius"],
        &mut background.enabled,
        |part| {
            set_color(part, "color", &mut background.color)?;
            set_number(part, "padding", &BACKGROUND_LENGTH_RANGE, padding)?;
            set_number(part, "cornerRadius", &BACKGROUND_LENGTH_RANGE, radius)
        },
    )?;
    let glow = &mut style.glow;
    switch(
        args,
        "glow",
        &["color", "radius"],
        &mut glow.enabled,
        |part| {
            set_color(part, "color", &mut glow.color)?;
            set_number(part, "radius", &GLOW_RADIUS_RANGE, &mut glow.radius)
        },
    )?;
    let highlight = &mut style.highlight;
    switch(
        args,
        "highlight",
        &["color", "boxColor"],
        &mut highlight.enabled,
        |part| {
            set_color(part, "color", &mut highlight.color)?;
            if let Some(color) = nullable_color(part, "boxColor")? {
                highlight.box_enabled = color.is_some();
                highlight.box_color = color.unwrap_or(highlight.box_color);
            }
            Ok(())
        },
    )
}

/// A part of the style that an object switches on, reading its keys with `read`, and `null` off.
fn switch(
    args: &Value,
    key: &str,
    known: &[&str],
    enabled: &mut bool,
    read: impl FnOnce(&Value) -> Result<(), String>,
) -> Result<(), String> {
    let Some(value) = args.get(key) else {
        return Ok(());
    };
    *enabled = !value.is_null();
    if !*enabled {
        return Ok(());
    }
    check_keys(value, key, known)?;
    read(value).map_err(|err| format!("{key}.{err}"))
}

/// Refuses a value that is not an object, and a key `known` does not have.
fn check_keys(value: &Value, name: &str, known: &[&str]) -> Result<(), String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("{name} must be an object with {}", known.join(", ")))?;
    match object.keys().find(|key| !known.contains(&key.as_str())) {
        Some(unknown) => Err(format!(
            "unknown key '{unknown}' in {name}: it takes {}",
            known.join(", ")
        )),
        None => Ok(()),
    }
}

/// A number within a range of `app_core::text`. An error names the key and the range.
fn within(args: &Value, key: &str, range: &RangeInclusive<f32>) -> Result<Option<f32>, String> {
    let range = crate::decimal(*range.start())..=crate::decimal(*range.end());
    ranged(args, key, range)
}

fn set_number(
    args: &Value,
    key: &str,
    range: &RangeInclusive<f32>,
    field: &mut f32,
) -> Result<(), String> {
    *field = within(args, key, range)?.unwrap_or(*field);
    Ok(())
}

/// Sets a colour that is given. Returns whether it was.
fn set_color(args: &Value, key: &str, field: &mut Rgba8) -> Result<bool, String> {
    let color = nullable_color(args, key)?.flatten();
    *field = color.unwrap_or(*field);
    Ok(color.is_some())
}

fn font_weight(args: &Value, key: &str) -> Result<Option<u16>, String> {
    let Some(weight) = opt_u32(args, key)? else {
        return Ok(None);
    };
    let (min, max) = (FONT_WEIGHT_RANGE.start(), FONT_WEIGHT_RANGE.end());
    u16::try_from(weight)
        .ok()
        .filter(|weight| FONT_WEIGHT_RANGE.contains(weight))
        .map(Some)
        .ok_or_else(|| format!("{key} must be within {min}..={max}, not {weight}"))
}

/// An enum of the model by its name; `names` are the possible ones, for the error.
fn named<T: DeserializeOwned>(args: &Value, key: &str, names: &str) -> Result<Option<T>, String> {
    opt_str(args, key)?
        .map(|name| {
            serde_json::from_value(json!(name))
                .map_err(|_| format!("{key} must be {names}, not '{name}'"))
        })
        .transpose()
}

// ---- Edits ------------------------------------------------------------------------------------

/// The new title and what the tool answers.
fn add_text_edit(
    project: &Project,
    args: &Value,
    style: &StyleArguments<'_>,
) -> Result<(Box<dyn Command>, Value), String> {
    let content = required_str(args, "content")?.to_owned();
    let duration =
        opt_duration(args, "durationSec")?.unwrap_or(app_core::model::DEFAULT_TEXT_DURATION);
    let start = timeline_time(project, required_time(args, "startSec")?);
    let style = style.for_new_clip(project.settings.height)?;
    let add = AddClips::new(
        vec![NewClipSource::Text {
            content,
            style: Some(style),
        }],
        Placement::Overlay { at: start },
    )
    .with_still_duration(duration);
    let ids = add.clip_ids().to_vec();
    let mut commands: Vec<Box<dyn Command>> = vec![Box::new(add)];
    for value in title_position(args)? {
        commands.push(Box::new(SetClipProperty::new(ids.clone(), value)));
    }
    let answer = json!({
        "clipIds": ids,
        "startSec": seconds(start),
        "durationSec": seconds(duration),
    });
    Ok((
        Box::new(Batch::new(HistoryLabel::AddText, commands)),
        answer,
    ))
}

/// `positionX` and `positionY` of a title: from the canvas centre, held inside the canvas.
fn title_position(args: &Value) -> Result<Vec<PropertyValue>, String> {
    let position = |key| {
        let value = opt_f64(args, key)?;
        Ok::<_, String>(value.map(|value| value.clamp(-0.5, 0.5) as f32))
    };
    let x = position("positionX")?.map(PropertyValue::PositionX);
    let y = position("positionY")?.map(PropertyValue::PositionY);
    Ok([x, y].into_iter().flatten().collect())
}

/// One undo step for every named clip: text, style, position, then the parts.
fn update_text_edit(
    project: &Project,
    args: &Value,
    style: &StyleArguments<'_>,
) -> Result<(Box<dyn Command>, Vec<ClipId>), String> {
    let clips = named_clips(project, args)?;
    let content = opt_str(args, "content")?;
    let parts = args.get("parts").filter(|parts| !parts.is_null());
    if clips.len() != 1 && (content.is_some() || parts.is_some()) {
        return Err(format!(
            "content and parts need a single clip, not {}",
            clips.len()
        ));
    }
    let mut commands: Vec<Box<dyn Command>> = Vec::new();
    if let Some(content) = content {
        commands.push(Box::new(SetText::new(clips[0], content)));
    }
    if style.given() {
        // Clips that end up with the same style share a command.
        let mut styles: Vec<(TextStyle, Vec<ClipId>)> = Vec::new();
        for &clip in &clips {
            let new = style.for_clip(text_of(project, clip)?.1, project.settings.height)?;
            match styles.iter_mut().find(|(style, _)| *style == new) {
                Some((_, ids)) => ids.push(clip),
                None => styles.push((new, vec![clip])),
            }
        }
        for (style, ids) in styles {
            let value = TextStyleValue::Style(style);
            commands.push(Box::new(SetTextStyle::new(ids, value)));
        }
    }
    let position = title_position(args)?;
    if !position.is_empty() {
        for &id in &clips {
            let times = animate::keyframe_times(find_clip(project, id)?, PropertyKey::Position);
            if times.is_some_and(|times| !times.is_empty()) {
                return Err(format!(
                    "position of clip {id} has keyframes; set it with set_clip_property and atSec \
                     (or call clear_animation first)"
                ));
            }
        }
    }
    for value in position {
        commands.push(Box::new(SetClipProperty::new(clips.clone(), value)));
    }
    if let Some(parts) = parts {
        let content = content.unwrap_or(text_of(project, clips[0])?.0);
        for (range, value) in part_edits(parts, content)? {
            commands.push(Box::new(SetTextSpanStyle::new(clips[0], range, value)));
        }
    }
    let label = commands
        .first()
        .map(|command| command.label())
        .ok_or("give content, parts, positionX, positionY or a style argument to change")?;
    Ok((Box::new(Batch::new(label, commands)), clips))
}

/// The text clips of `clipId`, `clipIds` or `trackId`, each once.
fn named_clips(project: &Project, args: &Value) -> Result<Vec<ClipId>, String> {
    let clip = opt_str(args, "clipId")?
        .map(|id| parse_uuid(id, "clipId").map(ClipId))
        .transpose()?;
    let list = opt_clip_ids(args, "clipIds")?;
    let track = opt_track_id(args, "trackId")?;
    let clips = match (clip, list, track) {
        (Some(clip), None, None) => vec![clip],
        (None, Some(_), None) => {
            let mut clips = Vec::new();
            for id in required_clip_ids(args, "clipIds")? {
                if !clips.contains(&id) {
                    clips.push(id);
                }
            }
            clips
        }
        (None, None, Some(track)) => {
            let clips: Vec<ClipId> = find_track(project, track)?
                .clips
                .iter()
                .filter(|clip| matches!(clip.source, ClipSource::Text { .. }))
                .map(|clip| clip.id)
                .collect();
            if clips.is_empty() {
                return Err(format!("track {track} has no text clips"));
            }
            clips
        }
        _ => return Err("give exactly one of clipId, clipIds and trackId".into()),
    };
    for &clip in &clips {
        text_of(project, clip)?;
    }
    Ok(clips)
}

/// The content and the style of a text clip.
fn text_of(project: &Project, id: ClipId) -> Result<(&str, &TextStyle), String> {
    match &find_clip(project, id)?.source {
        ClipSource::Text { content, style, .. } => Ok((content, style)),
        _ => Err(format!("clip {id} is not a text")),
    }
}

/// The byte ranges of `content` that `parts` names and what is set on them, in order.
fn part_edits(parts: &Value, content: &str) -> Result<Vec<(Range<u32>, SpanStyleValue)>, String> {
    let parts = parts
        .as_array()
        .filter(|parts| (1..=MAX_PARTS).contains(&parts.len()))
        .ok_or_else(|| format!("parts must be an array of 1 to {MAX_PARTS} objects"))?;
    let mut edits = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        let name = format!("parts[{index}]");
        check_keys(
            part,
            &name,
            &[
                "words",
                "chars",
                "color",
                "fontWeight",
                "italic",
                "underline",
                "sizeScale",
                "clear",
            ],
        )?;
        let (range, values) = part_range(part, content)
            .and_then(|range| Ok((range, part_values(part)?)))
            .map_err(|err| format!("{name}.{err}"))?;
        if values.is_empty() {
            return Err(format!(
                "{name} changes nothing: give color, fontWeight, italic, underline, sizeScale or \
                 clear: true"
            ));
        }
        edits.extend(values.into_iter().map(|value| (range.clone(), value)));
    }
    Ok(edits)
}

fn part_values(part: &Value) -> Result<Vec<SpanStyleValue>, String> {
    /// `Some(None)` for `null`, which takes the override away.
    fn nullable<T>(
        part: &Value,
        key: &str,
        read: impl FnOnce() -> Result<Option<T>, String>,
    ) -> Result<Option<Option<T>>, String> {
        part.get(key).map(|_| read()).transpose()
    }
    let clear = opt_bool(part, "clear")?.unwrap_or(false);
    let weight = nullable(part, "fontWeight", || font_weight(part, "fontWeight"))?;
    let italic = nullable(part, "italic", || opt_bool(part, "italic"))?;
    let underline = nullable(part, "underline", || opt_bool(part, "underline"))?;
    let size = nullable(part, "sizeScale", || {
        within(part, "sizeScale", &SPAN_SIZE_RANGE)
    })?;
    let values = [
        clear.then_some(SpanStyleValue::Clear),
        nullable_color(part, "color")?.map(SpanStyleValue::Color),
        weight.map(SpanStyleValue::Weight),
        italic.map(SpanStyleValue::Italic),
        underline.map(SpanStyleValue::Underline),
        size.map(SpanStyleValue::Size),
    ];
    Ok(values.into_iter().flatten().collect())
}

/// The bytes of `content` that `words` or `chars` names: first and last, from 1, both included.
fn part_range(part: &Value, content: &str) -> Result<Range<u32>, String> {
    let given = |key| part.get(key).filter(|value: &&Value| !value.is_null());
    let (key, value, units) = match (given("words"), given("chars")) {
        (Some(value), None) => ("words", value, words(content)),
        (None, Some(value)) => ("chars", value, chars(content)),
        _ => return Err("words or chars is required, and not both".into()),
    };
    let ends = value.as_array().map(|ends| {
        let ends = ends.iter();
        ends.map(|end| end.as_u64().and_then(|end| usize::try_from(end).ok()))
            .collect::<Vec<_>>()
    });
    let Some([Some(first @ 1..), Some(last)]) = ends.as_deref() else {
        return Err(format!("{key} must be [first, last], counted from 1"));
    };
    if last < first {
        return Err(format!(
            "{key} must be [first, last] with first before last"
        ));
    }
    let Some(end) = units.get(last - 1) else {
        return Err(format!("{key}: the text has {} {key}", units.len()));
    };
    // A text is at most 10 000 bytes long.
    Ok(units[first - 1].start as u32..end.end as u32)
}

/// The byte range of every character.
fn chars(content: &str) -> Vec<Range<usize>> {
    content
        .char_indices()
        .map(|(at, c)| at..at + c.len_utf8())
        .collect()
}

/// The byte range of every run of characters without spaces.
fn words(content: &str) -> Vec<Range<usize>> {
    let mut words: Vec<Range<usize>> = Vec::new();
    for (at, c) in content.char_indices().filter(|(_, c)| !c.is_whitespace()) {
        let end = at + c.len_utf8();
        match words.last_mut() {
            Some(word) if word.end == at => word.end = end,
            _ => words.push(at..end),
        }
    }
    words
}

fn update_answer(
    project: &Project,
    clips: &[ClipId],
    style: &StyleArguments<'_>,
) -> Result<Value, String> {
    let mut answer = json!({ "clips": clips.len() });
    if let [clip] = clips {
        let (_, style) = text_of(project, *clip)?;
        answer["clipId"] = json!(clip);
        answer["textStyle"] = json!(style_json(style, project.settings.height));
    }
    if style.highlights() {
        let mut without = 0;
        for &clip in clips {
            if let ClipSource::Text { words, .. } = &find_clip(project, clip)?.source {
                without += usize::from(words.is_empty());
            }
        }
        if without > 0 {
            answer["withoutWordTimes"] = json!(without);
        }
    }
    Ok(answer)
}

fn template_edit(
    project: &Project,
    catalog: &EffectCatalog,
    args: &Value,
) -> Result<(Box<dyn Command>, ClipId), String> {
    let id = required_str(args, "template")?;
    let templates = &text_library().templates;
    let template = templates.iter().find(|t| t.id == id).ok_or_else(|| {
        let ids = templates.iter().map(|t| t.id.as_str()).collect::<Vec<_>>();
        format!(
            "template '{id}' is unknown; it is one of {}",
            ids.join(", ")
        )
    })?;
    let (command, clip) = text_template_command(
        catalog,
        project.settings.frame_rate,
        TextTemplate {
            content: required_str(args, "content")?.to_owned(),
            style: template.style.clone(),
            animations: template.animations.clone(),
            position: template.position,
        },
        timeline_time(project, required_time(args, "startSec")?),
        opt_duration(args, "durationSec")?,
    )
    .map_err(|err| err.to_string())?;
    Ok((Box::new(command), clip))
}

// ---- Reading styles ---------------------------------------------------------------------------

/// The style arguments that make `style` from the default one. A part that is on is there whole, one
/// that is off is left out.
fn style_json(style: &TextStyle, canvas_height: u32) -> Map<String, Value> {
    let default = TextStyle::default();
    let color = |color: Rgba8| json!(color.to_string());
    let size = crate::decimal(style.size) * f64::from(canvas_height);
    let fields = [
        (
            "fontFamily",
            style.font.family != default.font.family,
            json!(style.font.family),
        ),
        (
            "fontWeight",
            style.font.weight != default.font.weight,
            json!(style.font.weight),
        ),
        ("italic", style.font.italic, json!(true)),
        ("underline", style.underline, json!(true)),
        (
            "fontSize",
            style.size != default.size,
            json!((size * 10_000.0).round() / 10_000.0),
        ),
        (
            "color",
            style.fill.color != default.fill.color,
            color(style.fill.color),
        ),
        (
            "gradient",
            style.fill.gradient.enabled,
            json!({
                "to": color(style.fill.gradient.to),
                "angle": number(style.fill.gradient.angle),
            }),
        ),
        ("case", style.case != default.case, json!(style.case)),
        ("align", style.align != default.align, json!(style.align)),
        (
            "letterSpacing",
            style.letter_spacing != default.letter_spacing,
            json!(number(style.letter_spacing)),
        ),
        (
            "lineSpacing",
            style.line_spacing != default.line_spacing,
            json!(number(style.line_spacing)),
        ),
        (
            "wrapWidth",
            !style.wrap || style.wrap_width != default.wrap_width,
            json!(style.wrap.then(|| number(style.wrap_width))),
        ),
        (
            "outline",
            style.stroke.enabled,
            json!({ "color": color(style.stroke.color), "width": number(style.stroke.width) }),
        ),
        (
            "shadow",
            style.shadow.enabled,
            json!({
                "color": color(style.shadow.color),
                "blur": number(style.shadow.blur),
                "distance": number(style.shadow.distance),
                "angle": number(style.shadow.angle),
            }),
        ),
        (
            "background",
            style.background.enabled,
            json!({
                "color": color(style.background.color),
                "padding": number(style.background.padding),
                "cornerRadius": number(style.background.corner_radius),
            }),
        ),
        (
            "glow",
            style.glow.enabled,
            json!({ "color": color(style.glow.color), "radius": number(style.glow.radius) }),
        ),
        (
            "highlight",
            style.highlight.enabled,
            json!({
                "color": color(style.highlight.color),
                "boxColor": style.highlight.box_enabled.then(|| color(style.highlight.box_color)),
            }),
        ),
        (
            "curve",
            style.curve != default.curve,
            json!(number(style.curve)),
        ),
    ];
    fields
        .into_iter()
        .filter(|(_, differs, _)| *differs)
        .map(|(key, _, value)| (key.to_owned(), value))
        .collect()
}

/// The parts of `content` with a look of their own, as `update_text` takes them.
fn parts_json(content: &str, spans: &[TextSpan]) -> Vec<Value> {
    let chars_before = |byte: u32| {
        content
            .char_indices()
            .take_while(|(at, _)| *at < byte as usize)
            .count()
    };
    let part = |span: &TextSpan| {
        let mut json = json!({
            "chars": [chars_before(span.start) + 1, chars_before(span.end)],
            "text": text_preview(content.get(span.bytes()).unwrap_or_default()),
        });
        let style = &span.style;
        let values = [
            ("color", style.color.map(|color| json!(color.to_string()))),
            ("fontWeight", style.weight.map(|weight| json!(weight))),
            ("italic", style.italic.map(|italic| json!(italic))),
            ("underline", style.underline.map(|line| json!(line))),
            ("sizeScale", style.size.map(|size| json!(number(size)))),
        ];
        for (key, value) in values {
            if let Some(value) = value {
                json[key] = value;
            }
        }
        json
    };
    spans.iter().map(part).collect()
}

/// Adds `textStyle` and `textParts` to the clips of a track of the project summary. A style that at
/// least two clips share is written once, on the track: 300 captions cost one style.
pub(super) fn add_styles(json: &mut Value, track: &TrackView, canvas_height: u32) {
    let texts: Vec<_> = track
        .clips
        .iter()
        .enumerate()
        .filter_map(|(index, clip)| match &clip.source {
            ClipSourceView::Text {
                content,
                style,
                spans,
                ..
            } => Some((
                index,
                style_json(style, canvas_height),
                parts_json(content, spans),
            )),
            _ => None,
        })
        .collect();
    let shared = most_common(texts.iter().map(|(_, style, _)| style)).cloned();
    for (index, style, parts) in texts {
        let clip = &mut json["clips"][index];
        let own = match &shared {
            Some(shared) => style != *shared,
            None => !style.is_empty(),
        };
        if own {
            clip["textStyle"] = Value::Object(style);
        }
        if !parts.is_empty() {
            clip["textParts"] = json!(parts);
        }
    }
    if let Some(shared) = shared {
        json["textStyle"] = Value::Object(shared);
    }
}

/// The style most clips share, the default one aside; `None` when no two share one. The first wins
/// a tie.
fn most_common<'a>(
    styles: impl Iterator<Item = &'a Map<String, Value>>,
) -> Option<&'a Map<String, Value>> {
    let mut counts: Vec<(&Map<String, Value>, usize)> = Vec::new();
    for style in styles.filter(|style| !style.is_empty()) {
        match counts.iter_mut().find(|(known, _)| *known == style) {
            Some((_, count)) => *count += 1,
            None => counts.push((style, 1)),
        }
    }
    counts
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .min_by_key(|(_, count)| std::cmp::Reverse(*count))
        .map(|(style, _)| style)
}

#[cfg(test)]
mod tests;
