//! Commands that take objects out of videos (design `object-removal.md` §5.2).

use super::cut::ensure_unlocked;
use super::markers::clip_mut;
use super::{Command, CommandError, HistoryLabel};
use crate::media::{MediaAsset, MediaKind};
use crate::model::{ClipId, Project};
use crate::props::VisualProps;
use crate::removal::{MAX_CLIP_REMOVALS, MAX_REMOVALS, ObjectRemoval, ObjectRemovalId};

fn visual_mut(project: &mut Project, id: ClipId) -> Result<&mut VisualProps, CommandError> {
    clip_mut(project, id)?
        .visual
        .as_mut()
        .ok_or(CommandError::InvalidValue)
}

/// Stores a made patch and shows it on `clip`. A removal of the same tracked object on the clip is
/// no longer shown.
///
/// Errors: `ClipNotFound`; `TrackLocked`; `InvalidValue` (a clip of other media, a patch that is not a
/// video or already there, too many removals).
#[derive(Debug)]
pub struct RemoveObject {
    clip: ClipId,
    removal: ObjectRemoval,
    patch: MediaAsset,
    /// What the clip showed before.
    before: Option<Vec<ObjectRemovalId>>,
}

impl RemoveObject {
    pub fn new(clip: ClipId, removal: ObjectRemoval, patch: MediaAsset) -> Self {
        Self {
            clip,
            removal,
            patch,
            before: None,
        }
    }
}

impl Command for RemoveObject {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RemoveObject
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let (_, clip) = project
            .clip(self.clip)
            .ok_or(CommandError::ClipNotFound(self.clip))?;
        ensure_unlocked(project, [&self.clip])?;
        let removal = &self.removal;
        let known = |id| project.media.iter().any(|m| m.id == id);
        let ok = removal.check()
            && clip.source.media() == Some(removal.media)
            && project
                .media_asset(removal.media)
                .is_some_and(|m| m.kind == MediaKind::Video)
            && self.patch.kind == MediaKind::Video
            && self.patch.id == removal.patch
            && !known(removal.patch)
            && project.object_removal(removal.id).is_none()
            && project.object_removals.len() < MAX_REMOVALS;
        let visual = clip.visual.as_ref().filter(|_| ok);
        let shown = visual.ok_or(CommandError::InvalidValue)?.removals.clone();
        let mut now: Vec<ObjectRemovalId> = shown
            .iter()
            .copied()
            .filter(|id| {
                project
                    .object_removal(*id)
                    .is_some_and(|r| r.region != removal.region)
            })
            .collect();
        if now.len() >= MAX_CLIP_REMOVALS {
            return Err(CommandError::InvalidValue);
        }
        now.push(removal.id);
        visual_mut(project, self.clip)?.removals = now;
        project.media.push(self.patch.clone());
        project.object_removals.push(self.removal.clone());
        self.before = Some(shown);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        let Some(before) = self.before.take() else {
            return;
        };
        if let Ok(visual) = visual_mut(project, self.clip) {
            visual.removals = before;
        }
        // Both were added last.
        project.object_removals.pop();
        project.media.pop();
    }
}

/// Shows a stored removal on a clip of its video, or the object again.
///
/// Errors: `ClipNotFound`; `TrackLocked`; `InvalidValue` (an unknown removal, one of other media, too
/// many); `NothingToEdit`.
#[derive(Debug)]
pub struct ShowObjectRemoval {
    clip: ClipId,
    removal: ObjectRemovalId,
    on: bool,
    before: Option<Vec<ObjectRemovalId>>,
}

impl ShowObjectRemoval {
    pub fn new(clip: ClipId, removal: ObjectRemovalId, on: bool) -> Self {
        Self {
            clip,
            removal,
            on,
            before: None,
        }
    }
}

impl Command for ShowObjectRemoval {
    fn label(&self) -> HistoryLabel {
        if self.on {
            HistoryLabel::RemoveObject
        } else {
            HistoryLabel::RestoreObject
        }
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let (_, clip) = project
            .clip(self.clip)
            .ok_or(CommandError::ClipNotFound(self.clip))?;
        ensure_unlocked(project, [&self.clip])?;
        let removal = project
            .object_removal(self.removal)
            .filter(|r| clip.source.media() == Some(r.media))
            .ok_or(CommandError::InvalidValue)?;
        let region = removal.region;
        let visual = clip.visual.as_ref().ok_or(CommandError::InvalidValue)?;
        let before = visual.removals.clone();
        if before.contains(&self.removal) == self.on {
            return Err(CommandError::NothingToEdit);
        }
        // Another patch of the same object would lie below it for nothing.
        let mut now: Vec<ObjectRemovalId> = before
            .iter()
            .copied()
            .filter(|id| {
                *id != self.removal
                    && !(self.on
                        && project
                            .object_removal(*id)
                            .is_none_or(|r| r.region == region))
            })
            .collect();
        if self.on {
            if now.len() >= MAX_CLIP_REMOVALS {
                return Err(CommandError::InvalidValue);
            }
            now.push(self.removal);
        }
        visual_mut(project, self.clip)?.removals = now;
        self.before = Some(before);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let (Some(before), Ok(visual)) = (self.before.take(), visual_mut(project, self.clip)) {
            visual.removals = before;
        }
    }
}

#[cfg(test)]
mod tests;
