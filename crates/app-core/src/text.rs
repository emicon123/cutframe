//! Text clips (design `text.md` §3, ADR-0009): the style of a title, its ranges and defaults, and
//! the case mapping the renderer applies to the typed content.
//!
//! Lengths are relative so a title looks the same on every canvas: `size` is a fraction of the
//! canvas height, every decoration length (stroke, shadow, glow, padding, radius, letter spacing)
//! is in em (multiples of the font size), `wrap_width` is in canvas widths. Angles are degrees,
//! clockwise, 0 pointing right. Opacity is the alpha of each [`Rgba8`].

use std::borrow::Cow;
use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::model::Rgba8;

/// The family of new titles and the fallback for a family that is not installed. Bundled.
pub const DEFAULT_FONT_FAMILY: &str = "Noto Sans";
/// Longest `content` of a text clip, in bytes.
pub const MAX_TEXT_LEN: usize = 10_000;
/// Longest font family name, in bytes.
pub const MAX_FAMILY_LEN: usize = 256;

/// Font weights (CSS scale). Regular is 400, bold 700.
pub const FONT_WEIGHT_RANGE: RangeInclusive<u16> = 100..=900;
/// [`TextStyle::size`]: fraction of the canvas height.
pub const TEXT_SIZE_RANGE: RangeInclusive<f32> = 0.01..=1.0;
/// [`TextStyle::letter_spacing`], em.
pub const LETTER_SPACING_RANGE: RangeInclusive<f32> = -0.2..=1.0;
/// [`TextStyle::line_spacing`], multiples of the font size.
pub const LINE_SPACING_RANGE: RangeInclusive<f32> = 0.5..=3.0;
/// [`TextStyle::wrap_width`], canvas widths.
pub const WRAP_WIDTH_RANGE: RangeInclusive<f32> = 0.05..=2.0;
/// Every angle (gradient direction, shadow direction), degrees.
pub const ANGLE_RANGE: RangeInclusive<f32> = -180.0..=180.0;
/// [`TextStroke::width`], em.
pub const STROKE_WIDTH_RANGE: RangeInclusive<f32> = 0.0..=0.3;
/// [`TextShadow::blur`] and [`TextShadow::distance`], em.
pub const SHADOW_LENGTH_RANGE: RangeInclusive<f32> = 0.0..=0.5;
/// [`TextBackground::padding`] and [`TextBackground::corner_radius`], em.
pub const BACKGROUND_LENGTH_RANGE: RangeInclusive<f32> = 0.0..=1.0;
/// [`TextGlow::radius`], em.
pub const GLOW_RADIUS_RANGE: RangeInclusive<f32> = 0.01..=1.0;

/// The look of a title (F2.04-F2.12). Every number is finite and inside its range constant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextStyle {
    pub font: FontRef,
    /// Font size as a fraction of the canvas height ([`TEXT_SIZE_RANGE`]). 0.08 is 86 px at
    /// 1080p.
    pub size: f32,
    pub fill: TextFill,
    pub underline: bool,
    pub case: TextCase,
    pub align: TextAlign,
    /// Extra advance after each glyph, in em ([`LETTER_SPACING_RANGE`]).
    pub letter_spacing: f32,
    /// Line height as a multiple of the font size ([`LINE_SPACING_RANGE`]).
    pub line_spacing: f32,
    /// Wrap lines longer than `wrap_width` (F2.03).
    pub wrap: bool,
    /// Maximum line width in canvas widths ([`WRAP_WIDTH_RANGE`]).
    pub wrap_width: f32,
    pub stroke: TextStroke,
    pub shadow: TextShadow,
    pub background: TextBackground,
    pub glow: TextGlow,
    /// Karaoke highlight of the spoken word on captions with word timings (F3.04).
    pub highlight: TextHighlight,
}

/// The spoken word of a caption with word timings (F3.04, design `captions.md` §3.1). Paint only:
/// glyph positions never change. Box padding and radius are engine constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextHighlight {
    pub enabled: bool,
    /// Fill of the spoken word.
    pub color: Rgba8,
    /// A rounded box behind the spoken word.
    pub box_enabled: bool,
    pub box_color: Rgba8,
}

/// A font by family name, weight and style. A family that is not installed renders with
/// [`DEFAULT_FONT_FAMILY`] (the UI shows a missing-font badge).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct FontRef {
    /// Family name as the font reports it. 1..=256 bytes.
    pub family: String,
    /// [`FONT_WEIGHT_RANGE`]. Bold in the UI is 700, regular 400.
    pub weight: u16,
    pub italic: bool,
}

/// The fill of the glyphs and the underline: a colour, or a gradient from it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextFill {
    pub color: Rgba8,
    pub gradient: TextGradient,
}

/// Linear gradient from `fill.color` to `to` across the text block (F2.12).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextGradient {
    pub enabled: bool,
    pub to: Rgba8,
    /// Direction, degrees clockwise, 0 = left to right, 90 = top to bottom ([`ANGLE_RANGE`]).
    pub angle: f32,
}

/// How the typed content is displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum TextCase {
    AsTyped,
    Upper,
    Lower,
    /// The first letter of each word upper case, the rest lower case.
    Title,
}

/// Horizontal alignment of the lines inside the text block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

/// Outline outside the glyphs (F2.08). Not applied to colour glyphs (emoji).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextStroke {
    pub enabled: bool,
    pub color: Rgba8,
    /// em ([`STROKE_WIDTH_RANGE`]).
    pub width: f32,
}

/// Drop shadow of the glyphs, stroke and underline (F2.09).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextShadow {
    pub enabled: bool,
    /// The alpha is the opacity.
    pub color: Rgba8,
    /// Blur radius in em (Gaussian sigma = blur / 2; [`SHADOW_LENGTH_RANGE`]).
    pub blur: f32,
    /// Offset length in em ([`SHADOW_LENGTH_RANGE`]).
    pub distance: f32,
    /// Offset direction, degrees clockwise, 0 = right, 90 = down ([`ANGLE_RANGE`]).
    pub angle: f32,
}

/// Rounded rectangle behind the whole text block (F2.10).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextBackground {
    pub enabled: bool,
    pub color: Rgba8,
    /// em ([`BACKGROUND_LENGTH_RANGE`]).
    pub padding: f32,
    /// em ([`BACKGROUND_LENGTH_RANGE`]), clamped to half the box height when drawn.
    pub corner_radius: f32,
}

/// Soft halo around the glyphs (F2.11). Its strength is the colour's alpha.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextGlow {
    pub enabled: bool,
    pub color: Rgba8,
    /// em (Gaussian sigma = radius / 2; [`GLOW_RADIUS_RANGE`]).
    pub radius: f32,
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Rgba8 {
    Rgba8 { r, g, b, a }
}

impl Default for FontRef {
    fn default() -> Self {
        Self {
            family: DEFAULT_FONT_FAMILY.to_owned(),
            weight: 400,
            italic: false,
        }
    }
}

impl Default for TextGradient {
    fn default() -> Self {
        Self {
            enabled: false,
            to: rgba(0xff, 0xd4, 0x00, 0xff),
            angle: 90.0,
        }
    }
}

impl Default for TextFill {
    fn default() -> Self {
        Self {
            color: rgba(0xff, 0xff, 0xff, 0xff),
            gradient: TextGradient::default(),
        }
    }
}

impl Default for TextStroke {
    fn default() -> Self {
        Self {
            enabled: false,
            color: rgba(0, 0, 0, 0xff),
            width: 0.08,
        }
    }
}

impl Default for TextShadow {
    fn default() -> Self {
        Self {
            enabled: false,
            color: rgba(0, 0, 0, 0x99),
            blur: 0.06,
            distance: 0.06,
            angle: 45.0,
        }
    }
}

impl Default for TextBackground {
    fn default() -> Self {
        Self {
            enabled: false,
            color: rgba(0, 0, 0, 0xb3),
            padding: 0.25,
            corner_radius: 0.2,
        }
    }
}

impl Default for TextGlow {
    fn default() -> Self {
        Self {
            enabled: false,
            color: rgba(0xff, 0xff, 0xff, 0xcc),
            radius: 0.3,
        }
    }
}

impl Default for TextHighlight {
    fn default() -> Self {
        Self {
            enabled: false,
            color: rgba(0xff, 0xd4, 0x00, 0xff),
            box_enabled: false,
            box_color: rgba(0xe0, 0x24, 0x5e, 0xff),
        }
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font: FontRef::default(),
            size: 0.08,
            fill: TextFill::default(),
            underline: false,
            case: TextCase::AsTyped,
            align: TextAlign::Center,
            letter_spacing: 0.0,
            line_spacing: 1.2,
            wrap: true,
            wrap_width: 0.9,
            stroke: TextStroke::default(),
            shadow: TextShadow::default(),
            background: TextBackground::default(),
            glow: TextGlow::default(),
            highlight: TextHighlight::default(),
        }
    }
}

/// Which part of a text style is out of range (the name of the first failing field).
pub type TextStyleField = &'static str;

fn in_range(value: f32, range: &RangeInclusive<f32>) -> bool {
    value.is_finite() && range.contains(&value)
}

impl FontRef {
    /// A non-empty family of at most [`MAX_FAMILY_LEN`] bytes and a weight in
    /// [`FONT_WEIGHT_RANGE`].
    pub fn check(&self) -> Result<(), TextStyleField> {
        if self.family.trim().is_empty() || self.family.len() > MAX_FAMILY_LEN {
            return Err("font.family");
        }
        if !FONT_WEIGHT_RANGE.contains(&self.weight) {
            return Err("font.weight");
        }
        Ok(())
    }
}

impl TextFill {
    pub fn check(&self) -> Result<(), TextStyleField> {
        if !in_range(self.gradient.angle, &ANGLE_RANGE) {
            return Err("fill.gradient.angle");
        }
        Ok(())
    }
}

impl TextStroke {
    pub fn check(&self) -> Result<(), TextStyleField> {
        if !in_range(self.width, &STROKE_WIDTH_RANGE) {
            return Err("stroke.width");
        }
        Ok(())
    }
}

impl TextShadow {
    pub fn check(&self) -> Result<(), TextStyleField> {
        if !in_range(self.blur, &SHADOW_LENGTH_RANGE) {
            return Err("shadow.blur");
        }
        if !in_range(self.distance, &SHADOW_LENGTH_RANGE) {
            return Err("shadow.distance");
        }
        if !in_range(self.angle, &ANGLE_RANGE) {
            return Err("shadow.angle");
        }
        Ok(())
    }
}

impl TextBackground {
    pub fn check(&self) -> Result<(), TextStyleField> {
        if !in_range(self.padding, &BACKGROUND_LENGTH_RANGE) {
            return Err("background.padding");
        }
        if !in_range(self.corner_radius, &BACKGROUND_LENGTH_RANGE) {
            return Err("background.cornerRadius");
        }
        Ok(())
    }
}

impl TextGlow {
    pub fn check(&self) -> Result<(), TextStyleField> {
        if !in_range(self.radius, &GLOW_RADIUS_RANGE) {
            return Err("glow.radius");
        }
        Ok(())
    }
}

impl TextStyle {
    /// Checks every field against its range; returns the first failing field.
    pub fn check(&self) -> Result<(), TextStyleField> {
        self.font.check()?;
        if !in_range(self.size, &TEXT_SIZE_RANGE) {
            return Err("size");
        }
        self.fill.check()?;
        if !in_range(self.letter_spacing, &LETTER_SPACING_RANGE) {
            return Err("letterSpacing");
        }
        if !in_range(self.line_spacing, &LINE_SPACING_RANGE) {
            return Err("lineSpacing");
        }
        if !in_range(self.wrap_width, &WRAP_WIDTH_RANGE) {
            return Err("wrapWidth");
        }
        self.stroke.check()?;
        self.shadow.check()?;
        self.background.check()?;
        self.glow.check()
    }
}

impl TextCase {
    /// The displayed string and, for each of its bytes, the byte offset in `content` of the char
    /// it came from (non-decreasing, always on a char boundary of `content`). Upper, lower and
    /// title case use Unicode case mapping, which may change lengths ("ß" upper-cases to "SS").
    /// Title case upper-cases the first letter of each word and lower-cases the rest; a word is a
    /// run of letters, digits and marks, with apostrophes between letters kept inside it.
    pub fn apply(self, content: &str) -> (Cow<'_, str>, Vec<u32>) {
        if self == TextCase::AsTyped {
            let map = content
                .char_indices()
                .flat_map(|(at, c)| std::iter::repeat_n(at as u32, c.len_utf8()))
                .collect();
            return (Cow::Borrowed(content), map);
        }
        let mut out = String::with_capacity(content.len());
        let mut map = Vec::with_capacity(content.len());
        let mut in_word = false;
        let mut chars = content.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            let upper = match self {
                TextCase::Upper => true,
                TextCase::Lower | TextCase::AsTyped => false,
                TextCase::Title => !in_word,
            };
            if upper {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            map.resize(out.len(), at as u32);
            let next_is_letter = chars.peek().is_some_and(|(_, n)| n.is_alphabetic());
            in_word = is_word_char(c) || (in_word && is_apostrophe(c) && next_is_letter);
        }
        (Cow::Owned(out), map)
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || is_mark(c)
}

/// Combining marks (the common blocks), so "é" typed as e + U+0301 stays one word.
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe20..=0xfe2f)
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}')
}

#[cfg(test)]
mod tests;
