//! Styling vector shapes: one field at a time, like [`super::SetTextStyle`] (design
//! `stickers-shapes.md` §3.4, F2.75).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Command, CommandError, HistoryLabel};
use crate::model::{ClipId, ClipSource, Project, Rgba8};
use crate::props::Vec2;
use crate::shape::{
    SHAPE_RADIUS_RANGE, SHAPE_SIZE_RANGE, SHAPE_STROKE_WIDTH_RANGE, ShapeStroke, ShapeStyle,
};

/// One style field of [`SetShapeStyle`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "key", content = "value", rename_all = "camelCase")]
pub enum ShapeStyleValue {
    /// Canvas widths, both axes, 0.001..=4.
    Size(Vec2),
    /// Fraction of the shorter box side, 0..=0.5.
    CornerRadius(f32),
    /// The fill paint; `None` turns it off (the stroke must stay on).
    Fill(Option<Rgba8>),
    /// The outline paint; `None` turns it off (the fill must stay on).
    Stroke(Option<ShapeStroke>),
}

impl ShapeStyleValue {
    /// Whether the value itself is in range, before it meets a clip.
    fn is_valid(&self) -> bool {
        let finite = |v: f32, r: &std::ops::RangeInclusive<f32>| v.is_finite() && r.contains(&v);
        match self {
            ShapeStyleValue::Size(size) => {
                finite(size.x, &SHAPE_SIZE_RANGE) && finite(size.y, &SHAPE_SIZE_RANGE)
            }
            ShapeStyleValue::CornerRadius(radius) => finite(*radius, &SHAPE_RADIUS_RANGE),
            ShapeStyleValue::Fill(_) => true,
            ShapeStyleValue::Stroke(stroke) => stroke
                .is_none_or(|s| s.width.is_finite() && SHAPE_STROKE_WIDTH_RANGE.contains(&s.width)),
        }
    }

    /// `style` with this value set.
    fn set(&self, style: &ShapeStyle) -> ShapeStyle {
        let mut s = *style;
        match self {
            ShapeStyleValue::Size(size) => s.size = *size,
            ShapeStyleValue::CornerRadius(radius) => s.corner_radius = *radius,
            ShapeStyleValue::Fill(fill) => s.fill = *fill,
            ShapeStyleValue::Stroke(stroke) => s.stroke = *stroke,
        }
        s
    }
}

/// Applies one style value to every listed shape clip (`setShapeStyle`, F2.75); clips that are
/// not shapes are skipped. No link expansion.
///
/// Fails, changing nothing, with [`CommandError::InvalidValue`] (an empty list, an unknown clip,
/// no shape clip listed, a value out of range, a result without paint) and
/// [`CommandError::TrackLocked`] (a listed shape clip is on a locked track). Nothing changes when
/// every clip already has the value.
#[derive(Debug)]
pub struct SetShapeStyle {
    clips: Vec<ClipId>,
    value: ShapeStyleValue,
    /// The style before `apply` of every changed clip.
    previous: Vec<(ClipId, ShapeStyle)>,
}

impl SetShapeStyle {
    pub fn new(clips: Vec<ClipId>, value: ShapeStyleValue) -> Self {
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

    /// The new style of every listed shape clip whose style changes.
    fn updates(&self, project: &Project) -> Result<Vec<(ClipId, ShapeStyle)>, CommandError> {
        if self.clips.is_empty() || !self.value.is_valid() {
            return Err(CommandError::InvalidValue);
        }
        let mut seen = HashSet::new();
        let mut any_shape = false;
        let mut updates = Vec::new();
        for &id in &self.clips {
            if !seen.insert(id) {
                continue;
            }
            let (track, clip) = project.clip(id).ok_or(CommandError::InvalidValue)?;
            let ClipSource::Shape { style } = &clip.source else {
                continue;
            };
            any_shape = true;
            let track = &project.tracks[track];
            if track.locked {
                return Err(CommandError::TrackLocked(track.id));
            }
            let next = self.value.set(style);
            if next.check().is_err() {
                return Err(CommandError::InvalidValue);
            }
            if next != *style {
                updates.push((id, next));
            }
        }
        if !any_shape {
            return Err(CommandError::InvalidValue);
        }
        Ok(updates)
    }
}

/// Swaps `styles` into their clips; returns the styles they replaced.
fn swap_styles(
    project: &mut Project,
    styles: Vec<(ClipId, ShapeStyle)>,
) -> Vec<(ClipId, ShapeStyle)> {
    styles
        .into_iter()
        .map(|(id, next)| {
            let (track, _) = project.clip(id).expect("listed shape clip exists");
            let slot = project.tracks[track]
                .clips
                .iter_mut()
                .find(|c| c.id == id)
                .expect("listed shape clip exists");
            let ClipSource::Shape { style } = &mut slot.source else {
                unreachable!("listed shape clip is a shape")
            };
            (id, std::mem::replace(style, next))
        })
        .collect()
}

impl Command for SetShapeStyle {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetShapeStyle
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
