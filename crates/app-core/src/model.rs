//! The project model. Plain data: mutation happens only through [`crate::command::Command`]s.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::effects::{ClipAnimations, EffectInstance};
use crate::media::{MediaAsset, MediaId, MediaPath};
use crate::metadata::ProjectMetadata;
use crate::props::{AudioProps, VisualProps};
use crate::shape::ShapeStyle;
use crate::speed_curve::SpeedCurve;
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

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                self.0.fmt(f)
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
    /// The camera's motion through parts of videos, for stabilised clips (F3.34, schema v23, design
    /// `motion-analysis.md` §3). Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub motion_paths: Vec<crate::motion::MotionPath>,
    /// Objects taken out of videos (F4.03, schema v25, design `object-removal.md` §5), in creation
    /// order, unique ids. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub object_removals: Vec<crate::removal::ObjectRemoval>,
    /// Larger pictures made for videos (F4.05, schema v28, design `video-upscaling.md` §5), in creation
    /// order. Their files are project media. Omitted from JSON when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upscales: Vec<crate::upscale::Upscale>,
    /// The YouTube title, description, hashtags and chapters (F4.20, schema v27, design
    /// `mcp-server.md` §6.3). Omitted when empty.
    #[serde(default, skip_serializing_if = "ProjectMetadata::is_empty")]
    pub metadata: ProjectMetadata,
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

/// The tracks of a compound clip (design `compound-group-speed-curves.md` §4.1): what [`Project`]
/// holds for the main timeline. Everything else (media, settings, LUTs, background, master
/// volume) belongs to the project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timeline {
    pub tracks: Vec<Track>,
    pub main_track: TrackId,
    pub magnetic: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
}

/// How many compound clips may lie inside each other.
pub const MAX_COMPOUND_DEPTH: usize = 4;

/// The tracks of a project or of a compound clip.
#[derive(Debug, Clone, Copy)]
pub struct TimelineRef<'a> {
    pub tracks: &'a [Track],
    pub main_track: TrackId,
}

impl<'a> TimelineRef<'a> {
    /// Every clip of every track, top track first; not the clips inside compounds.
    pub fn clips(self) -> impl Iterator<Item = &'a Clip> {
        self.tracks.iter().flat_map(|t| t.clips.iter())
    }

    pub fn main_index(self) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == self.main_track)
    }

    /// End of the last clip on any track.
    pub fn duration(self) -> Time {
        self.clips().map(Clip::end).max().unwrap_or(Time::ZERO)
    }
}

impl Timeline {
    pub fn view(&self) -> TimelineRef<'_> {
        TimelineRef {
            tracks: &self.tracks,
            main_track: self.main_track,
        }
    }

    /// Gives everything inside (nested compounds too) the id derived from the new clip `copy` and
    /// the old id, so a copy shares no id with its original and redo recreates the same ids.
    fn renew_ids(&mut self, copy: ClipId) {
        let new = |id: uuid::Uuid| crate::effects::derive_id(copy.0, id);
        self.main_track = TrackId(new(self.main_track.0));
        for marker in &mut self.markers {
            marker.id = MarkerId(new(marker.id.0));
        }
        for track in &mut self.tracks {
            track.id = TrackId(new(track.id.0));
            for clip in &mut track.clips {
                clip.id = ClipId(new(clip.id.0));
                clip.link = clip.link.map(|l| LinkId(new(l.0)));
                clip.group = clip.group.map(|g| GroupId(new(g.0)));
                for marker in &mut clip.markers {
                    marker.id = MarkerId(new(marker.id.0));
                }
                for effect in &mut clip.effects {
                    effect.id = crate::effects::derive_instance_id(copy, effect.id);
                }
                if let Some(nested) = clip.source.timeline_mut() {
                    nested.renew_ids(copy);
                }
            }
        }
    }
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
    /// The rest of the mixer strip: pan, equaliser, compressor, ducking (F3.24, schema v21).
    /// Omitted from JSON when nothing is set.
    #[serde(
        default,
        skip_serializing_if = "crate::audio_fx::TrackAudio::is_default"
    )]
    pub audio: crate::audio_fx::TrackAudio,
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
            audio: crate::audio_fx::TrackAudio::default(),
            clips: Vec::new(),
        }
    }
}

/// A clip on a track. Its fields are those of [`ClipFields`]; copies share all of them but `start`
/// until one is written (copy-on-write). An edit works on copies of the project and the undo
/// history keeps the tracks before each edit, so copying a clip must be cheap, and so must moving
/// it: a trim on the magnetic main track moves every later clip (design `performance.md` §5).
///
/// A field is read and written as if it were declared here. Taking `&mut` of anything but `start`
/// ends the sharing, so code that goes over many clips checks before it writes. To build a clip from
/// its fields: `Clip::from(ClipFields { .. })`.
#[derive(Clone, PartialEq, Deserialize)]
#[serde(from = "ClipFields")]
pub struct Clip {
    /// Timeline position. `end() = start + duration`.
    pub start: Time,
    /// Everything else. Its own `start` is unused and always zero.
    shared: Arc<ClipFields>,
}

#[cfg(test)]
impl Clip {
    /// Whether the two are copies of one clip that nothing wrote to (they may start elsewhere).
    pub(crate) fn shares_fields_with(&self, other: &Clip) -> bool {
        Arc::ptr_eq(&self.shared, &other.shared)
    }
}

impl std::ops::Deref for Clip {
    type Target = ClipFields;

    fn deref(&self) -> &ClipFields {
        &self.shared
    }
}

impl std::ops::DerefMut for Clip {
    fn deref_mut(&mut self) -> &mut ClipFields {
        Arc::make_mut(&mut self.shared)
    }
}

impl From<ClipFields> for Clip {
    fn from(mut fields: ClipFields) -> Self {
        let start = std::mem::replace(&mut fields.start, Time::ZERO);
        Self {
            start,
            shared: Arc::new(fields),
        }
    }
}

impl From<Clip> for ClipFields {
    fn from(clip: Clip) -> Self {
        Self {
            start: clip.start,
            ..Arc::unwrap_or_clone(clip.shared)
        }
    }
}

impl std::fmt::Debug for Clip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        borrowed::Clip::from(self).fmt(f)
    }
}

impl Serialize for Clip {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        borrowed::Clip::from(self).serialize(serializer)
    }
}

/// The fields of a [`Clip`], to build one and as they are in the project file.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[cfg_attr(test, derive(Serialize))] // To check `borrowed::Clip` against.
#[serde(rename = "Clip", rename_all = "camelCase")]
pub struct ClipFields {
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

/// A [`Clip`] with its fields in one place, to print and to save it.
mod borrowed {
    use super::*;

    #[derive(Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Clip<'a> {
        id: ClipId,
        name: &'a str,
        start: Time,
        duration: Time,
        source: &'a ClipSource,
        link: Option<LinkId>,
        #[serde(skip_serializing_if = "Option::is_none")]
        group: Option<GroupId>,
        visual: &'a Option<VisualProps>,
        audio: &'a Option<AudioProps>,
        #[serde(skip_serializing_if = "Option::is_none")]
        color: Option<Rgba8>,
        #[serde(skip_serializing_if = "<[_]>::is_empty")]
        markers: &'a [Marker],
        #[serde(skip_serializing_if = "ClipAnimations::is_empty")]
        animations: &'a ClipAnimations,
        #[serde(skip_serializing_if = "<[_]>::is_empty")]
        effects: &'a [EffectInstance],
        #[serde(skip_serializing_if = "Option::is_none")]
        transition: &'a Option<crate::transition::Transition>,
    }

    impl<'a> From<&'a super::Clip> for Clip<'a> {
        fn from(clip: &'a super::Clip) -> Self {
            // Every field by name: a new one does not compile until it is saved too.
            let ClipFields {
                id,
                name,
                start: _,
                duration,
                source,
                link,
                group,
                visual,
                audio,
                color,
                markers,
                animations,
                effects,
                transition,
            } = &*clip.shared;
            Self {
                id: *id,
                name,
                start: clip.start,
                duration: *duration,
                source,
                link: *link,
                group: *group,
                visual,
                audio,
                color: *color,
                markers,
                animations,
                effects,
                transition,
            }
        }
    }
}

/// What a clip shows or plays. The UI gets it as a view type of the shell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
        /// Speed that changes over the clip (F2.95, schema v19). With a curve `speed` is
        /// [`Speed::NORMAL`]; never on images and looping stills. Omitted when `None`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curve: Option<SpeedCurve>,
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
    /// Clips combined into one (F2.90, schema v20, design `compound-group-speed-curves.md` §4).
    /// Video tracks only, always with `visual` and `audio`. The timing works as for media, with the
    /// time inside `timeline` as the source time; past the content the clip is empty and silent.
    #[serde(rename_all = "camelCase")]
    Compound {
        timeline: Box<Timeline>,
        source_in: Time,
        speed: Speed,
        reverse: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curve: Option<SpeedCurve>,
    },
}

/// The timing fields of a media or compound source, to change them.
pub(crate) struct TimingMut<'a> {
    pub source_in: &'a mut Time,
    pub speed: &'a mut Speed,
    pub reverse: &'a mut bool,
    pub curve: &'a mut Option<SpeedCurve>,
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
            curve: None,
        }
    }

    /// The timeline of a compound.
    pub fn timeline(&self) -> Option<&Timeline> {
        match self {
            ClipSource::Compound { timeline, .. } => Some(timeline),
            _ => None,
        }
    }

    pub(crate) fn timeline_mut(&mut self) -> Option<&mut Timeline> {
        match self {
            ClipSource::Compound { timeline, .. } => Some(timeline),
            _ => None,
        }
    }

    pub(crate) fn timing_mut(&mut self) -> Option<TimingMut<'_>> {
        match self {
            ClipSource::Media {
                source_in,
                speed,
                reverse,
                curve,
                ..
            }
            | ClipSource::Compound {
                source_in,
                speed,
                reverse,
                curve,
                ..
            } => Some(TimingMut {
                source_in,
                speed,
                reverse,
                curve,
            }),
            _ => None,
        }
    }

    /// The mapping of a media or compound source.
    fn mapping(&self) -> Option<Mapping<'_>> {
        match self {
            ClipSource::Media {
                source_in,
                speed,
                reverse,
                loop_len,
                curve,
                ..
            } => Some(Mapping {
                source_in: *source_in,
                speed: *speed,
                reverse: *reverse,
                loop_len: *loop_len,
                curve: curve.as_ref(),
            }),
            ClipSource::Compound {
                source_in,
                speed,
                reverse,
                curve,
                ..
            } => Some(Mapping {
                source_in: *source_in,
                speed: *speed,
                reverse: *reverse,
                loop_len: None,
                curve: curve.as_ref(),
            }),
            _ => None,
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

/// The timeline-to-source mapping of a media or compound source (design `clip-speed-audio.md` §3.2 and
/// `compound-group-speed-curves.md` §3.2), the only place it lives. Offsets `o` count from the
/// clip's start and `d` is its duration. With `k(o)` the source time played in `o`:
/// - constant speed `p` percent: `k(o) = floor(o p / 100)`, `span(d) = ceil(d p / 100)`
/// - curve: `k(o)` is the exact integral of the curve ([`SpeedCurve::advance`]),
///   `span(d) = k(d - 1) + 1`
/// - `end = source_in + span(d)`; forward the source time is `source_in + k(o)`, reversed
///   `end - 1 - k(o)`
///
/// Both stay inside `source_in..end` for every `o` in `0..d`. At 1x forward this is the plain
/// `source_in + o`.
#[derive(Clone, Copy)]
struct Mapping<'a> {
    source_in: Time,
    speed: Speed,
    reverse: bool,
    loop_len: Option<Time>,
    curve: Option<&'a SpeedCurve>,
}

impl Mapping<'_> {
    fn k(&self, o: Time) -> Time {
        match self.curve {
            Some(curve) => curve.advance(o),
            None => self.speed.source_floor(o),
        }
    }

    fn span(&self, d: Time) -> Time {
        match self.curve {
            Some(_) if d <= Time::ZERO => Time::ZERO,
            Some(curve) => curve.advance(d - Time(1)) + Time(1),
            None => self.speed.source_ceil(d),
        }
    }

    /// End of the used range (exclusive).
    fn end(&self, d: Time) -> Time {
        Time(
            self.source_in
                .flicks()
                .saturating_add(self.span(d).flicks()),
        )
    }

    /// The source time after `o`, continued past the clip's edges.
    fn at(&self, o: Time, d: Time) -> Time {
        let k = self.k(o);
        if self.reverse {
            self.end(d) - Time(1) - k
        } else {
            self.source_in + k
        }
    }

    /// The length of a looping still.
    fn looping(&self) -> Option<Time> {
        self.loop_len.filter(|len| *len > Time::ZERO)
    }

    /// [`Mapping::at`], wrapped into `0..loop_len` for a looping still: the phase `source_in + k`.
    fn wrapped(&self, o: Time, d: Time) -> Time {
        match self.looping() {
            Some(len) => Time(
                self.source_in
                    .flicks()
                    .saturating_add(self.k(o).flicks())
                    .rem_euclid(len.flicks()),
            ),
            None => self.at(o, d),
        }
    }

    /// `source_in` of the part that starts at `offset` and lasts `n`.
    fn part_in(&self, offset: Time, n: Time, d: Time) -> Time {
        if self.looping().is_some() || !self.reverse {
            return self.wrapped(offset, d);
        }
        match self.curve {
            // k telescopes, so the part maps every moment exactly as the whole.
            Some(_) => self.end(d) - Time(1) - self.k(offset + n - Time(1)),
            None => self.end(d) - self.k(offset) - self.span(n),
        }
    }

    /// The first offset in `0..=d` that shows `content`, or the nearest edge.
    fn offset_of(&self, content: Time, d: Time) -> Time {
        if let Some(len) = self.looping() {
            let phase = (content.flicks() - self.source_in.flicks()).rem_euclid(len.flicks());
            return Time(phase).clamp(Time::ZERO, d);
        }
        let distance = if self.reverse {
            self.end(d) - Time(1) - content
        } else {
            content - self.source_in
        };
        match self.curve {
            Some(curve) => {
                let shown = |o: i64| o >= d.flicks() || curve.advance(Time(o)) >= distance;
                Time(first(0, d.flicks(), shown))
            }
            None => self.speed.timeline_ceil(distance).clamp(Time::ZERO, d),
        }
    }

    /// A length whose span is more than `free` for sure, at the lowest speed of `curve`.
    fn bound(curve: &SpeedCurve, free: Time) -> i64 {
        let fit = curve.min_speed().timeline_ceil(free + Time(2));
        fit.flicks().saturating_add(2).max(0)
    }

    /// The longest duration whose used range, from `source_in` on, ends at or before `end`; not
    /// positive when there is none.
    fn longest(&self, end: Time) -> Time {
        let free = end - self.source_in;
        match self.curve {
            Some(curve) => {
                let overflows = |d: i64| self.span(Time(d)) > free;
                Time(first(0, Self::bound(curve, free), overflows) - 1)
            }
            None => self.speed.timeline_floor(free),
        }
    }

    /// How far the start and the end edge can be extended with the used range inside
    /// `0..media_len`.
    fn room(&self, d: Time, media_len: Time) -> (Time, Time) {
        let end = self.end(d);
        // Free source below and above the used range; reversed, the start edge extends upwards.
        let (at_start, at_end) = if self.reverse {
            (media_len - end, self.source_in)
        } else {
            (self.source_in, media_len - end)
        };
        let Some(curve) = self.curve else {
            let room = |t: Time| t.max(Time::ZERO);
            // Exact limits: ceil(r p / 100) <= free source  <=>  r <= floor(free x 100 / p).
            // At the end edge the other end of the range stays: the whole range up to the
            // limit, minus what the clip already uses.
            let whole = self.span(d) + at_end;
            return (
                room(self.speed.timeline_floor(at_start)),
                room(self.speed.timeline_floor(whole) - d),
            );
        };
        let used = self.span(d);
        let start_overflows = |r: i64| -curve.advance(Time(-r)) > at_start;
        let end_overflows = |r: i64| self.span(d + Time(r)) - used > at_end;
        let largest = |free: Time, overflows: &dyn Fn(i64) -> bool| {
            Time((first(0, Self::bound(curve, free), overflows) - 1).max(0))
        };
        (
            largest(at_start, &start_overflows),
            largest(at_end, &end_overflows),
        )
    }
}

/// The first value in `lo..=hi` that `holds`, which is false up to some point and true from it on
/// (`hi` when none does).
fn first(mut lo: i64, mut hi: i64, holds: impl Fn(i64) -> bool) -> i64 {
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if holds(mid) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo
}

impl Clip {
    /// A colour card for a video track, with default visual props.
    pub fn color(name: impl Into<String>, start: Time, duration: Time, color: Rgba8) -> Self {
        Self::from(ClipFields {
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
        })
    }

    /// An adjustment segment for an adjustment track: no `visual`, no `audio`, no effects yet.
    pub fn adjustment(name: impl Into<String>, start: Time, duration: Time) -> Self {
        Self::from(ClipFields {
            source: ClipSource::Adjustment {},
            visual: None,
            ..Self::color(name, start, duration, Rgba8::BLACK).into()
        })
    }

    /// A title for a text track, with the default style and default visual props.
    pub fn text(
        name: impl Into<String>,
        start: Time,
        duration: Time,
        content: impl Into<String>,
    ) -> Self {
        Self::from(ClipFields {
            source: ClipSource::Text {
                content: content.into(),
                style: crate::text::TextStyle::default(),
                words: Vec::new(),
                spans: Vec::new(),
            },
            ..Self::color(name, start, duration, Rgba8::BLACK).into()
        })
    }

    /// A vector shape for a video track, with the default visual props.
    pub fn shape(name: impl Into<String>, start: Time, duration: Time, style: ShapeStyle) -> Self {
        Self::from(ClipFields {
            source: ClipSource::Shape { style },
            ..Self::color(name, start, duration, Rgba8::BLACK).into()
        })
    }

    /// All of `timeline` as one clip for a video track, at normal speed.
    pub fn compound(name: impl Into<String>, start: Time, timeline: Timeline) -> Self {
        let duration = timeline.view().duration();
        Self::from(ClipFields {
            source: ClipSource::Compound {
                timeline: Box::new(timeline),
                source_in: Time::ZERO,
                speed: Speed::NORMAL,
                reverse: false,
                curve: None,
            },
            audio: Some(AudioProps::default()),
            ..Self::color(name, start, duration, Rgba8::BLACK).into()
        })
    }

    pub fn end(&self) -> Time {
        self.start + self.duration
    }

    /// This clip and, for a compound, every clip inside it at any depth.
    pub fn with_nested(&self) -> impl Iterator<Item = &Clip> {
        let mut pending = vec![self];
        std::iter::from_fn(move || {
            let clip = pending.pop()?;
            if let Some(timeline) = clip.source.timeline() {
                let at = pending.len();
                pending.extend(timeline.view().clips());
                pending[at..].reverse();
            }
            Some(clip)
        })
    }

    /// Runs `edit` on this clip and, for a compound, on every clip inside it at any depth.
    pub(crate) fn for_each_nested_mut(&mut self, edit: &mut impl FnMut(&mut Clip)) {
        edit(self);
        let Some(timeline) = self.source.timeline_mut() else {
            return;
        };
        for clip in timeline.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            clip.for_each_nested_mut(edit);
        }
    }

    /// Gives everything inside a compound new ids, derived from the clip's id: call after a copy
    /// got its new clip id ([`Clip::renew_effect_ids`] does).
    pub(crate) fn renew_nested_ids(&mut self) {
        let copy = self.id;
        if let Some(timeline) = self.source.timeline_mut() {
            timeline.renew_ids(copy);
        }
    }

    /// `source_in` of a media or compound clip; 0 for freeze, colour, text and shape clips.
    pub fn source_in(&self) -> Time {
        self.source.mapping().map_or(Time::ZERO, |m| m.source_in)
    }

    /// Constant speed of a media or compound clip; [`Speed::NORMAL`] with a speed curve
    /// ([`Clip::speed_at`]) and for every other clip.
    pub fn speed(&self) -> Speed {
        self.source.mapping().map_or(Speed::NORMAL, |m| m.speed)
    }

    /// The speed curve of a media or compound clip.
    pub fn curve(&self) -> Option<&SpeedCurve> {
        self.source.mapping().and_then(|m| m.curve)
    }

    /// The speed at timeline time `t`, rounded to a percent: the curve's at that moment (the end
    /// speed holds outside the curve), else [`Clip::speed`]. For pacing decoders, never for
    /// mapping time.
    pub fn speed_at(&self, t: Time) -> Speed {
        match self.curve() {
            Some(curve) => curve.speed_at(curve.offset + (t - self.start)),
            None => self.speed(),
        }
    }

    /// The lowest speed of the clip.
    pub fn min_speed(&self) -> Speed {
        self.curve()
            .map_or_else(|| self.speed(), SpeedCurve::min_speed)
    }

    /// Whether a media or compound clip plays backwards.
    pub fn reversed(&self) -> bool {
        self.source.mapping().is_some_and(|m| m.reverse)
    }

    // ---- Source mapping: see [`Mapping`] ------------------------------------------------------

    /// End of the used source range (exclusive) of a media or compound clip; the loop's length for an
    /// animated still. `None` for freeze, colour, text and shape clips.
    pub fn source_end(&self) -> Option<Time> {
        let mapping = self.source.mapping()?;
        Some(
            mapping
                .loop_len
                .unwrap_or_else(|| mapping.end(self.duration)),
        )
    }

    /// Source time the clip plays from its start to its end; its duration for clips without media
    /// (and images, which run at 1x).
    pub fn source_span(&self) -> Time {
        self.source
            .mapping()
            .map_or(self.duration, |m| m.span(self.duration))
    }

    /// Upper bound of the source time played in the `len` after offset `o` from the clip's start.
    pub fn source_advance(&self, o: Time, len: Time) -> Time {
        match self.source.mapping() {
            Some(m) if m.curve.is_some() => m.k(o + len) - m.k(o) + Time(1),
            Some(m) => m.span(len),
            None => len,
        }
    }

    /// The source time shown or played at timeline time `t` in `start..end()`: the mapping for
    /// media and compound clips, `source_time` itself for freeze clips. `None` outside the clip and for
    /// colour, text and shape clips.
    pub fn source_time(&self, t: Time) -> Option<Time> {
        if t < self.start || t >= self.end() {
            return None;
        }
        match self.source {
            ClipSource::Freeze { source_time, .. } => Some(source_time),
            _ => self
                .source
                .mapping()
                .map(|m| m.wrapped(t - self.start, self.duration)),
        }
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
        if let ClipSource::Freeze { source_time, .. } = self.source {
            return Some(source_time);
        }
        let centre = Time(t_n.flicks().saturating_add(frame.flicks() / 2));
        let mapped = self
            .source
            .mapping()?
            .at(centre - self.start, self.duration);
        let mapped = match media_len {
            Some(len) => mapped.min(len - Time(1)),
            None => mapped,
        };
        Some(mapped.max(Time::ZERO))
    }

    /// The time inside a compound clip that its picture shows in the project frame starting at
    /// `t_n` and lasting `frame` (design `compound-group-speed-curves.md` §4.6): the start of the
    /// content the frame covers, so `min` over the frame of the mapped time. At 1x this is the
    /// nested time of `t_n` itself; reversed, the start of the mirrored frame. Outside
    /// `start..end()` (a transition handle) the mapping continues, but holds at the first and the
    /// last frame of the content like media without a handle, or at the clip's own edge if that
    /// lies past the content (where the compound is empty). `None` for other sources.
    pub fn nested_frame_time(&self, t_n: Time, frame: Time) -> Option<Time> {
        let content = self.source.timeline()?.view().duration();
        let mapping = self.source.mapping()?;
        let d = self.duration;
        // The frame from offset `first` on, up to offset `last`.
        let shown = |first: Time, last: Time| {
            let last = last.min(first + frame - Time(1));
            mapping
                .at(first, d)
                .min(mapping.at(last, d))
                .max(Time::ZERO)
        };
        let o = t_n - self.start;
        let end = d - Time(1);
        if (Time::ZERO..=end).contains(&o) {
            return Some(shown(o, end));
        }
        let edge = if o < Time::ZERO {
            shown(Time::ZERO, end)
        } else {
            shown((d - frame).max(Time::ZERO), end)
        };
        let handle = shown(o, Time(i64::MAX));
        Some(handle.min(edge.max(content - frame)))
    }

    /// The inverse of [`Clip::nested_frame_time`]: the start of the project frame (at `rate`) of
    /// this compound clip that covers its nested time `content`; the clip's first or last frame
    /// when it does not show `content`.
    fn frame_of_nested(&self, content: Time, rate: FrameRate) -> Time {
        let near = (self.start + self.offset_of_content(content)).to_frames(rate);
        // The offset is exact to a flick or, reversed, to a frame: look at the neighbours too.
        let frames = (near - 1..=near + 1)
            .map(|n| Time::from_frames(n, rate))
            .filter(|t| (self.start..self.end()).contains(t))
            .filter_map(|t| Some((self.nested_frame_time(t, rate.frame_duration())?, t)));
        // The frame whose content starts last before `content`, else the nearest.
        frames
            .min_by_key(|&(shown, _)| (shown > content, Time((content - shown).flicks().abs())))
            .map_or(self.start, |(_, t)| t)
    }

    /// The clip-local time at which a side of a transition evaluates its properties at timeline
    /// time `t` (design `effects.md` §4.5): `t - start` clamped to `0..=duration`, so keyframes
    /// hold their edge values in the handle.
    pub fn handle_local_time(&self, t: Time) -> Time {
        (t - self.start).clamp(Time::ZERO, self.duration)
    }

    /// The source of the part of this clip that starts `offset` after its start and lasts
    /// `duration` (a negative offset or a longer duration extends it), keeping every content
    /// moment where it is on the timeline: exactly with a speed curve, whose window moves along,
    /// and within one flick at a constant speed. For a looping still the phase moves.
    ///
    /// Split, trim and trim-to-playhead use it, so `source_in` never moves without the curve.
    /// Only for video and audio media and compounds ([`Project::has_timed_source`]): images keep
    /// `source_in == 0`. Other sources come back unchanged.
    pub fn sub_source(&self, offset: Time, duration: Time) -> ClipSource {
        let mut part = self.source.clone();
        if let (Some(mapping), Some(timing)) = (self.source.mapping(), part.timing_mut()) {
            *timing.source_in = mapping.part_in(offset, duration, self.duration);
            if let Some(curve) = timing.curve {
                curve.offset = curve.offset + offset;
            }
        }
        part
    }

    /// The longest duration with the clip's `source_in`, speed and direction whose used source
    /// range ends at or before `end`; not positive when there is none. Media and compounds only.
    pub(crate) fn longest_until(&self, end: Time) -> Time {
        self.source
            .mapping()
            .map_or(self.duration, |m| m.longest(end))
    }

    /// How far the start and the end edge of a video, audio or compound clip can be extended, in
    /// timeline flicks, before the used source range leaves `0..media_len`. Each is at least 0.
    /// Forward, extending the start lowers `source_in` and extending the end raises
    /// `source_end`; reversed it is the other way round. Past a speed curve its end speed holds.
    /// Unlimited for a looping still (it repeats) and every other source.
    pub fn extend_room(&self, media_len: Time) -> (Time, Time) {
        match self.source.mapping() {
            Some(m) if m.loop_len.is_none() => m.room(self.duration, media_len),
            _ => (Time(i64::MAX), Time(i64::MAX)),
        }
    }

    /// The content under timeline time `t`, as anchors keep it (timeline-editing §3.7): the
    /// mapped source time for media clips (images run at 1x from 0, so this is the offset), and
    /// the offset from the start for freeze, colour, text and shape clips.
    pub fn content_at(&self, t: Time) -> Time {
        let offset = t - self.start;
        self.source
            .mapping()
            .map_or(offset, |m| m.wrapped(offset, self.duration))
    }

    /// The inverse of [`Clip::content_at`]: the offset from the start where `content` is shown,
    /// clamped to `0..=duration`. Exact for speeds of 1x and above; slower speeds show one source
    /// flick over several timeline flicks, so this returns the first of them.
    pub fn offset_of_content(&self, content: Time) -> Time {
        self.source.mapping().map_or_else(
            || content.clamp(Time::ZERO, self.duration),
            |m| m.offset_of(content, self.duration),
        )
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
            motion_paths: Vec::new(),
            object_removals: Vec::new(),
            upscales: Vec::new(),
            metadata: ProjectMetadata::default(),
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

    /// The tracks as a [`TimelineRef`].
    pub fn timeline(&self) -> TimelineRef<'_> {
        TimelineRef {
            tracks: &self.tracks,
            main_track: self.main_track,
        }
    }

    /// The timeline of the last compound of `path` (clip ids from the main timeline inwards);
    /// `None` when `path` is empty or a clip of it is missing or no compound.
    pub fn nested_timeline(&self, path: &[ClipId]) -> Option<&Timeline> {
        self.compound_at(path)?.source.timeline()
    }

    /// The last clip of `path` (clip ids from the main timeline inwards); the ones before it must
    /// be compounds.
    pub fn compound_at(&self, path: &[ClipId]) -> Option<&Clip> {
        let (last, parents) = path.split_last()?;
        if parents.is_empty() {
            Some(self.clip(*last)?.1)
        } else {
            let parent = self.nested_timeline(parents)?.view();
            parent.clips().find(|c| c.id == *last)
        }
    }

    /// Where playhead `t` of the compound opened at `from` goes when `to` is opened (paths as in
    /// [`Project::nested_timeline`], empty = the main timeline), so the preview keeps showing the
    /// same moment (design `compound-group-speed-curves.md` §4.8). Going in, a playhead outside
    /// the clip goes to 0. Going out, a moment the clip does not show goes to its first or last
    /// frame.
    pub fn playhead_between(&self, from: &[ClipId], to: &[ClipId], t: Time) -> Time {
        let rate = self.settings.frame_rate;
        let common = from.iter().zip(to).take_while(|(a, b)| a == b).count();
        let mut t = t;
        for depth in (common + 1..=from.len()).rev() {
            if let Some(clip) = self.compound_at(&from[..depth]) {
                t = clip.frame_of_nested(t, rate);
            }
        }
        for depth in common + 1..=to.len() {
            t = self
                .compound_at(&to[..depth])
                .filter(|clip| (clip.start..clip.end()).contains(&t))
                .and_then(|clip| clip.nested_frame_time(t, rate.frame_duration()))
                .unwrap_or(Time::ZERO);
        }
        t
    }

    /// The project with the timeline of the compound at `path` as its tracks, main track,
    /// magnetic flag and markers: how an open compound is edited. `None` as
    /// [`Project::nested_timeline`].
    pub fn opened_at(&self, path: &[ClipId]) -> Option<Project> {
        let timeline = self.nested_timeline(path)?;
        Some(Project {
            schema_version: self.schema_version,
            id: self.id,
            name: self.name.clone(),
            settings: self.settings,
            background: self.background.clone(),
            main_track: timeline.main_track,
            magnetic: timeline.magnetic,
            tracks: timeline.tracks.clone(),
            media: self.media.clone(),
            markers: timeline.markers.clone(),
            luts: self.luts.clone(),
            tracked_regions: self.tracked_regions.clone(),
            motion_paths: self.motion_paths.clone(),
            object_removals: self.object_removals.clone(),
            upscales: self.upscales.clone(),
            metadata: self.metadata.clone(),
            master_volume: self.master_volume,
            master_limiter: self.master_limiter,
        })
    }

    /// Whether trims, splits and speed changes move `clip` through a source: video and audio media
    /// and compounds. Images keep `source_in == 0`; the other sources have none.
    pub fn has_timed_source(&self, clip: &Clip) -> bool {
        match &clip.source {
            ClipSource::Media { media, .. } => self
                .media_asset(*media)
                .is_some_and(|m| m.kind != crate::media::MediaKind::Image),
            ClipSource::Compound { .. } => true,
            _ => false,
        }
    }

    /// The length of a [timed source](Project::has_timed_source): the media's duration (`None` when
    /// unknown), or the end of the last clip in a compound.
    pub fn source_length(&self, clip: &Clip) -> Option<Time> {
        match &clip.source {
            ClipSource::Compound { timeline, .. } => Some(timeline.view().duration()),
            ClipSource::Media { media, .. } if self.has_timed_source(clip) => {
                self.media_asset(*media)?.info.duration
            }
            _ => None,
        }
    }

    /// How many clips reference media `id`, the ones inside compounds included.
    pub fn media_users(&self, id: MediaId) -> usize {
        self.all_clips()
            .filter(|c| c.source.media() == Some(id))
            .count()
    }

    /// Every clip of every track, top track first; not the clips inside compounds.
    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.timeline().clips()
    }

    /// The media files whose picture or sound the clips use in `from..to` of the timeline, each
    /// once, in timeline order. A compound counts only with what its own range shows, and a clip
    /// also with what a transition shows past its edges. Hidden and muted tracks count too.
    pub fn media_in(&self, from: Time, to: Time) -> Vec<MediaId> {
        let mut found = Vec::new();
        self.timeline().media_in(from, to, &mut found);
        // With an object taken out or a larger picture, the video needs that file too, wherever the clip
        // shows it.
        let patches: Vec<MediaId> = self
            .all_clips()
            .filter(|c| c.source.media().is_some_and(|id| found.contains(&id)))
            .flat_map(|c| {
                let enhanced = self.upscale_of(c).map(|u| u.enhanced);
                self.removals_of(c).map(|r| r.patch).chain(enhanced)
            })
            .collect();
        for patch in patches {
            if !found.contains(&patch) {
                found.push(patch);
            }
        }
        found
    }

    /// The clips whose picture is drawn in `from..to` of the timeline, in timeline order, those inside
    /// a compound included when its own range shows them. As [`Self::media_in`], but without hidden
    /// tracks.
    pub fn visible_clips_in(&self, from: Time, to: Time) -> Vec<&Clip> {
        let mut found = Vec::new();
        self.timeline().clips_in(from, to, false, &mut |clip| {
            if clip.visual.is_some() && clip.source.timeline().is_none() {
                found.push(clip);
            }
        });
        found
    }

    /// Every clip of the project, each compound followed by the clips inside it.
    pub fn all_clips(&self) -> impl Iterator<Item = &Clip> {
        self.clips().flat_map(Clip::with_nested)
    }

    /// The font families of the titles and captions, each once, sorted.
    pub fn font_families(&self) -> Vec<&str> {
        let mut families: Vec<&str> = self
            .all_clips()
            .filter_map(|clip| match &clip.source {
                ClipSource::Text { style, .. } => Some(style.font.family.as_str()),
                _ => None,
            })
            .collect();
        families.sort_unstable();
        families.dedup();
        families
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
    /// source range `[source_in, source_end)`. Regions of kind `face` (task 0775) also belong to
    /// photo clips (all faces of the photo) and to freeze frames (the faces seen at the frozen
    /// time); a face seen in one analysed frame only (found on a freeze frame) belongs to no video
    /// clip, since nothing says where it is in the other frames.
    pub fn regions_of_clip<'a>(
        &'a self,
        clip: &'a Clip,
    ) -> impl Iterator<Item = &'a crate::tracking::TrackedRegion> + 'a {
        use crate::media::MediaKind;
        use crate::tracking::{ANALYSIS_STEP, TrackedRegionKind};
        let kind = clip
            .source
            .media()
            .and_then(|id| self.media_asset(id))
            .map(|m| m.kind);
        self.tracked_regions.iter().filter(move |region| {
            if clip.source.media() != Some(region.media) {
                return false;
            }
            let face = region.kind == TrackedRegionKind::Face;
            let single = region.track.samples.len() == 1;
            let (first, last) = region.track.span();
            match (&clip.source, kind) {
                (ClipSource::Media { .. } | ClipSource::Freeze { .. }, Some(MediaKind::Image)) => {
                    face
                }
                (ClipSource::Media { loop_len: None, .. }, Some(MediaKind::Video)) => {
                    !(face && single)
                        && clip
                            .source_end()
                            .is_some_and(|to| first < to && last >= clip.source_in())
                }
                (ClipSource::Freeze { source_time, .. }, Some(MediaKind::Video)) if face => {
                    // One sample: seen on the grid point at or before the frozen time.
                    let half = Time::from_flicks(ANALYSIS_STEP.flicks() / 2);
                    let hold = if single { ANALYSIS_STEP } else { half };
                    first - half <= *source_time && *source_time <= last + hold
                }
                _ => false,
            }
        })
    }

    /// End of the last clip on any track.
    pub fn duration(&self) -> Time {
        self.timeline().duration()
    }

    /// The next free default name for a track of `kind`, e.g. "Video 2".
    pub fn next_track_name(&self, kind: TrackKind) -> String {
        self.timeline().next_track_name(kind)
    }
}

impl<'a> TimelineRef<'a> {
    /// [`Project::media_in`], adding to `found`.
    fn media_in(self, from: Time, to: Time, found: &mut Vec<MediaId>) {
        self.clips_in(from, to, true, &mut |clip| {
            if let Some(media) = clip.source.media()
                && !found.contains(&media)
            {
                found.push(media);
            }
        });
    }

    /// Hands `visit` every clip that is used in `from..to`, transition handles included, each compound
    /// before the clips its own range shows. `hidden`: also those of hidden tracks.
    fn clips_in(self, from: Time, to: Time, hidden: bool, visit: &mut dyn FnMut(&'a Clip)) {
        for track in self.tracks.iter().filter(|track| hidden || !track.hidden) {
            // How far the transition of the clip before reaches into the one after it.
            let mut lead = Time::ZERO;
            for clip in &track.clips {
                let tail = clip
                    .transition
                    .as_ref()
                    .map_or(Time::ZERO, |t| t.after_cut());
                let first = from.max(clip.start - lead);
                let last = to.min(clip.end() + tail) - Time(1);
                lead = clip
                    .transition
                    .as_ref()
                    .map_or(Time::ZERO, |t| t.before_cut());
                if first > last {
                    continue;
                }
                visit(clip);
                if let Some(timeline) = clip.source.timeline()
                    && let (Some(a), Some(b)) = (
                        clip.nested_frame_time(first, Time(1)),
                        clip.nested_frame_time(last, Time(1)),
                    )
                {
                    timeline
                        .view()
                        .clips_in(a.min(b), a.max(b) + Time(1), hidden, visit);
                }
            }
        }
    }

    /// [`Project::next_track_name`].
    pub(crate) fn next_track_name(self, kind: TrackKind) -> String {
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
