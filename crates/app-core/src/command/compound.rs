//! Compound clips (design `compound-group-speed-curves.md` §4): running a command inside an open
//! compound, keeping a compound as long as its content, combining and uncombining.

use super::cut::ensure_unlocked;
use super::{Command, CommandError, CommandScope, HistoryLabel};
use crate::model::{Clip, ClipId, Project, Timeline, Track, TrackId, TrackKind};
use crate::time::{Speed, Time};
use crate::timeline::{
    Follow, IdPool, expand_selection, finish_tracks, follow_main, is_free, normalize_links,
    place_clip, remove_emptied_tracks, repack_main, retime_keyframes,
};
use crate::transition::{normalize_tracks, normalize_transitions};

fn clip_mut(project: &mut Project, id: ClipId) -> Option<&mut Clip> {
    let mut clips = project.tracks.iter_mut().flat_map(|t| t.clips.iter_mut());
    clips.find(|c| c.id == id)
}

/// Makes `timeline` the timeline of `project` and returns the one it had.
fn exchange(project: &mut Project, timeline: Timeline) -> Timeline {
    Timeline {
        tracks: std::mem::replace(&mut project.tracks, timeline.tracks),
        main_track: std::mem::replace(&mut project.main_track, timeline.main_track),
        magnetic: std::mem::replace(&mut project.magnetic, timeline.magnetic),
        markers: std::mem::replace(&mut project.markers, timeline.markers),
    }
}

/// Runs `edit` on `project` with the timeline of the compound at `path` (clip ids from the current
/// timeline inwards) in place of its own, and puts both back, on an error too. Returns the result
/// and how long the content was before. Fails with [`CommandError::ClipNotFound`] when `path` does
/// not lead to a compound.
pub(super) fn inside<T>(
    project: &mut Project,
    path: &[ClipId],
    edit: impl FnOnce(&mut Project) -> Result<T, CommandError>,
) -> Result<(T, Time), CommandError> {
    let Some((&id, rest)) = path.split_first() else {
        let length = project.duration();
        return edit(project).map(|value| (value, length));
    };
    let slot = clip_mut(project, id).and_then(|c| c.source.timeline_mut());
    // The clip holds an empty timeline while its own is the project's.
    let empty = Timeline {
        tracks: Vec::new(),
        main_track: TrackId::NIL,
        magnetic: false,
        markers: Vec::new(),
    };
    let nested = std::mem::replace(slot.ok_or(CommandError::ClipNotFound(id))?, empty);
    let outer = exchange(project, nested);
    let result = inside(project, rest, edit);
    let nested = exchange(project, outer);
    *clip_mut(project, id)
        .and_then(|c| c.source.timeline_mut())
        .expect("the parent timeline was out of reach") = nested;
    result
}

/// Keeps the compound `id` of the current timeline as long as its content, which was `old_length`
/// long before an edit inside (design §4.3). Returns whether the clip's length changed.
///
/// Only a clip that showed the end of its content (to within a frame: speeds round) changes: its
/// range then ends at the new end. Its start stays. On the magnetic main track the later clips
/// ripple and the other tracks follow; elsewhere the clip grows up to the next clip. It stays as
/// it is when less than one frame would be left, and on a locked track.
pub(super) fn fit_clip(
    project: &mut Project,
    id: ClipId,
    old_length: Time,
    track_ids: &mut IdPool<TrackId>,
) -> Result<bool, CommandError> {
    let (index, clip) = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
    let track = &project.tracks[index];
    let length = project.source_length(clip).unwrap_or(old_length);
    let frame = project.settings.frame_rate.frame_duration();
    let (at_start, at_end) = clip.extend_room(old_length);
    let hidden = if clip.reversed() { at_start } else { at_end };
    let showed_end = hidden < frame && clip.source_end().is_some_and(|end| end <= old_length);
    if length == old_length || !showed_end || track.locked {
        return Ok(false);
    }
    let ripples = project.magnetic && track.id == project.main_track;
    let mut duration = clip.longest_until(length);
    if !ripples && let Some(next) = track.clips.iter().find(|c| c.start >= clip.end()) {
        duration = duration.min(next.start - clip.start);
    }
    if duration == clip.duration || duration < frame {
        return Ok(false);
    }
    let before = ripples.then(|| project.clone());
    let clip = clip_mut(project, id).expect("found above");
    // Reversed, the new end of the content plays first and moves the rest.
    let shift = if clip.reversed() {
        clip.duration - duration
    } else {
        Time::ZERO
    };
    clip.duration = duration;
    retime_keyframes(clip, shift);
    if let Some(before) = before {
        repack_main(project);
        follow_main(
            &before,
            project,
            Follow {
                moved: &[],
                delete_inside: false,
                track_ids,
            },
        )?;
    }
    normalize_transitions(project);
    Ok(true)
}

/// A [`CommandScope::Timeline`] command run on the timeline of an open compound (design §4.2),
/// after which the compounds around it follow the length of their content ([`fit_clip`]).
#[derive(Debug)]
pub(crate) struct InTimeline {
    /// Clip ids from the main timeline to the compound; not empty.
    path: Vec<ClipId>,
    inner: Box<dyn Command>,
    track_ids: IdPool<TrackId>,
    /// The project's tracks after `inner`, before the compounds followed; `None` when the content
    /// kept its length.
    before_fit: Option<Vec<Track>>,
}

impl InTimeline {
    pub(crate) fn new(path: Vec<ClipId>, inner: Box<dyn Command>) -> Self {
        Self {
            path,
            inner,
            track_ids: IdPool::default(),
            before_fit: None,
        }
    }

    fn fit(&mut self, project: &mut Project, mut old_length: Time) -> Result<(), CommandError> {
        for depth in (0..self.path.len()).rev() {
            let id = self.path[depth];
            let track_ids = &mut self.track_ids;
            let (changed, length) = inside(project, &self.path[..depth], |parent| {
                fit_clip(parent, id, old_length, track_ids)
            })?;
            if !changed {
                break;
            }
            old_length = length;
        }
        Ok(())
    }
}

impl Command for InTimeline {
    fn label(&self) -> HistoryLabel {
        self.inner.label()
    }

    fn scope(&self) -> CommandScope {
        CommandScope::Project
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        self.track_ids.rewind();
        self.before_fit = None;
        let inner = &mut self.inner;
        let (length, old_length) = inside(project, &self.path, |timeline| {
            inner.apply(timeline)?;
            Ok(timeline.duration())
        })?;
        let mut result = Ok(());
        if length != old_length {
            self.before_fit = Some(project.tracks.clone());
            result = self.fit(project, old_length);
        }
        let result = result.and_then(|()| project.validate().map_err(CommandError::InvalidResult));
        if result.is_err() {
            self.revert(project);
        }
        result
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(tracks) = self.before_fit.take() {
            project.tracks = tracks;
        }
        let inner = &mut self.inner;
        inside(project, &self.path, |timeline| {
            inner.revert(timeline);
            Ok(())
        })
        .expect("the command ran inside this compound");
    }
}

/// Combines clips into one compound clip (`combineClips`, F2.90, design §4.4).
///
/// The clips are expanded with [`expand_selection`] and move, with their ids, onto copies of their
/// tracks inside the compound, which covers the time from the earliest start to the latest end. The
/// nested main track is the copy of the main track, else of the lowest selected video track when
/// nothing selected lies below it, else a new empty one.
///
/// - **With main-track clips**, which must be neighbours, the compound takes their place on the main
///   track. Where other clips stick out it is longer than they were: on the magnetic main track
///   the later clips ripple and the other tracks follow, else the range must be free
///   ([`CommandError::Overlap`]).
/// - **Otherwise** it goes on the lowest selected video track if the range is free there, else on a
///   new track above it. A new track is also used when that track is muted, hidden or not at
///   volume 1 and other tracks take part, which it would change too.
///
/// The transition out of the last selected clip of that track moves to the compound; tracks left
/// empty are removed. Fails with [`CommandError::NothingToEdit`] for no clips,
/// [`CommandError::EmptyName`], [`CommandError::TrackLocked`] and [`CommandError::NotCombinable`]
/// when no clip draws (sounds alone: use a group) or the main clips are not neighbours.
#[derive(Debug)]
pub struct CombineClips {
    clips: Vec<ClipId>,
    name: String,
    id: ClipId,
    track_ids: IdPool<TrackId>,
    previous: Option<Vec<Track>>,
}

impl CombineClips {
    pub fn new(clips: Vec<ClipId>, name: impl Into<String>) -> Self {
        Self {
            clips,
            name: name.into(),
            id: ClipId::new(),
            track_ids: IdPool::default(),
            previous: None,
        }
    }

    /// The id of the compound clip, fixed here so redo recreates it.
    pub fn clip_id(&self) -> ClipId {
        self.id
    }

    fn combined(&mut self, project: &Project) -> Result<Project, CommandError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(CommandError::EmptyName);
        }
        if self.clips.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        let members = expand_selection(project, &self.clips)?;
        ensure_unlocked(project, &members)?;
        let main = project.main_index().ok_or(CommandError::MainTrack)?;
        let selected = |c: &Clip| members.contains(&c.id);
        let clips = || project.clips().filter(|c| selected(c));
        let from = clips().map(|c| c.start).min().unwrap_or(Time::ZERO);
        let to = clips().map(Clip::end).max().unwrap_or(Time::ZERO);

        // The tracks that take part, top to bottom.
        let parts: Vec<usize> = (0..project.tracks.len())
            .filter(|&i| project.tracks[i].clips.iter().any(selected))
            .collect();
        let draws = |i: &usize| {
            project.tracks[*i]
                .clips
                .iter()
                .any(|c| selected(c) && c.visual.is_some())
        };
        let lowest = *parts
            .iter()
            .rfind(|i| draws(i))
            .ok_or(CommandError::NotCombinable)?;
        let lowest_video = parts
            .iter()
            .copied()
            .rfind(|&i| project.tracks[i].kind == TrackKind::Video);
        let on_main = lowest_video == Some(main);
        // Where the compound goes: an existing track, or a new one at this index.
        let place = lowest_video.unwrap_or(lowest);
        let track = &project.tracks[place];
        let neutral = track.volume == 1.0 && !track.muted && !track.hidden;
        let existing = on_main
            || (lowest_video.is_some()
                && is_free(track, from, to, &members)
                && (neutral || parts.len() == 1));

        let mut tracks: Vec<Track> = Vec::with_capacity(parts.len() + 1);
        for &i in &parts {
            let track = &project.tracks[i];
            let mut copy = Track {
                id: self.track_ids.take(),
                clips: track
                    .clips
                    .iter()
                    .filter(|c| selected(c))
                    .cloned()
                    .collect(),
                ..track.clone()
            };
            for clip in &mut copy.clips {
                clip.start = clip.start - from;
            }
            if existing && i == place {
                // The track the compound is on still applies its own.
                (copy.volume, copy.muted, copy.hidden) = (1.0, false, false);
            }
            tracks.push(copy);
        }
        let overlays = parts.iter().take_while(|&&i| i <= main).count();
        let main_at = match overlays.checked_sub(1).map(|i| (i, tracks[i].kind)) {
            Some((i, TrackKind::Video)) => i,
            _ => {
                let mut track =
                    Track::new(TrackKind::Video, project.next_track_name(TrackKind::Video));
                track.id = self.track_ids.take();
                tracks.insert(overlays, track);
                overlays
            }
        };
        let mut end = Time::ZERO;
        let contiguous = tracks[main_at].clips.iter().all(|c| {
            let fits = c.start == end;
            end = c.end();
            fits
        });
        // The cuts at the edges of the selection are not inside.
        normalize_tracks(&mut tracks, project.settings.frame_rate);
        let timeline = Timeline {
            main_track: tracks[main_at].id,
            magnetic: project.magnetic && contiguous,
            tracks,
            markers: Vec::new(),
        };
        let mut compound = Clip::compound(name, from, timeline);
        compound.id = self.id;
        if existing {
            let last = track.clips.iter().rfind(|c| selected(c));
            compound.transition = last.and_then(|c| c.transition.clone());
        }

        let mut next = project.clone();
        for track in &mut next.tracks {
            track.clips.retain(|c| !selected(c));
        }
        if on_main {
            let clips = &project.tracks[main].clips;
            let (Some(first), Some(last)) = (
                clips.iter().position(selected),
                clips.iter().rposition(selected),
            ) else {
                return Err(CommandError::NotCombinable);
            };
            if !clips[first..=last].iter().all(selected) {
                return Err(CommandError::NotCombinable);
            }
            if project.magnetic {
                // First exactly in the place of the main clips, so nothing moves; then as long as
                // everything, and the rest follows that.
                let whole = compound.duration;
                let head = clips[first].start - from;
                compound.start = clips[first].start;
                compound.duration = clips[last].end() - clips[first].start;
                compound.source = compound.sub_source(head, compound.duration);
                next.tracks[main].clips.insert(first, compound);
                let before = next.clone();
                let compound = &mut next.tracks[main].clips[first];
                compound.source = compound.sub_source(Time::ZERO - head, whole);
                compound.duration = whole;
                close_main(&before, &mut next, &mut self.track_ids)?;
            } else {
                place_clip(&mut next.tracks[main], compound)?;
            }
        } else if existing {
            place_clip(&mut next.tracks[place], compound)?;
        } else {
            let mut track = Track::new(TrackKind::Video, project.next_track_name(TrackKind::Video));
            track.id = self.track_ids.take();
            track.clips.push(compound);
            next.tracks.insert(place, track);
        }
        normalize_links(&mut next);
        remove_emptied_tracks(project, &mut next);
        finish_tracks(&mut next)?;
        Ok(next)
    }
}

/// Repacks the magnetic main track of `after`; the other tracks follow the change from `before`.
fn close_main(
    before: &Project,
    after: &mut Project,
    track_ids: &mut IdPool<TrackId>,
) -> Result<(), CommandError> {
    repack_main(after);
    follow_main(
        before,
        after,
        Follow {
            moved: &[],
            delete_inside: false,
            track_ids,
        },
    )
}

impl Command for CombineClips {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::CombineClips
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        self.track_ids.rewind();
        let next = self.combined(project)?;
        self.previous = Some(std::mem::replace(&mut project.tracks, next.tracks));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(tracks) = self.previous.take() {
            project.tracks = tracks;
        }
    }
}

/// Puts the clips of a compound back on the timeline (`uncombineClip`, design §4.4), trimmed to
/// what the compound shows of them, with their ids and at the times they play.
///
/// On the main track the nested main clips (or, when there are none, those of the lowest nested
/// video track that has some) take the place of the compound; when it is magnetic it closes up
/// and the other tracks follow. Every other clip goes to a free unlocked track with the kind and
/// the name of its nested track, else to a new track, the order of the tracks kept.
///
/// The compound's own transform, effects, volume, fades, animations and markers are dropped, and so
/// are the markers of its timeline; its transition goes to the last clip in its place. Fails with
/// [`CommandError::ClipNotFound`], [`CommandError::TrackLocked`],
/// [`CommandError::PropertyNotApplicable`] (no compound), [`CommandError::CompoundRetimed`] unless it
/// plays forward at 1x without a curve, and [`CommandError::NotCombinable`] when nothing can take its
/// place on the main track.
#[derive(Debug)]
pub struct UncombineClip {
    clip: ClipId,
    track_ids: IdPool<TrackId>,
    previous: Option<Vec<Track>>,
}

impl UncombineClip {
    pub fn new(clip: ClipId) -> Self {
        Self {
            clip,
            track_ids: IdPool::default(),
            previous: None,
        }
    }

    fn uncombined(&mut self, project: &Project) -> Result<Project, CommandError> {
        let (index, compound) = project
            .clip(self.clip)
            .ok_or(CommandError::ClipNotFound(self.clip))?;
        let timeline = compound
            .source
            .timeline()
            .ok_or(CommandError::PropertyNotApplicable)?;
        ensure_unlocked(project, [&self.clip])?;
        let retimed =
            compound.speed() != Speed::NORMAL || compound.reversed() || compound.curve().is_some();
        if retimed {
            return Err(CommandError::CompoundRetimed);
        }
        let main = project.main_index().ok_or(CommandError::MainTrack)?;
        let main_nested = timeline.view().main_index();

        // The nested tracks with what the compound shows, still in nested time.
        let (from, to) = (
            compound.source_in(),
            compound.source_in() + compound.duration,
        );
        let mut tracks: Vec<Track> = timeline.tracks.clone();
        for track in &mut tracks {
            track.clips.retain(|c| c.start < to && c.end() > from);
            for clip in &mut track.clips {
                trim_to(project, clip, from, to);
            }
        }

        let mut next = project.clone();
        let mut last_main = None;
        let mut start = compound.start;
        let mut origin = from;
        if index == main {
            let in_place = main_nested
                .filter(|&i| !tracks[i].clips.is_empty())
                .or_else(|| {
                    let with_video = |t: &Track| t.kind == TrackKind::Video && !t.clips.is_empty();
                    tracks.iter().rposition(with_video)
                })
                .ok_or(CommandError::NotCombinable)?;
            let mut clips = std::mem::take(&mut tracks[in_place].clips);
            let at = project.tracks[main]
                .clips
                .iter()
                .position(|c| c.id == self.clip)
                .expect("found above");
            let mut main = main;
            if project.magnetic {
                // The reverse of combining: first only as long as the clips that take its place, so
                // the rest moves back, then those clips instead of it.
                origin = clips[0].start;
                let until = clips[clips.len() - 1].end();
                trim_to(
                    project,
                    &mut next.tracks[main].clips[at],
                    start + (origin - from),
                    start + (until - from),
                );
                close_main(project, &mut next, &mut self.track_ids)?;
                // Following may have added tracks above it.
                main = next.main_index().ok_or(CommandError::MainTrack)?;
                start = next.tracks[main].clips[at].start;
            }
            for clip in &mut clips {
                clip.start = start + (clip.start - origin);
            }
            if let Some(last) = clips.last_mut() {
                last.transition = compound.transition.clone();
                last_main = Some(last.id);
            }
            next.tracks[main].clips.splice(at..=at, clips);
        } else {
            next.tracks[index].clips.retain(|c| c.id != self.clip);
        }
        let others = || tracks.iter().flat_map(|t| &t.clips);
        let first = others().map(|c| start + (c.start - origin)).min();
        // Clips that started before the ones on the main track may start before 0 now: all of them
        // move on together then.
        let lift = Time::ZERO - first.unwrap_or(Time::ZERO).min(Time::ZERO);
        for clip in tracks.iter_mut().flat_map(|t| t.clips.iter_mut()) {
            clip.start = start + (clip.start - origin) + lift;
        }

        // Overlays from the bottom up, each above the one before; sounds from the top down.
        let overlays = main_nested.map_or(0, |i| i + 1);
        let sounds = tracks.split_off(overlays);
        let mut below: Option<usize> = None;
        for track in tracks.into_iter().rev().filter(|t| !t.clips.is_empty()) {
            let main = next.main_index().ok_or(CommandError::MainTrack)?;
            let limit = below.unwrap_or(main);
            let found = (0..limit).rfind(|&i| takes(&next.tracks[i], &track));
            let at = found.unwrap_or_else(|| {
                let at = below.unwrap_or(if last_main.is_some() { main } else { index });
                self.insert_track(&mut next, at, &track);
                at
            });
            fill(&mut next.tracks[at], track.clips)?;
            below = Some(at);
        }
        let mut above = next.main_index().ok_or(CommandError::MainTrack)?;
        let mut placed = false;
        for track in sounds.into_iter().filter(|t| !t.clips.is_empty()) {
            let len = next.tracks.len();
            let found = (above + 1..len).find(|&i| takes(&next.tracks[i], &track));
            let at = found.unwrap_or_else(|| {
                let at = if placed { above + 1 } else { len };
                self.insert_track(&mut next, at, &track);
                at
            });
            fill(&mut next.tracks[at], track.clips)?;
            (above, placed) = (at, true);
        }

        normalize_links(&mut next);
        if last_main.is_some() && next.magnetic {
            // Gaps between the clips on the nested main track close.
            let gapped = next.clone();
            close_main(&gapped, &mut next, &mut self.track_ids)?;
        }
        remove_emptied_tracks(project, &mut next);
        finish_tracks(&mut next)?;
        Ok(next)
    }

    /// Inserts an empty track like `nested` at `at`, under its name if that is free.
    fn insert_track(&mut self, project: &mut Project, at: usize, nested: &Track) {
        let taken = project.tracks.iter().any(|t| t.name == nested.name);
        let name = if taken {
            project.next_track_name(nested.kind)
        } else {
            nested.name.clone()
        };
        let track = Track {
            id: self.track_ids.take(),
            name,
            locked: false,
            clips: Vec::new(),
            ..nested.clone()
        };
        project.tracks.insert(at, track);
    }
}

/// Trims `clip` to `from..to` on its timeline, its content staying in place.
fn trim_to(project: &Project, clip: &mut Clip, from: Time, to: Time) {
    let (start, end) = (clip.start.max(from), clip.end().min(to));
    let offset = start - clip.start;
    if offset == Time::ZERO && end == clip.end() {
        return;
    }
    if project.has_timed_source(clip) {
        clip.source = clip.sub_source(offset, end - start);
    }
    clip.start = start;
    clip.duration = end - start;
    retime_keyframes(clip, offset);
}

/// Whether the clips of the nested track `from` can go back onto `track`.
fn takes(track: &Track, from: &Track) -> bool {
    track.kind == from.kind
        && track.name == from.name
        && !track.locked
        && from.clips.iter().all(|clip| {
            is_free(track, clip.start, clip.end(), &[])
                && (clip.link.is_none() || track.clips.iter().all(|c| c.link != clip.link))
        })
}

fn fill(track: &mut Track, clips: Vec<Clip>) -> Result<(), CommandError> {
    for clip in clips {
        place_clip(track, clip)?;
    }
    Ok(())
}

impl Command for UncombineClip {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::UncombineClip
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        self.track_ids.rewind();
        let next = self.uncombined(project)?;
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
