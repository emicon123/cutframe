//! The bundled text styles, caption styles and templates (F2.16, F2.19, F3.03; design
//! `text-advanced.md` §6.3): data in `library.json`, the only copy. The UI gets it as the constant
//! `TEXT_LIBRARY`, the MCP tools apply an entry by its id.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::TextStyle;
use crate::effects::{AnimationSlot, EffectId};
use crate::props::Vec2;

/// A name or a default text in the languages of the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalizedText {
    pub en: String,
    pub pl: String,
}

/// One bundled style: a whole [`TextStyle`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StylePreset {
    pub id: String,
    pub name: LocalizedText,
    pub style: TextStyle,
}

/// One animation of a template, at its package's default duration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemplateAnimation {
    pub slot: AnimationSlot,
    pub effect: EffectId,
}

/// One bundled template: a style, a default text, at most one animation per slot (a combo alone)
/// and a position.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplatePreset {
    pub id: String,
    pub name: LocalizedText,
    /// The text of a new title until the user types one.
    pub text: LocalizedText,
    pub style: TextStyle,
    pub animations: Vec<TemplateAnimation>,
    /// Canvas widths / heights from the centre; `null` = centred.
    pub position: Option<Vec2>,
}

/// Every bundled entry, each list in display order.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLibrary {
    /// Title styles.
    pub styles: Vec<StylePreset>,
    /// Caption styles: smaller, wrapped to 80 % of the width, some with a karaoke highlight. An id
    /// may be the same as that of a title style.
    pub caption_styles: Vec<StylePreset>,
    pub templates: Vec<TemplatePreset>,
}

/// The library of this build.
pub fn text_library() -> &'static TextLibrary {
    static LIBRARY: LazyLock<TextLibrary> = LazyLock::new(|| {
        parse(include_str!("library.json")).expect("library.json is checked by the unit tests")
    });
    &LIBRARY
}

/// The file: as [`TextLibrary`], but a `style` has only what differs from the default.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LibraryFile {
    styles: Vec<StyleEntry>,
    caption_styles: Vec<StyleEntry>,
    templates: Vec<TemplateEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StyleEntry {
    id: String,
    name: LocalizedText,
    style: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TemplateEntry {
    id: String,
    name: LocalizedText,
    text: LocalizedText,
    style: Value,
    animations: Vec<TemplateAnimation>,
    #[serde(default)]
    position: Option<Vec2>,
}

fn parse(json: &str) -> Result<TextLibrary, String> {
    let file: LibraryFile = serde_json::from_str(json).map_err(|err| err.to_string())?;
    let presets = |entries: Vec<StyleEntry>| {
        entries
            .into_iter()
            .map(|entry| {
                Ok(StylePreset {
                    style: whole_style(&entry.id, entry.style)?,
                    id: entry.id,
                    name: entry.name,
                })
            })
            .collect::<Result<Vec<_>, String>>()
    };
    Ok(TextLibrary {
        styles: presets(file.styles)?,
        caption_styles: presets(file.caption_styles)?,
        templates: file
            .templates
            .into_iter()
            .map(|entry| {
                Ok(TemplatePreset {
                    style: whole_style(&entry.id, entry.style)?,
                    id: entry.id,
                    name: entry.name,
                    text: entry.text,
                    animations: entry.animations,
                    position: entry.position,
                })
            })
            .collect::<Result<_, String>>()?,
    })
}

/// The default style with `changes` laid over it.
fn whole_style(id: &str, changes: Value) -> Result<TextStyle, String> {
    let mut style = serde_json::to_value(TextStyle::default()).map_err(|err| err.to_string())?;
    lay_over(&mut style, changes).map_err(|key| format!("{id}: unknown key {key}"))?;
    serde_json::from_value(style).map_err(|err| format!("{id}: {err}"))
}

/// Replaces in `base` what `changes` has, key by key. Fails with a key that `base` does not have.
fn lay_over(base: &mut Value, changes: Value) -> Result<(), String> {
    match (base, changes) {
        (Value::Object(base), Value::Object(changes)) => {
            for (key, value) in changes {
                let Some(field) = base.get_mut(&key) else {
                    return Err(key);
                };
                lay_over(field, value)?;
            }
        }
        (base, changes) => *base = changes,
    }
    Ok(())
}

#[cfg(test)]
mod tests;
