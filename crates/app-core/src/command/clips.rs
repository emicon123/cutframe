//! Commands that put clips on the timeline, or take them off with their media (design
//! `timeline-editing.md` §4.1, §4.9).

use serde::{Deserialize, Serialize};

use super::captions::round_to_frame;
use super::{Command, CommandError, CommandScope, HistoryLabel, compound};
use crate::media::{MediaId, MediaKind};
use crate::model::{
    CanvasBackground, Clip, ClipFields, ClipId, ClipSource, DEFAULT_COLOR_DURATION,
    DEFAULT_IMAGE_DURATION, DEFAULT_SHAPE_DURATION, DEFAULT_TEXT_DURATION, Project, Rgba8, Track,
    TrackId, TrackKind,
};
use crate::props::{AudioProps, VisualProps};
use crate::shape::ShapeStyle;
use crate::text::{MAX_TEXT_LEN, TextStyle};
use crate::time::{FrameRate, Time};
use crate::timeline::{
    Follow, IdPool, follow_main, is_free, nearest_boundary, normalize_groups, normalize_links,
    place_clip, remove_emptied_tracks, repack_main, section_index,
};

/// What a new clip shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NewClipSource {
    /// A media item: the whole source range of a video or audio file at 1x, or an image for
    /// the command's image duration ([`AddClips::with_image_duration`]).
    Media { media: MediaId },
    /// A colour card for [`DEFAULT_COLOR_DURATION`].
    Color { color: Rgba8 },
    /// A title for [`DEFAULT_TEXT_DURATION`] (rounded to whole project frames) on a text track,
    /// with `style` or the default style. `content` is at most [`MAX_TEXT_LEN`] bytes.
    Text {
        content: String,
        style: Option<TextStyle>,
    },
    /// A vector shape for [`DEFAULT_SHAPE_DURATION`] (rounded to whole project frames) on a
    /// video track.
    Shape { style: ShapeStyle },
}

/// The track a drop lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TrackTarget {
    Existing {
        track: TrackId,
    },
    /// A new track created at `index` (top = 0), clamped into the section that fits the first
    /// clip: video tracks above the main track, audio tracks below it.
    New {
        index: u32,
    },
}

/// Where [`AddClips`] puts its clips. Several clips go one after another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Placement {
    /// At the end of the main track; audio-only media at the end of the first unlocked audio
    /// track (a new one at the top of the audio section if there is none).
    Append,
    /// Into the main track at the clip boundary nearest `at`. Later main clips ripple and the
    /// clips on other tracks follow them.
    Insert { at: Time },
    /// On `track` from `start`. On the magnetic main track this is [`Placement::Insert`].
    /// Elsewhere a clip that would overlap fails with [`CommandError::Overlap`].
    Drop { track: TrackTarget, start: Time },
    /// From `at` on the topmost unlocked track of the clips' lane in the overlay section that is
    /// free over their whole range, or on a new track at the top of the overlay section (adding a
    /// title at the playhead, design `text.md` §3.1). Video and text clips only, all of one lane;
    /// audio fails with [`CommandError::InvalidValue`], mixed lanes with
    /// [`CommandError::TrackKindMismatch`].
    Overlay { at: Time },
}

impl Placement {
    /// The same placement with its time on the nearest frame of `rate`: for a time chosen on the grid
    /// of another rate.
    pub fn on_frames(self, rate: FrameRate) -> Self {
        let round = |time| round_to_frame(time, rate.frame_duration());
        match self {
            Self::Append => Self::Append,
            Self::Insert { at } => Self::Insert { at: round(at) },
            Self::Drop { track, start } => Self::Drop {
                track,
                start: round(start),
            },
            Self::Overlay { at } => Self::Overlay { at: round(at) },
        }
    }
}

/// Which tracks a new clip may go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lane {
    /// Video tracks (the main track or an overlay): video, image and colour clips.
    Video,
    /// Audio tracks: audio-only media.
    Audio,
    /// Text tracks: titles.
    Text,
}

impl Lane {
    fn fits(self, kind: TrackKind) -> bool {
        self.kind() == kind
    }

    /// The kind of track this lane's clips go on.
    fn kind(self) -> TrackKind {
        match self {
            Lane::Video => TrackKind::Video,
            Lane::Audio => TrackKind::Audio,
            Lane::Text => TrackKind::Text,
        }
    }
}

/// Adds media, colour and text clips in one history entry (`addClips`, design §4.1; `addText`
/// when every source is a title).
///
/// The clip ids are fixed in [`AddClips::new`], so the caller knows them before `apply` and redo
/// recreates the same ids, as it does for the tracks the command creates. Fails, changing
/// nothing, for unknown media ([`CommandError::MediaNotFound`]), a target track that is locked
/// ([`CommandError::TrackLocked`]) or of the wrong kind ([`CommandError::TrackKindMismatch`]),
/// an occupied range ([`CommandError::Overlap`]) and an empty source list.
#[derive(Debug)]
pub struct AddClips {
    sources: Vec<NewClipSource>,
    placement: Placement,
    ids: Vec<ClipId>,
    image_duration: Time,
    still_duration: Option<Time>,
    track_ids: IdPool<TrackId>,
    previous: Option<Vec<Track>>,
}

impl AddClips {
    /// Images get [`DEFAULT_IMAGE_DURATION`] unless [`AddClips::with_image_duration`] says
    /// otherwise.
    pub fn new(sources: Vec<NewClipSource>, placement: Placement) -> Self {
        Self {
            ids: sources.iter().map(|_| ClipId::new()).collect(),
            sources,
            placement,
            image_duration: DEFAULT_IMAGE_DURATION,
            still_duration: None,
            track_ids: IdPool::default(),
            previous: None,
        }
    }

    /// The length of new image clips (the user's preference, snapped to the frame grid by the
    /// caller). Fails the apply with [`CommandError::InvalidValue`] unless it is positive.
    pub fn with_image_duration(mut self, duration: Time) -> Self {
        self.image_duration = duration;
        self
    }

    /// The length of every new clip whose source has none of its own (images, colour cards, titles
    /// and shapes), rounded to whole project frames, instead of the defaults. The placement sees
    /// this length, so a clip never lands on a spot it does not fit. Fails the apply with
    /// [`CommandError::InvalidValue`] unless it is positive.
    pub fn with_still_duration(mut self, duration: Time) -> Self {
        self.still_duration = Some(duration);
        self
    }

    /// The ids of the new clips, one per source, in source order.
    pub fn clip_ids(&self) -> &[ClipId] {
        &self.ids
    }

    /// The new clips (at start 0) and the tracks they may go on.
    fn clips(&self, project: &Project) -> Result<Vec<(Clip, Lane)>, CommandError> {
        let rate = project.settings.frame_rate;
        let durations = match self.still_duration {
            Some(duration) => {
                let duration = whole_frames(duration, rate);
                Durations {
                    image: duration,
                    color: duration,
                    text: duration,
                    shape: duration,
                }
            }
            None => Durations {
                image: self.image_duration,
                color: DEFAULT_COLOR_DURATION,
                text: whole_frames(DEFAULT_TEXT_DURATION, rate),
                shape: whole_frames(DEFAULT_SHAPE_DURATION, rate),
            },
        };
        self.sources
            .iter()
            .zip(&self.ids)
            .map(|(source, &id)| {
                let (mut clip, lane) = new_clip(project, source, durations)?;
                clip.id = id;
                Ok((clip, lane))
            })
            .collect()
    }
}

/// Lengths of new still clips.
#[derive(Debug, Clone, Copy)]
struct Durations {
    image: Time,
    color: Time,
    text: Time,
    shape: Time,
}

/// `duration` rounded to the nearest whole frame of `rate`, at least one frame.
fn whole_frames(duration: Time, rate: FrameRate) -> Time {
    let frame = rate.frame_duration().flicks();
    let frames = (duration.flicks() + frame / 2).div_euclid(frame).max(1);
    Time::from_frames(frames, rate)
}

/// The name of a new title: its first non-empty line, at most 40 characters.
pub(crate) fn text_name(content: &str) -> String {
    let line = content.lines().map(str::trim).find(|l| !l.is_empty());
    line.unwrap_or("Text").chars().take(40).collect()
}

/// A clip for `source` at start 0, with the props its kind of track needs.
fn new_clip(
    project: &Project,
    source: &NewClipSource,
    durations: Durations,
) -> Result<(Clip, Lane), CommandError> {
    let id = match source {
        &NewClipSource::Color { color } => {
            let clip = Clip::color(color.to_string(), Time::ZERO, durations.color, color);
            return Ok((clip, Lane::Video));
        }
        NewClipSource::Text { content, style } => {
            let style = style.clone().unwrap_or_default();
            if content.len() > MAX_TEXT_LEN || style.check().is_err() {
                return Err(CommandError::InvalidValue);
            }
            let clip = Clip::from(ClipFields {
                source: ClipSource::Text {
                    content: content.clone(),
                    style,
                    words: Vec::new(),
                    spans: Vec::new(),
                },
                ..Clip::text(text_name(content), Time::ZERO, durations.text, "").into()
            });
            return Ok((clip, Lane::Text));
        }
        NewClipSource::Shape { style } => {
            if style.check().is_err() {
                return Err(CommandError::InvalidValue);
            }
            let style = *style;
            let clip = Clip::shape(style.kind.name(), Time::ZERO, durations.shape, style);
            return Ok((clip, Lane::Video));
        }
        &NewClipSource::Media { media } => media,
    };
    let clip = media_clip(project, id, durations.image)?;
    let lane = if clip.visual.is_some() {
        Lane::Video
    } else {
        Lane::Audio
    };
    Ok((clip, lane))
}

/// A clip of all of the media item `id` at start 0; an image lasts `image`.
pub fn media_clip(project: &Project, id: MediaId, image: Time) -> Result<Clip, CommandError> {
    let asset = project
        .media_asset(id)
        .ok_or(CommandError::MediaNotFound(id))?;
    let name = asset.file_name();
    let name = name
        .rsplit_once('.')
        .map_or(name, |(stem, _)| stem)
        .to_owned();
    let has_audio = has_sound(asset);
    let duration = match asset.kind {
        MediaKind::Image => image,
        MediaKind::Video | MediaKind::Audio => asset.info.duration.unwrap_or_default(),
    };
    let loop_len = if asset.info.animated {
        asset.info.duration
    } else {
        None
    };
    Ok(Clip::from(ClipFields {
        id: ClipId::new(),
        name,
        start: Time::ZERO,
        duration,
        source: ClipSource::Media {
            media: id,
            source_in: Time::ZERO,
            speed: crate::time::Speed::NORMAL,
            reverse: false,
            loop_len,
            curve: None,
        },
        link: None,
        group: None,
        visual: (asset.kind != MediaKind::Audio).then(VisualProps::default),
        audio: has_audio.then(AudioProps::default),
        color: None,
        markers: Vec::new(),
        animations: crate::effects::ClipAnimations::default(),
        effects: Vec::new(),
        transition: None,
    }))
}

impl Command for AddClips {
    fn label(&self) -> HistoryLabel {
        let text = |s: &NewClipSource| matches!(s, NewClipSource::Text { .. });
        let shape = |s: &NewClipSource| matches!(s, NewClipSource::Shape { .. });
        if !self.sources.is_empty() && self.sources.iter().all(text) {
            HistoryLabel::AddText
        } else if !self.sources.is_empty() && self.sources.iter().all(shape) {
            HistoryLabel::AddShape
        } else {
            HistoryLabel::AddClips
        }
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        if self.sources.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        if self.image_duration <= Time::ZERO || self.still_duration.is_some_and(|d| d <= Time::ZERO)
        {
            return Err(CommandError::InvalidValue);
        }
        self.track_ids.rewind();
        let clips = self.clips(project)?;
        let mut next = project.clone();
        let rippled = place(&mut next, clips, self.placement, &mut self.track_ids)?;
        if rippled {
            repack_main(&mut next);
            follow_main(
                project,
                &mut next,
                Follow {
                    moved: &[],
                    delete_inside: false,
                    track_ids: &mut self.track_ids,
                },
            )?;
        }
        remove_emptied_tracks(project, &mut next);
        crate::timeline::finish_tracks(&mut next)?;
        self.previous = Some(std::mem::replace(&mut project.tracks, next.tracks));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(tracks) = self.previous.take() {
            project.tracks = tracks;
        }
    }
}

/// Puts `clips` where `placement` says. Returns whether main-track clips may have shifted, so
/// the caller repacks and lets the other tracks follow.
fn place(
    project: &mut Project,
    clips: Vec<(Clip, Lane)>,
    placement: Placement,
    track_ids: &mut IdPool<TrackId>,
) -> Result<bool, CommandError> {
    let main = project.main_index().ok_or(CommandError::MainTrack)?;
    match placement {
        Placement::Append => {
            for (clip, lane) in clips {
                // A title may have added a track above the main track.
                let main = project.main_index().ok_or(CommandError::MainTrack)?;
                let index = match lane {
                    Lane::Video => unlocked(project, main)?,
                    // A title has no main track to append to: the top free text track at 0.
                    Lane::Text => {
                        let at = Placement::Overlay { at: Time::ZERO };
                        place(project, vec![(clip, lane)], at, track_ids)?;
                        continue;
                    }
                    Lane::Audio => match project
                        .tracks
                        .iter()
                        .position(|t| t.kind == TrackKind::Audio && !t.locked)
                    {
                        Some(index) => index,
                        None => new_track(project, TrackKind::Audio, Some(main + 1), track_ids),
                    },
                };
                append(&mut project.tracks[index], clip);
            }
            Ok(false)
        }
        Placement::Insert { at } => {
            insert_main(project, clips, at)?;
            Ok(true)
        }
        Placement::Overlay { at } => {
            let lane = match clips.first() {
                Some((_, Lane::Audio)) | None => return Err(CommandError::InvalidValue),
                Some(&(_, lane)) => lane,
            };
            if clips.iter().any(|(_, l)| *l != lane) {
                return Err(CommandError::TrackKindMismatch);
            }
            let total = clips
                .iter()
                .fold(Time::ZERO, |sum, (clip, _)| sum + clip.duration);
            let end = at + total;
            let free = (0..main).find(|&i| {
                let track = &project.tracks[i];
                track.kind == lane.kind() && !track.locked && is_free(track, at, end, &[])
            });
            let index = match free {
                Some(index) => index,
                None => new_track(project, lane.kind(), Some(0), track_ids),
            };
            let track = &mut project.tracks[index];
            let mut start = at;
            for (mut clip, _) in clips {
                clip.start = start;
                start = clip.end();
                place_clip(track, clip)?;
            }
            Ok(false)
        }
        Placement::Drop { track, start } => {
            let index = match track {
                TrackTarget::Existing { track } => project
                    .track_index(track)
                    .ok_or(CommandError::TrackNotFound(track))?,
                TrackTarget::New { index } => {
                    let kind = clips.first().map_or(TrackKind::Video, |(_, l)| l.kind());
                    new_track(project, kind, Some(index as usize), track_ids)
                }
            };
            if index == project.main_index().ok_or(CommandError::MainTrack)? && project.magnetic {
                insert_main(project, clips, start)?;
                return Ok(true);
            }
            let index = unlocked(project, index)?;
            let track = &mut project.tracks[index];
            let mut at = start;
            for (mut clip, lane) in clips {
                if !lane.fits(track.kind) {
                    return Err(CommandError::TrackKindMismatch);
                }
                clip.start = at;
                at = clip.end();
                place_clip(track, clip)?;
            }
            Ok(false)
        }
    }
}

/// `index` if that track is unlocked, else [`CommandError::TrackLocked`].
fn unlocked(project: &Project, index: usize) -> Result<usize, CommandError> {
    let track = &project.tracks[index];
    if track.locked {
        return Err(CommandError::TrackLocked(track.id));
    }
    Ok(index)
}

/// Creates an empty track of `kind` in its section and returns its index.
fn new_track(
    project: &mut Project,
    kind: TrackKind,
    index: Option<usize>,
    track_ids: &mut IdPool<TrackId>,
) -> usize {
    let mut track = Track::new(kind, project.next_track_name(kind));
    track.id = track_ids.take();
    let index = section_index(project, kind, index);
    project.tracks.insert(index, track);
    index
}

/// Puts `clip` after the last clip of `track`.
fn append(track: &mut Track, mut clip: Clip) {
    clip.start = track.clips.last().map_or(Time::ZERO, Clip::end);
    track.clips.push(clip);
}

/// Inserts `clips` into the main track at the clip boundary nearest `at` (ties: the earlier
/// one), shifting the later main clips by their total length.
fn insert_main(
    project: &mut Project,
    clips: Vec<(Clip, Lane)>,
    at: Time,
) -> Result<(), CommandError> {
    if clips.iter().any(|(_, lane)| *lane != Lane::Video) {
        return Err(CommandError::TrackKindMismatch);
    }
    let main = unlocked(
        project,
        project.main_index().ok_or(CommandError::MainTrack)?,
    )?;
    let track = &mut project.tracks[main];
    let boundary = nearest_boundary(&track.clips, at);
    let total = clips
        .iter()
        .fold(Time::ZERO, |sum, (clip, _)| sum + clip.duration);
    for clip in track.clips.iter_mut().filter(|c| c.start >= boundary) {
        clip.start = clip.start + total;
    }
    let index = track.clips.partition_point(|c| c.start < boundary);
    let mut start = boundary;
    let new = clips.into_iter().map(|(mut clip, _)| {
        clip.start = start;
        start = clip.end();
        clip
    });
    track.clips.splice(index..index, new);
    Ok(())
}

/// Removes every clip that uses `media`, inside compounds too, and clears a canvas background that shows it (back to
/// black), in the media design's remove-media `Batch` (design §4.9). The main track repacks, the
/// other tracks follow to the removal point (never deleted), links and groups are normalised and
/// emptied tracks removed; each compound that got shorter inside follows its content
/// (`fit_clip`). Fails with [`CommandError::TrackLocked`] when a clip of the media is on a locked
/// track. Succeeds without a change when nothing uses the media.
#[derive(Debug)]
pub struct RemoveClipsOfMedia {
    media: MediaId,
    track_ids: IdPool<TrackId>,
    previous: Option<(Vec<Track>, CanvasBackground)>,
}

impl RemoveClipsOfMedia {
    pub fn new(media: MediaId) -> Self {
        Self {
            media,
            track_ids: IdPool::default(),
            previous: None,
        }
    }
}

impl Command for RemoveClipsOfMedia {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RemoveMedia
    }

    fn scope(&self) -> CommandScope {
        CommandScope::Project
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        self.track_ids.rewind();
        let mut next = project.clone();
        remove_clips_of(&mut next, self.media, &mut self.track_ids)?;
        if next.background == (CanvasBackground::Image { media: self.media }) {
            next.background = CanvasBackground::default();
        }
        self.previous = Some((
            std::mem::replace(&mut project.tracks, next.tracks),
            std::mem::replace(&mut project.background, next.background),
        ));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some((tracks, background)) = self.previous.take() {
            project.tracks = tracks;
            project.background = background;
        }
    }
}

/// Takes the clips of `media` out of the timeline of `project`, the compounds in it first. On an
/// error `project` is partly changed.
fn remove_clips_of(
    project: &mut Project,
    media: MediaId,
    track_ids: &mut IdPool<TrackId>,
) -> Result<(), CommandError> {
    let uses = |c: &Clip| c.source.media() == Some(media);
    let compounds: Vec<ClipId> = project
        .clips()
        .filter(|c| c.source.timeline().is_some() && c.with_nested().any(uses))
        .map(|c| c.id)
        .collect();
    for id in compounds {
        let ((), old_length) = compound::inside(project, &[id], |nested| {
            remove_clips_of(nested, media, track_ids)
        })?;
        compound::fit_clip(project, id, old_length, track_ids)?;
    }
    if !project.clips().any(uses) {
        return Ok(());
    }
    if let Some(track) = project
        .tracks
        .iter()
        .find(|t| t.locked && t.clips.iter().any(uses))
    {
        return Err(CommandError::TrackLocked(track.id));
    }
    let before = project.clone();
    for track in &mut project.tracks {
        track.clips.retain(|c| !uses(c));
    }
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
    normalize_links(project);
    normalize_groups(project);
    remove_emptied_tracks(&before, project);
    crate::transition::normalize_transitions(project);
    Ok(())
}

/// Points a clip at other media (`replaceClipMedia`, design §4.14), keeping its start, duration,
/// link, group and props; its name becomes the new media's default clip name.
///
/// Speed and reverse stay. `source_in` stays when the new media is long enough for the used
/// source range from there, else it becomes 0; images always use 0 at 1x. A freeze frame keeps
/// its `source_time` when it lies inside the new video, else 0, and needs video media
/// ([`CommandError::MediaKindMismatch`]). The clip's `audio` becomes `None` when the new media has no sound, stays `None`
/// when the sound was detached (a video-track clip without `audio` whose old media had sound),
/// and otherwise keeps its props (or gets defaults). A colour clip on a video track becomes a
/// media clip. Nothing moves, so nothing follows, and linked members are not changed.
///
/// Fails, changing nothing, with [`CommandError::MediaNotFound`], [`CommandError::TrackLocked`],
/// [`CommandError::TrackKindMismatch`] (audio-only media on a video track, media without sound on
/// an audio track, any media on a text track), [`CommandError::PropertyNotApplicable`] (a
/// compound) and [`CommandError::MediaTooShort`] (the media is
/// shorter than the clip's used source range).
#[derive(Debug)]
pub struct ReplaceClipMedia {
    clip: ClipId,
    media: MediaId,
    previous: Option<Clip>,
}

impl ReplaceClipMedia {
    pub fn new(clip: ClipId, media: MediaId) -> Self {
        Self {
            clip,
            media,
            previous: None,
        }
    }
}

/// Whether clips of `asset` make sound: video and audio media with an audio stream.
fn has_sound(asset: &crate::media::MediaAsset) -> bool {
    asset.kind != MediaKind::Image && !asset.info.audio.is_empty()
}

impl Command for ReplaceClipMedia {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::ReplaceClipMedia
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let (track, old) = project
            .clip(self.clip)
            .ok_or(CommandError::ClipNotFound(self.clip))?;
        let track = &project.tracks[track];
        if track.locked {
            return Err(CommandError::TrackLocked(track.id));
        }
        if old.source.timeline().is_some() {
            return Err(CommandError::PropertyNotApplicable);
        }
        let asset = project
            .media_asset(self.media)
            .ok_or(CommandError::MediaNotFound(self.media))?;
        let sound = has_sound(asset);
        let fits = match track.kind {
            TrackKind::Video => asset.kind != MediaKind::Audio,
            TrackKind::Audio => sound,
            TrackKind::Text | TrackKind::Caption | TrackKind::Adjustment => false,
        };
        if !fits {
            return Err(CommandError::TrackKindMismatch);
        }
        let source = match (&old.source, asset.kind) {
            (&ClipSource::Freeze { source_time, .. }, kind) => {
                if kind != MediaKind::Video || asset.info.video.is_none() {
                    return Err(CommandError::MediaKindMismatch {
                        id: self.media,
                        expected: MediaKind::Video,
                        got: kind,
                    });
                }
                let inside = asset.info.duration.is_some_and(|len| source_time < len);
                ClipSource::Freeze {
                    media: self.media,
                    source_time: if inside { source_time } else { Time::ZERO },
                }
            }
            (_, MediaKind::Image) => ClipSource::media_at(self.media, Time::ZERO),
            _ => {
                // Speed, curve and reverse stay, so the clip keeps its length and direction; an animated
                // still loops instead, so it always plays at 1x forward.
                let mut speed = old.speed();
                let mut reverse = old.reversed();
                let mut curve = old.curve().cloned();
                let loop_len = if asset.info.animated {
                    speed = crate::time::Speed::NORMAL;
                    reverse = false;
                    curve = None;
                    asset.info.duration
                } else {
                    None
                };
                let source_in = match asset.info.duration {
                    _ if loop_len.is_some() => match loop_len {
                        Some(len) if len > Time::ZERO => {
                            Time(old.source_in().flicks().rem_euclid(len.flicks()))
                        }
                        _ => Time::ZERO,
                    },
                    None => Time::ZERO,
                    Some(length) => {
                        if old.source_span() > length {
                            return Err(CommandError::MediaTooShort);
                        }
                        if old.source_end().is_some_and(|end| end <= length) {
                            old.source_in()
                        } else {
                            Time::ZERO
                        }
                    }
                };
                ClipSource::Media {
                    media: self.media,
                    source_in,
                    speed,
                    reverse,
                    loop_len,
                    curve,
                }
            }
        };
        let freeze = matches!(source, ClipSource::Freeze { .. });
        let detached = track.kind == TrackKind::Video
            && old.audio.is_none()
            && old
                .source
                .media()
                .and_then(|m| project.media_asset(m))
                .is_some_and(has_sound);
        let audio = match (sound, detached || freeze) {
            (true, false) => Some(old.audio.clone().unwrap_or_default()),
            _ => None,
        };
        let name = asset.file_name();
        let name = name
            .rsplit_once('.')
            .map_or(name, |(stem, _)| stem)
            .to_owned();
        let mut clip = Clip::from(ClipFields {
            name,
            source,
            audio,
            ..old.clone().into()
        });
        // A tracked object belongs to the media it was tracked in.
        project.drop_unfit_cutouts(&mut clip);
        let mut next = project.clone();
        let (track, _) = next.clip(self.clip).expect("clip exists");
        let slot = next.tracks[track]
            .clips
            .iter_mut()
            .find(|c| c.id == self.clip)
            .expect("clip is on its track");
        let previous = std::mem::replace(slot, clip);
        crate::timeline::finish_tracks(&mut next)?;
        project.tracks = next.tracks;
        self.previous = Some(previous);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(previous) = self.previous.take()
            && let Some((track, _)) = project.clip(previous.id)
            && let Some(slot) = project.tracks[track]
                .clips
                .iter_mut()
                .find(|c| c.id == previous.id)
        {
            *slot = previous;
        }
    }
}

/// Lands a recorded voiceover take (`stopRecording`'s job, F2.78; design `audio-basics.md` §3.4)
/// as one history entry: adds `asset` (an audio item) to the media, inserts a new audio track
/// named `track_name` at the top of the audio section (just below the main track), and puts one
/// clip of the asset on it from `start` with default audio props, `source_in` as given and the
/// rest of the media as its length. The ids are fixed here, so redo restores the same media,
/// track and clip ids.
///
/// Fails, changing nothing, with [`CommandError::InvalidValue`] (not an audio asset, no duration,
/// `start < 0`, `source_in` outside `0..duration`, a blank track name, a clip past the largest
/// supported time), [`CommandError::DuplicateMedia`] (the id or the same content, by fingerprint
/// hash, is already in the project) and [`CommandError::InvalidMedia`].
#[derive(Debug)]
pub struct AddVoiceover {
    asset: crate::media::MediaAsset,
    start: Time,
    source_in: Time,
    track_name: String,
    track: TrackId,
    clip: ClipId,
}

impl AddVoiceover {
    pub fn new(
        asset: crate::media::MediaAsset,
        start: Time,
        source_in: Time,
        track_name: impl Into<String>,
    ) -> Self {
        Self {
            asset,
            start,
            source_in,
            track_name: track_name.into().trim().to_owned(),
            track: TrackId::new(),
            clip: ClipId::new(),
        }
    }

    /// The new track's id.
    pub fn track_id(&self) -> TrackId {
        self.track
    }

    /// The new clip's id.
    pub fn clip_id(&self) -> ClipId {
        self.clip
    }

    /// The new clip, after checking the asset and the times.
    fn new_clip(&self, project: &Project) -> Result<Clip, CommandError> {
        let asset = &self.asset;
        if project
            .media
            .iter()
            .any(|m| m.id == asset.id || m.fingerprint.hash == asset.fingerprint.hash)
        {
            return Err(CommandError::DuplicateMedia(asset.id));
        }
        crate::media::validate_asset(asset).map_err(|problem| CommandError::InvalidMedia {
            id: asset.id,
            problem,
        })?;
        let length = asset.info.duration.ok_or(CommandError::InvalidValue)?;
        let times_ok =
            self.start >= Time::ZERO && self.source_in >= Time::ZERO && self.source_in < length;
        if asset.kind != MediaKind::Audio || !times_ok || self.track_name.is_empty() {
            return Err(CommandError::InvalidValue);
        }
        let name = asset.file_name();
        let name = name
            .rsplit_once('.')
            .map_or(name, |(stem, _)| stem)
            .to_owned();
        Ok(Clip::from(ClipFields {
            id: self.clip,
            name,
            start: self.start,
            duration: length - self.source_in,
            source: ClipSource::media_at(asset.id, self.source_in),
            link: None,
            group: None,
            visual: None,
            audio: Some(AudioProps::default()),
            color: None,
            markers: Vec::new(),
            animations: crate::effects::ClipAnimations::default(),
            effects: Vec::new(),
            transition: None,
        }))
    }
}

impl Command for AddVoiceover {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RecordVoiceover
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let clip = self.new_clip(project)?;
        let mut next = project.clone();
        next.media.push(self.asset.clone());
        let mut track = Track::new(TrackKind::Audio, self.track_name.clone());
        track.id = self.track;
        track.clips.push(clip);
        let index = section_index(&next, TrackKind::Audio, Some(0));
        next.tracks.insert(index, track);
        next.validate().map_err(CommandError::InvalidResult)?;
        *project = next;
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        project.tracks.retain(|t| t.id != self.track);
        project.media.retain(|m| m.id != self.asset.id);
    }
}

#[cfg(test)]
mod replace_tests;
#[cfg(test)]
mod tests;
