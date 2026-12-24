//! Beat markers written by the beat detection, and cutting the main track to them (design
//! `beats.md` §3, §5).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::captions::round_to_frame;
use super::cut::ensure_unlocked;
use super::markers::clip_mut;
use super::{Batch, Command, CommandError, HistoryLabel, SplitClips};
use crate::beats::{BEAT_MARKER_COLOR, BeatChoice, beat_times, is_beat};
use crate::model::{Clip, ClipId, Marker, Project, Track, TrackId};
use crate::time::Time;
use crate::timeline::{
    Follow, IdPool, expand_links, finish_tracks, follow_main, repack_main, retime_keyframes,
};

/// Replaces the beat markers of a clip (`detectBeats`; `clearBeats` for no beats). Its other
/// markers stay. Times outside the clip are left out.
#[derive(Debug)]
pub struct SetBeatMarkers {
    clip: ClipId,
    beats: Vec<Marker>,
    previous: Option<Vec<Marker>>,
}

impl SetBeatMarkers {
    /// `times` count from the start of the clip.
    pub fn new(clip: ClipId, times: &[Time]) -> Self {
        let beat = |&time: &Time| Marker::new(time, "", BEAT_MARKER_COLOR);
        Self {
            clip,
            beats: times.iter().map(beat).collect(),
            previous: None,
        }
    }
}

impl Command for SetBeatMarkers {
    fn label(&self) -> HistoryLabel {
        if self.beats.is_empty() {
            HistoryLabel::ClearBeats
        } else {
            HistoryLabel::DetectBeats
        }
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let clip = clip_mut(project, self.clip)?;
        let inside = |m: &&Marker| Time::ZERO <= m.time && m.time <= clip.duration;
        let mut markers: Vec<Marker> = clip
            .markers
            .iter()
            .filter(|m| !is_beat(m))
            .cloned()
            .collect();
        markers.extend(self.beats.iter().filter(inside).cloned());
        markers.sort_by_key(|m| m.time);
        if markers == clip.markers {
            return Err(CommandError::NothingToEdit);
        }
        self.previous = Some(std::mem::replace(&mut clip.markers, markers));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let (Some(previous), Ok(clip)) = (self.previous.take(), clip_mut(project, self.clip)) {
            clip.markers = previous;
        }
    }
}

/// How the main track is cut to the beat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum BeatCutMode {
    /// Every clip is shortened to end on a beat, and the next one starts there.
    Shorten,
    /// The clips are split at the beats; nothing moves.
    Split,
}

/// What a cut to the beat did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BeatCutReport {
    /// Cuts that lie on a beat now.
    pub cuts: u32,
    /// Clips that end before the first beat they could end on; they keep their length.
    pub too_short: u32,
}

/// The edit that cuts the main track to the beats of `choice`, as one history entry (`cutToBeat`),
/// and what it does. Clips before the first beat and after the last one stay as they are.
///
/// Errors: `TrackNotFound`; `InvalidValue` (a bad choice; shortening clips the music itself
/// belongs to); `TrackLocked`; `NothingToEdit` (no beats, or none a cut could go on).
pub fn cut_to_beats(
    project: &Project,
    choice: &BeatChoice,
    mode: BeatCutMode,
) -> Result<(Box<dyn Command>, BeatCutReport), CommandError> {
    let music = project
        .track(choice.track)
        .ok_or(CommandError::TrackNotFound(choice.track))?;
    if !choice.is_valid() {
        return Err(CommandError::InvalidValue);
    }
    let main = project.main().ok_or(CommandError::MainTrack)?;
    let beats = Beats::new(project, music, choice);
    let (command, report): (Box<dyn Command>, _) = match mode {
        BeatCutMode::Split => {
            let splits = splits(project, main, &beats);
            let cuts = splits.len() as u32;
            let batch = Batch::new(HistoryLabel::CutToBeat, splits);
            (Box::new(batch), BeatCutReport { cuts, too_short: 0 })
        }
        BeatCutMode::Shorten => {
            let main_links: HashSet<_> = main.clips.iter().filter_map(|c| c.link).collect();
            let tied = |c: &Clip| c.link.is_some_and(|l| main_links.contains(&l));
            if music.id == main.id || music.clips.iter().any(tied) {
                return Err(CommandError::InvalidValue);
            }
            let (ends, report) = ends(project, main, &beats);
            (Box::new(ShortenToBeats::new(ends, music.id)), report)
        }
    };
    if report.cuts == 0 {
        return Err(CommandError::NothingToEdit);
    }
    Ok((command, report))
}

/// Timeline times of beats on the frame grid, in order, each once: at most half a frame off.
struct Beats {
    all: Vec<Time>,
    /// Those of the choice.
    chosen: Vec<Time>,
}

impl Beats {
    fn new(project: &Project, music: &Track, choice: &BeatChoice) -> Self {
        let frame = project.settings.frame_rate.frame_duration();
        let mut all = beat_times(music);
        for time in &mut all {
            *time = round_to_frame(*time, frame);
        }
        all.dedup();
        let (first, step) = (choice.offset as usize, choice.every as usize);
        let chosen = all.iter().copied().skip(first).step_by(step).collect();
        Self { all, chosen }
    }
}

/// The splits of the clips of `main` at the chosen beats: from the last to the first, so the clip to split
/// next is always the left half, which keeps its id.
fn splits(project: &Project, main: &Track, beats: &Beats) -> Vec<Box<dyn Command>> {
    let frame = project.settings.frame_rate.frame_duration();
    let mut splits: Vec<Box<dyn Command>> = Vec::new();
    for clip in &main.clips {
        let mut end = clip.end();
        for &at in beats.chosen.iter().rev() {
            if clip.start + frame <= at && at + frame <= end {
                splits.push(Box::new(SplitClips::new(vec![clip.id], at)));
                end = at;
            }
        }
    }
    splits
}

/// The first of `beats` that leaves a clip starting at `start` at least half a beat of length.
fn next_beat(beats: &[Time], start: Time) -> Option<Time> {
    let from = beats.partition_point(|&b| b <= start);
    (from..beats.len())
        .find(|&i| {
            let step = match (beats.get(i + 1), i.checked_sub(1)) {
                (Some(&next), _) => next - beats[i],
                (None, Some(previous)) => beats[i] - beats[previous],
                (None, None) => Time::ZERO,
            };
            2 * (beats[i] - start).flicks() >= step.flicks()
        })
        .map(|i| beats[i])
}

/// The new lengths of the clips of `main` when each ends on the next chosen beat after its start. A clip
/// too short for that ends on its last beat of all, if it has one.
fn ends(project: &Project, main: &Track, beats: &Beats) -> (Vec<(ClipId, Time)>, BeatCutReport) {
    let mut report = BeatCutReport::default();
    let mut lengths = Vec::new();
    // How far the clips after the shortened ones move to the left.
    let mut shift = Time::ZERO;
    for clip in &main.clips {
        let start = clip.start - shift;
        let Some(wanted) = next_beat(&beats.chosen, start) else {
            // The music is over.
            continue;
        };
        let end = start + clip.duration;
        if beats.all.first().is_none_or(|&first| end < first) {
            // The music has not begun.
            continue;
        }
        let least = next_beat(&beats.all, start);
        let last = beats.all[..beats.all.partition_point(|&b| b <= end)].last();
        let on_beat = if wanted <= end {
            Some(wanted)
        } else {
            last.copied().filter(|&b| least.is_some_and(|l| l <= b))
        };
        let frame = project.settings.frame_rate.frame_duration();
        match on_beat.filter(|&b| b - start >= frame) {
            Some(beat) => {
                report.cuts += 1;
                let length = beat - start;
                if length < clip.duration {
                    lengths.push((clip.id, length));
                    shift = shift + (clip.duration - length);
                }
            }
            None => report.too_short += 1,
        }
    }
    (lengths, report)
}

/// Shortens main-track clips at their ends, with the sound linked to them, and closes up. Clips on
/// other tracks follow (design `timeline-editing.md` §3.7) except the music, whose beats the new
/// lengths were made for.
#[derive(Debug)]
struct ShortenToBeats {
    lengths: Vec<(ClipId, Time)>,
    music: TrackId,
    track_ids: IdPool<TrackId>,
    previous: Option<Vec<Track>>,
}

impl ShortenToBeats {
    fn new(lengths: Vec<(ClipId, Time)>, music: TrackId) -> Self {
        Self {
            lengths,
            music,
            track_ids: IdPool::default(),
            previous: None,
        }
    }

    fn shortened(&mut self, project: &Project) -> Result<Project, CommandError> {
        if self.lengths.is_empty() {
            // Every cut was on the beat before.
            return Err(CommandError::NothingToEdit);
        }
        let mut next = project.clone();
        for &(id, length) in &self.lengths {
            let (_, clip) = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
            let (end, cut) = (clip.end(), clip.duration - length);
            // As a trim of the end does (`TrimClip`): linked clips that end together stay so.
            let mut group = expand_links(project, &[id])?;
            group.retain(|&member| {
                project
                    .clip(member)
                    .is_some_and(|(_, c)| c.end() == end && c.duration > cut)
            });
            ensure_unlocked(project, &group)?;
            for clip in next.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()) {
                if group.contains(&clip.id) {
                    shorten(project, clip, clip.duration - cut);
                }
            }
        }
        let main = next.main_index().ok_or(CommandError::MainTrack)?;
        if next.magnetic {
            repack_main(&mut next);
        } else {
            // Gaps the user left stay as long as they are.
            let mut shift = Time::ZERO;
            for (clip, old) in next.tracks[main]
                .clips
                .iter_mut()
                .zip(&project.tracks[main].clips)
            {
                clip.start = clip.start - shift;
                shift = shift + (old.duration - clip.duration);
            }
        }
        let music: Vec<ClipId> = project
            .track(self.music)
            .map(|track| track.clips.iter().map(|c| c.id).collect())
            .unwrap_or_default();
        follow_main(
            project,
            &mut next,
            Follow {
                moved: &music,
                delete_inside: false,
                track_ids: &mut self.track_ids,
            },
        )?;
        finish_tracks(&mut next)?;
        Ok(next)
    }
}

/// Cuts the end of `clip` off, leaving `duration`.
fn shorten(project: &Project, clip: &mut Clip, duration: Time) {
    if project.has_timed_source(clip) {
        clip.source = clip.sub_source(Time::ZERO, duration);
    }
    clip.duration = duration;
    retime_keyframes(clip, Time::ZERO);
}

impl Command for ShortenToBeats {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::CutToBeat
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        self.track_ids.rewind();
        let next = self.shortened(project)?;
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
