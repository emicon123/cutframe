//! The project model. Plain data: mutation happens only through [`crate::command::Command`]s.

use serde::{Deserialize, Serialize};

use crate::effects::{ClipAnimations, EffectInstance};
use crate::media::{MediaAsset, MediaId, MediaPath};
use crate::props::{AudioProps, VisualProps};
use crate::shape::ShapeStyle;
use crate::time::{FrameRate, Speed, Time};

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, ::serde::Serialize, ::serde::Deserialize)]
        #[cfg_attr(feature = "specta", derive(specta::Type))]
        #[serde(transparent)]
        pub struct $name(pub ::uuid::Uuid);

        impl $name {
            /// The all-zero identifier: a placeholder in fixed-size buffers, never a real id.
            pub const NIL: Self = Self(::uuid::Uuid::nil());

            /// A new time-ordered (UUID v7) identifier.
            pub fn new() -> Self {
                Self(::uuid::Uuid::now_v7())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }
    };
}
pub(crate) use id_type;

id_type!(
    /// Identifies a project across saves.
    ProjectId
);
id_type!(
    /// Identifies a track within a project.
    TrackId
);
id_type!(
    /// Identifies a clip within a project.
    ClipId
);
id_type!(
    /// Shared by the clips of one link group: clips that move, trim, split and delete together
    /// (design `timeline-editing.md` §3.5). Not a unique id: every member carries the same value.
    LinkId
);
id_type!(
    /// Clips that are selected, moved, deleted and copied together (F2.91, design
    /// `compound-group-speed-curves.md` §2). Like [`LinkId`], every member carries the same value;
    /// unlike a link, members may share a track and still trim and split one by one.
    GroupId
);
id_type!(
    /// Identifies a timeline or clip marker (design `timeline-productivity.md` §3.1).
    MarkerId
);
id_type!(
    /// Identifies an imported `.cube` LUT in [`Project::luts`] (design `effects.md`, task 0540 §B).
    LutId
);

/// An imported 3D LUT (`.cube`, F2.36): a project-level table entry like a media item (ADR-0002
/// §7 applies: the file is referenced, never embedded or copied). Entries stay when no clip uses
/// them; they are the "LUTs in this project" list of the picker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LutItem {
    pub id: LutId,
    /// The file stem at import, shown in the picker.
    pub name: String,
    /// `relative` is written on save by the same helpers as media paths.
    pub path: MediaPath,
}

/// Default length of a new image clip and of a freeze frame; the shell passes the user's
/// preference instead (F1.83, [`crate::command::AddClips::with_image_duration`]).
pub const DEFAULT_IMAGE_DURATION: Time = Time::from_seconds(5);
/// Default length of a new colour clip.
pub const DEFAULT_COLOR_DURATION: Time = Time::from_seconds(5);
/// Default length of a new text clip.
pub const DEFAULT_TEXT_DURATION: Time = Time::from_seconds(3);
/// Default length of a new shape clip (design `stickers-shapes.md` §3.3).
pub const DEFAULT_SHAPE_DURATION: Time = DEFAULT_IMAGE_DURATION;
/// Commands that create or shorten clips keep at least this many project frames.
pub const MIN_CLIP_FRAMES: i64 = 1;

/// A timeline or clip marker (F2.88, F2.89; design `timeline-productivity.md` §3.1).
///
/// In [`Project::markers`] `time` is a timeline position; in [`Clip::markers`] it is an offset from
/// the clip's start, so the marker moves with the clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Marker {
    pub id: MarkerId,
    pub time: Time,
    /// May be empty; the UI then shows the time.
    pub label: String,
    /// Flag colour.
    pub color: Rgba8,
}

impl Marker {
    pub fn new(time: Time, label: impl Into<String>, color: Rgba8) -> Self {
        Self {
            id: MarkerId::new(),
            time,
            label: label.into(),
            color,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub schema_version: u32,
    pub id: ProjectId,
    pub name: String,
    pub settings: ProjectSettings,
    /// What fills the canvas behind the main track (F1.76).
    pub background: CanvasBackground,
    /// The magnetic main track: always an existing video track (§3.3).
    pub main_track: TrackId,
    /// While on, the main track has no gaps: its clips are contiguous from time 0.
    pub magnetic: bool,
    /// Top to bottom as shown in the timeline: overlay tracks (video, text), then the main track,
    /// then audio tracks. Higher tracks composite over lower ones.
    pub tracks: Vec<Track>,
    /// Imported media, in import order. The media panel sorts and filters its own view of it.
    pub media: Vec<MediaAsset>,
    /// Timeline markers (F2.88): sorted by `time`, unique ids. Omitted from JSON when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    /// Imported LUTs (F2.36, schema v10), in import order, unique ids. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub luts: Vec<LutItem>,
    /// Tracked regions (F3.38, schema v15, design `region-tracking.md` §3.1), in creation order,
    /// unique ids. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tracked_regions: Vec<crate::tracking::TrackedRegion>,
    /// Linear gain of the whole mix before the final clamp, `0..=`[`crate::props::MAX_TRACK_VOLUME`]; 1 =
    /// unchanged (F2.81, schema v16). Not animatable. Absent in older files (= 1).
    #[serde(default = "unity")]
    pub master_volume: f32,
    /// The master true-peak limiter (ceiling −1 dBTP) after the master volume (schema v17,
    /// design `audio-polish.md` §3). Absent in older files: the migration writes `true` and so
    /// does the serde default.
    #[serde(default = "yes")]
    pub master_limiter: bool,
}

/// The default of track and master volume (serde default for files before schema v16).
fn unity() -> f32 {
    1.0
}

/// The default of the master limiter (serde default for files before schema v17).
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProjectSettings {
    pub width: u32,
    pub height: u32,
    pub frame_rate: FrameRate,
    pub sample_rate: u32,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            frame_rate: FrameRate::FPS_30,
            sample_rate: 48_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum TrackKind {
    Video,
    Audio,
    Text,
    /// Captions: text clips with optional word timings, in the overlay section (design
    /// `captions.md` §3.1). Created by transcription and subtitle import only.
    Caption,
    /// Adjustment segments (design `effects.md` §4.2, task 0540): an overlay track of adjustment
    /// clips whose effects run over everything composited below them.
    Adjustment,
}

impl TrackKind {
    /// Text and caption tracks: both hold text clips.
    pub fn holds_text(self) -> bool {
        matches!(self, TrackKind::Text | TrackKind::Caption)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: TrackId,
    pub kind: TrackKind,
    pub name: String,
    pub muted: bool,
    pub hidden: bool,
    /// Edits never change this track's clips, and its clips never follow the main track.
    pub locked: bool,
    /// Linear gain applied to every voice of the track, `0..=`[`crate::props::MAX_TRACK_VOLUME`]; 1 =
    /// unchanged (F2.81, schema v16). Not animatable. Meaningful on tracks that can sound (audio
    /// tracks and video tracks with media clips); kept but ignored on the others. Absent in
    /// older files (= 1).
    #[serde(default = "unity")]
    pub volume: f32,
    /// Sorted by `start`, never overlapping.
    pub clips: Vec<Clip>,
}

impl Track {
    pub fn new(kind: TrackKind, name: impl Into<String>) -> Self {
        Self {
            id: TrackId::new(),
            kind,
            name: name.into(),
            muted: false,
            hidden: false,
            locked: false,
            volume: 1.0,
            clips: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub id: ClipId,
    pub name: String,
    /// Timeline position and length. `end() = start + duration`.
    pub start: Time,
    pub duration: Time,
    pub source: ClipSource,
    pub link: Option<LinkId>,
    /// The clip's group (F2.91, schema v18); at least two clips carry the same value. Omitted when
    /// `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<GroupId>,
    /// Present exactly on clips of video, text and caption tracks.
    pub visual: Option<VisualProps>,
    /// Present on clips that make sound: audio-track clips, and video-track media clips whose
    /// media has audio that was not detached.
    pub audio: Option<AudioProps>,
    /// UI label colour (F2.92); `None` draws the track's colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgba8>,
    /// Clip markers (F2.89): sorted by `time`, unique ids, offsets from the clip's start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    /// In, out and combo motion presets (design `effects.md` §4.6); clips with `visual` only.
    #[serde(default, skip_serializing_if = "ClipAnimations::is_empty")]
    pub animations: ClipAnimations,
    /// Filters, adjustments and effects, applied first to last (design `effects.md` §4.2, schema
    /// v10). Allowed on clips with `visual` and on adjustment clips. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<EffectInstance>,
    /// The transition from this clip into the next clip of its track (design `effects.md` §4.2,
    /// §4.5, schema v11): video-track clips whose next clip starts exactly at [`Clip::end`].
    /// Every command that changes track contents keeps it consistent
    /// ([`crate::transition::normalize_transitions`]). Omitted when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<crate::transition::Transition>,
}

/// What a clip shows or plays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ClipSource {
    /// A video, audio or image file. `source_in` is the lowest media time of the used source
    /// range, in flicks (seeked by timestamp, never a frame index); always 0 for images. The
    /// range is `source_in..`[`Clip::source_end`]; see [`Clip::source_time`] for the mapping.
    #[serde(rename_all = "camelCase")]
    Media {
        media: MediaId,
        source_in: Time,
        /// Playback speed; always [`Speed::NORMAL`] on image media and on looping stills.
        speed: Speed,
        /// Plays the used source range backwards. Always false on image media and on looping
        /// stills.
        reverse: bool,
        /// Animated stills only: one loop of the source, in media time. The clip repeats
        /// `0..loop_len` for its whole (freely trimmable) length; `source_in` is the phase
        /// (design `stickers-shapes.md` §3.2).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        loop_len: Option<Time>,
    },
    /// A still of video `media` at media time `source_time`: the frame a sample-and-hold lookup
    /// at that time returns (freeze frame, F1.82). Video tracks only; no audio.
    #[serde(rename_all = "camelCase")]
    Freeze { media: MediaId, source_time: Time },
    /// A solid colour card.
    Color { color: Rgba8 },
    /// A title or a caption (design `text.md` §3, `captions.md` §3). `content` is the text as
    /// typed; line breaks are `'\n'`.
    Text {
        content: String,
        style: crate::text::TextStyle,
        /// Word timings (captions, [`crate::captions::words_valid`]); empty for titles and for
        /// captions without timings.
        words: Vec<crate::captions::CaptionWord>,
        /// Rich-text overrides on byte ranges of `content` (F2.14,
        /// [`crate::text::spans_valid`]); empty for plain text. Absent in files written before
        /// schema 14.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spans: Vec<crate::text::TextSpan>,
    },
    /// An adjustment segment (design `effects.md` §4.2): draws nothing itself; its clip's
    /// `effects` run over the canvas composited below it. Adjustment tracks only.
    Adjustment {},
    /// A vector shape (design `stickers-shapes.md` §3.3). Video tracks only; no audio.
    #[serde(rename_all = "camelCase")]
    Shape { style: ShapeStyle },
}

impl ClipSource {
    /// The media of a media or freeze source.
    pub fn media(&self) -> Option<MediaId> {
        match self {
            ClipSource::Media { media, .. } | ClipSource::Freeze { media, .. } => Some(*media),
            _ => None,
        }
    }

    /// A media source at normal speed, forward, from `source_in`.
    pub fn media_at(media: MediaId, source_in: Time) -> Self {
        ClipSource::Media {
            media,
            source_in,
            speed: Speed::NORMAL,
            reverse: false,
            loop_len: None,
        }
    }

    /// The loop length of an animated still, in media time; `None` for every other source.
    pub fn loop_len(&self) -> Option<Time> {
        match self {
            ClipSource::Media { loop_len, .. } => *loop_len,
            _ => None,
        }
    }
}

impl Clip {
    /// A colour card for a video track, with default visual props.
    pub fn color(name: impl Into<String>, start: Time, duration: Time, color: Rgba8) -> Self {
        Self {
            id: ClipId::new(),
            name: name.into(),
            start,
            duration,
            source: ClipSource::Color { color },
            link: None,
            group: None,
            visual: Some(VisualProps::default()),
            audio: None,
            color: None,
            markers: Vec::new(),
            animations: ClipAnimations::default(),
            effects: Vec::new(),
            transition: None,
        }
    }

    /// An adjustment segment for an adjustment track: no `visual`, no `audio`, no effects yet.
    pub fn adjustment(name: impl Into<String>, start: Time, duration: Time) -> Self {
        Self {
            source: ClipSource::Adjustment {},
            visual: None,
            ..Self::color(name, start, duration, Rgba8::BLACK)
        }
    }

    /// A title for a text track, with the default style and default visual props.
    pub fn text(
        name: impl Into<String>,
        start: Time,
        duration: Time,
        content: impl Into<String>,
    ) -> Self {
        Self {
            source: ClipSource::Text {
                content: content.into(),
                style: crate::text::TextStyle::default(),
                words: Vec::new(),
                spans: Vec::new(),
            },
            ..Self::color(name, start, duration, Rgba8::BLACK)
        }
    }

    /// A vector shape for a video track, with the default visual props.
    pub fn shape(name: impl Into<String>, start: Time, duration: Time, style: ShapeStyle) -> Self {
        Self {
            source: ClipSource::Shape { style },
            ..Self::color(name, start, duration, Rgba8::BLACK)
        }
    }

    pub fn end(&self) -> Time {
        self.start + self.duration
    }

    /// `source_in` of a media clip; 0 for freeze, colour, text and shape clips.
    pub fn source_in(&self) -> Time {
        match self.source {
            ClipSource::Media { source_in, .. } => source_in,
            _ => Time::ZERO,
        }
    }

    /// Speed of a media clip; [`Speed::NORMAL`] for every other clip.
    pub fn speed(&self) -> Speed {
        match self.source {
            ClipSource::Media { speed, .. } => speed,
            _ => Speed::NORMAL,
        }
    }

    /// Whether a media clip plays backwards.
    pub fn reversed(&self) -> bool {
        matches!(self.source, ClipSource::Media { reverse: true, .. })
    }

    // ---- Source mapping (design `clip-speed-audio.md` §3.2) ----------------------------------
    //
    // The only place the timeline-to-source mapping lives. With p = speed percent, a = source_in,
    // d = duration and o = t - start:
    //   span = ceil(d p / 100), source_end = a + span, k(o) = floor(o p / 100)
    //   forward: source_time = a + k(o)      reverse: source_time = source_end - 1 - k(o)
    // Both stay inside a..source_end for every t in start..end(). At 1x forward this is the
    // plain `source_in + (t - start)`.

    /// End of the used source range (exclusive) of a media clip: `source_in + ceil(duration x
    /// speed)`; the loop's length for an animated still. `None` for freeze, colour, text and
    /// shape clips.
    pub fn source_end(&self) -> Option<Time> {
        match self.source {
            ClipSource::Media {
                source_in,
                speed,
                loop_len,
                ..
            } => Some(match loop_len {
                Some(len) => len,
                None => Time(
                    source_in
                        .flicks()
                        .saturating_add(speed.source_ceil(self.duration).flicks()),
                ),
            }),
            _ => None,
        }
    }

    /// The media time shown or played at timeline time `t` in `start..end()`: the mapping above
    /// for media clips, `source_time` itself for freeze clips. `None` outside the clip and for
    /// colour, text and shape clips.
    pub fn source_time(&self, t: Time) -> Option<Time> {
        if t < self.start || t >= self.end() {
            return None;
        }
        match self.source {
            ClipSource::Media {
                source_in,
                speed,
                reverse,
                loop_len,
                ..
            } => {
                let k = speed.source_floor(t - self.start);
                if let Some(len) = loop_len.filter(|len| len > &Time::ZERO) {
                    return Some(Self::loop_phase(source_in, len, k));
                }
                Some(if reverse {
                    self.source_end()? - Time(1) - k
                } else {
                    source_in + k
                })
            }
            ClipSource::Freeze { source_time, .. } => Some(source_time),
            _ => None,
        }
    }

    /// The source time of a looping still after `k` timeline flicks from its start: the phase
    /// `source_in + k` wrapped into `0..loop_len`.
    fn loop_phase(source_in: Time, loop_len: Time, k: Time) -> Time {
        Time((source_in.flicks().saturating_add(k.flicks())).rem_euclid(loop_len.flicks()))
    }

    /// Media time a video layer samples for project frame `t_n` (render-graph §4.1): the source
    /// time at the frame centre `t_n + frame / 2` (kept inside the clip, so inside the used
    /// range); `source_time` itself for a freeze clip. `None` when the clip does not contain
    /// `t_n` and for colour and text clips. Shared by the render plan and
    /// [`crate::command::InsertFreezeFrame`], so a freeze shows exactly the frame the preview
    /// showed.
    pub fn frame_sample_time(&self, t_n: Time, frame: Time) -> Option<Time> {
        if t_n < self.start || t_n >= self.end() {
            return None;
        }
        let centre = Time(t_n.flicks().saturating_add(frame.flicks() / 2));
        self.source_time(centre.min(self.end() - Time(1)))
    }

    /// [`Clip::frame_sample_time`] extended outside `start..end()` for transition handles (design
    /// `effects.md` §4.5): inside the clip it is exactly `frame_sample_time`; outside, the same
    /// mapping (speed and direction included) continues past the clip's edges and is clamped to
    /// the media, `0..=media_len - 1 flick`, so where the media runs out the edge frame is held.
    /// `media_len` is the media's duration (`None` = unknown or an image: no upper clamp). Freeze
    /// frames return their `source_time` at any time; colour, text and adjustment clips `None`.
    pub fn handle_sample_time(
        &self,
        t_n: Time,
        frame: Time,
        media_len: Option<Time>,
    ) -> Option<Time> {
        if t_n >= self.start && t_n < self.end() {
            return self.frame_sample_time(t_n, frame);
        }
        match self.source {
            ClipSource::Media {
                source_in,
                speed,
                reverse,
                ..
            } => {
                let centre = Time(t_n.flicks().saturating_add(frame.flicks() / 2));
                let k = speed.source_floor(centre - self.start);
                let mapped = if reverse {
                    self.source_end()? - Time(1) - k
                } else {
                    source_in + k
                };
                let mapped = match media_len {
                    Some(len) => mapped.min(len - Time(1)),
                    None => mapped,
                };
                Some(mapped.max(Time::ZERO))
            }
            ClipSource::Freeze { source_time, .. } => Some(source_time),
            _ => None,
        }
    }

    /// The clip-local time at which a side of a transition evaluates its properties at timeline
    /// time `t` (design `effects.md` §4.5): `t - start` clamped to `0..=duration`, so keyframes
    /// hold their edge values in the handle.
    pub fn handle_local_time(&self, t: Time) -> Time {
        (t - self.start).clamp(Time::ZERO, self.duration)
    }

    /// `source_in` of the part of this media clip that starts `offset` after its start and
    /// lasts `duration` (a negative offset or a longer duration extends it), keeping every
    /// content moment where it is on the timeline (within one flick):
    /// - forward: `source_in + floor(offset x p / 100)`
    /// - reverse: `source_end - floor(offset x p / 100) - ceil(duration x p / 100)`
    /// - looping still: that phase wrapped into `0..loop_len`
    ///
    /// Split, trim and trim-to-playhead use it. Only meaningful for video and audio media
    /// (images keep `source_in == 0`); 0 for every other source.
    pub fn sub_source_in(&self, offset: Time, duration: Time) -> Time {
        match self.source {
            ClipSource::Media {
                source_in,
                speed,
                reverse,
                loop_len,
                ..
            } => {
                if let Some(len) = loop_len.filter(|len| len > &Time::ZERO) {
                    return Self::loop_phase(source_in, len, speed.source_floor(offset));
                }
                if reverse {
                    let end = self.source_end().unwrap_or(source_in);
                    end - speed.source_floor(offset) - speed.source_ceil(duration)
                } else {
                    source_in + speed.source_floor(offset)
                }
            }
            _ => Time::ZERO,
        }
    }

    /// How far the start and the end edge of a video or audio media clip can be extended, in
    /// timeline flicks, before the used source range leaves `0..media_len`. Each is at least 0.
    /// Forward, extending the start lowers `source_in` and extending the end raises
    /// `source_end`; reversed it is the other way round. Unlimited for a looping still (it
    /// repeats) and every other source.
    pub fn extend_room(&self, media_len: Time) -> (Time, Time) {
        let ClipSource::Media {
            source_in,
            speed,
            reverse,
            loop_len,
            ..
        } = self.source
        else {
            return (Time(i64::MAX), Time(i64::MAX));
        };
        if loop_len.is_some() {
            return (Time(i64::MAX), Time(i64::MAX));
        }
        let end = self.source_end().unwrap_or(source_in);
        let room = |t: Time| t.max(Time::ZERO);
        // Exact limits: ceil(r p / 100) <= free source  <=>  r <= floor(free x 100 / p).
        let below = room(speed.timeline_floor(source_in));
        let above = room(speed.timeline_floor(media_len - end));
        // Growing at the edge that keeps the other end of the range fixed: the whole range up to
        // the limit, minus what the clip already uses.
        let to_end = room(speed.timeline_floor(media_len - source_in) - self.duration);
        let to_zero = room(speed.timeline_floor(end) - self.duration);
        if reverse {
            (above, to_zero)
        } else {
            (below, to_end)
        }
    }

    /// The content under timeline time `t`, as anchors keep it (timeline-editing §3.7): the
    /// mapped source time for media clips (images run at 1x from 0, so this is the offset), and
    /// the offset from the start for freeze, colour, text and shape clips.
    pub fn content_at(&self, t: Time) -> Time {
        let offset = t - self.start;
        match self.source {
            ClipSource::Media {
                source_in,
                speed,
                reverse,
                loop_len,
                ..
            } => {
                let k = speed.source_floor(offset);
                if let Some(len) = loop_len.filter(|len| len > &Time::ZERO) {
                    return Self::loop_phase(source_in, len, k);
                }
                if reverse {
                    self.source_end().unwrap_or(source_in) - Time(1) - k
                } else {
                    source_in + k
                }
            }
            _ => offset,
        }
    }

    /// The inverse of [`Clip::content_at`]: the offset from the start where `content` is shown,
    /// clamped to `0..=duration`. Exact for speeds of 1x and above; slower speeds show one source
    /// flick over several timeline flicks, so this returns the first of them.
    pub fn offset_of_content(&self, content: Time) -> Time {
        let offset = match self.source {
            ClipSource::Media {
                source_in,
                speed,
                reverse,
                loop_len,
                ..
            } => {
                if let Some(len) = loop_len.filter(|len| len > &Time::ZERO) {
                    let phase = (content.flicks() - source_in.flicks()).rem_euclid(len.flicks());
                    return Time(phase).clamp(Time::ZERO, self.duration);
                }
                let from = if reverse {
                    self.source_end().unwrap_or(source_in) - Time(1) - content
                } else {
                    content - source_in
                };
                speed.timeline_ceil(from)
            }
            _ => content,
        };
        offset.clamp(Time::ZERO, self.duration)
    }
}

/// An sRGB colour with straight alpha, written as `"#rrggbbaa"` (lowercase hex).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(try_from = "String", into = "String")]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    pub const BLACK: Rgba8 = Rgba8::rgb(0, 0, 0);
    /// The colour v1/v2 clips on video tracks become in the v3 migration.
    pub const MIGRATED_GRAY: Rgba8 = Rgba8::rgb(0x80, 0x80, 0x80);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
}

impl std::fmt::Display for Rgba8 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "#{:02x}{:02x}{:02x}{:02x}",
            self.r, self.g, self.b, self.a
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is not a #rrggbbaa colour")]
pub struct ColorParseError(String);

impl std::str::FromStr for Rgba8 {
    type Err = ColorParseError;

    /// Exactly `#` and 8 hex digits; upper case is accepted, written colours are lower case.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let error = || ColorParseError(s.to_owned());
        let hex = s
            .strip_prefix('#')
            .filter(|h| h.len() == 8 && h.is_ascii())
            .ok_or_else(error)?;
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| error());
        Ok(Self {
            r: byte(0)?,
            g: byte(2)?,
            b: byte(4)?,
            a: byte(6)?,
        })
    }
}

impl TryFrom<String> for Rgba8 {
    type Error = ColorParseError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<Rgba8> for String {
    fn from(color: Rgba8) -> Self {
        color.to_string()
    }
}

/// What fills the canvas behind the main track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CanvasBackground {
    Color {
        color: Rgba8,
    },
    /// The frame of the main-track clip itself, blurred, behind it. `amount` is 0..=1.
    Blur {
        amount: f32,
    },
    /// An image media asset.
    Image {
        media: MediaId,
    },
}

impl Default for CanvasBackground {
    /// Opaque black.
    fn default() -> Self {
        CanvasBackground::Color {
            color: Rgba8::BLACK,
        }
    }
}

impl Project {
    /// A new project: an empty magnetic main track ("Video 1") and one audio track.
    pub fn new(name: impl Into<String>) -> Self {
        let main = Track::new(TrackKind::Video, "Video 1");
        Self {
            schema_version: crate::serialization::CURRENT_SCHEMA_VERSION,
            id: ProjectId::new(),
            name: name.into(),
            settings: ProjectSettings::default(),
            background: CanvasBackground::default(),
            main_track: main.id,
            magnetic: true,
            tracks: vec![main, Track::new(TrackKind::Audio, "Audio 1")],
            media: Vec::new(),
            markers: Vec::new(),
            luts: Vec::new(),
            tracked_regions: Vec::new(),
            master_volume: 1.0,
            master_limiter: true,
        }
    }

    /// Index of the main track in `tracks`. `None` only in a project that breaks the invariants.
    pub fn main_index(&self) -> Option<usize> {
        self.track_index(self.main_track)
    }

    /// The main track. `None` only in a project that breaks the invariants.
    pub fn main(&self) -> Option<&Track> {
        self.track(self.main_track)
    }

    /// The clip with `id` and the index of its track.
    pub fn clip(&self, id: ClipId) -> Option<(usize, &Clip)> {
        self.tracks
            .iter()
            .enumerate()
            .find_map(|(index, track)| track.clips.iter().find(|c| c.id == id).map(|c| (index, c)))
    }

    /// How many clips reference media `id`.
    pub fn media_users(&self, id: MediaId) -> usize {
        self.clips()
            .filter(|c| c.source.media() == Some(id))
            .count()
    }

    /// Every clip of every track, top track first.
    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.tracks.iter().flat_map(|t| t.clips.iter())
    }

    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    pub fn track_index(&self, id: TrackId) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == id)
    }

    pub fn media_asset(&self, id: crate::media::MediaId) -> Option<&MediaAsset> {
        self.media.iter().find(|m| m.id == id)
    }

    /// The imported LUT with `id`.
    pub fn lut(&self, id: LutId) -> Option<&LutItem> {
        self.luts.iter().find(|l| l.id == id)
    }

    /// The stored tracked region with `id`.
    pub fn tracked_region(
        &self,
        id: crate::tracking::TrackedRegionId,
    ) -> Option<&crate::tracking::TrackedRegion> {
        self.tracked_regions.iter().find(|r| r.id == id)
    }

    /// The tracked regions of `clip`'s media whose span `[first, last]` intersects the clip's used
    /// source range `[source_in, source_end)`: media clips only (not freeze frames, images or
    /// looping stills).
    pub fn regions_of_clip<'a>(
        &'a self,
        clip: &'a Clip,
    ) -> impl Iterator<Item = &'a crate::tracking::TrackedRegion> + 'a {
        let range = match clip.source {
            ClipSource::Media {
                media,
                loop_len: None,
                ..
            } if self
                .media_asset(media)
                .is_some_and(|m| m.kind == crate::media::MediaKind::Video) =>
            {
                clip.source_end().map(|end| (media, clip.source_in(), end))
            }
            _ => None,
        };
        self.tracked_regions.iter().filter(move |region| {
            range.is_some_and(|(media, from, to)| {
                let (first, last) = region.track.span();
                region.media == media && first < to && last >= from
            })
        })
    }

    /// End of the last clip on any track.
    pub fn duration(&self) -> Time {
        self.tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(Clip::end))
            .max()
            .unwrap_or(Time::ZERO)
    }

    /// The next free default name for a track of `kind`, e.g. "Video 2".
    pub fn next_track_name(&self, kind: TrackKind) -> String {
        let prefix = match kind {
            TrackKind::Video => "Video",
            TrackKind::Audio => "Audio",
            TrackKind::Text => "Text",
            TrackKind::Caption => "Captions",
            TrackKind::Adjustment => "Adjustment",
        };
        let count = self.tracks.iter().filter(|t| t.kind == kind).count();
        (count + 1..)
            .map(|n| format!("{prefix} {n}"))
            .find(|name| self.tracks.iter().all(|t| &t.name != name))
            .unwrap_or_else(|| prefix.to_owned())
    }
}

#[cfg(test)]
mod tests;
