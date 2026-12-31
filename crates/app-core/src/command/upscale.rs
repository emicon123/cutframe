//! Commands for videos made larger (design `video-upscaling.md` §5.1).

use super::cut::ensure_unlocked;
use super::markers::clip_mut;
use super::{Command, CommandError, HistoryLabel, media_users, take};
use crate::media::{MediaAsset, MediaId, MediaKind};
use crate::model::{ClipId, Project};
use crate::upscale::{MAX_UPSCALES, Upscale, UpscaleId};

/// Makes `clip` show `upscale`: what it showed before.
fn show(
    project: &mut Project,
    clip: ClipId,
    upscale: Option<UpscaleId>,
) -> Result<Option<UpscaleId>, CommandError> {
    let visual = clip_mut(project, clip)?.visual.as_mut();
    let visual = visual.ok_or(CommandError::InvalidValue)?;
    Ok(std::mem::replace(&mut visual.upscale, upscale))
}

/// Stores a made enhanced version with its file and shows it on `clip`.
///
/// Errors: `ClipNotFound`; `TrackLocked`; `InvalidValue` (a clip of other media, a file that is not a
/// video or already there, too many enhanced versions).
#[derive(Debug)]
pub struct ApplyUpscale {
    clip: ClipId,
    upscale: Upscale,
    enhanced: MediaAsset,
    /// What the clip showed before.
    before: Option<Option<UpscaleId>>,
}

impl ApplyUpscale {
    pub fn new(clip: ClipId, upscale: Upscale, enhanced: MediaAsset) -> Self {
        Self {
            clip,
            upscale,
            enhanced,
            before: None,
        }
    }
}

impl Command for ApplyUpscale {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::Upscale
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let (_, clip) = project
            .clip(self.clip)
            .ok_or(CommandError::ClipNotFound(self.clip))?;
        ensure_unlocked(project, [&self.clip])?;
        let upscale = &self.upscale;
        let ok = upscale.check()
            && clip.source.media() == Some(upscale.media)
            && project
                .media_asset(upscale.media)
                .is_some_and(|m| m.kind == MediaKind::Video)
            && self.enhanced.kind == MediaKind::Video
            && self.enhanced.id == upscale.enhanced
            && project.media_asset(upscale.enhanced).is_none()
            && project.upscale(upscale.id).is_none()
            && project.upscales.len() < MAX_UPSCALES;
        if !ok {
            return Err(CommandError::InvalidValue);
        }
        self.before = Some(show(project, self.clip, Some(upscale.id))?);
        project.media.push(self.enhanced.clone());
        project.upscales.push(self.upscale.clone());
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        let Some(before) = self.before.take() else {
            return;
        };
        let _ = show(project, self.clip, before);
        // Both were added last.
        project.upscales.pop();
        project.media.pop();
    }
}

/// Shows a stored enhanced version on a clip of its video, or the original again.
///
/// Errors: `ClipNotFound`; `TrackLocked`; `InvalidValue` (an unknown version, one of other media, a clip
/// without a picture); `NothingToEdit`.
#[derive(Debug)]
pub struct ShowUpscale {
    clip: ClipId,
    upscale: UpscaleId,
    on: bool,
    before: Option<Option<UpscaleId>>,
}

impl ShowUpscale {
    pub fn new(clip: ClipId, upscale: UpscaleId, on: bool) -> Self {
        Self {
            clip,
            upscale,
            on,
            before: None,
        }
    }
}

impl Command for ShowUpscale {
    fn label(&self) -> HistoryLabel {
        if self.on {
            HistoryLabel::Upscale
        } else {
            HistoryLabel::ShowOriginal
        }
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let (_, clip) = project
            .clip(self.clip)
            .ok_or(CommandError::ClipNotFound(self.clip))?;
        ensure_unlocked(project, [&self.clip])?;
        project
            .upscale(self.upscale)
            .filter(|u| clip.source.media() == Some(u.media))
            .ok_or(CommandError::InvalidValue)?;
        let visual = clip.visual.as_ref().ok_or(CommandError::InvalidValue)?;
        if (visual.upscale == Some(self.upscale)) == self.on {
            return Err(CommandError::NothingToEdit);
        }
        let now = self.on.then_some(self.upscale);
        self.before = Some(show(project, self.clip, now)?);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(before) = self.before.take() {
            let _ = show(project, self.clip, before);
        }
    }
}

/// Takes every enhanced version of a video out of the project, with the entries of their files; the
/// files stay on the disk. Clips keep an id that names nothing, so they show the original.
///
/// Errors: `NothingToEdit` (there is none); `TrackLocked` (a clip on a locked track shows one);
/// `MediaInUse` (a clip uses the file itself).
#[derive(Debug)]
pub struct RemoveUpscales {
    media: MediaId,
    /// Index before the removal, ascending.
    upscales: Vec<(usize, Upscale)>,
    enhanced: Vec<(usize, MediaAsset)>,
}

impl RemoveUpscales {
    pub fn new(media: MediaId) -> Self {
        Self {
            media,
            upscales: Vec::new(),
            enhanced: Vec::new(),
        }
    }
}

impl Command for RemoveUpscales {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RemoveUpscale
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let files: Vec<MediaId> = project
            .upscales
            .iter()
            .filter(|u| u.media == self.media)
            .map(|u| u.enhanced)
            .collect();
        if files.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        for track in project.tracks.iter().filter(|t| t.locked) {
            let mut clips = track.clips.iter().flat_map(|c| c.with_nested());
            let shown = |u: &Upscale| u.media == self.media;
            if clips.any(|c| project.upscale_of(c).is_some_and(shown)) {
                return Err(CommandError::TrackLocked(track.id));
            }
        }
        if let Some(used) = files.iter().find(|id| media_users(project, **id) > 0) {
            return Err(CommandError::MediaInUse(*used));
        }
        self.upscales = take(&mut project.upscales, |u| u.media == self.media);
        self.enhanced = take(&mut project.media, |m| files.contains(&m.id));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        for (index, upscale) in std::mem::take(&mut self.upscales) {
            project.upscales.insert(index, upscale);
        }
        for (index, asset) in std::mem::take(&mut self.enhanced) {
            project.media.insert(index, asset);
        }
    }
}

#[cfg(test)]
mod tests;
