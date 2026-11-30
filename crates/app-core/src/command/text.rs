//! Editing titles: their content and their style (design `text.md` §3.1). Both are ADR-0006
//! gestures: the docked editor and the inspector send `update` while typing or dragging and
//! `commit` once, so one editing session is one history entry.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Command, CommandError, HistoryLabel};
use crate::captions::{CaptionWord, retime_words};
use crate::model::{ClipId, ClipSource, Project};
use crate::text::{
    FONT_WEIGHT_RANGE, LETTER_SPACING_RANGE, LINE_SPACING_RANGE, MAX_TEXT_LEN, TEXT_SIZE_RANGE,
    TextAlign, TextBackground, TextCase, TextFill, TextGlow, TextHighlight, TextShadow, TextStroke,
    TextStyle, WRAP_WIDTH_RANGE,
};
use crate::time::Time;

/// The content, style and words of the text clip `id`, and its duration, for in-place edits.
fn text_source_mut(
    project: &mut Project,
    id: ClipId,
) -> Option<(&mut String, &mut TextStyle, &mut Vec<CaptionWord>, Time)> {
    project
        .tracks
        .iter_mut()
        .flat_map(|t| t.clips.iter_mut())
        .find(|c| c.id == id)
        .and_then(|clip| match &mut clip.source {
            ClipSource::Text {
                content,
                style,
                words,
            } => Some((content, style, words, clip.duration)),
            _ => None,
        })
}

/// Replaces the content of one text clip (`setText`, F2.02/F2.03). Line breaks are `'\n'`.
/// Empty content is allowed: the clip draws nothing but keeps a selectable box.
///
/// Fails, changing nothing, with [`CommandError::ClipNotFound`], [`CommandError::TrackLocked`]
/// and [`CommandError::InvalidValue`] (not a text clip, longer than [`MAX_TEXT_LEN`] bytes).
/// Content equal to the current one changes nothing ([`SetText::changes`]).
#[derive(Debug)]
pub struct SetText {
    clip: ClipId,
    content: String,
    previous: Option<(String, Vec<CaptionWord>)>,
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
        let (content, _, words, duration) =
            text_source_mut(project, self.clip).expect("checked by changes");
        let retimed = retime_words(content, words, &self.content, duration);
        self.previous = Some((
            std::mem::replace(content, self.content.clone()),
            std::mem::replace(words, retimed),
        ));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some((previous, previous_words)) = self.previous.take()
            && let Some((content, _, words, _)) = text_source_mut(project, self.clip)
        {
            *content = previous;
            *words = previous_words;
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
}

impl TextStyleValue {
    /// Whether the value itself is in range, before it meets a clip.
    fn is_valid(&self) -> bool {
        let range = |v: f32, r: &std::ops::RangeInclusive<f32>| v.is_finite() && r.contains(&v);
        match self {
            TextStyleValue::Style(style) => style.check().is_ok(),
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
            let (_, style, _, _) = text_source_mut(project, id).expect("listed text clip exists");
            (id, std::mem::replace(style, next))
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

#[cfg(test)]
mod tests;
