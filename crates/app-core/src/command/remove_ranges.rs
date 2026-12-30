//! Cutting spans of time out of tracks in one edit: silences, words and filler words (design
//! `speech-tools.md` §3).

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use super::captions::round_to_frame;
use super::cut::split_clip;
use super::{Command, CommandError, HistoryLabel};
use crate::animation::{AnimatedVisitor, Interpolate};
use crate::model::{Clip, ClipId, ClipSource, LinkId, Project, Track, TrackId, TrackKind};
use crate::props::Animated;
use crate::time::{FLICKS_PER_SECOND, Time, TimeRange, merge_ranges};
use crate::timeline::{
    IdPool, finish_tracks, normalize_links, remove_emptied_tracks, retime_keyframes,
};
use crate::transcript::WordRef;

/// Fade at every new cut of a clip that sounds, against clicks: 5 ms.
const CUT_FADE: Time = Time(FLICKS_PER_SECOND / 200);

/// What a [`RemoveTimeRanges`] cuts; picks the history label only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutKind {
    Silences,
    Words,
    Fillers,
}

/// `tracks` and, to a fixed point, every track that holds a clip linked to a clip on one of them,
/// in track order (design §3.2). Caption tracks are never part of it, and links to captions do not
/// count. Fails with [`CommandError::TrackNotFound`] for an unknown id.
pub fn cut_scope(project: &Project, tracks: &[TrackId]) -> Result<Vec<TrackId>, CommandError> {
    if let Some(&missing) = tracks.iter().find(|id| project.track(**id).is_none()) {
        return Err(CommandError::TrackNotFound(missing));
    }
    let candidates: Vec<(TrackId, HashSet<LinkId>)> = project
        .tracks
        .iter()
        .filter(|t| t.kind != TrackKind::Caption)
        .map(|t| (t.id, t.clips.iter().filter_map(|c| c.link).collect()))
        .collect();
    let mut scoped: Vec<bool> = candidates
        .iter()
        .map(|(id, _)| tracks.contains(id))
        .collect();
    loop {
        let links: HashSet<LinkId> = candidates
            .iter()
            .zip(&scoped)
            .filter(|(_, scoped)| **scoped)
            .flat_map(|((_, links), _)| links.iter().copied())
            .collect();
        let mut grown = false;
        for ((_, own), scoped) in candidates.iter().zip(&mut scoped) {
            if !*scoped && !own.is_disjoint(&links) {
                *scoped = true;
                grown = true;
            }
        }
        if !grown {
            break;
        }
    }
    Ok(candidates
        .iter()
        .zip(scoped)
        .filter(|(_, scoped)| *scoped)
        .map(|((id, _), _)| *id)
        .collect())
}

/// Cuts `ranges` of time out of tracks and closes up what is left, as one edit
/// (`removeSilences`, `cutWords`, `removeFillerWords`; design §3).
///
/// - **Cut tracks:** `tracks` closed over links ([`cut_scope`]). Every range, rounded to the
///   nearest frame, is taken out of all of them and what is behind it moves up, so picture and
///   sound stay in sync whatever the shape of the clips. A rest shorter than a frame goes with the
///   range next to it. The parts of a clip are those of a split; the first one keeps the id, parts
///   between the same two ranges stay linked, and new cuts get a 5 ms audio fade.
/// - **Captions** on unlocked tracks move with the same map of time and are never split. `words`
///   and the words that lie wholly inside a range as it was asked for go from their text; a caption
///   left without text or shorter than a frame is removed.
/// - **Other clips** on unlocked tracks follow when the main track is cut (design §3.4): deleted
///   inside a range, else moved with their start and trimmed at the next clip and at the new end of
///   the cut tracks.
///
/// Timeline markers stay. Fails, changing nothing, with [`CommandError::TrackNotFound`],
/// [`CommandError::ClipNotFound`], [`CommandError::TrackLocked`] (a cut track, the track of a
/// listed word), [`CommandError::NothingToEdit`] (nothing on the timeline to cut and no words) and
/// [`CommandError::InvalidValue`] (an empty range, a word that is not there, or nothing left on the
/// cut tracks).
#[derive(Debug)]
pub struct RemoveTimeRanges {
    ranges: Vec<TimeRange>,
    tracks: Vec<TrackId>,
    words: Vec<WordRef>,
    kind: CutKind,
    ids: IdPool<ClipId>,
    links: IdPool<LinkId>,
    previous: Option<Vec<Track>>,
}

impl RemoveTimeRanges {
    pub fn new(
        ranges: Vec<TimeRange>,
        tracks: Vec<TrackId>,
        words: Vec<WordRef>,
        kind: CutKind,
    ) -> Self {
        Self {
            ranges,
            tracks,
            words,
            kind,
            ids: IdPool::default(),
            links: IdPool::default(),
            previous: None,
        }
    }

    /// The listed words as one flag per word of their caption.
    fn listed_words(&self, project: &Project) -> Result<HashMap<ClipId, Vec<bool>>, CommandError> {
        let mut listed: HashMap<ClipId, Vec<bool>> = HashMap::new();
        for word in &self.words {
            let flags = match listed.entry(word.clip) {
                Entry::Occupied(flags) => flags.into_mut(),
                Entry::Vacant(flags) => {
                    let (track, clip) = project
                        .clip(word.clip)
                        .ok_or(CommandError::ClipNotFound(word.clip))?;
                    let track = &project.tracks[track];
                    let words = match &clip.source {
                        ClipSource::Text { words, .. } if track.kind == TrackKind::Caption => words,
                        _ => return Err(CommandError::InvalidValue),
                    };
                    if track.locked {
                        return Err(CommandError::TrackLocked(track.id));
                    }
                    flags.insert(vec![false; words.len()])
                }
            };
            *flags
                .get_mut(word.index as usize)
                .ok_or(CommandError::InvalidValue)? = true;
        }
        Ok(listed)
    }

    /// The project after the edit.
    fn removed(&mut self, project: &Project) -> Result<Project, CommandError> {
        let scope = cut_scope(project, &self.tracks)?;
        let scoped = |t: &Track| scope.contains(&t.id);
        if let Some(track) = project.tracks.iter().find(|t| t.locked && scoped(t)) {
            return Err(CommandError::TrackLocked(track.id));
        }
        let listed = self.listed_words(project)?;
        if self.ranges.iter().any(|r| r.start >= r.end) {
            return Err(CommandError::InvalidValue);
        }
        let frame = project.settings.frame_rate.frame_duration();
        let scoped_clips = || {
            project
                .tracks
                .iter()
                .filter(|t| scoped(t))
                .map(|t| &t.clips)
        };
        let ranges = absorb_slivers(
            on_the_grid(&self.ranges, project.duration(), frame),
            scoped_clips,
            frame,
        );
        if ranges.is_empty() && listed.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        let cuts = Cuts::new(ranges);

        let mut next = project.clone();
        self.cut_scoped(project, &mut next, &scope, &cuts);
        if next.tracks.iter().all(|t| !scoped(t) || t.clips.is_empty()) {
            return Err(CommandError::InvalidValue);
        }
        let requested = Cuts::new(merge_ranges(self.ranges.clone()));
        for track in &mut next.tracks {
            if track.kind != TrackKind::Caption || track.locked {
                continue;
            }
            track.clips = std::mem::take(&mut track.clips)
                .into_iter()
                .filter_map(|clip| {
                    let listed = listed.get(&clip.id).map(Vec::as_slice);
                    cut_caption(clip, &cuts, &requested, listed, frame)
                })
                .collect();
        }
        if scope.contains(&project.main_track) {
            let old_end = scoped_clips().flatten().map(Clip::end).max();
            follow(&mut next, &scope, &cuts, old_end.unwrap_or_default(), frame);
        }
        normalize_links(&mut next);
        remove_emptied_tracks(project, &mut next);
        finish_tracks(&mut next)?;
        if next.tracks == project.tracks {
            return Err(CommandError::NothingToEdit);
        }
        Ok(next)
    }

    /// Cuts the clips of the tracks in `scope` and moves the parts up (design §3.3, step 5).
    fn cut_scoped(
        &mut self,
        project: &Project,
        next: &mut Project,
        scope: &[TrackId],
        cuts: &Cuts,
    ) {
        // The first kept span ("segment") that holds a part of each link: it keeps the link id.
        let mut first: HashMap<LinkId, usize> = HashMap::new();
        for track in next.tracks.iter_mut().filter(|t| scope.contains(&t.id)) {
            let mut parts = Vec::with_capacity(track.clips.len());
            for clip in std::mem::take(&mut track.clips) {
                let timed = project.has_timed_source(&clip);
                cut_clip(clip, cuts, timed, &mut self.ids, &mut parts);
            }
            for part in &parts {
                if let Some(link) = part.link {
                    let segment = cuts.before(part.start);
                    let first = first.entry(link).or_insert(segment);
                    *first = segment.min(*first);
                }
            }
            track.clips = parts;
        }
        let mut links: HashMap<(LinkId, usize), LinkId> = HashMap::new();
        for track in next.tracks.iter_mut().filter(|t| scope.contains(&t.id)) {
            for part in &mut track.clips {
                if let Some(link) = part.link {
                    let segment = cuts.before(part.start);
                    if segment != first[&link] {
                        let new = links
                            .entry((link, segment))
                            .or_insert_with(|| self.links.take());
                        part.link = Some(*new);
                    }
                }
                part.start = cuts.map(part.start);
            }
        }
    }
}

impl Command for RemoveTimeRanges {
    fn label(&self) -> HistoryLabel {
        match self.kind {
            CutKind::Silences => HistoryLabel::RemoveSilences,
            CutKind::Words => HistoryLabel::CutWords,
            CutKind::Fillers => HistoryLabel::RemoveFillerWords,
        }
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        self.ids.rewind();
        self.links.rewind();
        let next = self.removed(project)?;
        self.previous = Some(std::mem::replace(&mut project.tracks, next.tracks));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(tracks) = self.previous.take() {
            project.tracks = tracks;
        }
    }
}

/// `ranges` inside `0..=end`, each edge at the nearest frame, merged.
fn on_the_grid(ranges: &[TimeRange], end: Time, frame: Time) -> Vec<TimeRange> {
    let edge = |t: Time| round_to_frame(t.clamp(Time::ZERO, end), frame);
    merge_ranges(
        ranges
            .iter()
            .map(|r| TimeRange::new(edge(r.start), edge(r.end)))
            .collect(),
    )
}

/// Merged `ranges` grown until they leave no part of a cut clip shorter than `frame`. A clip no
/// range overlaps stays, however short it is.
fn absorb_slivers<'a, I: Iterator<Item = &'a Vec<Clip>>>(
    ranges: Vec<TimeRange>,
    tracks: impl Fn() -> I,
    frame: Time,
) -> Vec<TimeRange> {
    let mut cuts = Cuts::new(ranges);
    loop {
        let mut slivers = Vec::new();
        for clip in tracks().flatten() {
            let mut kept_from = clip.start;
            let mut add = |from: Time, to: Time| {
                if from < to && to - from < frame {
                    slivers.push(TimeRange::new(from, to));
                }
            };
            let inside = cuts.overlapping(clip.start, clip.end());
            for range in inside {
                add(kept_from, range.start);
                kept_from = range.end;
            }
            if !inside.is_empty() {
                add(kept_from, clip.end());
            }
        }
        if slivers.is_empty() {
            return cuts.ranges;
        }
        slivers.extend(cuts.ranges);
        cuts = Cuts::new(merge_ranges(slivers));
    }
}

/// Merged ranges and where they take every moment of the timeline.
struct Cuts {
    ranges: Vec<TimeRange>,
    /// The length of the ranges before each one.
    removed: Vec<Time>,
}

impl Cuts {
    fn new(ranges: Vec<TimeRange>) -> Self {
        let mut sum = Time::ZERO;
        let removed = ranges
            .iter()
            .map(|r| {
                let before = sum;
                sum = sum + (r.end - r.start);
                before
            })
            .collect();
        Self { ranges, removed }
    }

    /// `t` without the ranges before it; the start of the range for a `t` inside one. Monotone, and
    /// no two moments end up further apart.
    fn map(&self, t: Time) -> Time {
        match self.ranges.partition_point(|r| r.start < t) {
            0 => t,
            n => {
                let range = self.ranges[n - 1];
                t - self.removed[n - 1] - (t.min(range.end) - range.start)
            }
        }
    }

    /// How many ranges end at or before `t`.
    fn before(&self, t: Time) -> usize {
        self.ranges.partition_point(|r| r.end <= t)
    }

    /// The ranges that share time with `start..end`.
    fn overlapping(&self, start: Time, end: Time) -> &[TimeRange] {
        let from = self.before(start);
        let to = self.ranges.partition_point(|r| r.start < end);
        &self.ranges[from..to.max(from)]
    }

    /// Whether one range contains `start..end`.
    fn contain(&self, start: Time, end: Time) -> bool {
        matches!(self.overlapping(start, end), [r] if r.start <= start && end <= r.end)
    }
}

/// Adds what the ranges leave of `clip` to `parts`, still at its old place. Every split takes an
/// id, also for a part that is dropped.
fn cut_clip(clip: Clip, cuts: &Cuts, timed: bool, ids: &mut IdPool<ClipId>, parts: &mut Vec<Clip>) {
    let mut rest = clip;
    let mut after_cut = false;
    for range in cuts.overlapping(rest.start, rest.end()) {
        if rest.start < range.start {
            let right = split_clip(&mut rest, range.start, ids.take(), timed);
            fade_cuts(&mut rest, after_cut, true);
            parts.push(std::mem::replace(&mut rest, right));
        }
        if rest.end() <= range.end {
            return;
        }
        rest = split_clip(&mut rest, range.end, ids.take(), timed);
        after_cut = true;
    }
    if after_cut {
        fade_cuts(&mut rest, true, false);
    }
    parts.push(rest);
}

/// Gives the new cut edges of `part` a short fade. A fade of its own at the other edge gives way.
pub(super) fn fade_cuts(part: &mut Clip, at_start: bool, at_end: bool) {
    let duration = part.duration;
    let fade = CUT_FADE.min(Time(duration.flicks() / 2));
    if let Some(audio) = &mut part.audio {
        if at_start {
            audio.fade_in = fade;
            audio.fade_out = audio.fade_out.min(duration - fade);
        }
        if at_end {
            audio.fade_out = fade;
            audio.fade_in = audio.fade_in.min(duration - fade);
        }
    }
}

/// `clip`, a caption, after the cut (design §3.5); `None` when it goes. `requested` are the ranges
/// before rounding, `listed` flags the words to remove.
fn cut_caption(
    mut clip: Clip,
    cuts: &Cuts,
    requested: &Cuts,
    listed: Option<&[bool]>,
    frame: Time,
) -> Option<Clip> {
    let old_start = clip.start;
    let (start, end) = (cuts.map(old_start), cuts.map(clip.end()));
    let ClipSource::Text { words, .. } = &clip.source else {
        return Some(clip);
    };
    let remove: Vec<bool> = words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            listed.is_some_and(|listed| listed[i])
                || (w.start < w.end && requested.contain(old_start + w.start, old_start + w.end))
        })
        .collect();
    let removes = remove.contains(&true);
    clip.start = start;
    if end - start == clip.duration && !removes {
        // Nothing of it was cut.
        return Some(clip);
    }
    if end - start < frame {
        return None;
    }
    let map = |t: Time| cuts.map(old_start + t) - start;
    clip.duration = end - start;
    for marker in &mut clip.markers {
        marker.time = map(marker.time);
    }
    clip.visit_animated(&mut MapTimes(map));
    if let ClipSource::Text {
        content,
        words,
        spans,
        ..
    } = &mut clip.source
    {
        if removes {
            (*content, *words, *spans) =
                crate::captions::remove_words(content, words, spans, &remove);
            if content.trim().is_empty() {
                return None;
            }
        }
        for word in words {
            word.start = map(word.start);
            word.end = map(word.end);
        }
    }
    Some(clip)
}

/// Moves every keyframe with [`Animated::map_times`].
struct MapTimes<F>(F);

impl<F: Fn(Time) -> Time> AnimatedVisitor for MapTimes<F> {
    fn visit<T: Interpolate>(&mut self, animated: &mut Animated<T>) {
        animated.map_times(&self.0);
    }
}

/// What happens to the clips of a link group outside the cut tracks.
#[derive(Clone, Copy)]
enum Group {
    /// They move together.
    Shift(Time),
    /// All lie inside one range.
    Delete,
    /// One is on a locked track, so none moves.
    Stay,
}

/// Lets the clips on the unlocked tracks outside `scope`, captions aside, follow the cuts (design
/// §3.4). `old_end` is where the cut tracks ended.
fn follow(project: &mut Project, scope: &[TrackId], cuts: &Cuts, old_end: Time, frame: Time) {
    let follows = |t: &Track| !scope.contains(&t.id) && t.kind != TrackKind::Caption;
    let groups = link_groups(project, follows, cuts);
    let new_end = cuts.map(old_end);
    let timed: HashSet<ClipId> = project
        .clips()
        .filter(|c| project.has_timed_source(c))
        .map(|c| c.id)
        .collect();
    for track in project
        .tracks
        .iter_mut()
        .filter(|t| !t.locked && follows(t))
    {
        // (old start, clip at its new start, where it has to end)
        let mut moved: Vec<(Time, Clip, Time)> = Vec::with_capacity(track.clips.len());
        for mut clip in std::mem::take(&mut track.clips) {
            let (old_start, end) = (clip.start, clip.end());
            let group = match clip.link.and_then(|l| groups.get(&l)) {
                Some(group) => *group,
                None if cuts.contain(old_start, end) => Group::Delete,
                None => Group::Shift(cuts.map(old_start) - old_start),
            };
            let limit = match group {
                Group::Delete => continue,
                Group::Shift(delta) => {
                    clip.start = old_start + delta;
                    if end <= old_end { new_end } else { clip.end() }
                }
                Group::Stay => end,
            };
            moved.push((old_start, clip, limit));
        }
        moved.sort_by_key(|(old_start, clip, _)| (clip.start, *old_start, clip.id));
        let starts: Vec<Time> = moved.iter().map(|(_, clip, _)| clip.start).collect();
        for (i, (_, mut clip, limit)) in moved.into_iter().enumerate() {
            let end = starts.get(i + 1).map_or(limit, |next| limit.min(*next));
            if clip.end() > end {
                if end - clip.start < frame {
                    continue;
                }
                let duration = end - clip.start;
                if timed.contains(&clip.id) {
                    clip.source = clip.sub_source(Time::ZERO, duration);
                }
                clip.duration = duration;
                retime_keyframes(&mut clip, Time::ZERO);
            }
            track.clips.push(clip);
        }
    }
}

/// How each link group on the tracks that `follows` moves: with its earliest clip.
fn link_groups(
    project: &Project,
    follows: impl Fn(&Track) -> bool,
    cuts: &Cuts,
) -> HashMap<LinkId, Group> {
    let mut members: HashMap<LinkId, (Vec<&Clip>, bool)> = HashMap::new();
    for track in project.tracks.iter().filter(|t| follows(t)) {
        for clip in &track.clips {
            if let Some(link) = clip.link {
                let (clips, locked) = members.entry(link).or_default();
                clips.push(clip);
                *locked |= track.locked;
            }
        }
    }
    members
        .into_iter()
        .map(|(link, (clips, locked))| {
            let start = clips.iter().map(|c| c.start).min().unwrap_or_default();
            let end = clips.iter().map(|c| c.end()).max().unwrap_or_default();
            let group = if locked {
                Group::Stay
            } else if cuts.contain(start, end) {
                Group::Delete
            } else {
                Group::Shift(cuts.map(start) - start)
            };
            (link, group)
        })
        .collect()
}

#[cfg(test)]
mod tests;
