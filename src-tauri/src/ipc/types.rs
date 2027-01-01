//! Data shapes sent to the UI. These are views of the model, not the model itself: they contain
//! what the UI needs to draw and nothing that would tie the UI to internal structures.

use std::collections::BTreeMap;
use std::path::Path;

use app_core::command::HistoryLabel;
use app_core::effects::{
    AnimationSlot, EffectId, EffectKind, EffectRef, LocalizedText, PREVIEW_FRAMES, Package,
    ParamType, ParamUi, ParamUnit, ParamValue,
};
use app_core::footage_rate::FootageRates;
use app_core::media::{FilmstripLayout, HdrTransfer, MediaAsset};
use app_core::tracking::{TrackedRegionId, TrackedRegionKind};
use app_core::{
    AudioProps, CanvasBackground, Clip, ClipId, ClipSource, CurvePoint, Document, FrameRate,
    GroupId, LinkId, Marker, MediaId, MediaKind, MetadataIssue, Project, ProjectId,
    ProjectSettings, Rational, Rgba8, SpeedCurvePreset, Time, TimeRange, Track, TrackId, TrackKind,
    VisualProps,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::media_status::MediaStatuses;

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectState {
    /// Increases on every change and is never reset during the app session, not even when another
    /// project is opened or created. Keep the payload with the highest revision.
    pub revision: u64,
    pub project: ProjectView,
    pub history: HistoryState,
    /// Absolute path of the open project file; `None` for a new project that was never saved.
    pub file_path: Option<String>,
    /// Unsaved changes: the history moved since the last save or open, or a gesture is open.
    pub dirty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryState {
    pub can_undo: bool,
    pub can_redo: bool,
    /// Key of the entry `undo` would revert (e.g. `addTrack`). The UI translates it.
    pub undo_label: Option<HistoryLabel>,
    /// Key of the entry `redo` would re-apply. The UI translates it.
    pub redo_label: Option<HistoryLabel>,
    /// Every history entry, oldest first: the applied ones, then the undone ones `redo` can
    /// re-apply. At most `DEFAULT_HISTORY_LIMIT` (500); older entries are dropped. An open
    /// gesture is not an entry.
    pub entries: Vec<HistoryEntryView>,
    /// How many of `entries` are applied: 0 = the oldest state in the history, `entries.length`
    /// = nothing to redo. Pass a value in `0..=entries.length` to `jumpToHistory`.
    pub current: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntryView {
    /// Key of the edit (e.g. `addTrack`). The UI translates it.
    pub label: HistoryLabel,
}

/// An open compound clip, for the way back ("Main > Intro").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CompoundCrumb {
    pub clip: ClipId,
    pub name: String,
}

/// The project as the timeline shows it. While a compound clip is open (`openCompound`),
/// `duration`, `mainTrack`, `magnetic`, `markers` and `tracks` are the compound's own.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    pub id: ProjectId,
    pub name: String,
    pub settings: ProjectSettings,
    /// End of the last clip, in flicks.
    pub duration: Time,
    /// The compound clips opened one inside another, outermost first; empty = the main timeline.
    /// The clip ids are the path `openCompound` takes. Undo and redo change it too.
    pub open_compounds: Vec<CompoundCrumb>,
    /// What fills the canvas behind the main track.
    pub background: CanvasBackground,
    /// The magnetic main track (always a video track in `tracks`).
    pub main_track: TrackId,
    /// While on, the main track has no gaps.
    pub magnetic: bool,
    /// Timeline markers (F2.88), in time order.
    pub markers: Vec<Marker>,
    /// Top to bottom as shown in the timeline: overlay tracks (video, text), the main track, then
    /// audio tracks.
    pub tracks: Vec<TrackView>,
    /// Imported media in import order. The media panel sorts and filters its own view of it.
    pub media: Vec<MediaView>,
    /// Imported LUTs (task 0540 §B), in import order: the "LUTs in this project" list of the
    /// LUT picker. Unused entries are kept.
    pub luts: Vec<LutView>,
    /// Tracked objects (and faces) of the project's media (task 0766), in creation order. No
    /// samples cross IPC: the engine draws the box.
    pub tracked_regions: Vec<TrackedRegionView>,
    /// Linear gain of the whole mix, 0..=4 (1 = unchanged; F2.81). Set with `setMasterVolume`.
    pub master_volume: f32,
    /// The master true-peak limiter (−1 dBTP) is on (design `audio-polish.md` §3). Set with
    /// `setMasterLimiter`.
    pub master_limiter: bool,
    /// The YouTube title, description, hashtags and chapters. Set with `setProjectMetadata`.
    pub metadata: MetadataView,
    /// Most of the footage has this rate and it does not suit `settings.frameRate`, so motion looks
    /// uneven (design `project-lifecycle.md` §12); `None` when all is well. Of the whole project, also
    /// while a compound clip is open.
    pub frame_rate_mismatch: Option<FrameRate>,
}

/// The YouTube texts of the whole project, also while a compound clip is open (task 0990, design
/// `mcp-server.md` §6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MetadataView {
    pub title: String,
    pub description: String,
    /// Without the leading `#`.
    pub hashtags: Vec<String>,
    /// In time order.
    pub chapters: Vec<ChapterView>,
    /// The text for YouTube's description field: description, chapters and hashtags.
    pub upload_text: String,
    /// What YouTube would object to; never blocks an export.
    pub issues: Vec<MetadataIssue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ChapterView {
    pub start: Time,
    /// `start` as YouTube reads it: `01:05`, or `1:01:05` from an hour on.
    pub timestamp: String,
    pub title: String,
}

impl MetadataView {
    /// `root` is the whole project, not an open compound clip.
    pub fn new(root: &Project) -> Self {
        let metadata = &root.metadata;
        Self {
            title: metadata.title.clone(),
            description: metadata.description.clone(),
            hashtags: metadata.hashtags.clone(),
            chapters: metadata
                .chapters
                .iter()
                .map(|chapter| ChapterView {
                    start: chapter.start,
                    timestamp: chapter.timestamp(),
                    title: chapter.title.clone(),
                })
                .collect(),
            upload_text: metadata.upload_text(),
            issues: metadata.issues(root.duration()),
        }
    }
}

/// A stored tracked region (design `region-tracking.md` §4.1).
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TrackedRegionView {
    pub id: TrackedRegionId,
    pub media: MediaId,
    pub kind: TrackedRegionKind,
    pub number: u32,
    /// `None`: the UI shows its own "Object {number}" / "Face {number}".
    pub name: Option<String>,
    /// Media-time span of the samples (flicks): the first and last tracked frame.
    pub start: Time,
    pub end: Time,
}

impl TrackedRegionView {
    fn new(region: &app_core::tracking::TrackedRegion) -> Self {
        let (start, end) = region.track.span();
        Self {
            id: region.id,
            media: region.media,
            kind: region.kind,
            number: region.number,
            name: region.name.clone(),
            start,
            end,
        }
    }
}

/// An object taken out of a clip's video (design `object-removal.md` §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ClipRemovalView {
    pub id: app_core::ObjectRemovalId,
    /// The tracked object it was made from; it may be gone.
    pub region: TrackedRegionId,
    pub number: u32,
    /// `None`: the UI shows its own "Object {number}".
    pub name: Option<String>,
    /// The clip shows the video without the object (`showObjectRemoval`).
    pub shown: bool,
    /// It reaches everything the clip shows. After a longer trim it does not: remove again.
    pub complete: bool,
}

impl ClipRemovalView {
    fn all(project: &Project, clip: &Clip) -> Vec<Self> {
        let used = clip.source_in()..clip.source_end().unwrap_or(clip.source_in());
        let found = project.removals_for(clip);
        found
            .into_iter()
            .map(|(removal, shown)| {
                // Outside the time in which the object was tracked there is nothing to take out.
                let region = project
                    .tracked_regions
                    .iter()
                    .find(|r| r.id == removal.region);
                let (first, last) = match region {
                    Some(region) => {
                        let (first, last) = region.track.span();
                        (first.max(used.start), last.min(used.end))
                    }
                    None => (used.start, used.end),
                };
                Self {
                    id: removal.id,
                    region: removal.region,
                    number: removal.number,
                    name: removal.name.clone(),
                    shown,
                    complete: removal.start <= first && removal.end >= last,
                }
            })
            .collect()
    }
}

/// The larger picture of a clip's video (design `video-upscaling.md` §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ClipUpscaleView {
    pub id: app_core::UpscaleId,
    /// The clip shows it (`showUpscale`).
    pub shown: bool,
    /// It reaches everything the clip shows. After a longer trim it does not: upscale again.
    pub complete: bool,
}

impl ClipUpscaleView {
    /// The one shown, else the newest that touches what the clip uses.
    pub(crate) fn of(project: &Project, clip: &Clip) -> Option<Self> {
        /// A video may begin or end a few frames beside its sound.
        const SLACK: Time = Time::from_flicks(app_core::FLICKS_PER_SECOND / 10);
        let (upscale, shown) = project.upscale_for(clip)?;
        let used = clip.source_in()..clip.source_end().unwrap_or(clip.source_in());
        Some(Self {
            id: upscale.id,
            shown,
            complete: upscale.start <= used.start + SLACK && upscale.end + SLACK >= used.end,
        })
    }
}

/// What a video can be made into (design `video-upscaling.md` §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpscaleOfferView {
    /// The new size, upright.
    pub width: u32,
    pub height: u32,
    /// Estimated size of the file per minute of video.
    pub bytes_per_minute: u32,
}

impl UpscaleOfferView {
    pub(crate) fn of(asset: &MediaAsset) -> Option<Self> {
        let offer = engine::media::upscaled::offer(&asset.info)?;
        let (width, height) = offer.size;
        let turned = asset
            .info
            .video
            .as_ref()
            .is_some_and(|v| v.rotation.swaps_axes());
        let (width, height) = if turned {
            (height, width)
        } else {
            (width, height)
        };
        Some(Self {
            width,
            height,
            bytes_per_minute: u32::try_from(offer.bytes_per_minute).unwrap_or(u32::MAX),
        })
    }
}

/// An imported `.cube` LUT of the project.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LutView {
    pub id: app_core::LutId,
    /// The file stem at import.
    pub name: String,
    /// The absolute path of the file.
    pub path: String,
    /// The file is missing or does not parse: `adjust` renders without it. Offer "Locate…"
    /// (`relinkLut`).
    pub missing: bool,
}

/// One filter, adjustment or effect on a clip, as stored, plus whether its package is installed.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EffectInstanceView {
    pub id: app_core::effects::EffectInstanceId,
    pub effect: EffectRef,
    /// The eye toggle; a disabled instance renders as if it were absent.
    pub enabled: bool,
    /// Intensity `0..=1` (keyframes included); ignored by packages without `mix` (`adjust`).
    pub mix: app_core::Animated<f32>,
    /// Only the values that differ from the manifest defaults; absent = default.
    pub params: BTreeMap<String, app_core::Animated<ParamValue>>,
    /// The imported LUT of an `adjust` instance.
    pub lut: Option<app_core::LutId>,
    /// The tracked region a `privacy-blur` was made from (it may have been deleted since).
    pub region: Option<TrackedRegionId>,
    /// The package is not installed, or only an older version is: the instance is skipped when
    /// rendering and kept in the project.
    pub missing: bool,
}

impl EffectInstanceView {
    fn new(
        instance: &app_core::effects::EffectInstance,
        catalog: &app_core::effects::EffectCatalog,
    ) -> Self {
        Self {
            id: instance.id,
            effect: instance.effect.clone(),
            enabled: instance.enabled,
            mix: instance.mix.clone(),
            params: instance.params.clone(),
            lut: instance.lut,
            region: instance.region,
            missing: catalog.check_instance(instance).is_err(),
        }
    }
}

/// The transition from a clip into the next clip of its track (task 0550, design `effects.md`
/// §4.5), as stored, plus whether its package is installed.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TransitionView {
    /// A package of kind `transition`.
    pub effect: EffectRef,
    /// The whole window, centred on the cut: `floor(duration / 2)` before it (inside this clip),
    /// the rest after it (inside the next clip).
    pub duration: Time,
    /// Only the values that differ from the manifest defaults; absent = default.
    pub params: BTreeMap<String, ParamValue>,
    /// The package is not installed, not a transition, or only an older version is, or a stored
    /// value no longer fits: the cut renders as a plain cut and the transition is kept.
    pub missing: bool,
}

impl TransitionView {
    fn new(transition: &app_core::Transition, catalog: &app_core::effects::EffectCatalog) -> Self {
        let is_transition = catalog
            .get(&transition.effect.id)
            .is_some_and(|m| m.kind == EffectKind::Transition);
        Self {
            effect: transition.effect.clone(),
            duration: transition.duration,
            params: transition.params.clone(),
            missing: !is_transition
                || catalog
                    .check(&transition.effect, &transition.params)
                    .is_err(),
        }
    }
}

/// How much media a video-track clip has beyond its edges, in timeline flicks (its speed
/// applied): what a transition can show of it before its start and after its end (design
/// `effects.md` §4.5). Where a transition's half is longer, the renderer holds the edge frame:
/// draw that part hatched. Images, colour cards and freeze frames have unlimited handles
/// (`MAX_IPC_FLICKS`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Handles {
    /// Media available before the clip's start.
    pub before: Time,
    /// Media available after the clip's end.
    pub after: Time,
}

impl Handles {
    /// The handles of `clip` on a track of `kind`: `None` off video tracks.
    fn of(clip: &Clip, kind: TrackKind, project: &Project) -> Option<Self> {
        if kind != TrackKind::Video {
            return None;
        }
        let unlimited = Time::from_flicks(app_core::MAX_IPC_FLICKS);
        let asset = clip.source.media().and_then(|id| project.media_asset(id));
        let (before, after) = match (&clip.source, asset) {
            (ClipSource::Media { .. }, Some(asset)) if asset.kind != MediaKind::Image => {
                // An unknown length: only the used range is known to exist.
                let len = asset
                    .info
                    .duration
                    .or_else(|| clip.source_end())
                    .unwrap_or(Time::ZERO);
                clip.extend_room(len)
            }
            (ClipSource::Compound { timeline, .. }, _) => {
                clip.extend_room(timeline.view().duration())
            }
            _ => (unlimited, unlimited),
        };
        Some(Self {
            before: before.min(unlimited),
            after: after.min(unlimited),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TrackView {
    pub id: TrackId,
    pub kind: TrackKind,
    pub name: String,
    pub muted: bool,
    pub hidden: bool,
    pub locked: bool,
    /// Linear gain of every voice of the track, 0..=4 (1 = unchanged; F2.81). Meaningful on
    /// tracks that can sound. Set with `setTrackVolume`.
    pub volume: f32,
    /// Pan, equaliser, compressor and ducking (F3.16, F3.24). Set with `setTrackAudio`.
    pub audio: app_core::TrackAudio,
    pub clips: Vec<ClipView>,
}

impl TrackView {
    fn new(track: &Track, project: &Project, catalog: &app_core::effects::EffectCatalog) -> Self {
        Self {
            id: track.id,
            kind: track.kind,
            name: track.name.clone(),
            muted: track.muted,
            hidden: track.hidden,
            locked: track.locked,
            volume: track.volume,
            audio: track.audio,
            clips: track
                .clips
                .iter()
                .map(|c| ClipView::new(c, track.kind, project, catalog))
                .collect(),
        }
    }
}

/// A clip's animatable properties at one time (`evaluateClip`), clamped as the renderer and
/// the mixer use them.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ClipValues {
    /// Position, scale, rotation, opacity and crop; present on clips of video and text tracks.
    pub visual: Option<app_core::VisualValues>,
    /// Linear gain; present on clips that make sound.
    pub volume: Option<f32>,
    /// Every effect instance of the clip, in stack order: `mix` and every parameter (defaults
    /// filled in, numbers clamped to the manifest range).
    pub effects: Vec<app_core::effects::EffectValues>,
}

/// What a clip shows or plays: [`ClipSource`] for the UI, without the raw speed curve (the UI
/// gets that ready to draw). Exported to TypeScript as `ClipSource`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[serde(rename = "ClipSource")]
pub enum ClipSourceView {
    /// A video, audio or image file. `sourceIn` is the lowest media time of the used source range
    /// (always 0 for images); the range ends at `ClipView.sourceEnd`.
    #[serde(rename_all = "camelCase")]
    Media {
        media: MediaId,
        source_in: Time,
        /// Playback speed; always 100 on image media, on looping stills and with a speed curve.
        speed: app_core::Speed,
        /// Plays the used source range backwards. Always false on image media and on looping
        /// stills.
        reverse: bool,
        /// Animated stills only: one loop of the source, in media time. The clip repeats
        /// `0..loopLen` for its whole (freely trimmable) length; `sourceIn` is the phase.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        loop_len: Option<Time>,
    },
    /// A still of video `media` at media time `sourceTime` (freeze frame, F1.82). Video tracks
    /// only; no audio.
    #[serde(rename_all = "camelCase")]
    Freeze { media: MediaId, source_time: Time },
    /// A solid colour card.
    Color { color: Rgba8 },
    /// A title or a caption. `content` is the text as typed; line breaks are `'\n'`.
    Text {
        content: String,
        style: app_core::text::TextStyle,
        /// Word timings (captions); empty for titles and for captions without timings.
        words: Vec<app_core::captions::CaptionWord>,
        /// Rich-text overrides on byte ranges of `content` (F2.14); absent for plain text.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spans: Vec<app_core::text::TextSpan>,
    },
    /// An adjustment segment: draws nothing itself; its clip's `effects` run over the canvas
    /// composited below it. Adjustment tracks only.
    Adjustment {},
    /// A vector shape. Video tracks only; no audio.
    Shape { style: app_core::shape::ShapeStyle },
    /// Clips combined into one (F2.90); the clips inside are not sent here. Timed like media, with
    /// the time inside as the source time. Video tracks only, always with `visual` and `audio`.
    #[serde(rename_all = "camelCase")]
    Compound {
        source_in: Time,
        /// Always 100 with a speed curve (`ClipView.speedCurve`).
        speed: app_core::Speed,
        reverse: bool,
        /// End of the last clip inside: the limit for trims. The clip may show more, which is empty.
        content_duration: Time,
        /// How many clips are directly inside.
        clip_count: u32,
    },
}

impl ClipSourceView {
    fn of(source: &ClipSource) -> Self {
        match source {
            ClipSource::Media {
                media,
                source_in,
                speed,
                reverse,
                loop_len,
                curve: _,
            } => Self::Media {
                media: *media,
                source_in: *source_in,
                speed: *speed,
                reverse: *reverse,
                loop_len: *loop_len,
            },
            ClipSource::Freeze { media, source_time } => Self::Freeze {
                media: *media,
                source_time: *source_time,
            },
            ClipSource::Color { color } => Self::Color { color: *color },
            ClipSource::Text {
                content,
                style,
                words,
                spans,
            } => Self::Text {
                content: content.clone(),
                style: style.clone(),
                words: words.clone(),
                spans: spans.clone(),
            },
            ClipSource::Adjustment {} => Self::Adjustment {},
            ClipSource::Shape { style } => Self::Shape { style: *style },
            ClipSource::Compound {
                timeline,
                source_in,
                speed,
                reverse,
                curve: _,
            } => Self::Compound {
                source_in: *source_in,
                speed: *speed,
                reverse: *reverse,
                content_duration: timeline.view().duration(),
                clip_count: u32::try_from(timeline.view().clips().count()).unwrap_or(u32::MAX),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ClipView {
    pub id: ClipId,
    pub name: String,
    pub start: Time,
    pub duration: Time,
    /// Media (with `sourceIn`, `speed` in percent and `reverse`), freeze frame (`sourceTime`),
    /// colour or text.
    pub source: ClipSourceView,
    /// Clips with the same link move, trim, split and delete together.
    pub link: Option<LinkId>,
    /// Clips with the same group select, move, delete and copy together (F2.91); `None` = in no
    /// group.
    pub group: Option<GroupId>,
    /// Present on clips of video and text tracks.
    pub visual: Option<VisualProps>,
    /// Present on clips that make sound.
    pub audio: Option<AudioProps>,
    /// Label colour (F2.92); `None` = the track's default.
    pub color: Option<Rgba8>,
    /// Clip markers (F2.89), as offsets from the clip's start, in time order.
    pub markers: Vec<Marker>,
    /// In, out and combo animations (F2.48-F2.52); empty when the clip has none.
    pub animations: app_core::effects::ClipAnimations,
    /// Filters, `adjust` and effects, in render order (task 0540); empty when the clip has none.
    pub effects: Vec<EffectInstanceView>,
    /// The transition into the next clip of the track (task 0550); `None` when the cut after
    /// this clip is a plain cut (or there is no cut).
    pub transition: Option<TransitionView>,
    /// Media beyond the clip's edges, for the hatched no-handle band of a transition; present
    /// on clips of video tracks.
    pub handles: Option<Handles>,
    /// Length of the clip's media or of a compound's content, for trim limits; `None` for images,
    /// colour and text clips.
    /// Freeze frames report their video's length.
    pub source_duration: Option<Time>,
    /// End (exclusive) of the source range a video, audio or compound clip uses: it plays
    /// `sourceIn` up to here at its speed, or from here down to `sourceIn` when reversed. Draw
    /// filmstrips and waveforms over this range. `None` for freeze, colour and text clips.
    pub source_end: Option<Time>,
    /// Tracked regions of the clip's media inside its used source range (task 0766), in
    /// creation order; empty for every clip that is not a video media clip.
    pub tracked_regions: Vec<TrackedRegionId>,
    /// The objects that were taken out of what the clip shows (F4.03), or can be again without a new
    /// run; one per tracked object.
    pub removals: Vec<ClipRemovalView>,
    /// The larger picture the clip shows, or can show without a new run (F4.05).
    pub upscale: Option<ClipUpscaleView>,
    /// The camera's motion is known for everything the clip shows, so `setStabilization` can turn
    /// stabilisation on without an analysis.
    pub motion_covered: bool,
    /// The speed curve of a video, audio or compound clip (F2.95); absent for a constant speed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_curve: Option<SpeedCurveView>,
}

/// A clip's speed curve, as the clip shows it now (after splits and trims).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SpeedCurveView {
    /// The curve over the clip, for the editor: valid `custom` points of `setSpeedCurve`.
    pub points: Vec<CurvePoint>,
    /// The way from clip offsets to media times, for drawing filmstrips and waveforms:
    /// interpolate linearly between entries. `offset` ascends from 0 to the clip's duration;
    /// `source` ascends inside `sourceIn..=sourceEnd`, or descends when the clip is reversed.
    pub map: Vec<CurveMapPoint>,
}

/// One entry of [`SpeedCurveView::map`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CurveMapPoint {
    /// From the clip's start.
    pub offset: Time,
    /// Media time shown there.
    pub source: Time,
}

impl SpeedCurveView {
    /// Map entries per piece between two curve points: a waveform is off by at most 1/256 of the
    /// speed change over the piece.
    const STEPS: i64 = 8;

    fn of(clip: &Clip) -> Option<Self> {
        let curve = clip.curve()?;
        let (first, last) = (clip.source_in(), clip.source_end()?);
        let entry = |offset: Time| CurveMapPoint {
            offset,
            source: clip.content_at(clip.start + offset).clamp(first, last),
        };
        let inside = curve
            .points
            .iter()
            .map(|p| p.at - curve.offset)
            .filter(|&o| o > Time::ZERO && o < clip.duration);
        let mut map = vec![entry(Time::ZERO)];
        let mut from = Time::ZERO;
        for to in inside.chain([clip.duration]) {
            let length = i128::from((to - from).flicks());
            for step in 1..=Self::STEPS {
                let part = (length * i128::from(step) / i128::from(Self::STEPS)) as i64;
                // A piece shorter than eight flicks has fewer entries.
                if map[map.len() - 1].offset < from + Time(part) {
                    map.push(entry(from + Time(part)));
                }
            }
            from = to;
        }
        Some(Self {
            points: curve.window_points(clip.duration),
            map,
        })
    }
}

/// A built-in speed curve and its shape (the constant `SPEED_CURVE_PRESETS`).
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SpeedCurvePresetShape {
    pub preset: SpeedCurvePreset,
    pub points: Vec<CurvePoint>,
}

/// Every preset, in the order the UI lists them.
pub fn speed_curve_presets() -> Vec<SpeedCurvePresetShape> {
    SpeedCurvePreset::ALL
        .into_iter()
        .map(|preset| SpeedCurvePresetShape {
            preset,
            points: preset.points(),
        })
        .collect()
}

impl ClipView {
    pub(crate) fn new(
        clip: &Clip,
        kind: TrackKind,
        project: &Project,
        catalog: &app_core::effects::EffectCatalog,
    ) -> Self {
        Self {
            id: clip.id,
            name: clip.name.clone(),
            start: clip.start,
            duration: clip.duration,
            source: ClipSourceView::of(&clip.source),
            link: clip.link,
            group: clip.group,
            visual: clip.visual.clone(),
            audio: clip.audio.clone(),
            color: clip.color,
            markers: clip.markers.clone(),
            animations: clip.animations.clone(),
            effects: clip
                .effects
                .iter()
                .map(|e| EffectInstanceView::new(e, catalog))
                .collect(),
            transition: clip
                .transition
                .as_ref()
                .map(|t| TransitionView::new(t, catalog)),
            handles: Handles::of(clip, kind, project),
            source_duration: match clip.source.media() {
                Some(id) => project.media_asset(id).and_then(|m| m.info.duration),
                None => project.source_length(clip),
            },
            source_end: clip.source_end(),
            tracked_regions: project.regions_of_clip(clip).map(|r| r.id).collect(),
            removals: ClipRemovalView::all(project, clip),
            upscale: ClipUpscaleView::of(project, clip),
            motion_covered: project.motion_covered(clip),
            speed_curve: SpeedCurveView::of(clip),
        }
    }
}

impl ProjectState {
    /// The view of `doc` at the session-wide `revision` (owned by `AppState`), opened from or last
    /// saved to `file_path`.
    /// `statuses` is the session's media status (design §6.6).
    pub fn new(
        doc: &Document,
        revision: u64,
        file_path: Option<&Path>,
        dirty: bool,
        statuses: &MediaStatuses,
        catalog: &app_core::effects::EffectCatalog,
        luts: &engine::render::LutStore,
    ) -> Self {
        let project = doc.project();
        let path = doc.open_path();
        Self {
            revision,
            project: ProjectView {
                id: project.id,
                name: project.name.clone(),
                settings: project.settings,
                duration: project.duration(),
                background: project.background.clone(),
                open_compounds: (1..=path.len())
                    .filter_map(|depth| doc.root().compound_at(&path[..depth]))
                    .map(|clip| CompoundCrumb {
                        clip: clip.id,
                        name: clip.name.clone(),
                    })
                    .collect(),
                main_track: project.main_track,
                magnetic: project.magnetic,
                markers: project.markers.clone(),
                tracks: project
                    .tracks
                    .iter()
                    .map(|t| TrackView::new(t, project, catalog))
                    .collect(),
                tracked_regions: project
                    .tracked_regions
                    .iter()
                    .map(TrackedRegionView::new)
                    .collect(),
                master_volume: project.master_volume,
                master_limiter: project.master_limiter,
                metadata: MetadataView::new(doc.root()),
                frame_rate_mismatch: FootageRates::of(doc.root())
                    .mismatch(project.settings.frame_rate),
                luts: project
                    .luts
                    .iter()
                    .map(|l| LutView {
                        id: l.id,
                        name: l.name.clone(),
                        path: l.path.absolute.clone(),
                        missing: !luts.contains(l.id),
                    })
                    .collect(),
                media: {
                    let mut used_by: std::collections::HashMap<MediaId, u32> =
                        std::collections::HashMap::new();
                    // Everywhere in the project, not only in the open compound.
                    for media in doc.root().all_clips().filter_map(|c| c.source.media()) {
                        *used_by.entry(media).or_default() += 1;
                    }
                    project
                        .media
                        .iter()
                        .map(|m| {
                            MediaView::new(
                                m,
                                statuses.get(m),
                                used_by.get(&m.id).copied().unwrap_or(0),
                                project.is_patch(m.id),
                            )
                        })
                        .collect()
                },
            },
            history: HistoryState {
                can_undo: doc.can_undo(),
                can_redo: doc.can_redo(),
                undo_label: doc.undo_label(),
                redo_label: doc.redo_label(),
                entries: doc
                    .history_labels()
                    .map(|label| HistoryEntryView { label })
                    .collect(),
                // Capped by `DEFAULT_HISTORY_LIMIT`, far below `u32::MAX`.
                current: u32::try_from(doc.history_cursor()).unwrap_or(u32::MAX),
            },
            file_path: file_path.map(|p| p.to_string_lossy().into_owned()),
            dirty,
        }
    }
}

/// An autosave left by an instance that did not exit cleanly, offered for restore at startup.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryEntry {
    /// Session id of the crashed instance; pass it to `restoreRecovery` / `discardRecovery`.
    pub id: Uuid,
    /// The project's name (model data, not translated).
    pub project_name: String,
    /// The project's file at the time of the autosave; `None` = never saved.
    pub file_path: Option<String>,
    /// When the autosave was taken, in Unix milliseconds. The UI formats it.
    pub saved_at_ms: i64,
}

impl From<crate::recovery::Entry> for RecoveryEntry {
    fn from(entry: crate::recovery::Entry) -> Self {
        Self {
            id: entry.id,
            project_name: entry.project_name,
            file_path: entry.file_path.map(|p| p.to_string_lossy().into_owned()),
            saved_at_ms: entry.saved_at_ms,
        }
    }
}

/// A project on the home screen's recent list, newest first (design `home-screen.md` §5).
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecentProject {
    /// Absolute path of the project file; pass it back to the recent-project commands.
    pub path: String,
    /// The project's name at the last open or save (model data, not translated).
    pub name: String,
    /// The project's duration at that time, flicks.
    pub duration: Time,
    /// Unix milliseconds of the last open, save or duplicate by this app.
    pub opened_at_ms: i64,
    /// The file's modification time in Unix milliseconds; `null` = the file is missing or
    /// unreachable (show it as missing, offer only `removeRecentProject`).
    pub modified_ms: Option<i64>,
    /// The cover's id for `media://cover/<hash>` (404 = show a placeholder): the cover of the
    /// project's last export with a cover if there was one, else the content hash of its
    /// automatic cover.
    pub cover: Option<String>,
}

impl From<crate::recent::Listed> for RecentProject {
    fn from(listed: crate::recent::Listed) -> Self {
        let entry = listed.entry;
        Self {
            path: entry.path,
            name: entry.name,
            duration: entry.duration,
            opened_at_ms: entry.opened_at_ms,
            modified_ms: listed.modified_ms,
            cover: entry.custom_cover.or(entry.cover),
        }
    }
}

/// One imported media item as the media panel shows it. No fingerprint, size or mtime crosses
/// IPC (design §4).
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MediaView {
    pub id: MediaId,
    pub kind: MediaKind,
    pub file_name: String,
    /// Absolute path, for the list view and tooltips.
    pub path: String,
    /// `None` for images.
    pub duration: Option<Time>,
    /// The upright picture size on screen (after rotation and pixel aspect); `None` for audio.
    pub display_width: Option<u32>,
    pub display_height: Option<u32>,
    /// Source frame rate, informational; `None` for audio and images.
    pub frame_rate: Option<Rational>,
    pub video_codec: Option<String>,
    /// HDR badge; `dolbyVisionOnly` gets a warning (its colours will be wrong).
    pub hdr: Option<HdrTransfer>,
    /// The default audio stream; `None` without audio.
    pub audio: Option<AudioSummary>,
    /// Whether the file is reachable and unchanged. Session state: `online` until the background
    /// check after open says otherwise; it changes at runtime when a file disappears, and after a
    /// relink.
    pub status: MediaStatus,
    /// How many clips of the whole project reference this media, inside compounds too (the "used
    /// in timeline" badge).
    pub used_by: u32,
    /// Append as `?v=` to every `media://` URL of this item. Opaque; it changes whenever a relink
    /// changes the file's path or content, so the UI fetches the previews again (also after an
    /// item that was offline is relinked to its own content at a new place).
    pub preview_version: String,
    /// The filmstrip of a video (hover-scrub tiles at `media://…/filmstrip/<id>?tile=<n>`);
    /// `None` for audio and images.
    pub filmstrip: Option<FilmstripLayout>,
    /// An animated still (GIF, APNG, animated WebP): its clips loop (F2.73/F2.74).
    pub animated: bool,
    /// The new pixels of a removed object, made by the app: not for the media panel. Its file can go
    /// offline like any other.
    pub patch: bool,
    /// What `startUpscale` would make of it; `None` for media that cannot be made larger.
    pub upscale: Option<UpscaleOfferView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AudioSummary {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u16,
    /// Number of audio streams in the file (OBS-style recordings have several).
    pub stream_count: u32,
}

/// Whether the media file is reachable. Session state, not saved (design §6.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum MediaStatus {
    Online,
    /// The file is missing (or its drive is not reachable): relink it.
    Offline,
    /// The file at the path has other content than when it was imported or relinked; relink to
    /// the file "as it is now" (`allowMismatch`) or to the original.
    Changed,
}

impl MediaView {
    /// The view of `asset`, used by `used_by` clips.
    pub fn new(asset: &MediaAsset, status: MediaStatus, used_by: u32, patch: bool) -> Self {
        let video = asset.info.video.as_ref();
        let display = video.map(|v| v.display_size());
        Self {
            id: asset.id,
            kind: asset.kind,
            file_name: asset.file_name().to_owned(),
            path: asset.path.absolute.clone(),
            duration: asset.info.duration,
            display_width: display.map(|(w, _)| w),
            display_height: display.map(|(_, h)| h),
            frame_rate: video.and_then(|v| v.frame_rate),
            video_codec: video.map(|v| v.codec.clone()),
            hdr: video.and_then(|v| v.hdr).map(|h| h.transfer),
            audio: asset.info.audio.first().map(|a| AudioSummary {
                codec: a.codec.clone(),
                sample_rate: a.sample_rate,
                channels: a.channels,
                stream_count: asset.info.audio.len() as u32,
            }),
            status,
            used_by,
            preview_version: crate::previews::preview_version(asset),
            filmstrip: FilmstripLayout::of(asset),
            animated: asset.info.animated,
            patch,
            upscale: UpscaleOfferView::of(asset).filter(|_| !patch),
        }
    }
}

/// Identifies a background job (import, later previews, export). UUID v7.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(transparent)]
pub struct JobId(pub Uuid);

impl JobId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

/// What a job is for (design `performance.md` §3.1); a stable key. Unlike [`JobStage`] it never
/// changes while the job runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum JobKind {
    Import,
    MediaCheck,
    Previews,
    Relink,
    ExtractAudio,
    Voiceover,
    Loudness,
    /// Bringing the timeline or clips to a loudness target.
    LoudnessNormalization,
    /// Learning the background noise of clips.
    NoiseReduction,
    Transcription,
    /// Measuring the loudness of a track's speech to find its pauses.
    SilenceAnalysis,
    /// Finding the beats of a clip's music.
    BeatDetection,
    /// Finding where clips lie in time from their sound.
    AudioSync,
    /// Reading titles or captions aloud.
    TextToSpeech,
    FaceBlur,
    ObjectTracking,
    /// Taking a tracked object out of a clip's video.
    ObjectRemoval,
    /// Looking through the media so that it can be searched by content.
    ContentIndex,
    /// Splitting a clip where its video cuts to another scene.
    SceneDetection,
    /// Measuring the camera's motion in a clip to steady it.
    Stabilization,
    /// Moving clips inside a canvas of another ratio so that their subject stays in view.
    AutoReframe,
    /// Looking for frames that make a good cover.
    CoverSuggestion,
    /// Looking for the best parts of a clip, or adding the chosen ones.
    Highlights,
    /// Looking through media for a first cut to a song.
    AutoEdit,
    /// Cutting people or an object out of clips.
    Cutout,
    /// Making a clip's video twice as large.
    Upscale,
    /// Finding the faces of clips and their parts, for retouching.
    FaceAnalysis,
    Export,
    EncoderProbe,
    /// Making a smaller copy of heavy media for the preview.
    Proxy,
    /// Rendering heavy timeline parts ahead for the preview.
    RenderCache,
    /// Collecting the project and its files into one folder.
    Archive,
}

/// Where a listed job is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum JobState {
    /// Waits for a free worker, or for playback, edits or an export to end.
    Queued,
    Running,
    /// Started, and waits for playback, edits, a recording or an export to end.
    Paused,
}

/// One row of [`JobList`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct JobSummary {
    pub id: JobId,
    pub kind: JobKind,
    pub stage: JobStage,
    pub state: JobState,
    /// 0..=1 when the list was made; newer values come as `jobProgress`. `None` while the amount
    /// of work is not known.
    pub progress: Option<f32>,
    /// What the job works on, e.g. a file name. Data, not UI text.
    pub subject: Option<String>,
}

/// The unfinished jobs in start order (`listJobs`, `jobsChanged`). Media checks and the encoder
/// probe are left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct JobList {
    /// Grows with every change except progress. Ignore a list older than the one you have.
    pub revision: u32,
    pub jobs: Vec<JobSummary>,
}

/// The proxies of the open project's media (`getProxyStates`, `proxyStatesChanged`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProxyStates {
    /// Grows with every change. Ignore states older than the ones you have.
    pub revision: u32,
    /// Every media item of the project, in its order.
    pub media: Vec<MediaProxy>,
}

/// One item of [`ProxyStates`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MediaProxy {
    pub id: MediaId,
    pub state: ProxyState,
}

/// Whether a media item has a smaller copy for the preview (design `performance.md` §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ProxyState {
    /// Cannot have one: not a video, video with alpha or RGB, or its file is offline or changed.
    NotEligible,
    None,
    Queued,
    /// Being made (also while paused); progress comes with its job.
    Generating,
    /// On disk. The preview reads it while `useProxies` is on.
    Ready,
    /// Could not be made or read. `generateProxies` tries again.
    Failed,
}

/// The heavy parts of the open timeline and whether the preview has them rendered
/// (`getRenderCache`, `renderCacheChanged`; design `performance.md` §4.4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RenderCacheView {
    /// The `ProjectState.revision` it was computed for. While the project has a newer one, the
    /// ranges may be out of date: the new timeline is looked at about 1 s after the last edit.
    /// 0 before the first look.
    pub project_revision: u64,
    /// In time order, never overlapping; neighbours in the same state are one range. Empty when
    /// nothing is heavy. Times are of the open timeline (inside an open compound clip: its own).
    pub ranges: Vec<RenderCacheRange>,
}

/// One stretch of [`RenderCacheView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RenderCacheRange {
    pub start: Time,
    pub end: Time,
    pub state: RenderCacheState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum RenderCacheState {
    /// Heavy and not rendered: playback may drop frames here.
    Needed,
    /// Being rendered now (also while its job is paused).
    Rendering,
    /// Playback shows the rendered file.
    Ready,
}

/// What a job is doing; a stable key the UI translates (ADR-0003 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum JobStage {
    /// Reading and probing media files (import).
    Probing,
    /// Making posters, waveforms and filmstrips in the background (after import and open).
    GeneratingPreviews,
    /// Checking in the background that every media file is still there and unchanged (after
    /// open and restore).
    CheckingMedia,
    /// Looking for missing media files in a folder (`relinkMediaFolder`).
    SearchingFolder,
    /// Test-encoding with each export encoder, once per session (`getExportCapabilities`).
    ProbingEncoders,
    /// Export: opening the encoder, the renderer and the output file. No progress value.
    ExportPreparing,
    /// Export: rendering and encoding frames; progress is frames done / frames.
    ExportEncoding,
    /// Export: flushing the encoders, finishing the MP4 and renaming it. No progress value.
    ExportFinalizing,
    /// Downloading models (transcription, search by content, cutouts); progress is bytes done / size
    /// of all.
    DownloadingModel,
    /// Writing a media item's or the timeline's sound: extract audio (frames written / frames of
    /// all items) or the transcription mixdown to 16 kHz mono (samples done / samples).
    ExtractingAudio,
    /// Transcription: speech-to-text; progress is whisper's percentage.
    Transcribing,
    /// Face blur: decoding the clip's frames and finding faces; progress is analysed grid frames
    /// done / total (frames found in the cache count as done at once). Retouching
    /// (`startFaceAnalysis`): frames looked at / all that were missing.
    DetectingFaces,
    /// Object tracking: frames followed / frames of the clip's used range (both directions; a
    /// direction that lost the object counts its remaining frames as done).
    TrackingObject,
    /// Object removal (`startObjectRemoval`): frames of its three passes done / all.
    RemovingObject,
    /// Making a video larger (`startUpscale`): media time done / the range worked on.
    Upscaling,
    /// Looking through the media (`startContentIndexing`): pictures done / all.
    IndexingContent,
    /// Scene cuts of a clip (`startSceneDetection`): media time looked at / the clip's.
    DetectingScenes,
    /// The camera's motion in a clip (`startStabilization`): media time measured / to measure.
    AnalyzingMotion,
    /// Faces and scenes for `startAutoReframe`: media time looked at / that of all clips.
    FindingSubject,
    /// Cover suggestions (`suggestCovers`): frames looked at / all.
    ChoosingCover,
    /// The analyses of `startHighlightAnalysis` and `startAutoEditAnalysis`: sound, pictures, cuts.
    RatingMoments,
    /// Cutouts (`startCutout`): frames cut out / all that were missing.
    CuttingOut,
    /// Measuring loudness: of the whole timeline (`measureLoudness`, samples done / samples), or
    /// before normalising (`normalizeLoudness`, `normalizeClips`; may jump to its end).
    MeasuringLoudness,
    /// Learning the background noise of clips (`reduceNoise`).
    AnalysingNoise,
    /// Measuring the loudness of a track's speech (`startSilenceAnalysis`): samples done / samples.
    AnalysingSpeech,
    /// Finding the beats of a clip (`startBeatDetection`): samples done / samples.
    DetectingBeats,
    /// Listening to clips and comparing them (`startAudioSync`): samples done / samples.
    ComparingSounds,
    /// Reading titles or captions aloud (`startTextToSpeech`): distinct texts done / texts.
    SynthesisingSpeech,
    /// Voiceover drift correction in the stop job: input frames resampled / frames (comes before
    /// `probing`, only when the take's clocks drifted 1 ms or more).
    AligningTake,
    /// Making a proxy of one media item.
    MakingProxy,
    /// Rendering heavy timeline parts ahead for the preview.
    RenderingPreview,
    /// Copying the project's files into a folder (`startArchive`): bytes done / bytes.
    CopyingFiles,
}

/// Video codec of an export (export.md §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum VideoCodec {
    H264,
    Hevc,
}

impl From<VideoCodec> for engine::export::plan::VideoCodec {
    fn from(codec: VideoCodec) -> Self {
        match codec {
            VideoCodec::H264 => Self::H264,
            VideoCodec::Hevc => Self::Hevc,
        }
    }
}

impl From<engine::export::plan::VideoCodec> for VideoCodec {
    fn from(codec: engine::export::plan::VideoCodec) -> Self {
        use engine::export::plan::VideoCodec as Engine;
        match codec {
            Engine::H264 => Self::H264,
            Engine::Hevc => Self::Hevc,
        }
    }
}

/// An export encoder implementation (export.md §4.4). Keys are stable; `CUTFRAME_ENCODERS`
/// uses the same ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum EncoderKind {
    /// NVIDIA NVENC.
    Nvenc,
    /// Intel Quick Sync.
    Qsv,
    /// AMD AMF.
    Amf,
    /// A Media Foundation hardware encoder (the GPU driver's MFT).
    MfHardware,
    /// Microsoft's Media Foundation software H.264 encoder.
    MfSoftware,
    /// OpenH264 (software, last resort).
    OpenH264,
    /// Apple VideoToolbox on the media engine (macOS).
    VideoToolbox,
    /// Apple VideoToolbox with Apple's software H.264 encoder (macOS fallback).
    VideoToolboxSoftware,
}

impl From<EncoderKind> for engine::export::encoders::EncoderKind {
    fn from(kind: EncoderKind) -> Self {
        match kind {
            EncoderKind::Nvenc => Self::Nvenc,
            EncoderKind::Qsv => Self::Qsv,
            EncoderKind::Amf => Self::Amf,
            EncoderKind::MfHardware => Self::MfHardware,
            EncoderKind::MfSoftware => Self::MfSoftware,
            EncoderKind::OpenH264 => Self::OpenH264,
            EncoderKind::VideoToolbox => Self::VideoToolbox,
            EncoderKind::VideoToolboxSoftware => Self::VideoToolboxSoftware,
        }
    }
}

impl From<engine::export::encoders::EncoderKind> for EncoderKind {
    fn from(kind: engine::export::encoders::EncoderKind) -> Self {
        use engine::export::encoders::EncoderKind as Engine;
        match kind {
            Engine::Nvenc => Self::Nvenc,
            Engine::Qsv => Self::Qsv,
            Engine::Amf => Self::Amf,
            Engine::MfHardware => Self::MfHardware,
            Engine::MfSoftware => Self::MfSoftware,
            Engine::OpenH264 => Self::OpenH264,
            Engine::VideoToolbox => Self::VideoToolbox,
            Engine::VideoToolboxSoftware => Self::VideoToolboxSoftware,
        }
    }
}

/// One export encoder candidate and whether this machine can use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EncoderStatus {
    pub codec: VideoCodec,
    pub encoder: EncoderKind,
    /// Runs on the GPU (NVENC, Quick Sync, AMF, Media Foundation hardware, VideoToolbox).
    pub hardware: bool,
    /// The session's test encode worked (`false` also when `CUTFRAME_ENCODERS` left it out).
    pub available: bool,
}

/// The export encoders of this machine (`getExportCapabilities`, `exportCapabilitiesChanged`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportCapabilities {
    /// `false` until the session's probe finished; `encoders` is empty until then.
    pub probed: bool,
    /// Every candidate in priority order, H.264 first.
    pub encoders: Vec<EncoderStatus>,
}

impl ExportCapabilities {
    /// Before the probe finished.
    pub const PENDING: Self = Self {
        probed: false,
        encoders: Vec::new(),
    };
}

impl From<&engine::export::encoders::ProbeReport> for ExportCapabilities {
    fn from(report: &engine::export::encoders::ProbeReport) -> Self {
        use engine::export::encoders::ProbeOutcome;
        Self {
            probed: true,
            encoders: report
                .entries
                .iter()
                .map(|entry| EncoderStatus {
                    codec: entry.codec.into(),
                    encoder: entry.kind.into(),
                    hardware: entry.kind.is_hardware(),
                    available: matches!(entry.outcome, ProbeOutcome::Available(_)),
                })
                .collect(),
        }
    }
}

/// Output size of a video export: the canvas, or a short side of 480 ... 2160 px with the
/// canvas aspect (export.md §4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ExportResolution {
    Project,
    P480,
    P720,
    P1080,
    P1440,
    P2160,
}

impl From<ExportResolution> for engine::export::plan::ExportResolution {
    fn from(resolution: ExportResolution) -> Self {
        match resolution {
            ExportResolution::Project => Self::Project,
            ExportResolution::P480 => Self::P480,
            ExportResolution::P720 => Self::P720,
            ExportResolution::P1080 => Self::P1080,
            ExportResolution::P1440 => Self::P1440,
            ExportResolution::P2160 => Self::P2160,
        }
    }
}

/// Quality as a factor on YouTube's upload bitrate, or an explicit bitrate (500..=200000 kbps).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportQuality {
    Low,
    Recommended,
    High,
    Custom { kbps: u32 },
}

impl From<ExportQuality> for engine::export::plan::ExportQuality {
    fn from(quality: ExportQuality) -> Self {
        match quality {
            ExportQuality::Low => Self::Low,
            ExportQuality::Recommended => Self::Recommended,
            ExportQuality::High => Self::High,
            ExportQuality::Custom { kbps } => Self::Custom { kbps },
        }
    }
}

/// What the export dialog chose for a video export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct VideoExportSettings {
    pub codec: VideoCodec,
    pub resolution: ExportResolution,
    /// `None`: the project rate (60 fps if the project is faster). Otherwise 24, 25, 30, 50, 60
    /// or the project rate.
    pub frame_rate: Option<FrameRate>,
    pub quality: ExportQuality,
    /// `None`: automatic (the best available encoder, with fallback). `Some`: only this one.
    pub encoder: Option<EncoderKind>,
}

impl From<VideoExportSettings> for engine::export::plan::VideoExportSettings {
    fn from(settings: VideoExportSettings) -> Self {
        Self {
            codec: settings.codec.into(),
            resolution: settings.resolution.into(),
            frame_rate: settings.frame_rate,
            quality: settings.quality.into(),
            encoder: settings.encoder.map(Into::into),
        }
    }
}

/// The format of an audio-only export: stereo at the project sample rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum AudioExportFormat {
    /// 16-bit PCM WAV (`.wav`), lossless.
    Wav,
    /// MP3, 320 kbps CBR (`.mp3`).
    Mp3,
    /// AAC-LC, 256 kbps, in an MP4 audio file (`.m4a`).
    Aac,
}

impl From<AudioExportFormat> for engine::export::plan::AudioFormat {
    fn from(format: AudioExportFormat) -> Self {
        match format {
            AudioExportFormat::Wav => Self::Wav,
            AudioExportFormat::Mp3 => Self::Mp3,
            AudioExportFormat::Aac => Self::Aac,
        }
    }
}

/// The format of a still-frame export, at the canvas size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum StillFormat {
    /// PNG (`.png`), lossless.
    Png,
    /// JPEG (`.jpg`), quality about 95, no chroma subsampling.
    Jpeg,
}

impl From<StillFormat> for engine::export::plan::StillFormat {
    fn from(format: StillFormat) -> Self {
        match format {
            StillFormat::Png => Self::Png,
            StillFormat::Jpeg => Self::Jpeg,
        }
    }
}

/// A part of the timeline to export (task 0650): timeline time in flicks, `start` inclusive,
/// `end` exclusive. Video covers the frames that contain `start` through `end - 1` on the export
/// frame grid; audio-only covers the samples from `start` to `end`. An `end` past the timeline
/// is clamped to it; `start < 0`, `end <= start` or `start` at or after the timeline end is the
/// issue `invalidRange`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportRange {
    pub start: Time,
    pub end: Time,
}

impl From<ExportRange> for engine::export::plan::ExportRange {
    fn from(range: ExportRange) -> Self {
        Self {
            start: range.start,
            end: range.end,
        }
    }
}

/// Where a video export's cover comes from (task 0650). The cover is embedded in the MP4
/// (Explorer and players show it) and becomes the project's card on the home screen once the
/// export is done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportCover {
    /// The frame that contains `time` (normally the playhead), clamped to the timeline; any
    /// time, not only inside the range.
    Frame { time: Time },
    /// An image file (`.jpg`, `.jpeg`, `.png`, `.webp`, `.bmp`), absolute path. User data.
    Image { path: String },
}

/// A frame that would make a good cover (`suggestCovers`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CoverSuggestion {
    /// The frame's start: the `time` of an `ExportCover` `frame`.
    pub time: Time,
    /// Somebody's face is in the picture.
    pub has_face: bool,
}

/// The extensions an image cover may have (lowercase, without the dot).
pub const COVER_IMAGE_EXTENSIONS: [&str; 5] = ["jpg", "jpeg", "png", "webp", "bmp"];

/// What an export produces: a video (`.mp4`), the audio only (`.wav`, `.mp3`, `.m4a`) or one
/// frame as an image (`.png`, `.jpg`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportTarget {
    Video {
        settings: VideoExportSettings,
        /// `null`: the whole timeline.
        range: Option<ExportRange>,
        /// `null`: no cover.
        cover: Option<ExportCover>,
    },
    /// The timeline's mix to the sample: the whole timeline, or the range.
    Audio {
        format: AudioExportFormat,
        /// `null`: the whole timeline.
        range: Option<ExportRange>,
    },
    /// The frame that contains `time` (normally the playhead), clamped to the timeline like the
    /// preview: the frame at `time` is exactly the frame the paused preview shows there.
    Still { format: StillFormat, time: Time },
}

/// The settings of `checkExport` and `startExport`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportSettings {
    /// Absolute path of the output file (folder + name). The target's extension is appended when
    /// the name has none (`.mp4`; `.wav`, `.mp3` or `.m4a`; `.png` or `.jpg`), any other is
    /// `invalidPath`. User data, not user-facing text.
    pub path: String,
    pub target: ExportTarget,
}

/// A finding of `checkExport`. All but `fileExists`, `lowDiskSpace` and
/// `frameRateDiffers` block the export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportIssue {
    /// Blocking: nothing on the timeline.
    EmptyTimeline,
    /// Blocking: not an absolute path, a reserved name or character, another extension than the
    /// target's (`.mp4`; `.wav` / `.mp3` / `.m4a` for the format; `.png` / `.jpg`), or a folder.
    InvalidPath,
    /// Blocking: the folder does not exist.
    FolderMissing,
    /// Blocking: the path is a media file of the project.
    OutputIsSource { media: MediaId },
    /// Blocking, one per media: a file the timeline uses is missing (offer Relink). For a still
    /// only the media of the clips at its time.
    MediaOffline { media: MediaId },
    /// Blocking (only after the probe): no available encoder for the codec, or the chosen
    /// encoder is not available.
    CodecUnavailable,
    /// Blocking: the target file is open in another program.
    FileLocked,
    /// The target file exists: ask, then start with `overwrite`.
    FileExists,
    /// Warning: less free space than 1.2 x the estimated size.
    LowDiskSpace,
    /// Blocking: the range starts before 0, ends at or before its start, or starts at or after
    /// the timeline end.
    InvalidRange,
    /// Blocking: the cover image does not exist, is a folder, is not an absolute path, or has
    /// another extension than `.jpg`, `.jpeg`, `.png`, `.webp`, `.bmp`.
    CoverMissing,
    /// Blocking, one per clip: an effect of a visible clip in the exported part needs a cutout that is
    /// not (completely) prepared: offer `startCutout`. The clip may lie inside a compound clip.
    CutoutNotReady { clip: ClipId },
    /// Like `cutoutNotReady`, for an effect that reads the clip's faces (`EffectInfo.faces`): offer
    /// `startFaceAnalysis`.
    FacesNotReady { clip: ClipId },
    /// Warning, video only: most of the footage on the whole timeline has the rate `footage`, which
    /// does not suit the rate of this export (`ExportCheck.frameRate`).
    FrameRateDiffers { footage: FrameRate },
}

impl ExportIssue {
    /// The export cannot start while this is listed (`fileExists` needs `overwrite`).
    pub fn is_blocking(self) -> bool {
        !matches!(
            self,
            Self::FileExists | Self::LowDiskSpace | Self::FrameRateDiffers { .. }
        )
    }
}

/// The plan and the issues of `checkExport`. Which fields mean something depends on the target:
///
/// | Field | Video | Audio | Still |
/// |---|---|---|---|
/// | `width`, `height` | output size | 0 | canvas size |
/// | `frameRate` | export rate | project rate | project rate |
/// | `duration` | whole frames | the timeline (or range) to the sample | 0 |
/// | `frames` | frame count | 0 | 1 |
/// | `videoKbps` | video bitrate | 0 | 0 |
/// | `audioKbps` | 384 | 1536 at 48 kHz WAV (1411 at 44.1 kHz), 320 MP3, 256 AAC | 0 |
/// | `sampleRate` | project rate | project rate | project rate |
/// | `estimatedBytes` | estimate | estimate (exact for WAV) | upper bound (raw RGB), do not show |
/// | `encoder` | first candidate | `None` | `None` |
/// | `stillTime` | `None` | `None` | start of the frame shown |
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportCheck {
    pub width: u32,
    pub height: u32,
    pub frame_rate: FrameRate,
    /// Length of the exported file: the video rounded up to whole frames, the audio rounded up
    /// to whole samples; 0 for a still.
    pub duration: Time,
    pub frames: u32,
    pub video_kbps: u32,
    pub audio_kbps: u32,
    pub sample_rate: u32,
    /// Estimated file size in bytes, decimal string.
    pub estimated_bytes: String,
    /// Free bytes on the target volume (decimal string); `None` if the folder does not exist or
    /// cannot be queried.
    pub free_bytes: Option<String>,
    /// The encoder automatic selection tries first (or the chosen one); `None` before the
    /// session's probe finished, if none is available, and for audio and stills.
    pub encoder: Option<EncoderKind>,
    /// A still's frame: the start of the frame that contains the requested time, clamped to the
    /// timeline. `None` for video and audio, and for an empty timeline.
    pub still_time: Option<Time>,
    pub issues: Vec<ExportIssue>,
    /// No blocking issue: `startExport` accepts these settings now (with `overwrite` if
    /// `fileExists` is listed).
    pub can_start: bool,
}

/// Why an export failed (export.md §5.3); a stable key the UI words its message from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ExportErrorKind {
    /// A source file is missing (`media` says which); the media panel shows it offline.
    MediaOffline,
    /// A source cannot be decoded (`media`).
    DecodeFailed,
    /// No encoder candidate opened at the export settings.
    NoEncoder,
    /// The encoder failed after the export started writing, or the chosen encoder failed.
    EncoderFailed,
    /// The output volume is full.
    DiskFull,
    /// Any other output error (access denied, folder gone, drive removed, final rename failed).
    WriteFailed,
    /// The GPU failed (device lost).
    Gpu,
    /// The cover image could not be read or decoded.
    CoverFailed,
    /// A prepared cutout disappeared or broke during the export: prepare it again.
    CutoutMissing,
    /// A bug; details are in the log.
    Internal,
}

impl From<engine::export::run::ExportErrorKind> for ExportErrorKind {
    fn from(kind: engine::export::run::ExportErrorKind) -> Self {
        use engine::export::run::ExportErrorKind as Engine;
        match kind {
            Engine::MediaOffline => Self::MediaOffline,
            Engine::DecodeFailed => Self::DecodeFailed,
            Engine::NoEncoder => Self::NoEncoder,
            Engine::EncoderFailed => Self::EncoderFailed,
            Engine::DiskFull => Self::DiskFull,
            Engine::WriteFailed => Self::WriteFailed,
            Engine::Gpu => Self::Gpu,
            Engine::CoverFailed => Self::CoverFailed,
            Engine::CutoutMissing => Self::CutoutMissing,
            Engine::Internal => Self::Internal,
        }
    }
}

/// How an export ended (`exportReport`); a cancelled export has no report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportOutcome {
    #[serde(rename_all = "camelCase")]
    Done {
        /// Absolute path of the finished file.
        path: String,
        /// File size in bytes, decimal string.
        bytes: String,
        /// The video encoder that wrote the file (after any fallback); `None` for audio and
        /// stills.
        encoder: Option<EncoderKind>,
        elapsed_ms: u32,
        /// The loudness of the sound handed to the encoder (audio-polish.md §5.2.3); `None` for
        /// exports without sound (stills, GIF).
        loudness: Option<LoudnessMeasurement>,
    },
    #[serde(rename_all = "camelCase")]
    Failed {
        error: ExportErrorKind,
        /// The media of `mediaOffline` and `decodeFailed`.
        media: Option<MediaId>,
        /// A finished file kept under its partial name because the final rename failed.
        kept_path: Option<String>,
        /// English, for the log only.
        detail: String,
    },
}

/// The result of one file of a media job, in the order the files were given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MediaFileResult {
    /// Absolute path of the file (or of the folder, for a folder-level failure).
    pub path: String,
    pub outcome: MediaFileOutcome,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MediaFileOutcome {
    Added {
        media: MediaId,
    },
    /// The media now points at this file.
    Relinked {
        media: MediaId,
    },
    /// The same content (fingerprint) is already in the project, or earlier in the same import.
    AlreadyImported {
        media: MediaId,
    },
    /// `relinkMedia` without `allowMismatch`: the file has other content than the media. Ask the
    /// user, then call `relinkMedia` again with `allowMismatch = true`. Nothing changed.
    FingerprintMismatch {
        media: MediaId,
    },
    /// `relinkMediaFolder` found no file with this missing media's content; `path` is its old
    /// path.
    NotFound {
        media: MediaId,
    },
    Failed {
        error: MediaErrorKind,
        /// English, for the log only.
        detail: String,
    },
}

/// Why a file could not be imported; a stable key the UI translates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum MediaErrorKind {
    FileNotFound,
    AccessDenied,
    /// The path cannot be used (e.g. not valid UTF-8, not a file).
    UnsupportedPath,
    /// No demuxer recognises the file, or it has no video or audio stream.
    UnsupportedFormat,
    /// A stream exists but this build cannot decode it.
    UnsupportedCodec,
    /// The file is truncated or corrupt, or its duration is unknown.
    Damaged,
    /// A dropped folder holds more media files than one import takes (`MAX_IMPORT_FILES`);
    /// nothing from it was imported.
    TooManyFiles,
    /// `relinkMedia` to a file of another kind (e.g. a video to an audio file). Nothing changed.
    KindMismatch,
}

impl From<engine::media::MediaErrorKind> for MediaErrorKind {
    fn from(kind: engine::media::MediaErrorKind) -> Self {
        use engine::media::MediaErrorKind as E;
        match kind {
            E::FileNotFound => Self::FileNotFound,
            E::AccessDenied => Self::AccessDenied,
            E::UnsupportedPath => Self::UnsupportedPath,
            E::UnsupportedFormat => Self::UnsupportedFormat,
            E::UnsupportedCodec => Self::UnsupportedCodec,
            // A cancelled file never gets a result; the job reports `cancelled` instead.
            E::Damaged | E::Cancelled => Self::Damaged,
        }
    }
}

/// How the preview reaches the screen on this platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum PreviewMode {
    /// A native GPU window is placed over the preview area (Windows). The DOM must not draw there.
    Native,
    /// The UI pulls frames from `media://localhost/preview/frame` and draws them (Linux dev mode).
    Frames,
    /// No GPU available; the UI shows a placeholder.
    Unavailable,
}

/// The preview area in physical pixels, relative to the webview's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// What a `preview-pointer` event reports (ADR-0005 amendment 2026-12-15): the DOM pointer event
/// the UI re-dispatches it as (`pointerdown`, `pointermove`, `pointerup`, `pointercancel`,
/// `wheel`, `dblclick`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum PreviewPointerKind {
    /// A button was pressed; the shell captures the mouse.
    Down,
    Move,
    /// A button was released; the shell releases the capture when no button is left.
    Up,
    /// The mouse capture was lost otherwise (another window took it, the preview was hidden, the
    /// app was deactivated): abort the gesture.
    Cancel,
    Wheel,
    /// After the `up` of a left double click, as in the DOM.
    Dblclick,
}

/// A cursor over the native preview (`setPreviewCursor`); the UI maps its CSS cursor onto these.
/// Shown with the Windows system cursors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum PreviewCursor {
    /// The arrow.
    #[default]
    Default,
    Move,
    Crosshair,
    Grab,
    Grabbing,
    EwResize,
    NsResize,
    NwseResize,
    NeswResize,
    /// The rotation handle (shown as a crosshair: there are no custom cursors).
    Rotate,
    NotAllowed,
}

/// How a `seek` is meant (playback.md §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SeekMode {
    /// A click, a step or the end of a drag: show the exact frame.
    Exact,
    /// While the playhead is dragged: show the nearest ready frame at once.
    Scrub,
}

impl From<SeekMode> for engine::transport::SeekMode {
    fn from(mode: SeekMode) -> Self {
        match mode {
            SeekMode::Exact => Self::Exact,
            SeekMode::Scrub => Self::Scrub,
        }
    }
}

/// J, K and L (`shuttle`, playback.md §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ShuttleKey {
    /// J: reverse at -1x, then faster (-2x, -4x, -8x) on repeated presses.
    Reverse,
    /// K: pause.
    Pause,
    /// L: forward at 1x, then faster (2x, 4x, 8x) on repeated presses.
    Forward,
}

impl From<ShuttleKey> for engine::playback::ShuttleKey {
    fn from(key: ShuttleKey) -> Self {
        match key {
            ShuttleKey::Reverse => Self::Reverse,
            ShuttleKey::Pause => Self::Pause,
            ShuttleKey::Forward => Self::Forward,
        }
    }
}

/// Whether the transport plays (playback.md §8). Preroll (frames and sound being prepared,
/// usually well under 250 ms) already counts as playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum TransportStateView {
    Paused,
    Playing,
}

/// What the preview plays (`setPlaybackTarget`, playback.md §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PlaybackTarget {
    /// The timeline (the default).
    Timeline,
    /// One media item on its own (source preview): its picture fitted, its default audio
    /// stream, its own length and frame rate. Transport times are media times.
    Media { media: MediaId },
}

impl From<PlaybackTarget> for engine::playback::PlaybackTarget {
    fn from(target: PlaybackTarget) -> Self {
        match target {
            PlaybackTarget::Timeline => Self::Timeline,
            PlaybackTarget::Media { media } => Self::Media(media),
        }
    }
}

impl From<engine::playback::PlaybackTarget> for PlaybackTarget {
    fn from(target: engine::playback::PlaybackTarget) -> Self {
        match target {
            engine::playback::PlaybackTarget::Timeline => Self::Timeline,
            engine::playback::PlaybackTarget::Media(media) => Self::Media { media },
        }
    }
}

/// The preview's resolution (`setPreviewQuality`, render-graph.md §8): the composite at full,
/// half or quarter of the preview size. A UI preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum PreviewQuality {
    Full,
    Half,
    Quarter,
}

impl From<PreviewQuality> for engine::render::PreviewQuality {
    fn from(quality: PreviewQuality) -> Self {
        match quality {
            PreviewQuality::Full => Self::Full,
            PreviewQuality::Half => Self::Half,
            PreviewQuality::Quarter => Self::Quarter,
        }
    }
}

/// The preview's zoom (`setPreviewView`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PreviewZoom {
    /// The whole canvas fitted into the preview area (the default).
    Fit,
    /// Canvas pixels at `percent` % of screen (physical) pixels: 100 is one canvas pixel per
    /// screen pixel. Clamped to `PREVIEW_ZOOM_MIN_PERCENT..=PREVIEW_ZOOM_MAX_PERCENT`.
    Percent { percent: u16 },
}

/// Zoom and pan of the preview (`setPreviewView`, render-graph.md §8).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewView {
    pub zoom: PreviewZoom,
    /// The canvas point shown at the centre of the preview area, relative to the canvas centre,
    /// in canvas widths: 0 centred, 0.5 the right edge, -0.5 the left edge. Clamped to
    /// -0.5..=0.5; ignored at `fit`. `null` (a float's generated type allows it) counts as 0.
    pub pan_x: Option<f32>,
    /// The same in canvas heights: 0.5 the bottom edge.
    pub pan_y: Option<f32>,
}

impl From<PreviewView> for engine::render::PreviewView {
    fn from(view: PreviewView) -> Self {
        Self {
            zoom: match view.zoom {
                PreviewZoom::Fit => engine::render::PreviewZoom::Fit,
                PreviewZoom::Percent { percent } => engine::render::PreviewZoom::Percent(percent),
            },
            pan: (view.pan_x.unwrap_or(0.0), view.pan_y.unwrap_or(0.0)),
        }
    }
}

/// A point in preview-window pixels: physical pixels with the origin at the top left of the
/// preview area (the rectangle of `setPreviewRect`), `y` down. From a pointer event:
/// `((clientX - area.left) x devicePixelRatio, (clientY - area.top) x devicePixelRatio)`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, specta::Type)]
pub struct PreviewPoint {
    pub x: f32,
    pub y: f32,
}

impl From<engine::render::overlay::Point> for PreviewPoint {
    fn from((x, y): engine::render::overlay::Point) -> Self {
        Self { x, y }
    }
}

/// A rectangle in preview-window pixels (see `PreviewPoint`). It may extend past the window.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, specta::Type)]
pub struct PreviewBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// What the engine draws over the paused picture (`setPreviewOverlay`, ADR-0005 amendment
/// 2026-11-22 §4): an outline on every selected clip with a layer at the frame, corner and
/// rotation handles on the handle clip (`PreviewLayout.handles`), and the guides.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewOverlay {
    /// The selection (the whole selection, linked clips included). Clips without a layer at the
    /// frame are ignored.
    pub selected: Vec<ClipId>,
    /// Snapping guides of the current drag, in canvas (project) pixels; empty otherwise.
    pub guides: Vec<PreviewGuide>,
    /// The webview's `devicePixelRatio`: logical to window pixels for line and handle sizes.
    /// Clamped to 0.5..=8; `null` (what JSON makes of a non-finite number) counts as 1.
    pub pixel_ratio: Option<f32>,
    /// The canvas guides to draw (design `compositing.md` §7); also drawn while playing.
    #[serde(default)]
    pub canvas_guides: CanvasGuides,
    /// The mask whose outline and handles are drawn (the inspector's mask section is open); its
    /// clip must be the handle clip. `null`: none.
    #[serde(default)]
    pub mask: Option<PreviewMaskTarget>,
    /// The tracking box to draw on a clip (task 0766). `null`: none.
    #[serde(default)]
    pub region: Option<PreviewRegionTarget>,
    /// The numbered face boxes to draw on a clip (task 0775). `null`: none.
    #[serde(default)]
    pub faces: Option<PreviewFacesTarget>,
    /// The brush of an object cutout to draw on a clip (task 0930). `null`: none.
    #[serde(default)]
    pub cutout: Option<PreviewCutoutTarget>,
}

/// The brush of `setPreviewOverlay` (design `local-cutout.md` §7): the stored marks of `clip` where the
/// object is at the paused frame, and the stroke being drawn; green keeps, red removes. Without a
/// `region` target `PreviewLayout.region` maps this clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewCutoutTarget {
    pub clip: ClipId,
    /// The stroke so far, in source UV; empty when nothing is drawn. At most 1024 points are shown.
    pub draft: Vec<app_core::Vec2>,
    /// Whether the stroke keeps or removes.
    pub keep: bool,
}

/// The faces to choose from (`setPreviewOverlay.faces`): each one that is in the picture at the
/// paused frame gets a box with its number, yellow and filled when chosen, else white.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewFacesTarget {
    pub clip: ClipId,
    pub faces: Vec<PreviewFaceMark>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewFaceMark {
    pub region: TrackedRegionId,
    pub chosen: bool,
}

/// A face box on screen (`PreviewLayout.faces`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewFace {
    pub region: TrackedRegionId,
    /// The box's corners in order around it.
    pub corners: [PreviewPoint; 4],
}

impl From<&engine::render::LayoutFace> for PreviewFace {
    fn from(face: &engine::render::LayoutFace) -> Self {
        Self {
            region: face.region,
            corners: face.corners.map(PreviewPoint::from),
        }
    }
}

/// The tracking box of `setPreviewOverlay` (design `region-tracking.md` §4.4). Drawn when `clip`
/// has a layer at the paused frame, with or without handles.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRegionTarget {
    pub clip: ClipId,
    /// The box being drawn (source UV). Drawn white with a light fill.
    pub draft: Option<RegionBox>,
    /// A stored region whose box at the frame is drawn yellow, only where the frame's media time
    /// is inside its span (the selected row of the tracked-objects list).
    pub tracked: Option<TrackedRegionId>,
}

/// A box in a clip's upright source picture: centre and size in 0..1 (x right, y down).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RegionBox {
    pub center: app_core::Vec2,
    pub size: app_core::Vec2,
}

impl RegionBox {
    /// Every value finite.
    pub fn is_finite(&self) -> bool {
        [self.center.x, self.center.y, self.size.x, self.size.y]
            .iter()
            .all(|v| v.is_finite())
    }
}

/// The source-UV mapping of `setPreviewOverlay.region.clip`, or without one of
/// `setPreviewOverlay.cutout.clip` (`PreviewLayout.region`): the source
/// UV `(u, v)` (0..1 over the whole upright source, before crop) is at
/// `origin + u * uAxis + v * vAxis` in preview-window pixels, as in `PreviewMask`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRegion {
    pub clip: ClipId,
    pub origin: PreviewPoint,
    pub u_axis: PreviewPoint,
    pub v_axis: PreviewPoint,
}

impl From<&engine::render::LayoutRegion> for PreviewRegion {
    fn from(region: &engine::render::LayoutRegion) -> Self {
        Self {
            clip: region.clip,
            origin: region.origin.into(),
            u_axis: region.u.into(),
            v_axis: region.v.into(),
        }
    }
}

/// Which canvas guides the preview draws (preference `preview.guides`, F2.71).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CanvasGuides {
    /// Action-safe (93 %) and title-safe (90 %) rectangles.
    pub safe_areas: bool,
    /// Rule-of-thirds grid.
    pub thirds: bool,
    /// Centre lines.
    pub center: bool,
    /// Shaded areas where vertical short-video apps put their buttons and captions.
    pub social_ui: bool,
}

impl From<CanvasGuides> for engine::render::CanvasGuides {
    fn from(g: CanvasGuides) -> Self {
        Self {
            safe_areas: g.safe_areas,
            thirds: g.thirds,
            center: g.center,
            social_ui: g.social_ui,
        }
    }
}

/// A mask instance of a clip, or the box of its body reshape (`setPreviewOverlay.mask`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewMaskTarget {
    pub clip: ClipId,
    pub instance: app_core::effects::EffectInstanceId,
}

/// The mask handles of `PreviewLayout` (design `compositing.md` §5), in preview-window pixels.
/// The source UV `(u, v)` of the clip (0..1 over the whole upright source, before crop) is at
/// `origin + u * uAxis + v * vAxis`. The mask's sizes are in input heights; one input width is
/// `aspect` input heights.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewMask {
    pub clip: ClipId,
    pub instance: app_core::effects::EffectInstanceId,
    pub origin: PreviewPoint,
    pub u_axis: PreviewPoint,
    pub v_axis: PreviewPoint,
    pub aspect: f32,
    /// The centre handle: drag to move the mask.
    pub center: PreviewPoint,
    /// The width handle (the middle of the mask's right edge); `null` for a linear or mirror
    /// mask. Dragging it sets `width` to twice the pointer's distance along the mask's x axis.
    pub width: Option<PreviewPoint>,
    /// The height handle (the middle of the bottom edge, a mirror band's lower edge); `null` for a
    /// linear mask.
    pub height: Option<PreviewPoint>,
    /// The rotation handle.
    pub rotate: PreviewPoint,
}

impl From<&engine::render::LayoutMask> for PreviewMask {
    fn from(mask: &engine::render::LayoutMask) -> Self {
        Self {
            clip: mask.clip,
            instance: mask.instance,
            origin: mask.origin.into(),
            u_axis: mask.u.into(),
            v_axis: mask.v.into(),
            aspect: mask.aspect,
            center: mask.center.into(),
            width: mask.width.map(Into::into),
            height: mask.height.map(Into::into),
            rotate: mask.rotate.into(),
        }
    }
}

/// A snapping guide in canvas (project) pixels, origin at the canvas' top left. `null` (a
/// non-finite number) drops the guide.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "axis", rename_all = "camelCase")]
pub enum PreviewGuide {
    /// A vertical line at canvas `x`.
    Vertical { x: Option<f32> },
    /// A horizontal line at canvas `y`.
    Horizontal { y: Option<f32> },
}

impl From<PreviewOverlay> for engine::render::PreviewOverlay {
    /// Not clamped yet: the engine clamps (`PreviewOverlay::clamped`).
    fn from(overlay: PreviewOverlay) -> Self {
        use engine::render::Guide;
        Self {
            selected: overlay.selected,
            guides: overlay
                .guides
                .into_iter()
                .filter_map(|guide| match guide {
                    PreviewGuide::Vertical { x } => x.map(Guide::Vertical),
                    PreviewGuide::Horizontal { y } => y.map(Guide::Horizontal),
                })
                .collect(),
            pixel_ratio: overlay.pixel_ratio.unwrap_or(1.0),
            canvas_guides: overlay.canvas_guides.into(),
            mask: overlay.mask.map(|m| engine::render::MaskTarget {
                clip: m.clip,
                instance: m.instance,
            }),
            region: overlay.region.map(|r| engine::render::RegionTarget {
                clip: r.clip,
                // A non-finite box (never from a valid drag) is not drawn.
                draft: r
                    .draft
                    .filter(RegionBox::is_finite)
                    .map(|b| engine::render::RegionBox {
                        center: b.center,
                        size: b.size,
                    }),
                tracked: r.tracked,
            }),
            faces: overlay.faces.map(|f| engine::render::FacesTarget {
                clip: f.clip,
                marks: f
                    .faces
                    .iter()
                    .map(|m| engine::render::FaceMark {
                        region: m.region,
                        chosen: m.chosen,
                    })
                    .collect(),
            }),
            cutout: overlay.cutout.map(|c| engine::render::CutoutTarget {
                clip: c.clip,
                draft: c.draft,
                keep: c.keep,
            }),
        }
    }
}

/// One layer of `PreviewLayout`, in preview-window pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewLayer {
    pub clip: ClipId,
    /// The visible (cropped) quad: the images of the source's top left, top right, bottom right
    /// and bottom left corners (unit-quad (0,0), (1,0), (1,1), (0,1)). Flip and rotation can put
    /// them anywhere on screen; the quad is always a rectangle (possibly rotated).
    pub corners: [PreviewPoint; 4],
    /// The point scale and rotation keep fixed: the clip centre after position.
    pub pivot: PreviewPoint,
    /// The clip's track is locked: it can be selected, not manipulated (no handles).
    pub locked: bool,
}

/// The handles of `PreviewLayout`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewHandles {
    /// The clip with handles; its corner handles are its layer's `corners`.
    pub clip: ClipId,
    /// Centre of the rotation handle: 24 logical px beyond the midpoint of the edge
    /// `corners[0]`-`corners[1]`, away from the pivot.
    pub rotate: PreviewPoint,
}

impl From<&engine::render::LayoutLayer> for PreviewLayer {
    fn from(layer: &engine::render::LayoutLayer) -> Self {
        Self {
            clip: layer.clip,
            corners: layer.corners.map(PreviewPoint::from),
            pivot: layer.pivot.into(),
            locked: layer.locked,
        }
    }
}

/// The GPU capability report (status bar, Preferences → Performance).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GpuInfoView {
    /// Adapter name as the driver reports it (data, not translated).
    pub adapter: String,
    /// Graphics API, e.g. `Dx12` (data, not translated).
    pub backend: String,
    /// Software rasterizer (WARP): slower.
    pub software: bool,
    pub device_type: GpuDeviceType,
    /// Driver description; may be empty.
    pub driver: String,
    /// `false`: no adapter can present to the native preview window; it renders offscreen only.
    pub presents_to_window: bool,
    /// Why this is not the first-choice adapter; `None` = it is.
    pub fallback: Option<GpuFallback>,
    /// Hardware video decoders/encoders; `None` where they are not detected (Windows for now).
    pub video_acceleration: Option<VideoAccelerationView>,
}

/// Kind of GPU. The UI translates the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum GpuDeviceType {
    Discrete,
    Integrated,
    Virtual,
    Software,
    Other,
}

/// Why the GPU in use is not the first choice. The UI translates the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum GpuFallback {
    /// `WGPU_FORCE_FALLBACK_ADAPTER` forced software rendering.
    ForcedByEnv,
    /// A preferred GPU cannot present to the preview window.
    PreferredCannotPresent,
    /// No hardware GPU: software rendering.
    NoHardwareAdapter,
    /// The GPU stopped responding at runtime and the preview was restarted on this adapter.
    DeviceLost,
}

/// Hardware video codecs, by FFmpeg name (e.g. `hevc_videotoolbox`); filled on macOS only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct VideoAccelerationView {
    pub decoders: Vec<String>,
    pub encoders: Vec<String>,
}

impl From<&engine::render::GpuInfo> for GpuInfoView {
    fn from(info: &engine::render::GpuInfo) -> Self {
        use engine::render::{DeviceKind, FallbackReason};
        Self {
            adapter: info.adapter.clone(),
            backend: info.backend.clone(),
            software: info.software,
            device_type: match info.device_type {
                DeviceKind::Discrete => GpuDeviceType::Discrete,
                DeviceKind::Integrated => GpuDeviceType::Integrated,
                DeviceKind::Virtual => GpuDeviceType::Virtual,
                DeviceKind::Software => GpuDeviceType::Software,
                DeviceKind::Other => GpuDeviceType::Other,
            },
            driver: info.driver.clone(),
            presents_to_window: info.presents_to_window,
            fallback: info.fallback.map(|reason| match reason {
                FallbackReason::ForcedByEnv => GpuFallback::ForcedByEnv,
                FallbackReason::PreferredCannotPresent => GpuFallback::PreferredCannotPresent,
                FallbackReason::NoHardwareAdapter => GpuFallback::NoHardwareAdapter,
                FallbackReason::DeviceLost => GpuFallback::DeviceLost,
            }),
            video_acceleration: engine::media::video_acceleration().map(Into::into),
        }
    }
}

impl From<engine::media::VideoAcceleration> for VideoAccelerationView {
    fn from(acceleration: engine::media::VideoAcceleration) -> Self {
        Self {
            decoders: acceleration.decoders,
            encoders: acceleration.encoders,
        }
    }
}

/// The cache folder and what it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CacheInfo {
    /// The effective cache root (`<folder>/cutframe-cache`); the app only deletes inside it.
    pub path: String,
    /// Total size in bytes, as a decimal string (64-bit, ADR-0003 §3).
    pub size_bytes: String,
    pub files: u32,
}

impl CacheInfo {
    pub fn new(root: &Path, stats: crate::preferences::CacheStats) -> Self {
        Self {
            path: root.to_string_lossy().into_owned(),
            size_bytes: stats.size_bytes.to_string(),
            files: stats.files,
        }
    }
}

/// The local MCP (Model Context Protocol) bridge (design `mcp-server.md` §6.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    /// The user turned the connector on (kept in `mcp.json`).
    pub enabled: bool,
    /// The bridge is listening on its local pipe/socket right now.
    pub listening: bool,
    /// The endpoint `cutframe --mcp` connects to; `None` while not listening.
    pub endpoint: Option<String>,
    /// Why the last start failed (pipe in use, folder not writable); `None` otherwise.
    pub error: Option<String>,
}

/// Ready-to-paste MCP client configurations for the supported hosts (design §6.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct McpClientConfigs {
    /// The app binary that serves MCP with `--mcp`, resolved for this installation.
    pub executable_path: String,
    /// `claude_desktop_config.json` content (JSON).
    pub claude_desktop_json: String,
    /// `claude mcp add ...` command line.
    pub claude_code_command: String,
    /// `config.toml` snippet (`[mcp_servers.cutframe]`).
    pub codex_toml: String,
    /// Antigravity's MCP settings (JSON).
    pub antigravity_json: String,
}

/// An AI client that `connect_ai_client` can set up (design `mcp-server.md` §11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum AiClient {
    /// The ChatGPT desktop app, the Codex CLI and the Codex IDE extension (one shared file).
    Codex,
    Cursor,
    Antigravity,
    GeminiCli,
    /// Grok Build.
    Grok,
}

/// Whether an AI client on this computer is set up to start this installation of Cutframe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AiClientState {
    pub client: AiClient,
    /// The client's settings were found on this computer; only a hint.
    pub detected: bool,
    /// Its configuration starts this installation (`<this exe> --mcp`).
    pub connected: bool,
    /// The client's own configuration file.
    pub config_path: String,
}

/// The downloaded Claude Desktop extension (design `mcp-server.md` §10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeExtension {
    /// The `.mcpb` file in the user's Downloads folder.
    pub path: String,
    /// Claude Desktop was started with the file; otherwise the file manager shows it.
    pub opened: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    /// `None` when no GPU could be initialized at startup.
    pub gpu: Option<GpuInfoView>,
    /// `unavailable` also after the preview gave up following repeated GPU losses.
    pub preview_mode: PreviewMode,
}

/// How the running binary was built. A stable key; the UI translates it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum BuildProfile {
    Debug,
    Release,
}

impl BuildProfile {
    /// The profile of this binary (`debug_assertions` on or off).
    pub fn current() -> Self {
        if cfg!(debug_assertions) {
            BuildProfile::Debug
        } else {
            BuildProfile::Release
        }
    }
}

/// Static facts for the About dialog (F0.10). They do not change while the app runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AboutInfo {
    /// The workspace version, e.g. `0.1.0`.
    pub version: String,
    pub build_profile: BuildProfile,
    /// Short git commit hash the binary was built from; `None` when unknown at build time.
    pub commit: Option<String>,
    /// The linked FFmpeg's `av_version_info()`, e.g. `n7.1.1`. Informative only, never parsed.
    pub ffmpeg_version: String,
    /// The linked FFmpeg's licence as it reports it (e.g. `LGPL version 2.1 or later`).
    pub ffmpeg_license: String,
    /// The folder with the log files; `None` when logs go to stdout only.
    pub log_dir: Option<String>,
}

/// A newer release found by `checkForUpdate` (F0.12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    /// The announced version, e.g. `0.2.0`.
    pub version: String,
    /// The running version, e.g. `0.1.0`.
    pub current_version: String,
    /// Publish date as the release states it (RFC 3339), if it states one.
    pub date: Option<String>,
    /// Release notes as written in the release (Markdown or plain text, not translated).
    pub notes: Option<String>,
}

#[cfg(test)]
mod tests {
    use engine::render::{DeviceKind, FallbackReason, GpuInfo};

    use super::*;

    #[test]
    fn preview_controls_have_stable_json_shapes() {
        let view: PreviewView = serde_json::from_value(serde_json::json!({
            "zoom": { "kind": "percent", "percent": 200 },
            "panX": 0.25,
            "panY": null,
        }))
        .unwrap();
        assert_eq!(
            engine::render::PreviewView::from(view),
            engine::render::PreviewView {
                zoom: engine::render::PreviewZoom::Percent(200),
                pan: (0.25, 0.0),
            }
        );
        let fit: PreviewView = serde_json::from_value(serde_json::json!({
            "zoom": { "kind": "fit" }, "panX": 0, "panY": 0,
        }))
        .unwrap();
        assert_eq!(fit.zoom, PreviewZoom::Fit);
        assert_eq!(
            serde_json::to_value(PreviewQuality::Quarter).unwrap(),
            "quarter"
        );

        let media = MediaId::new();
        let target = PlaybackTarget::Media { media };
        let json = serde_json::to_value(target).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "kind": "media", "media": media.to_string() })
        );
        assert_eq!(
            PlaybackTarget::from(engine::playback::PlaybackTarget::from(target)),
            target
        );
        assert_eq!(
            serde_json::to_value(PlaybackTarget::Timeline).unwrap(),
            serde_json::json!({ "kind": "timeline" })
        );
    }

    #[test]
    fn preview_overlays_drop_non_finite_input() {
        use engine::render::Guide;
        let clip = ClipId::new();
        // `JSON.stringify` turns NaN and Infinity into `null`.
        let overlay: PreviewOverlay = serde_json::from_value(serde_json::json!({
            "selected": [clip.0.to_string()],
            "guides": [
                { "axis": "vertical", "x": 960.5 },
                { "axis": "horizontal", "y": null },
                { "axis": "horizontal", "y": 0 },
            ],
            "pixelRatio": null,
        }))
        .unwrap();
        let engine = engine::render::PreviewOverlay::from(overlay).clamped();
        assert_eq!(
            engine,
            engine::render::PreviewOverlay {
                selected: vec![clip],
                guides: vec![Guide::Vertical(960.5), Guide::Horizontal(0.0)],
                pixel_ratio: 1.0,
                ..engine::render::PreviewOverlay::default()
            }
        );
        let overlay: PreviewOverlay = serde_json::from_value(serde_json::json!({
            "selected": [], "guides": [], "pixelRatio": 20,
        }))
        .unwrap();
        assert_eq!(
            engine::render::PreviewOverlay::from(overlay)
                .clamped()
                .pixel_ratio,
            engine::render::overlay::MAX_PIXEL_RATIO
        );
    }

    #[test]
    fn preview_layouts_have_a_stable_json_shape() {
        use engine::render::{LayoutHandles, LayoutLayer};
        let clip = ClipId::new();
        let layer = LayoutLayer {
            clip,
            corners: [(0.0, 0.0), (64.0, 0.0), (64.0, 36.0), (0.0, 36.0)],
            pivot: (32.0, 18.0),
            locked: false,
        };
        let layout = engine::render::PreviewLayout {
            canvas: (1920, 1080),
            canvas_rect: [0.0, 4.0, 64.0, 36.0],
            layers: vec![layer],
            handles: Some(LayoutHandles {
                clip,
                rotate: (32.0, -24.0),
            }),
            motion_path: Vec::new(),
            mask: None,
            region: None,
            faces: Vec::new(),
            cutout: None,
        };
        let json = serde_json::to_value(crate::ipc::events::PreviewLayout::from(&layout)).unwrap();
        let point = |x: f32, y: f32| serde_json::json!({ "x": x, "y": y });
        assert_eq!(
            json,
            serde_json::json!({
                "canvasRect": { "x": 0.0, "y": 4.0, "width": 64.0, "height": 36.0 },
                "layers": [{
                    "clip": clip.0.to_string(),
                    "corners": [point(0.0, 0.0), point(64.0, 0.0), point(64.0, 36.0), point(0.0, 36.0)],
                    "pivot": point(32.0, 18.0),
                    "locked": false,
                }],
                "handles": { "clip": clip.0.to_string(), "rotate": point(32.0, -24.0) },
                "mask": null,
                "region": null,
                "faces": [],
            })
        );
        assert_eq!(
            serde_json::to_value(crate::ipc::events::PreviewLayout::default()).unwrap(),
            serde_json::json!({
                "canvasRect": { "x": 0.0, "y": 0.0, "width": 0.0, "height": 0.0 },
                "layers": [],
                "handles": null,
                "mask": null,
                "region": null,
                "faces": [],
            })
        );
    }

    #[test]
    fn gpu_report_serializes_stable_keys() {
        let info = GpuInfo {
            adapter: "Microsoft Basic Render Driver".into(),
            backend: "Dx12".into(),
            software: true,
            device_type: DeviceKind::Software,
            driver: String::new(),
            presents_to_window: true,
            fallback: Some(FallbackReason::NoHardwareAdapter),
        };
        assert_eq!(
            serde_json::to_value(GpuInfoView::from(&info)).unwrap(),
            serde_json::json!({
                "adapter": "Microsoft Basic Render Driver",
                "backend": "Dx12",
                "software": true,
                "deviceType": "software",
                "driver": "",
                "presentsToWindow": true,
                "fallback": "noHardwareAdapter",
                // `null` on Windows; detected on this machine on macOS.
                "videoAcceleration": engine::media::video_acceleration().map(|a| serde_json::json!({
                    "decoders": a.decoders,
                    "encoders": a.encoders,
                })),
            })
        );
        let keys = [
            (FallbackReason::ForcedByEnv, "forcedByEnv"),
            (
                FallbackReason::PreferredCannotPresent,
                "preferredCannotPresent",
            ),
            (FallbackReason::NoHardwareAdapter, "noHardwareAdapter"),
            (FallbackReason::DeviceLost, "deviceLost"),
        ];
        for (reason, key) in keys {
            let view = GpuInfoView::from(&GpuInfo {
                fallback: Some(reason),
                ..info.clone()
            });
            assert_eq!(serde_json::to_value(view.fallback).unwrap(), key);
        }
        let kinds = [
            (DeviceKind::Discrete, "discrete"),
            (DeviceKind::Integrated, "integrated"),
            (DeviceKind::Virtual, "virtual"),
            (DeviceKind::Software, "software"),
            (DeviceKind::Other, "other"),
        ];
        for (kind, key) in kinds {
            let view = GpuInfoView::from(&GpuInfo {
                device_type: kind,
                ..info.clone()
            });
            assert_eq!(serde_json::to_value(view.device_type).unwrap(), key);
        }
    }

    #[test]
    fn a_speed_curve_is_sent_ready_to_draw() {
        use app_core::SpeedCurveChoice;
        use app_core::command::{Command, SetSpeedCurve, SplitClips};
        use app_core::media::samples;

        let mut project = Project::new("View");
        project.media = vec![samples::video(1)];
        let mut clip = Clip::color("C", Time::ZERO, Time::from_seconds(4), Rgba8::BLACK);
        clip.source = ClipSource::media_at(project.media[0].id, Time::from_seconds(1));
        clip.audio = Some(AudioProps::default());
        let id = clip.id;
        project.tracks[0].clips.push(clip);
        let choice = SpeedCurveChoice::Preset {
            preset: SpeedCurvePreset::Hero,
        };
        let mut command = SetSpeedCurve::new(vec![id], &choice).unwrap();
        command.apply(&mut project).unwrap();

        let whole = project.tracks[0].clips[0].clone();
        let view = SpeedCurveView::of(&whole).unwrap();
        assert_eq!(view.points, SpeedCurvePreset::Hero.points());
        assert_eq!(view.map.len(), 5 * 8 + 1);
        assert_eq!(
            (view.map[0].offset, view.map[0].source),
            (Time::ZERO, whole.source_in())
        );
        assert_eq!(
            (view.map[40].offset, Some(view.map[40].source)),
            (whole.duration, whole.source_end())
        );
        for w in view.map.windows(2) {
            assert!(w[0].offset < w[1].offset && w[0].source < w[1].source);
            // Between entries the straight line is close to the clip's own map.
            let middle = Time((w[0].offset.flicks() + w[1].offset.flicks()) / 2);
            let line = (w[0].source.flicks() + w[1].source.flicks()) / 2;
            let exact = whole.source_time(middle).unwrap().flicks();
            assert!((line - exact).abs() < app_core::FLICKS_PER_SECOND / 500);
        }

        // The second half of a split, reversed: its own window, downwards.
        let at = Time(whole.duration.flicks() / 2 + 1);
        SplitClips::new(vec![id], at).apply(&mut project).unwrap();
        let mut half = project.tracks[0].clips[1].clone();
        if let ClipSource::Media { reverse, .. } = &mut half.source {
            *reverse = true;
        }
        let view = SpeedCurveView::of(&half).unwrap();
        assert!(app_core::speed_curve::curve_points_valid(&view.points));
        assert_eq!(view.points[0].speed.percent(), 40);
        let last = view.map.len() - 1;
        assert_eq!(view.map[last].source, half.source_in());
        assert!(view.map.windows(2).all(|w| w[0].source > w[1].source));

        let state = serde_json::to_value(&view).unwrap();
        assert_eq!(state["map"][0]["offset"], 0);
        assert_eq!(
            SpeedCurveView::of(&Clip::color("C", Time::ZERO, Time(9), Rgba8::BLACK)),
            None
        );
    }

    /// A compound is sent as one clip with the length of its content; what is inside is not sent,
    /// but its media count as used.
    #[test]
    fn a_compound_is_sent_without_its_content() {
        use app_core::command::{CombineClips, Command, SetClipSpeed};
        use app_core::media::samples;

        let mut project = Project::new("View");
        project.media = vec![samples::video(1)];
        let video = project.media[0].id;
        let mut clip = Clip::color("C", Time::ZERO, Time::from_seconds(4), Rgba8::BLACK);
        clip.source = ClipSource::media_at(video, Time::from_seconds(1));
        clip.audio = Some(AudioProps::default());
        let id = clip.id;
        project.tracks[0].clips.push(clip);
        let mut combine = CombineClips::new(vec![id], "Compound 1");
        combine.apply(&mut project).unwrap();
        let twice = app_core::Speed::new(200).unwrap();
        SetClipSpeed::new(vec![combine.clip_id()], twice)
            .apply(&mut project)
            .unwrap();

        let view = ProjectState::new(
            &Document::new(project.clone()),
            1,
            None,
            false,
            &crate::media_status::MediaStatuses::default(),
            &app_core::effects::EffectCatalog::default(),
            &engine::render::LutStore::default(),
        )
        .project;
        assert_eq!(view.media[0].used_by, 1);
        let clip = &view.tracks[0].clips[0];
        assert_eq!(clip.source_duration, Some(Time::from_seconds(4)));
        assert_eq!(clip.source_end, Some(Time::from_seconds(4)));
        assert_eq!(clip.duration, Time::from_seconds(2));
        assert_eq!(
            clip.handles.as_ref().map(|h| (h.before, h.after)),
            Some((Time::ZERO, Time::ZERO))
        );
        assert_eq!(
            serde_json::to_value(&clip.source).unwrap(),
            serde_json::json!({
                "kind": "compound", "sourceIn": 0, "speed": 200, "reverse": false,
                "contentDuration": Time::from_seconds(4), "clipCount": 1
            })
        );
    }

    #[test]
    fn project_view_counts_media_users_and_copies_clip_sources() {
        use app_core::media::samples;

        let mut project = Project::new("View");
        project.media = vec![samples::video(1), samples::image(2)];
        let video = project.media[0].id;
        let mut clip = Clip::color("C", Time::ZERO, Time(10), app_core::Rgba8::BLACK);
        clip.source = ClipSource::Media {
            media: video,
            source_in: Time(5),
            speed: app_core::Speed::new(250).unwrap(),
            reverse: true,
            loop_len: None,
            curve: None,
        };
        project.tracks[0].clips.push(clip);
        let mut freeze = Clip::color("F", Time(10), Time(10), app_core::Rgba8::BLACK);
        freeze.source = ClipSource::Freeze {
            media: video,
            source_time: Time(7),
        };
        project.tracks[0].clips.push(freeze);
        assert_eq!(project.validate(), Ok(()));

        let view = ProjectState::new(
            &Document::new(project.clone()),
            1,
            None,
            false,
            &crate::media_status::MediaStatuses::default(),
            &app_core::effects::EffectCatalog::default(),
            &engine::render::LutStore::default(),
        )
        .project;
        assert_eq!(
            view.media[0].used_by, 2,
            "the freeze frame uses the video too"
        );
        assert_eq!(view.media[1].used_by, 0);
        assert_eq!(view.main_track, project.main_track);
        assert!(view.magnetic);
        let clip = &view.tracks[0].clips[0];
        assert_eq!(clip.source_duration, Some(Time::from_seconds(5)));
        assert_eq!(clip.source_end, Some(Time(30)), "10 flicks at 2.5x from 5");
        let json = serde_json::to_value(clip).unwrap();
        assert_eq!(
            json["source"],
            serde_json::json!({
                "kind": "media", "media": video, "sourceIn": 5, "speed": 250, "reverse": true
            })
        );
        assert_eq!(json["sourceEnd"], 30);
        let freeze = serde_json::to_value(&view.tracks[0].clips[1]).unwrap();
        assert_eq!(
            freeze["source"],
            serde_json::json!({ "kind": "freeze", "media": video, "sourceTime": 7 })
        );
        assert_eq!(freeze["sourceEnd"], serde_json::Value::Null);
        assert_eq!(freeze["sourceDuration"], Time::from_seconds(5).flicks());
        assert_eq!(json["visual"]["fit"], "fit");
        assert_eq!(
            serde_json::to_value(&view.background).unwrap(),
            serde_json::json!({ "kind": "color", "color": "#000000ff" })
        );
    }

    #[test]
    fn cache_size_is_a_string() {
        let info = CacheInfo::new(
            Path::new("/c/cutframe-cache"),
            crate::preferences::CacheStats {
                size_bytes: u64::MAX,
                files: 2,
            },
        );
        assert_eq!(
            serde_json::to_value(info).unwrap(),
            serde_json::json!({
                "path": "/c/cutframe-cache",
                "sizeBytes": "18446744073709551615",
                "files": 2,
            })
        );
    }

    #[test]
    fn job_stages_serialize_as_stable_keys() {
        let cases = [
            (JobStage::Probing, "probing"),
            (JobStage::GeneratingPreviews, "generatingPreviews"),
            (JobStage::CheckingMedia, "checkingMedia"),
            (JobStage::SearchingFolder, "searchingFolder"),
            (JobStage::ProbingEncoders, "probingEncoders"),
            (JobStage::ExportPreparing, "exportPreparing"),
            (JobStage::ExportEncoding, "exportEncoding"),
            (JobStage::ExportFinalizing, "exportFinalizing"),
            (JobStage::MakingProxy, "makingProxy"),
            (JobStage::RenderingPreview, "renderingPreview"),
        ];
        for (stage, key) in cases {
            assert_eq!(serde_json::to_value(stage).unwrap(), key);
        }
    }

    #[test]
    fn encoder_keys_match_the_engine_and_the_env_variable() {
        use engine::export::encoders::EncoderKind as Engine;
        for kind in Engine::ALL {
            let view = EncoderKind::from(kind);
            assert_eq!(serde_json::to_value(view).unwrap(), kind.key());
            assert_eq!(Engine::from(view), kind);
        }
        for (codec, key) in [(VideoCodec::H264, "h264"), (VideoCodec::Hevc, "hevc")] {
            assert_eq!(serde_json::to_value(codec).unwrap(), key);
            assert_eq!(
                VideoCodec::from(engine::export::plan::VideoCodec::from(codec)),
                codec
            );
        }
    }

    #[test]
    fn capabilities_list_every_candidate_in_order() {
        use engine::export::encoders::{
            EncoderError, EncoderFilter, EncoderKind as Engine, OptionSet, ProbeReport, candidates,
        };
        use engine::export::plan::VideoCodec as EngineCodec;
        // The platform's chain: NVENC first on Windows, VideoToolbox on macOS.
        let first = candidates(EngineCodec::H264)[0];
        let h264 = candidates(EngineCodec::H264).len();
        let report = ProbeReport::run_with(&EncoderFilter::default(), |kind, _| {
            if kind == first || kind == Engine::OpenH264 {
                Ok(OptionSet::Full)
            } else {
                Err(EncoderError::NotInBuild("fake"))
            }
        });
        let caps = ExportCapabilities::from(&report);
        assert!(caps.probed);
        assert_eq!(
            caps.encoders.len(),
            h264 + candidates(EngineCodec::Hevc).len()
        );
        assert_eq!(
            caps.encoders[0],
            EncoderStatus {
                codec: VideoCodec::H264,
                encoder: EncoderKind::from(first),
                hardware: true,
                available: true,
            }
        );
        assert_eq!(
            serde_json::to_value(caps.encoders[h264 - 1]).unwrap(),
            serde_json::json!({
                "codec": "h264",
                "encoder": "openH264",
                "hardware": false,
                "available": true,
            })
        );
        assert!(!caps.encoders[1].available);
        assert_eq!(caps.encoders[h264].codec, VideoCodec::Hevc);
        assert_eq!(
            serde_json::to_value(ExportCapabilities::PENDING).unwrap(),
            serde_json::json!({ "probed": false, "encoders": [] })
        );
    }
}

/// A font family the UI can pick for a title (`list_fonts`). Family names are font data, not app
/// text (ADR-0003 §5 holds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FontFamilyInfo {
    pub family: String,
    /// Where it comes from; a family in several places reports the first of bundled, imported,
    /// system.
    pub source: FontSource,
    /// Available faces, sorted by (italic, weight).
    pub styles: Vec<FontStyleInfo>,
}

/// Where a font family comes from (the font picker's groups).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum FontSource {
    Bundled,
    Imported,
    System,
}

/// One face of a family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FontStyleInfo {
    /// 100..=900.
    pub weight: u16,
    pub italic: bool,
}

/// The result of `import_fonts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FontImport {
    /// Families added or already present, in file order, without duplicates.
    pub families: Vec<String>,
    pub rejected: Vec<RejectedFont>,
}

/// A file `import_fonts` did not add.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RejectedFont {
    pub path: String,
    pub reason: FontRejectReason,
}

/// Why a font file was rejected. The UI translates it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum FontRejectReason {
    /// Not a `.ttf`, `.otf` or `.ttc`, or no face could be read from it.
    NotAFont,
    /// The file could not be read.
    Unreadable,
}

impl FontFamilyInfo {
    pub fn from_engine(family: &engine::text::FontFamily) -> Self {
        use engine::text::FontOrigin;
        Self {
            family: family.family.clone(),
            source: match family.origin {
                FontOrigin::Bundled => FontSource::Bundled,
                FontOrigin::Imported => FontSource::Imported,
                FontOrigin::System => FontSource::System,
            },
            styles: family
                .styles
                .iter()
                .map(|s| FontStyleInfo {
                    weight: s.weight,
                    italic: s.italic,
                })
                .collect(),
        }
    }
}

impl FontImport {
    pub fn from_engine(report: engine::text::ImportReport) -> Self {
        use engine::text::RejectReason;
        Self {
            families: report.families,
            rejected: report
                .rejected
                .into_iter()
                .map(|(path, reason)| RejectedFont {
                    path: path.to_string_lossy().into_owned(),
                    reason: match reason {
                        RejectReason::NotAFont => FontRejectReason::NotAFont,
                        RejectReason::Unreadable => FontRejectReason::Unreadable,
                    },
                })
                .collect(),
        }
    }
}

/// A speech model of auto captions (ADR-0011 §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SpeechModel {
    /// large-v3-turbo q5_0 (574 MB): the better Polish transcripts; the default.
    Accurate,
    /// small q8_0 (264 MB): quicker, more mistakes.
    Fast,
}

impl From<SpeechModel> for speech::ModelKind {
    fn from(model: SpeechModel) -> Self {
        match model {
            SpeechModel::Accurate => Self::Accurate,
            SpeechModel::Fast => Self::Fast,
        }
    }
}

/// A speech model and whether it is on this computer (`list_speech_models`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SpeechModelInfo {
    pub model: SpeechModel,
    /// Download size in bytes, a decimal string (ADR-0003 §3).
    pub bytes: String,
    pub downloaded: bool,
    /// Bytes of an interrupted download already on disk (decimal string), if any.
    pub partial_bytes: Option<String>,
}

/// A model that makes cutouts (ADR-0018 §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum CutoutModel {
    /// MODNet: everybody in the picture.
    People,
    /// SlimSAM-77-uniform: one tracked object.
    Object,
}

/// A cutout model and whether it is on this computer (`listCutoutModels`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CutoutModelInfo {
    pub model: CutoutModel,
    /// Download size in bytes, a decimal string (ADR-0003 §3).
    pub bytes: String,
    pub downloaded: bool,
    /// Bytes of an interrupted download already on disk (decimal string), if any.
    pub partial_bytes: Option<String>,
}

/// Whether the cutout of a clip is prepared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CutoutState {
    /// Everything the clip shows is prepared.
    Ready {
        /// The object is not tracked over all of what the clip shows; nothing is kept there.
        gaps: bool,
    },
    /// `startCutout` has something to do.
    Missing {
        /// It was prepared before the clip was changed (e.g. trimmed longer, or a brush stroke).
        outdated: bool,
    },
    /// The running job prepares what is missing.
    Preparing,
    /// Cannot be prepared: the media file is offline or changed.
    Unavailable,
}

/// One clip of [`CutoutStates`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ClipCutout {
    pub clip: ClipId,
    pub state: CutoutState,
}

/// The cutouts of the open project (`getCutoutStates`, `cutoutStatesChanged`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CutoutStates {
    /// Grows with every change. Ignore states older than the ones you have.
    pub revision: u32,
    /// Every clip with an enabled effect that reads its cutout, those inside compound clips too.
    pub clips: Vec<ClipCutout>,
    /// Every clip with an enabled effect that reads its faces (`EffectInfo.faces`), in the same way;
    /// `startFaceAnalysis` prepares them.
    pub faces: Vec<ClipCutout>,
}

/// What the search by content can do now (`getContentSearchStatus`, design `content-search.md` §6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ContentSearchStatus {
    /// Download size of the models in bytes, a decimal string (ADR-0003 §3).
    pub model_bytes: String,
    /// Bytes of them already on this computer, an interrupted download included (decimal string).
    pub model_bytes_on_disk: String,
    pub downloaded: bool,
    /// Videos and images that were looked through.
    pub searchable: u32,
    /// Those that `startContentIndexing` would look through.
    pub pending: u32,
    /// Those that are missing, changed or cannot be read.
    pub skipped: u32,
    /// The running indexing.
    pub job: Option<JobId>,
}

/// What to search the media for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ContentQuery {
    /// A description, in Polish or English (the model knows more languages).
    Text { text: String },
    /// Pictures that look like the one `media` shows at `time` (media time).
    Picture { media: MediaId, time: Time },
}

/// A moment found by `searchContent`. Media times.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ContentMatch {
    pub media: MediaId,
    pub start: Time,
    /// Equal to `start` for an image.
    pub end: Time,
    /// Where it fits best.
    pub best: Time,
}

/// Blur or mosaic for the faces: the `privacy-blur` `mode` choice ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum FaceBlurMode {
    Blur,
    Mosaic,
}

impl FaceBlurMode {
    /// The `privacy-blur` choice id.
    pub fn choice(self) -> &'static str {
        match self {
            FaceBlurMode::Blur => "blur",
            FaceBlurMode::Mosaic => "mosaic",
        }
    }
}

/// What `start_face_blur` blurs and how (design `face-tracking.md` §4.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FaceBlurRequest {
    pub clip: app_core::ClipId,
    pub mode: FaceBlurMode,
    /// `privacy-blur` `strength`, 0.005..=0.15.
    pub strength: f32,
}

/// What `start_object_tracking` tracks (design `region-tracking.md` §4.1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ObjectTrackingRequest {
    pub clip: ClipId,
    /// Timeline time of the frame the box was drawn on (the playhead); inside the clip.
    pub at: Time,
    /// The box in the clip's upright source picture: centre and size in 0..1 (x right, y down).
    pub center: app_core::Vec2,
    pub size: app_core::Vec2,
}

/// What `start_object_removal` takes out (design `object-removal.md` §7).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ObjectRemovalRequest {
    pub clip: ClipId,
    /// A tracked object (or face) of the clip.
    pub region: TrackedRegionId,
    /// How much larger than the tracked box the replaced area is on every side, as a fraction of the
    /// box, 0..=1.
    pub margin: f32,
}

/// What `start_auto_reframe` works on (design `motion-analysis.md` §8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AutoReframeRequest {
    pub clips: Vec<ClipId>,
    /// The tracked object to keep in view (one clip only); `null` finds the main face by itself.
    pub region: Option<TrackedRegionId>,
}

/// What `start_adding_highlights` adds (design `auto-highlights-edit.md` §5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AddHighlightsRequest {
    /// The analysed clip.
    pub clip: ClipId,
    /// From the start of the clip, not overlapping, in any order.
    pub ranges: Vec<TimeRange>,
    /// What the new clips are called, before their number (localised by the UI).
    pub name: String,
    /// Also makes the project 1080 x 1920 and keeps the main face of each copy in view.
    pub vertical: bool,
}

/// What `blur_tracked_regions` adds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RegionBlurRequest {
    pub clip: ClipId,
    /// The regions to blur, 1 to 8.
    pub regions: Vec<TrackedRegionId>,
    pub mode: FaceBlurMode,
    /// `privacy-blur` `strength`, 0.005..=0.15.
    pub strength: f32,
}

/// What `follow_tracked_region` keys.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FollowRegionRequest {
    /// The clip that moves (title, sticker, shape, picture-in-picture).
    pub follower: ClipId,
    /// The video clip the region was tracked in, overlapping `follower` in time.
    pub source: ClipId,
    pub region: TrackedRegionId,
    /// The anchor (the playhead): the follower keeps its offset from the object there.
    pub at: Time,
}

/// What `attach_tracked_region` keys.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AttachRegionRequest {
    pub instance: app_core::command::EffectInstanceRef,
    pub region: TrackedRegionId,
}

/// Why a tracking run stored nothing (`ObjectTrackingReport.failure`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum TrackingFailure {
    /// The box has almost no texture (grey-level spread too low to match).
    NoDetail,
    /// Lost within the first 3 frames in both directions.
    LostAtStart,
}

/// What `start_transcription` transcribes with and how the captions look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionSettings {
    pub model: SpeechModel,
    /// A whisper language code (`"pl"`, `"en"`, ...); `null` detects the language.
    pub language: Option<String>,
    /// The style of the new captions (a preset from the UI).
    pub style: app_core::TextStyle,
    /// Vertical position of the captions, canvas heights from the centre (-0.5..=0.5).
    pub position_y: f32,
    /// Characters per caption line (10..=80); 32, or 20 for a vertical canvas.
    pub max_chars: u32,
    /// The user agreed to download the model if it is missing.
    pub allow_download: bool,
    /// Asks for filler words ("yyy", "um") in the spelling `findFillerWords` looks for. Ignored
    /// unless `language` is `"pl"` or `"en"`. Not every filler is written down even so.
    pub keep_fillers: bool,
}

/// A voice that can read texts aloud (`listVoices`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct VoiceInfo {
    /// Opaque; for `startTextToSpeech`.
    pub id: String,
    /// The operating system's name for it. Data, not UI text.
    pub name: String,
    /// BCP 47, e.g. `"pl-PL"`.
    pub language: String,
}

/// The result of `import_subtitles_dialog`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleImport {
    /// The new caption track.
    pub track: TrackId,
    /// Captions added.
    pub captions: u32,
    /// Blocks or lines of the file skipped for unusable times.
    pub skipped: u32,
}

/// One effect package as the library shows it (`list_effects`, design `effects.md` §6). The
/// catalogue is immutable for the session, so the UI asks once and filters locally.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EffectInfo {
    pub id: EffectId,
    pub version: u32,
    pub kind: EffectKind,
    /// One of the fixed keys per kind (design §9.1); the UI translates it.
    pub category: String,
    pub name: LocalizedText,
    pub description: Option<LocalizedText>,
    /// Search-only tags, by locale.
    pub tags: BTreeMap<String, Vec<String>>,
    pub params: Vec<ParamInfo>,
    /// The preview strip, when the package has one.
    pub preview: Option<EffectPreview>,
    /// The suggested duration of a transition or an animation.
    pub default_duration: Option<Time>,
    /// The slots an animation package fills; empty for the other kinds.
    pub slots: Vec<AnimationSlot>,
    /// Whether a `combo` animation repeats every duration (design §4.6).
    pub looping: bool,
    /// Not shown in the library: a package with its own inspector section (`mask`,
    /// `chroma-key`) or an internal helper.
    pub hidden: bool,
    /// An animation that reveals text per char or word (F2.20, an `animation.reveal` block):
    /// offered for titles and captions only; `setClipAnimation` skips other clips.
    pub text_only: bool,
    /// It reads the clip's cutout: with it enabled the clip is in `CutoutStates`, and it does nothing
    /// where the cutout is not prepared.
    pub matte: bool,
    /// It reads where the clip's faces are: with it enabled the clip is in `CutoutStates.faces`, and it
    /// does nothing where they are not prepared (`startFaceAnalysis`).
    pub faces: bool,
}

/// What a text template adds (F2.19, design `text-advanced.md` §4): the data comes from the UI's
/// template list (style, the localised default text, animations, position).
#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TextTemplate {
    /// At most 10 000 bytes.
    pub content: String,
    pub style: app_core::text::TextStyle,
    /// At most one per slot; `combo` together with `in` or `out` is `invalidEdit`.
    pub animations: Vec<TemplateAnimation>,
    /// The clip position (canvas widths / heights from the centre); `null` = centred.
    pub position: Option<app_core::props::Vec2>,
}

/// One animation of a [`TextTemplate`], at its package's default duration.
#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TemplateAnimation {
    pub slot: AnimationSlot,
    pub effect: EffectId,
}

/// The preview strip of a package: `frames` tiles of 160 x 90 side by side, served by
/// `/effect/<id>/preview?v=<version>` (design §9.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EffectPreview {
    pub frames: u32,
    /// The package version the strip belongs to; the `v` of its `media://` URL.
    pub version: String,
}

/// One parameter of a package, with everything a widget needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ParamInfo {
    pub id: String,
    pub name: LocalizedText,
    /// The type and its limits, tagged by `type`.
    pub spec: ParamSpecView,
    /// The value an instance uses when the user did not change it.
    pub default: ParamValue,
    /// Whether keyframes may animate it (task 0520).
    pub animatable: bool,
    /// Widget hint for a `float` parameter.
    pub ui: Option<ParamUi>,
    /// Unit hint for a `float` parameter.
    pub unit: Option<ParamUnit>,
}

/// The type of a parameter with its limits (design §3.2), tagged by `type`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ParamSpecView {
    Float {
        min: f32,
        max: f32,
        step: Option<f32>,
    },
    Int {
        min: i32,
        max: i32,
    },
    Bool {},
    Choice {
        options: Vec<ChoiceOptionView>,
    },
    Color {},
    Point {},
    /// A list of control points; an empty one is the neutral curve and the default.
    Curve {
        domain: app_core::effects::CurveDomain,
    },
}

/// One option of a `choice` parameter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceOptionView {
    pub id: String,
    pub name: LocalizedText,
}

impl EffectInfo {
    /// The library's view of a loaded package.
    pub fn from_package(package: &Package) -> Self {
        let manifest = &package.manifest;
        Self {
            id: manifest.id.clone(),
            version: manifest.version,
            kind: manifest.kind,
            category: manifest.category.clone(),
            name: manifest.name.clone(),
            description: manifest.description.clone(),
            tags: manifest.tags.clone(),
            params: manifest.params.iter().map(ParamInfo::from_spec).collect(),
            preview: package.preview().map(|_| EffectPreview {
                frames: PREVIEW_FRAMES,
                version: manifest.version.to_string(),
            }),
            default_duration: manifest.default_duration_ms().map(millis),
            slots: manifest.slots().to_vec(),
            looping: manifest.looping(),
            hidden: manifest.hidden,
            text_only: manifest.text_only(),
            matte: manifest.matte.is_some(),
            faces: manifest.faces,
        }
    }
}

impl ParamInfo {
    fn from_spec(spec: &app_core::effects::ParamSpec) -> Self {
        Self {
            id: spec.id.clone(),
            name: spec.name.clone(),
            spec: match &spec.kind {
                ParamType::Float {
                    min,
                    max,
                    step,
                    default: _,
                } => ParamSpecView::Float {
                    min: *min,
                    max: *max,
                    step: *step,
                },
                ParamType::Int {
                    min,
                    max,
                    default: _,
                } => ParamSpecView::Int {
                    min: *min,
                    max: *max,
                },
                ParamType::Bool { default: _ } => ParamSpecView::Bool {},
                ParamType::Choice {
                    default: _,
                    options,
                } => ParamSpecView::Choice {
                    options: options
                        .iter()
                        .map(|option| ChoiceOptionView {
                            id: option.id.clone(),
                            name: option.name.clone(),
                        })
                        .collect(),
                },
                ParamType::Color { default: _ } => ParamSpecView::Color {},
                ParamType::Point { default: _ } => ParamSpecView::Point {},
                ParamType::Curve { domain } => ParamSpecView::Curve { domain: *domain },
            },
            default: spec.default_value(),
            animatable: spec.kind.animatable(),
            ui: spec.ui,
            unit: spec.unit,
        }
    }
}

/// Milliseconds as `Time` (flicks), rounded down: durations are whole frames in the end.
fn millis(milliseconds: u32) -> Time {
    Time::from_flicks(i64::from(milliseconds) * app_core::FLICKS_PER_SECOND / 1000)
}

/// The loudness of a whole render (EBU R128 / ITU-R BS.1770-4, audio-polish.md §5.2): a
/// `measureLoudness` job or an export. `None` = not measurable (silence, or everything below the
/// −70 LUFS absolute gate).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LoudnessMeasurement {
    /// Integrated loudness, LUFS (gated).
    pub integrated: Option<f32>,
    /// Loudness range, LU (EBU Tech 3342).
    pub range: Option<f32>,
    /// Maximum true peak of both channels, dBTP (4x, BS.1770-4 Annex 2).
    pub true_peak: Option<f32>,
    /// Highest momentary (400 ms) loudness, LUFS (read every 100 ms).
    pub max_momentary: Option<f32>,
    /// Highest short-term (3 s) loudness, LUFS (read every 100 ms).
    pub max_short_term: Option<f32>,
    /// The YouTube target the verdict uses, LUFS (−14; data, so the UI never hard-codes it).
    pub target: f32,
    /// The master volume that would put `integrated` on `target` (linear, clamped to 0..=4);
    /// `None` within 1 LU of the target or when not measurable.
    pub suggested_master_volume: Option<f32>,
    /// The `ProjectState.revision` the measurement was made from (the UI marks it stale when
    /// the project changed since).
    pub revision: u64,
}

impl LoudnessMeasurement {
    /// The view of `measured`, made from a project with `master_volume` at `revision`.
    pub fn new(
        measured: engine::audio::LoudnessMeasurement,
        master_volume: f32,
        revision: u64,
    ) -> Self {
        Self {
            integrated: measured.integrated,
            range: measured.range,
            true_peak: measured.true_peak,
            max_momentary: measured.max_momentary,
            max_short_term: measured.max_short_term,
            target: engine::audio::loudness::YOUTUBE_TARGET_LUFS,
            suggested_master_volume: engine::audio::loudness::suggested_master_volume(
                master_volume,
                measured.integrated,
            ),
            revision,
        }
    }
}

/// The live loudness in `audio-levels` (audio-polish.md §5.2.2): the newest reading that became
/// audible in the event's window.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LiveLoudness {
    /// Momentary loudness (400 ms), LUFS; `None` until 400 ms of audio played, or below −70.
    pub momentary: Option<f32>,
    /// Short-term loudness (3 s), LUFS; `None` until 3 s of audio played, or below −70.
    pub short_term: Option<f32>,
    /// Integrated since playback started (gated), LUFS.
    pub integrated: Option<f32>,
    /// Maximum true peak since playback started, dBTP; `None` for silence.
    pub true_peak: Option<f32>,
}

impl From<engine::audio::LiveLoudness> for LiveLoudness {
    fn from(live: engine::audio::LiveLoudness) -> Self {
        Self {
            momentary: live.momentary,
            short_term: live.short_term,
            integrated: live.integrated,
            true_peak: live.true_peak,
        }
    }
}

/// A stereo peak, linear (1.0 = 0 dBFS).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, specta::Type)]
pub struct StereoLevel {
    pub left: f32,
    pub right: f32,
}

/// One track's peak in an `audio-levels` event, linear (1.0 = 0 dBFS): after clip volume, fade,
/// pan and track volume, before the master volume.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct TrackLevel {
    pub track: TrackId,
    pub peak: f32,
}

/// An audio input device for the Voiceover panel (design `audio-basics.md` §4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AudioInput {
    /// Stable across runs; pass it to `openRecorder` and keep it in `recordingInput`.
    pub id: String,
    /// The device's description from the operating system, for display (not translated).
    pub name: String,
    /// The system's default input.
    pub is_default: bool,
    /// Input channels of the device's default format (0 if unknown).
    pub channels: u16,
}

/// Which input channel becomes the mono recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum InputChannel {
    /// The average of inputs 1 and 2 (a mono device: its only input).
    #[default]
    Mix,
    /// Input 1 only.
    First,
    /// Input 2 only (input 1 on a mono device).
    Second,
}

impl From<InputChannel> for engine::audio::record::InputChannel {
    fn from(channel: InputChannel) -> Self {
        match channel {
            InputChannel::Mix => Self::Mix,
            InputChannel::First => Self::First,
            InputChannel::Second => Self::Second,
        }
    }
}

/// The input the recorder opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecorderInfo {
    /// The device id (as in `AudioInput.id`).
    pub input: String,
    /// The device's description, for display.
    pub name: String,
    pub sample_rate: u32,
    pub channels: u16,
}

impl From<&engine::audio::record::RecorderInfo> for RecorderInfo {
    fn from(info: &engine::audio::record::RecorderInfo) -> Self {
        Self {
            input: info.input.clone(),
            name: info.name.clone(),
            sample_rate: info.sample_rate,
            channels: info.channels,
        }
    }
}

/// The recorder's state in `recorder-status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum RecorderState {
    /// Open: the input meter runs, nothing is written.
    Monitoring,
    /// A take is being written.
    Recording,
    /// The recorder closed (`closeRecorder`, or the device was lost).
    Closed,
}

/// A recording problem, reported until the next take or `openRecorder`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum RecorderProblem {
    /// The microphone was unplugged or failed. An active take was kept as if Stop was pressed.
    DeviceLost,
    /// The take could not be written (disk full, file locked); it ends where writing stopped.
    WriteFailed,
    /// The computer could not keep up: some input was lost and replaced by silence (the take
    /// stays in sync).
    DroppedAudio,
}
