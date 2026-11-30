//! Timeline and clip markers, clip names and colour labels (design `timeline-productivity.md`
//! §3.1–3.2, §4).

use serde::{Deserialize, Serialize};

use super::{Command, CommandError, HistoryLabel};
use crate::model::{Clip, ClipId, Marker, MarkerId, Project, Rgba8};
use crate::time::{MAX_IPC_FLICKS, Time};

/// Where a marker lives: on the timeline or inside one clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MarkerTarget {
    Project,
    Clip { clip: ClipId },
}

/// The clip with `id`, rejecting one on a locked track.
pub(super) fn clip_mut(project: &mut Project, id: ClipId) -> Result<&mut Clip, CommandError> {
    for track in &mut project.tracks {
        if let Some(clip) = track.clips.iter_mut().find(|c| c.id == id) {
            if track.locked {
                return Err(CommandError::TrackLocked(track.id));
            }
            return Ok(clip);
        }
    }
    Err(CommandError::ClipNotFound(id))
}

/// The marker list of `target` and the largest time it accepts.
fn markers_mut(
    project: &mut Project,
    target: MarkerTarget,
) -> Result<(&mut Vec<Marker>, Time), CommandError> {
    match target {
        MarkerTarget::Project => Ok((&mut project.markers, Time(MAX_IPC_FLICKS))),
        MarkerTarget::Clip { clip } => {
            let clip = clip_mut(project, clip)?;
            let max = clip.duration;
            Ok((&mut clip.markers, max))
        }
    }
}

fn check_time(time: Time, max: Time) -> Result<(), CommandError> {
    if time < Time::ZERO || time > max {
        return Err(CommandError::MarkerOutOfRange);
    }
    Ok(())
}

/// The position where a marker with `time` goes: after markers with an earlier or equal time.
fn insert_index(markers: &[Marker], time: Time) -> usize {
    markers.partition_point(|m| m.time <= time)
}

/// Adds a marker to the project or a clip (`addMarker`).
#[derive(Debug)]
pub struct AddMarker {
    target: MarkerTarget,
    marker: Marker,
    inserted_at: Option<usize>,
}

impl AddMarker {
    pub fn new(target: MarkerTarget, marker: Marker) -> Self {
        Self {
            target,
            marker,
            inserted_at: None,
        }
    }

    pub fn marker_id(&self) -> MarkerId {
        self.marker.id
    }
}

impl Command for AddMarker {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::AddMarker
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let (markers, max) = markers_mut(project, self.target)?;
        check_time(self.marker.time, max)?;
        if markers.iter().any(|m| m.id == self.marker.id) {
            return Err(CommandError::MarkerExists(self.marker.id));
        }
        let index = insert_index(markers, self.marker.time);
        markers.insert(index, self.marker.clone());
        self.inserted_at = Some(index);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let (Some(index), Ok((markers, _))) =
            (self.inserted_at.take(), markers_mut(project, self.target))
            && markers.get(index).is_some_and(|m| m.id == self.marker.id)
        {
            markers.remove(index);
        }
    }
}

/// Removes a marker (`removeMarker`).
#[derive(Debug)]
pub struct RemoveMarker {
    target: MarkerTarget,
    marker: MarkerId,
    removed: Option<(usize, Marker)>,
}

impl RemoveMarker {
    pub fn new(target: MarkerTarget, marker: MarkerId) -> Self {
        Self {
            target,
            marker,
            removed: None,
        }
    }
}

impl Command for RemoveMarker {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RemoveMarker
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let (markers, _) = markers_mut(project, self.target)?;
        let index = markers
            .iter()
            .position(|m| m.id == self.marker)
            .ok_or(CommandError::MarkerNotFound(self.marker))?;
        self.removed = Some((index, markers.remove(index)));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let (Some((index, marker)), Ok((markers, _))) =
            (self.removed.take(), markers_mut(project, self.target))
        {
            markers.insert(index.min(markers.len()), marker);
        }
    }
}

/// Changes a marker's time, label or colour (`updateMarker`). The list is kept sorted when the
/// time changes.
#[derive(Debug)]
pub struct UpdateMarker {
    target: MarkerTarget,
    marker: MarkerId,
    time: Option<Time>,
    label: Option<String>,
    color: Option<Rgba8>,
    previous: Option<(usize, Marker)>,
}

impl UpdateMarker {
    pub fn new(target: MarkerTarget, marker: MarkerId) -> Self {
        Self {
            target,
            marker,
            time: None,
            label: None,
            color: None,
            previous: None,
        }
    }

    pub fn time(mut self, time: Time) -> Self {
        self.time = Some(time);
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn color(mut self, color: Rgba8) -> Self {
        self.color = Some(color);
        self
    }
}

impl Command for UpdateMarker {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::UpdateMarker
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let (markers, max) = markers_mut(project, self.target)?;
        let index = markers
            .iter()
            .position(|m| m.id == self.marker)
            .ok_or(CommandError::MarkerNotFound(self.marker))?;
        let mut updated = markers[index].clone();
        if let Some(time) = self.time {
            check_time(time, max)?;
            updated.time = time;
        }
        if let Some(label) = &self.label {
            updated.label = label.clone();
        }
        if let Some(color) = self.color {
            updated.color = color;
        }
        self.previous = Some((index, markers.remove(index)));
        let insert = insert_index(markers, updated.time);
        markers.insert(insert, updated);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let (Some((index, marker)), Ok((markers, _))) =
            (self.previous.take(), markers_mut(project, self.target))
        {
            if let Some(current) = markers.iter().position(|m| m.id == self.marker) {
                markers.remove(current);
            }
            markers.insert(index.min(markers.len()), marker);
        }
    }
}

/// Renames a clip (`renameClip`, F2.92). The name is trimmed and must not be empty.
#[derive(Debug)]
pub struct RenameClip {
    clip: ClipId,
    name: String,
    previous: Option<String>,
}

impl RenameClip {
    pub fn new(clip: ClipId, name: impl Into<String>) -> Self {
        Self {
            clip,
            name: name.into(),
            previous: None,
        }
    }
}

impl Command for RenameClip {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RenameClip
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(CommandError::EmptyName);
        }
        let clip = clip_mut(project, self.clip)?;
        self.previous = Some(std::mem::replace(&mut clip.name, name.to_owned()));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let (Some(previous), Ok(clip)) = (self.previous.take(), clip_mut(project, self.clip)) {
            clip.name = previous;
        }
    }
}

/// Sets a clip's label colour (`setClipColor`, F2.92); `None` restores the track colour.
#[derive(Debug)]
pub struct SetClipColor {
    clip: ClipId,
    color: Option<Rgba8>,
    previous: Option<Option<Rgba8>>,
}

impl SetClipColor {
    pub fn new(clip: ClipId, color: Option<Rgba8>) -> Self {
        Self {
            clip,
            color,
            previous: None,
        }
    }

    /// Whether applying would change the clip's colour.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        let clip = project
            .clip(self.clip)
            .map(|(_, clip)| clip)
            .ok_or(CommandError::ClipNotFound(self.clip))?;
        Ok(clip.color != self.color)
    }
}

impl Command for SetClipColor {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetClipColor
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let clip = clip_mut(project, self.clip)?;
        self.previous = Some(std::mem::replace(&mut clip.color, self.color));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let (Some(previous), Ok(clip)) = (self.previous.take(), clip_mut(project, self.clip)) {
            clip.color = previous;
        }
    }
}

#[cfg(test)]
mod tests;
