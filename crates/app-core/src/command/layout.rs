//! Split-screen layout presets (F2.69, design `compositing.md` §6): one command that places 2-4
//! clips so that each fills one cell of a layout.

use serde::{Deserialize, Serialize};

use super::properties::{Props, swap_props};
use super::{Command, CommandError, HistoryLabel};
use crate::model::{Clip, ClipId, ClipSource, Project};
use crate::props::{Animated, CropInsets, FitMode, Vec2, VisualProps};

/// A split-screen layout: the cells, as canvas fractions, in the order clips fill them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum SplitLayout {
    /// Two halves, left and right.
    SideBySide,
    /// Two halves, top and bottom.
    TopBottom,
    /// Three columns.
    ThreeColumns,
    /// One half on the left, two quarters stacked on the right.
    OneTwo,
    /// Four quarters, row by row.
    Grid,
}

/// A cell: left, top, width, height, as fractions of the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

const fn cell(x: f32, y: f32, w: f32, h: f32) -> Cell {
    Cell { x, y, w, h }
}

impl SplitLayout {
    pub const ALL: [SplitLayout; 5] = [
        SplitLayout::SideBySide,
        SplitLayout::TopBottom,
        SplitLayout::ThreeColumns,
        SplitLayout::OneTwo,
        SplitLayout::Grid,
    ];

    pub fn cells(self) -> &'static [Cell] {
        const THIRD: f32 = 1.0 / 3.0;
        const SIDE_BY_SIDE: [Cell; 2] = [cell(0.0, 0.0, 0.5, 1.0), cell(0.5, 0.0, 0.5, 1.0)];
        const TOP_BOTTOM: [Cell; 2] = [cell(0.0, 0.0, 1.0, 0.5), cell(0.0, 0.5, 1.0, 0.5)];
        const THREE_COLUMNS: [Cell; 3] = [
            cell(0.0, 0.0, THIRD, 1.0),
            cell(THIRD, 0.0, THIRD, 1.0),
            cell(2.0 * THIRD, 0.0, THIRD, 1.0),
        ];
        const ONE_TWO: [Cell; 3] = [
            cell(0.0, 0.0, 0.5, 1.0),
            cell(0.5, 0.0, 0.5, 0.5),
            cell(0.5, 0.5, 0.5, 0.5),
        ];
        const GRID: [Cell; 4] = [
            cell(0.0, 0.0, 0.5, 0.5),
            cell(0.5, 0.0, 0.5, 0.5),
            cell(0.0, 0.5, 0.5, 0.5),
            cell(0.5, 0.5, 0.5, 0.5),
        ];
        match self {
            SplitLayout::SideBySide => &SIDE_BY_SIDE,
            SplitLayout::TopBottom => &TOP_BOTTOM,
            SplitLayout::ThreeColumns => &THREE_COLUMNS,
            SplitLayout::OneTwo => &ONE_TWO,
            SplitLayout::Grid => &GRID,
        }
    }
}

/// Places `clips` in the cells of `layout` (`applySplitLayout`), bottom track first: fit `fit`,
/// rotation 0, crop centred to the cell's aspect, scale so the cropped picture covers the cell,
/// position at the cell centre. Keyframes of those properties are replaced by the static values.
/// One undo step.
///
/// Fails, changing nothing, with [`CommandError::NothingToEdit`] (no clips),
/// [`CommandError::ClipNotFound`], [`CommandError::InvalidValue`] (the number of distinct clips is
/// not the layout's cell count), [`CommandError::PropertyNotApplicable`] (a clip without a picture:
/// text, adjustment, audio, or media without a known picture size) and
/// [`CommandError::TrackLocked`].
#[derive(Debug)]
pub struct ApplySplitLayout {
    clips: Vec<ClipId>,
    layout: SplitLayout,
    previous: Vec<Props>,
}

impl ApplySplitLayout {
    pub fn new(clips: Vec<ClipId>, layout: SplitLayout) -> Self {
        Self {
            clips,
            layout,
            previous: Vec::new(),
        }
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(!self.updates(project)?.is_empty())
    }

    fn updates(&self, project: &Project) -> Result<Vec<Props>, CommandError> {
        if self.clips.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        let mut found = Vec::new();
        for &id in &self.clips {
            if found.iter().any(|&(_, c): &(usize, &Clip)| c.id == id) {
                continue;
            }
            found.push(project.clip(id).ok_or(CommandError::ClipNotFound(id))?);
        }
        let cells = self.layout.cells();
        if found.len() != cells.len() {
            return Err(CommandError::InvalidValue);
        }
        // Bottom track first: overlay tracks are above the main track at lower indices.
        found.sort_by_key(|&(track, clip)| (std::cmp::Reverse(track), clip.start));
        let canvas = (
            project.settings.width as f32,
            project.settings.height as f32,
        );
        let mut updates = Vec::new();
        for (&(track, clip), &cell) in found.iter().zip(cells) {
            let visual = clip
                .visual
                .as_ref()
                .ok_or(CommandError::PropertyNotApplicable)?;
            let picture = picture_size(project, clip).ok_or(CommandError::PropertyNotApplicable)?;
            let track = &project.tracks[track];
            if track.locked {
                return Err(CommandError::TrackLocked(track.id));
            }
            let placed = place(visual, picture, cell, canvas);
            if &placed != visual {
                updates.push(Props {
                    clip: clip.id,
                    visual: Some(placed),
                    audio: clip.audio.clone(),
                    effects: clip.effects.clone(),
                });
            }
        }
        Ok(updates)
    }
}

/// What a clip's picture is: `Some(Some(size))` for media and freeze frames with a known upright
/// size and compounds (canvas-sized), `Some(None)` for colour cards (no source, they fill the canvas), `None` otherwise (text,
/// shapes and adjustment clips keep their place).
fn picture_size(project: &Project, clip: &Clip) -> Option<Option<(f32, f32)>> {
    match &clip.source {
        ClipSource::Media { media, .. } | ClipSource::Freeze { media, .. } => {
            let video = project.media_asset(*media)?.info.video.as_ref()?;
            let (w, h) = video.display_size();
            (w > 0 && h > 0).then_some(Some((w as f32, h as f32)))
        }
        ClipSource::Compound { .. } => Some(Some((
            project.settings.width as f32,
            project.settings.height as f32,
        ))),
        ClipSource::Color { .. } => Some(None),
        ClipSource::Text { .. } | ClipSource::Shape { .. } | ClipSource::Adjustment {} => None,
    }
}

/// `visual` placed into `cell` (design §6). `picture` is the upright source size, `None` for a
/// colour card (which ignores crop and fills the canvas before scale).
pub(crate) fn place(
    visual: &VisualProps,
    picture: Option<(f32, f32)>,
    cell: Cell,
    canvas: (f32, f32),
) -> VisualProps {
    let cell_px = (cell.w * canvas.0, cell.h * canvas.1);
    let (crop, scale) = match picture {
        Some((sw, sh)) => {
            let cell_aspect = cell_px.0 / cell_px.1;
            let source_aspect = sw / sh;
            let mut crop = CropInsets::default();
            // The visible part after the crop has the cell's aspect.
            let (vw, vh) = if source_aspect > cell_aspect {
                let keep = cell_aspect / source_aspect;
                crop.left = (1.0 - keep) / 2.0;
                crop.right = crop.left;
                (sw * keep, sh)
            } else {
                let keep = source_aspect / cell_aspect;
                crop.top = (1.0 - keep) / 2.0;
                crop.bottom = crop.top;
                (sw, sh * keep)
            };
            // `fit` contains the visible part in the canvas; scale it up to the cell.
            let fitted = (canvas.0 / vw).min(canvas.1 / vh);
            let s = cell_px.0 / (vw * fitted);
            (crop, Vec2 { x: s, y: s })
        }
        None => (
            CropInsets::default(),
            Vec2 {
                x: cell.w,
                y: cell.h,
            },
        ),
    };
    let clamp = |s: f32| s.clamp(crate::props::MIN_SCALE, crate::props::MAX_SCALE);
    VisualProps {
        position: Animated::constant(Vec2 {
            x: cell.x + cell.w / 2.0 - 0.5,
            y: cell.y + cell.h / 2.0 - 0.5,
        }),
        scale: Animated::constant(Vec2 {
            x: clamp(scale.x),
            y: clamp(scale.y),
        }),
        rotation: Animated::constant(0.0),
        crop: Animated::constant(crop),
        fit: FitMode::Fit,
        ..visual.clone()
    }
}

impl Command for ApplySplitLayout {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::ApplySplitLayout
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let updates = self.updates(project)?;
        self.previous = swap_props(project, updates);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        swap_props(project, std::mem::take(&mut self.previous));
    }
}

#[cfg(test)]
mod tests;
