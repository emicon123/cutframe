//! Syncing clips by their sound (F3.58, design `audio-sync.md` §4): which of the selected clips
//! stay and which move, and the edit that moves them. The engine finds the offsets
//! (`engine::audio_sync`).

use super::cut::ensure_unlocked;
use super::{Command, CommandError, HistoryLabel};
use crate::model::{Clip, ClipId, Project, Track, TrackId};
use crate::time::{FLICKS_PER_SECOND, Time};
use crate::timeline::{
    IdPool, expand_links, finish_tracks, place_or_bump, remove_emptied_tracks, retime_keyframes,
};

/// A clip this close to its place is there: far less than anyone hears (1 ms).
const IN_PLACE: i64 = FLICKS_PER_SECOND / 1_000;

/// The clips to listen to: of clips linked to each other the longest with sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPlan {
    /// These stay where they are.
    pub fixed: Vec<ClipId>,
    /// Each of these goes to where it matches one of `fixed`.
    pub moving: Vec<ClipId>,
}

/// Sorts `clips` into those that stay and those that move. Clips on the main track (or linked to
/// one there) and on locked tracks stay; without any, the longest one does.
///
/// Errors: `ClipNotFound`; `NothingToEdit` (fewer than two clips with sound that are not linked to
/// each other, or none that may move).
pub fn sync_plan(project: &Project, clips: &[ClipId]) -> Result<SyncPlan, CommandError> {
    let clips = expand_links(project, clips)?;
    // One entry per link group: its longest clip with sound, and whether the group stays.
    let mut units: Vec<(&Clip, bool)> = Vec::new();
    let selected = |c: &&Clip| clips.contains(&c.id);
    for clip in project.clips().filter(selected) {
        let first = |c: &&Clip| c.link.is_some() && c.link == clip.link;
        if project.clips().find(first).is_some_and(|c| c.id != clip.id) {
            continue;
        }
        let members: Vec<(&Track, &Clip)> = project
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(move |c| (t, c)))
            .filter(|(_, c)| c.id == clip.id || (c.link.is_some() && c.link == clip.link))
            .collect();
        let stays = members
            .iter()
            .any(|(t, _)| t.locked || t.id == project.main_track);
        let sounding = members.iter().filter(|(_, c)| c.audio.is_some());
        if let Some((_, longest)) = sounding.rev().max_by_key(|(_, c)| c.duration) {
            units.push((longest, stays));
        }
    }
    if units.iter().all(|(_, stays)| !stays)
        && let Some(longest) = units.iter_mut().rev().max_by_key(|(c, _)| c.duration)
    {
        longest.1 = true;
    }
    let (fixed, moving): (Vec<_>, Vec<_>) = units.into_iter().partition(|(_, stays)| *stays);
    if fixed.is_empty() || moving.is_empty() {
        return Err(CommandError::NothingToEdit);
    }
    let ids = |units: Vec<(&Clip, bool)>| units.into_iter().map(|(c, _)| c.id).collect();
    Ok(SyncPlan {
        fixed: ids(fixed),
        moving: ids(moving),
    })
}

/// Where a clip belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncTo {
    pub clip: ClipId,
    /// The clip it is in sync with, which stays.
    pub fixed: ClipId,
    /// The start of `clip`, from the start of `fixed`; may be negative.
    pub offset: Time,
}

/// Moves clips, with those linked to them, to where they are in sync (`syncByAudio`).
///
/// - A clip that would begin before the timeline is cut there: the recorder ran first.
/// - A clip without room on its track goes to the nearest free track of the same kind, or a new
///   one, as clips that follow the main track do (design `timeline-editing.md` §3.7).
/// - Errors: `ClipNotFound`; `TrackLocked`; `InvalidValue` (a linked clip would lie before the
///   timeline altogether); `NothingToEdit` (all are in sync already).
#[derive(Debug)]
pub struct SyncClips {
    places: Vec<SyncTo>,
    track_ids: IdPool<TrackId>,
    previous: Option<Vec<Track>>,
}

impl SyncClips {
    pub fn new(places: Vec<SyncTo>) -> Self {
        Self {
            places,
            track_ids: IdPool::default(),
            previous: None,
        }
    }

    fn synced(&mut self, project: &Project) -> Result<Project, CommandError> {
        let clip = |id| {
            let found = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
            Ok::<_, CommandError>(found.1)
        };
        let mut next = project.clone();
        let mut moving = Vec::new();
        for place in &self.places {
            let start = clip(place.fixed)?.start + place.offset;
            let delta = start - clip(place.clip)?.start;
            if delta.flicks().abs() < IN_PLACE {
                continue;
            }
            let group = expand_links(project, &[place.clip])?;
            ensure_unlocked(project, &group)?;
            for track in &mut next.tracks {
                let clips = std::mem::take(&mut track.clips);
                let (out, kept) = clips.into_iter().partition(|c| group.contains(&c.id));
                track.clips = kept;
                for clip in out {
                    let old_start = clip.start;
                    moving.push((track.id, old_start, shifted(project, clip, delta)?));
                }
            }
        }
        if moving.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        place_or_bump(&mut next, moving, &mut self.track_ids);
        remove_emptied_tracks(project, &mut next);
        finish_tracks(&mut next)?;
        Ok(next)
    }
}

/// `clip` moved by `delta`, without what would then lie before the timeline.
fn shifted(project: &Project, mut clip: Clip, delta: Time) -> Result<Clip, CommandError> {
    clip.start = clip.start + delta;
    let cut = Time::ZERO - clip.start;
    if cut > Time::ZERO {
        let left = clip.duration - cut;
        if left < project.settings.frame_rate.frame_duration() {
            return Err(CommandError::InvalidValue);
        }
        if project.has_timed_source(&clip) {
            clip.source = clip.sub_source(cut, left);
        }
        (clip.start, clip.duration) = (Time::ZERO, left);
        retime_keyframes(&mut clip, cut);
    }
    Ok(clip)
}

impl Command for SyncClips {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SyncByAudio
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        self.track_ids.rewind();
        let next = self.synced(project)?;
        self.previous = Some(std::mem::replace(&mut project.tracks, next.tracks));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(tracks) = self.previous.take() {
            project.tracks = tracks;
        }
    }
}

#[cfg(test)]
mod tests;
