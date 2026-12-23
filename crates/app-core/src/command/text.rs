//! Editing titles: their content, their style and their rich-text spans (design `text.md` §3.1,
//! `text-advanced.md` §3.3). All are ADR-0006 gestures: the docked editor and the inspector send
//! `update` while typing or dragging and `commit` once, so one editing session is one history
//! entry.

use std::collections::HashSet;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use super::{Command, CommandError, HistoryLabel};
use crate::captions::{CaptionWord, retime_words};
use crate::model::{ClipId, ClipSource, Project};
use crate::text::{
    CURVE_RANGE, FONT_WEIGHT_RANGE, LETTER_SPACING_RANGE, LINE_SPACING_RANGE, MAX_TEXT_LEN,
    MAX_TEXT_SPANS, SpanStyleValue, TEXT_SIZE_RANGE, TextAlign, TextBackground, TextCase, TextFill,
    TextGlow, TextHighlight, TextShadow, TextSpan, TextStroke, TextStyle, WRAP_WIDTH_RANGE,
    remap_spans, set_span_style,
};
use crate::time::Time;

/// The parts of a text clip that its commands edit in place.
struct TextSourceMut<'a> {
    content: &'a mut String,
    style: &'a mut TextStyle,
    words: &'a mut Vec<CaptionWord>,
    spans: &'a mut Vec<TextSpan>,
    duration: Time,
}

/// The content, style, words and spans of the text clip `id`, and its duration.
fn text_source_mut(project: &mut Project, id: ClipId) -> Option<TextSourceMut<'_>> {
    project
        .tracks
        .iter_mut()
        .flat_map(|t| t.clips.iter_mut())
        .find(|c| c.id == id)
        .and_then(|clip| {
            let duration = clip.duration;
            match &mut clip.source {
                ClipSource::Text {
                    content,
                    style,
                    words,
                    spans,
                } => Some(TextSourceMut {
                    content,
                    style,
                    words,
                    spans,
                    duration,
                }),
                _ => None,
            }
        })
}

/// Replaces the content of one text clip (`setText`, F2.02/F2.03). Line breaks are `'\n'`.
/// Empty content is allowed: the clip draws nothing but keeps a selectable box.
///
/// Fails, changing nothing, with [`CommandError::ClipNotFound`], [`CommandError::TrackLocked`]
/// and [`CommandError::InvalidValue`] (not a text clip, longer than [`MAX_TEXT_LEN`] bytes).
/// Content equal to the current one changes nothing ([`SetText::changes`]). Rich-text spans
/// follow the edit ([`remap_spans`]: a char diff from the content before `apply`, which is the
/// gesture's base).
#[derive(Debug)]
pub struct SetText {
    clip: ClipId,
    content: String,
    previous: Option<(String, Vec<CaptionWord>, Vec<TextSpan>)>,
}

impl SetText {
    pub fn new(clip: ClipId, content: impl Into<String>) -> Self {
        Self {
            clip,
            content: content.into(),
            previous: None,
        }
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        let (track, clip) = project
            .clip(self.clip)
            .ok_or(CommandError::ClipNotFound(self.clip))?;
        let ClipSource::Text { content, .. } = &clip.source else {
            return Err(CommandError::InvalidValue);
        };
        if self.content.len() > MAX_TEXT_LEN {
            return Err(CommandError::InvalidValue);
        }
        let track = &project.tracks[track];
        if track.locked {
            return Err(CommandError::TrackLocked(track.id));
        }
        Ok(*content != self.content)
    }
}

impl Command for SetText {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetText
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        self.changes(project)?;
        let source = text_source_mut(project, self.clip).expect("checked by changes");
        let retimed = retime_words(source.content, source.words, &self.content, source.duration);
        let remapped = remap_spans(source.content, &self.content, source.spans);
        self.previous = Some((
            std::mem::replace(source.content, self.content.clone()),
            std::mem::replace(source.words, retimed),
            std::mem::replace(source.spans, remapped),
        ));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some((previous, previous_words, previous_spans)) = self.previous.take()
            && let Some(source) = text_source_mut(project, self.clip)
        {
            *source.content = previous;
            *source.words = previous_words;
            *source.spans = previous_spans;
        }
    }
}

/// One style field (or the whole style) for [`SetTextStyle`]. Sub-styles (`fill`, `stroke`,
/// `shadow`, `background`, `glow`) are set as a whole; on a mixed selection the UI sends the
/// primary clip's sub-style with the edited field changed (design `text.md` §3.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "key", content = "value", rename_all = "camelCase")]
pub enum TextStyleValue {
    /// The whole style (presets, paste style, batch caption styling).
    Style(TextStyle),
    /// The family; each clip keeps its weight and italic.
    FontFamily(String),
    /// 100..=900.
    Weight(u16),
    Italic(bool),
    /// Fraction of the canvas height, 0.01..=1.
    Size(f32),
    Fill(TextFill),
    Underline(bool),
    Case(TextCase),
    Align(TextAlign),
    /// em, -0.2..=1.
    LetterSpacing(f32),
    /// Multiples of the font size, 0.5..=3.
    LineSpacing(f32),
    Wrap(bool),
    /// Canvas widths, 0.05..=2.
    WrapWidth(f32),
    Stroke(TextStroke),
    Shadow(TextShadow),
    Background(TextBackground),
    Glow(TextGlow),
    /// Karaoke highlight of the spoken word (captions with word timings, F3.04).
    Highlight(TextHighlight),
    /// Bend of the lines, -1..=1 (F2.15).
    Curve(f32),
    /// A text style preset (F2.16, F2.17): every field except `highlight`, so a caption keeps
    /// its karaoke settings.
    Preset(TextStyle),
}

impl TextStyleValue {
    /// Whether the value itself is in range, before it meets a clip.
    fn is_valid(&self) -> bool {
        let range = |v: f32, r: &std::ops::RangeInclusive<f32>| v.is_finite() && r.contains(&v);
        match self {
            TextStyleValue::Style(style) | TextStyleValue::Preset(style) => style.check().is_ok(),
            TextStyleValue::Curve(v) => range(*v, &CURVE_RANGE),
            TextStyleValue::FontFamily(family) => crate::text::FontRef {
                family: family.clone(),
                ..Default::default()
            }
            .check()
            .is_ok(),
            TextStyleValue::Weight(w) => FONT_WEIGHT_RANGE.contains(w),
            TextStyleValue::Size(v) => range(*v, &TEXT_SIZE_RANGE),
            TextStyleValue::LetterSpacing(v) => range(*v, &LETTER_SPACING_RANGE),
            TextStyleValue::LineSpacing(v) => range(*v, &LINE_SPACING_RANGE),
            TextStyleValue::WrapWidth(v) => range(*v, &WRAP_WIDTH_RANGE),
            TextStyleValue::Fill(fill) => fill.check().is_ok(),
            TextStyleValue::Stroke(stroke) => stroke.check().is_ok(),
            TextStyleValue::Shadow(shadow) => shadow.check().is_ok(),
            TextStyleValue::Background(background) => background.check().is_ok(),
            TextStyleValue::Glow(glow) => glow.check().is_ok(),
            TextStyleValue::Italic(_)
            | TextStyleValue::Underline(_)
            | TextStyleValue::Case(_)
            | TextStyleValue::Align(_)
            | TextStyleValue::Wrap(_)
            | TextStyleValue::Highlight(_) => true,
        }
    }

    /// `style` with this value set.
    fn set(&self, style: &TextStyle) -> TextStyle {
        let mut s = style.clone();
        match self {
            TextStyleValue::Style(style) => s = style.clone(),
            TextStyleValue::FontFamily(family) => s.font.family.clone_from(family),
            TextStyleValue::Weight(w) => s.font.weight = *w,
            TextStyleValue::Italic(i) => s.font.italic = *i,
            TextStyleValue::Size(v) => s.size = *v,
            TextStyleValue::Fill(fill) => s.fill = *fill,
            TextStyleValue::Underline(u) => s.underline = *u,
            TextStyleValue::Case(c) => s.case = *c,
            TextStyleValue::Align(a) => s.align = *a,
            TextStyleValue::LetterSpacing(v) => s.letter_spacing = *v,
            TextStyleValue::LineSpacing(v) => s.line_spacing = *v,
            TextStyleValue::Wrap(w) => s.wrap = *w,
            TextStyleValue::WrapWidth(v) => s.wrap_width = *v,
            TextStyleValue::Stroke(stroke) => s.stroke = *stroke,
            TextStyleValue::Shadow(shadow) => s.shadow = *shadow,
            TextStyleValue::Background(background) => s.background = *background,
            TextStyleValue::Glow(glow) => s.glow = *glow,
            TextStyleValue::Highlight(highlight) => s.highlight = *highlight,
            TextStyleValue::Curve(v) => s.curve = *v,
            TextStyleValue::Preset(preset) => {
                s = TextStyle {
                    highlight: s.highlight,
                    ..preset.clone()
                };
            }
        }
        s
    }
}

/// Applies one style value to every listed text clip (`setTextStyle`, F2.04-F2.12); clips that
/// are not titles are skipped. No link expansion.
///
/// Fails, changing nothing, with [`CommandError::InvalidValue`] (an empty list, an unknown clip,
/// no text clip listed, a value out of range) and [`CommandError::TrackLocked`] (a listed text
/// clip is on a locked track). Nothing changes when every clip already has the value
/// ([`SetTextStyle::changes`]).
#[derive(Debug)]
pub struct SetTextStyle {
    clips: Vec<ClipId>,
    value: TextStyleValue,
    /// The style before `apply` of every changed clip.
    previous: Vec<(ClipId, TextStyle)>,
}

impl SetTextStyle {
    pub fn new(clips: Vec<ClipId>, value: TextStyleValue) -> Self {
        Self {
            clips,
            value,
            previous: Vec::new(),
        }
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(!self.updates(project)?.is_empty())
    }

    /// The new style of every listed text clip whose style changes.
    fn updates(&self, project: &Project) -> Result<Vec<(ClipId, TextStyle)>, CommandError> {
        if self.clips.is_empty() || !self.value.is_valid() {
            return Err(CommandError::InvalidValue);
        }
        let mut seen = HashSet::new();
        let mut any_text = false;
        let mut updates = Vec::new();
        for &id in &self.clips {
            if !seen.insert(id) {
                continue;
            }
            let (track, clip) = project.clip(id).ok_or(CommandError::InvalidValue)?;
            let ClipSource::Text { style, .. } = &clip.source else {
                continue;
            };
            any_text = true;
            let track = &project.tracks[track];
            if track.locked {
                return Err(CommandError::TrackLocked(track.id));
            }
            let next = self.value.set(style);
            if next != *style {
                updates.push((id, next));
            }
        }
        if !any_text {
            return Err(CommandError::InvalidValue);
        }
        Ok(updates)
    }
}

/// Swaps `styles` into their clips; returns the styles they replaced.
fn swap_styles(
    project: &mut Project,
    styles: Vec<(ClipId, TextStyle)>,
) -> Vec<(ClipId, TextStyle)> {
    styles
        .into_iter()
        .map(|(id, next)| {
            let source = text_source_mut(project, id).expect("listed text clip exists");
            (id, std::mem::replace(source.style, next))
        })
        .collect()
}

impl Command for SetTextStyle {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetTextStyle
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let updates = self.updates(project)?;
        self.previous = swap_styles(project, updates);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        swap_styles(project, std::mem::take(&mut self.previous));
    }
}

/// Sets one rich-text override on a byte range of one title's content (`setTextSpanStyle`,
/// F2.14, design `text-advanced.md` §3.3). A gesture for the colour picker; buttons commit once.
///
/// Fails, changing nothing, with [`CommandError::ClipNotFound`], [`CommandError::TrackLocked`]
/// and [`CommandError::InvalidValue`] (not a text clip, an empty range, a range past the end or
/// off char boundaries, a value out of range, more than [`MAX_TEXT_SPANS`] spans afterwards).
/// Nothing changes when the spans would stay the same ([`SetTextSpanStyle::changes`]).
#[derive(Debug)]
pub struct SetTextSpanStyle {
    clip: ClipId,
    range: Range<u32>,
    value: SpanStyleValue,
    previous: Option<Vec<TextSpan>>,
}

impl SetTextSpanStyle {
    pub fn new(clip: ClipId, range: Range<u32>, value: SpanStyleValue) -> Self {
        Self {
            clip,
            range,
            value,
            previous: None,
        }
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        let (current, next) = self.update(project)?;
        Ok(*current != next)
    }

    /// The clip's current spans and the spans after the change.
    fn update<'a>(
        &self,
        project: &'a Project,
    ) -> Result<(&'a Vec<TextSpan>, Vec<TextSpan>), CommandError> {
        let (track, clip) = project
            .clip(self.clip)
            .ok_or(CommandError::ClipNotFound(self.clip))?;
        let ClipSource::Text { content, spans, .. } = &clip.source else {
            return Err(CommandError::InvalidValue);
        };
        let Range { start, end } = self.range.clone();
        let range_ok = start < end
            && (end as usize) <= content.len()
            && content.is_char_boundary(start as usize)
            && content.is_char_boundary(end as usize);
        if !range_ok || self.value.check().is_err() {
            return Err(CommandError::InvalidValue);
        }
        let track = &project.tracks[track];
        if track.locked {
            return Err(CommandError::TrackLocked(track.id));
        }
        let next = set_span_style(spans, self.range.clone(), &self.value);
        if next.len() > MAX_TEXT_SPANS {
            return Err(CommandError::InvalidValue);
        }
        Ok((spans, next))
    }
}

impl Command for SetTextSpanStyle {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetTextFormat
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let (_, next) = self.update(project)?;
        let source = text_source_mut(project, self.clip).expect("checked by update");
        self.previous = Some(std::mem::replace(source.spans, next));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(previous) = self.previous.take()
            && let Some(source) = text_source_mut(project, self.clip)
        {
            *source.spans = previous;
        }
    }
}

#[cfg(test)]
mod tests;
