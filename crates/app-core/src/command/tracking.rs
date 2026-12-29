//! Tracked-region commands (design `region-tracking.md` §3.5, task 0766): store, rename and
//! delete a tracked region, and bake a clip's position to follow one. Effect parameters that
//! follow a region are written by `AttachTrackedRegion` (`command/effects/tracked.rs`).

use std::sync::Arc;

use super::{Command, CommandError, CommandScope, HistoryLabel};
use crate::effects::EffectCatalog;
use crate::media::MediaId;
use crate::model::{ClipId, Project};
use crate::props::{Animated, Vec2};
use crate::time::Time;
use crate::tracking::faces::{FacePlan, plan_faces};
use crate::tracking::follow::{FollowOptions, follow_keyframes};
use crate::tracking::{
    MAX_REGION_NAME, MAX_TRACKED_REGIONS, RegionTrack, TrackedRegion, TrackedRegionId,
    TrackedRegionKind,
};

/// The number a new region of `media` and `kind` gets: one more than the highest in use.
pub fn next_region_number(project: &Project, media: MediaId, kind: TrackedRegionKind) -> u32 {
    project
        .tracked_regions
        .iter()
        .filter(|r| r.media == media && r.kind == kind)
        .map(|r| r.number)
        .max()
        .unwrap_or(0)
        .saturating_add(1)
}

/// Stores a tracked region (history `TrackObject`). Its `number` is assigned in `apply` (the
/// highest of its media and kind + 1), so the value passed in is ignored. Fails with
/// `MediaNotFound` for unknown media and `InvalidValue` for media the kind does not fit, an id
/// already in the project, samples that break `RegionTrack::check` or a full project.
#[derive(Debug)]
pub struct AddTrackedRegion {
    region: TrackedRegion,
    label: HistoryLabel,
}

impl AddTrackedRegion {
    pub fn new(region: TrackedRegion) -> Self {
        Self {
            region,
            label: HistoryLabel::TrackObject,
        }
    }

    /// The same edit under another history label (e.g. found faces).
    pub fn with_label(mut self, label: HistoryLabel) -> Self {
        self.label = label;
        self
    }

    pub fn id(&self) -> TrackedRegionId {
        self.region.id
    }
}

impl Command for AddTrackedRegion {
    fn label(&self) -> HistoryLabel {
        self.label
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let region = &self.region;
        let asset = project
            .media_asset(region.media)
            .ok_or(CommandError::MediaNotFound(region.media))?;
        if !region.kind.fits(asset.kind)
            || project.tracked_region(region.id).is_some()
            || !region.track.check()
            || region
                .name
                .as_deref()
                .is_some_and(|n| !TrackedRegion::name_valid(n))
            || project.tracked_regions.len() >= MAX_TRACKED_REGIONS
        {
            return Err(CommandError::InvalidValue);
        }
        let number = next_region_number(project, region.media, region.kind);
        project.tracked_regions.push(TrackedRegion {
            number,
            ..region.clone()
        });
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        project.tracked_regions.retain(|r| r.id != self.region.id);
    }
}

/// Stores the faces found in a media file (history `FindFaces`, task 0775) as regions of kind
/// `face`, numbered in the order given. A face already stored ([`plan_faces`]) is not added again:
/// it keeps its id, number and name, and its track grows when the new one reaches further. Ids
/// derive from a seed fixed in [`AddFoundFaces::new`], so redo recreates them. Errors:
/// `MediaNotFound`, `InvalidValue` (media without a picture, samples that break
/// `RegionTrack::check`), `NothingToEdit` (every face is stored already, or no room is left).
#[derive(Debug)]
pub struct AddFoundFaces {
    media: MediaId,
    tracks: Vec<RegionTrack>,
    seed: TrackedRegionId,
    /// Tracks replaced by `apply`, and how many regions it appended.
    replaced: Vec<(TrackedRegionId, RegionTrack)>,
    added: usize,
}

/// What [`AddFoundFaces`] does to a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundFaces {
    /// The stored region of every face, in the order given (a stored one may repeat).
    pub regions: Vec<TrackedRegionId>,
    /// How many of them are new.
    pub added: usize,
    /// Faces left out because the project holds [`MAX_TRACKED_REGIONS`].
    pub skipped: usize,
}

impl AddFoundFaces {
    pub fn new(media: MediaId, tracks: Vec<RegionTrack>) -> Self {
        Self {
            media,
            tracks,
            seed: TrackedRegionId::new(),
            replaced: Vec::new(),
            added: 0,
        }
    }

    fn new_id(&self, index: usize) -> TrackedRegionId {
        TrackedRegionId(crate::effects::derive_id(
            self.seed.0,
            uuid::Uuid::from_u128(index as u128 + 1),
        ))
    }

    fn plan(&self, project: &Project) -> FacePlan {
        let room = MAX_TRACKED_REGIONS.saturating_sub(project.tracked_regions.len());
        plan_faces(&project.tracked_regions, self.media, &self.tracks, room)
    }

    /// What `apply` would do to `project` (for the report).
    pub fn outcome(&self, project: &Project) -> FoundFaces {
        let plan = self.plan(project);
        FoundFaces {
            added: plan.added.len(),
            skipped: plan.skipped,
            regions: plan
                .of_track
                .iter()
                .filter_map(|slot| match *slot {
                    Some(crate::tracking::faces::Slot::Stored(id)) => Some(id),
                    Some(crate::tracking::faces::Slot::New(index)) => Some(self.new_id(index)),
                    None => None,
                })
                .collect(),
        }
    }
}

impl Command for AddFoundFaces {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::FindFaces
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let asset = project
            .media_asset(self.media)
            .ok_or(CommandError::MediaNotFound(self.media))?;
        if !TrackedRegionKind::Face.fits(asset.kind) || !self.tracks.iter().all(RegionTrack::check)
        {
            return Err(CommandError::InvalidValue);
        }
        let plan = self.plan(project);
        if plan.added.is_empty() && plan.grown.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        self.replaced.clear();
        for (id, track) in plan.grown {
            if let Some(region) = project.tracked_regions.iter_mut().find(|r| r.id == id) {
                self.replaced
                    .push((id, std::mem::replace(&mut region.track, track)));
            }
        }
        let first = next_region_number(project, self.media, TrackedRegionKind::Face);
        self.added = plan.added.len();
        for (index, track) in plan.added.into_iter().enumerate() {
            project.tracked_regions.push(TrackedRegion {
                id: self.new_id(index),
                media: self.media,
                kind: TrackedRegionKind::Face,
                number: first.saturating_add(index as u32),
                name: None,
                track,
            });
        }
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        let keep = project.tracked_regions.len().saturating_sub(self.added);
        project.tracked_regions.truncate(keep);
        for (id, track) in self.replaced.drain(..) {
            if let Some(region) = project.tracked_regions.iter_mut().find(|r| r.id == id) {
                region.track = track;
            }
        }
    }
}

/// Renames a tracked region (history `RenameTrackedObject`): trimmed, empty = the default name.
/// `InvalidValue` for an unknown id or a name over 100 chars; `NothingToEdit` when unchanged.
#[derive(Debug)]
pub struct RenameTrackedRegion {
    id: TrackedRegionId,
    name: Option<String>,
    previous: Option<String>,
}

impl RenameTrackedRegion {
    pub fn new(id: TrackedRegionId, name: Option<String>) -> Self {
        let name = name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
        Self {
            id,
            name,
            previous: None,
        }
    }
}

impl Command for RenameTrackedRegion {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RenameTrackedObject
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        if self
            .name
            .as_ref()
            .is_some_and(|n| n.chars().count() > MAX_REGION_NAME)
        {
            return Err(CommandError::InvalidValue);
        }
        let region = project
            .tracked_regions
            .iter_mut()
            .find(|r| r.id == self.id)
            .ok_or(CommandError::InvalidValue)?;
        if region.name == self.name {
            return Err(CommandError::NothingToEdit);
        }
        self.previous = std::mem::replace(&mut region.name, self.name.clone());
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(region) = project.tracked_regions.iter_mut().find(|r| r.id == self.id) {
            region.name = self.previous.take();
        }
    }
}

/// Deletes a tracked region (history `RemoveTrackedObject`); followers keep their baked keys.
/// `InvalidValue` for an unknown id, `RegionInUse` while the cutout of a clip refers to it.
#[derive(Debug)]
pub struct RemoveTrackedRegion {
    id: TrackedRegionId,
    removed: Option<(usize, TrackedRegion)>,
}

impl RemoveTrackedRegion {
    pub fn new(id: TrackedRegionId) -> Self {
        Self { id, removed: None }
    }
}

impl Command for RemoveTrackedRegion {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RemoveTrackedObject
    }

    /// Clips anywhere may use the region, and none is changed.
    fn scope(&self) -> CommandScope {
        CommandScope::Project
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let index = project
            .tracked_regions
            .iter()
            .position(|r| r.id == self.id)
            .ok_or(CommandError::InvalidValue)?;
        if project.region_in_use(self.id) {
            return Err(CommandError::RegionInUse(self.id));
        }
        self.removed = Some((index, project.tracked_regions.remove(index)));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some((index, region)) = self.removed.take() {
            project.tracked_regions.insert(index, region);
        }
    }
}

/// Keys `follower`'s position so it moves with `region` as `source` shows it (history
/// `FollowObject`, design §3.4): replaces the position lane with
/// [`follow_keyframes`], anchored at `at`. Errors: `ClipNotFound`, `TrackLocked` (the follower's
/// track), `InvalidValue` (follower = source, a region of another media or never inside the
/// source clip, or a [`crate::tracking::follow::FollowError`]).
#[derive(Debug)]
pub struct FollowTrackedRegion {
    follower: ClipId,
    source: ClipId,
    region: TrackedRegionId,
    at: Time,
    catalog: Arc<EffectCatalog>,
    previous: Option<Animated<Vec2>>,
}

impl FollowTrackedRegion {
    pub fn new(
        follower: ClipId,
        source: ClipId,
        region: TrackedRegionId,
        at: Time,
        catalog: Arc<EffectCatalog>,
    ) -> Self {
        Self {
            follower,
            source,
            region,
            at,
            catalog,
            previous: None,
        }
    }

    fn keys(&self, project: &Project) -> Result<Animated<Vec2>, CommandError> {
        let (track, follower) = project
            .clip(self.follower)
            .ok_or(CommandError::ClipNotFound(self.follower))?;
        let (_, source) = project
            .clip(self.source)
            .ok_or(CommandError::ClipNotFound(self.source))?;
        if self.follower == self.source {
            return Err(CommandError::InvalidValue);
        }
        let track = &project.tracks[track];
        if track.locked {
            return Err(CommandError::TrackLocked(track.id));
        }
        let region = project
            .regions_of_clip(source)
            .find(|r| r.id == self.region)
            .ok_or(CommandError::InvalidValue)?;
        let options = FollowOptions::for_rate(project.settings.frame_rate);
        follow_keyframes(
            project,
            follower,
            source,
            region,
            self.at,
            &self.catalog,
            &options,
        )
        .map_err(|_| CommandError::InvalidValue)
        .and_then(|keys| {
            let finite = |v: &Vec2| v.x.is_finite() && v.y.is_finite();
            if finite(&keys.value) && keys.keyframes.iter().all(|k| finite(&k.value)) {
                Ok(keys)
            } else {
                Err(CommandError::InvalidValue)
            }
        })
    }
}

impl Command for FollowTrackedRegion {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::FollowObject
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let keys = self.keys(project)?;
        let visual = project
            .tracks
            .iter_mut()
            .flat_map(|t| t.clips.iter_mut())
            .find(|c| c.id == self.follower)
            .and_then(|c| c.visual.as_mut())
            .ok_or(CommandError::InvalidValue)?;
        self.previous = Some(std::mem::replace(&mut visual.position, keys));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        let Some(previous) = self.previous.take() else {
            return;
        };
        if let Some(visual) = project
            .tracks
            .iter_mut()
            .flat_map(|t| t.clips.iter_mut())
            .find(|c| c.id == self.follower)
            .and_then(|c| c.visual.as_mut())
        {
            visual.position = previous;
        }
    }
}

#[cfg(test)]
mod tests;
