//! Invariants of a [`Project`], checked when a file is loaded (ADR-0002 §3) and when settings change.
//!
//! An invalid project is reported, never repaired: every command may assume these invariants hold.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::media::{MediaId, MediaKind, MediaValidationError, validate_media};
use crate::model::{
    CanvasBackground, Clip, ClipId, ClipSource, GroupId, LinkId, Project, ProjectSettings,
    TimelineRef, Track, TrackId, TrackKind,
};
use crate::props::PropertyName;
use crate::time::{MAX_IPC_FLICKS, Speed, Time};

/// Canvas width and height limits, in pixels. Both must also be even (yuv420 encoders need it).
pub const CANVAS_SIZE_RANGE: std::ops::RangeInclusive<u32> = 16..=8192;
/// Highest supported frame rate, in frames per second. The lowest is 1.
pub const MAX_FPS: u32 = 240;
/// Supported audio sample rates, in Hz.
pub const SAMPLE_RATES: [u32; 2] = [44_100, 48_000];

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum ValidationError {
    /// Project, track and clip ids share one id space, the ones inside compounds included.
    #[error("id {0} is used more than once")]
    DuplicateId(Uuid),
    #[error("project name is empty")]
    EmptyName,
    #[error("clip {clip:?} has a duration that is not positive")]
    ClipNotPositive { clip: ClipId },
    #[error("clip {clip:?} starts before zero")]
    ClipNegativeStart { clip: ClipId },
    #[error("clip {clip:?} ends after the largest supported time")]
    TimeOutOfRange { clip: ClipId },
    #[error("clip {clip:?} on track {track:?} starts before the clip before it")]
    ClipsOutOfOrder { track: TrackId, clip: ClipId },
    #[error("clips {first:?} and {second:?} on track {track:?} overlap")]
    ClipsOverlap {
        track: TrackId,
        first: ClipId,
        second: ClipId,
    },
    #[error("canvas size {width}x{height} is not even or outside 16..=8192")]
    CanvasSize { width: u32, height: u32 },
    #[error("frame rate {num}/{den} is outside 1..=240 fps")]
    FrameRateRange { num: u32, den: u32 },
    #[error("sample rate {0} Hz is not supported")]
    SampleRate(u32),
    /// A media asset breaks a media invariant (design `media-import.md` §3).
    #[error(transparent)]
    Media(#[from] MediaValidationError),
    #[error("main track {0:?} is not a video track of the project")]
    MainTrack(TrackId),
    /// Tracks must be overlay (video, text, caption) tracks, then the main track, then audio tracks.
    #[error("track {0:?} is in the wrong section")]
    TrackSection(TrackId),
    /// The clip's source, or its visual/audio props, cannot live on its track (§3.3).
    #[error("clip {clip:?} does not fit its {kind:?} track")]
    ClipTrackMismatch { clip: ClipId, kind: TrackKind },
    #[error("clip {clip:?} references media {media} that is not in the project")]
    ClipMediaMissing { clip: ClipId, media: MediaId },
    /// The media's kind or audio does not match the clip (e.g. audio props without audio).
    #[error("clip {clip:?} does not match the type of media {media}")]
    ClipMediaMismatch { clip: ClipId, media: MediaId },
    /// `source_in` is negative, or the used range runs past the media's end (images: not 0; a
    /// compound may show more than its content, up to the largest supported time).
    #[error("clip {clip:?} uses a source range outside its media")]
    SourceRange { clip: ClipId },
    #[error("the magnetic main track has a gap or overlap before clip {clip:?}")]
    MainTrackNotContiguous { clip: ClipId },
    #[error("link {0:?} has fewer than two clips")]
    LinkTooSmall(LinkId),
    #[error("link {0:?} has two clips on one track")]
    LinkSameTrack(LinkId),
    #[error("group {0:?} has fewer than two clips")]
    GroupTooSmall(GroupId),
    #[error("clip {clip:?} has property {property} out of range")]
    PropertyRange {
        clip: ClipId,
        property: PropertyName,
    },
    /// A text clip's content is longer than [`crate::text::MAX_TEXT_LEN`] bytes.
    #[error("text clip {clip:?} is too long")]
    TextTooLong { clip: ClipId },
    /// A text clip's style has a field out of range (design `text.md` §3).
    #[error("text clip {clip:?} has style field {field} out of range")]
    TextStyle {
        clip: ClipId,
        field: crate::text::TextStyleField,
    },
    /// A text clip's word timings break the caption-word rules (design `captions.md` §3.1).
    #[error("text clip {clip:?} has invalid word timings")]
    CaptionWords { clip: ClipId },
    /// A text clip's rich-text spans break their rules (design `text-advanced.md` §3.1): out of
    /// order, overlapping, empty, off char boundaries, without an override, adjacent equal
    /// styles, an override out of range or more than [`crate::text::MAX_TEXT_SPANS`].
    #[error("text clip {clip:?} has invalid rich-text spans")]
    TextSpans { clip: ClipId },
    /// The YouTube texts are over their limits or not as [`crate::ProjectMetadata`] stores them.
    #[error("the video's title, description, hashtags or chapters are invalid")]
    Metadata,
    /// A blur amount outside 0..=1, or an image background that is not an image asset.
    #[error("the canvas background is invalid")]
    Background,
    /// A clip's in/out/combo animations break their rules (design `effects.md` §4.2): a slot on a
    /// clip without `visual`, a duration that is not positive, an effect version below 1, or a
    /// combo together with an in or an out animation.
    #[error("clip {clip:?} has invalid animations")]
    ClipAnimations { clip: ClipId },
    /// Markers are sorted, unique and inside their range (timeline or the clip).
    #[error("marker {0:?} is out of order or out of range")]
    Marker(crate::model::MarkerId),
    #[error("marker id {0:?} is used more than once")]
    DuplicateMarker(crate::model::MarkerId),
    /// A clip's effect stack breaks its rules (task 0540 §J): effects on a clip that neither
    /// draws nor is an adjustment clip, a version below 1, a `mix` outside `0..=1`, a
    /// non-finite number, keyframes outside the clip or out of order, or a LUT that is not in
    /// `Project.luts`. Whether the package exists is the catalogue's business (`missing`).
    #[error("clip {clip:?} has an invalid effect stack")]
    ClipEffects { clip: ClipId },
    /// Effect instance ids are unique within the project (their own id space).
    #[error("effect instance id {0:?} is used more than once")]
    DuplicateEffect(crate::effects::EffectInstanceId),
    /// A LUT id used more than once, or a blank LUT name.
    #[error("LUT {0:?} is invalid or used more than once")]
    Lut(crate::model::LutId),
    /// A clip's transition breaks its rules (design `effects.md` §4.2): not on a video track, no
    /// next clip starting exactly at the clip's end, a duration that is not positive, a version
    /// below 1, a non-finite parameter, or the halves of the transitions into and out of a clip
    /// that do not fit inside it. Whether the package exists is the catalogue's business.
    #[error("clip {clip:?} has an invalid transition")]
    ClipTransition { clip: ClipId },
    /// A looping still breaks its rules (design `stickers-shapes.md` §3.5): a loop on media that
    /// is not an animated still or has sound, a loop length outside `0..=duration`, a
    /// `source_in` outside `0..loop_len`, or speed/reverse on a loop.
    #[error("clip {clip:?} has an invalid loop")]
    ClipLoop { clip: ClipId },
    /// A speed curve breaks its rules (design `compound-group-speed-curves.md` §3.1): invalid
    /// points ([`crate::SpeedCurve::is_valid`]), a constant speed next to it, or a curve on an
    /// image or a looping still.
    #[error("clip {clip:?} has an invalid speed curve")]
    SpeedCurve { clip: ClipId },
    /// Compounds lie deeper inside each other than [`crate::model::MAX_COMPOUND_DEPTH`].
    #[error("compound clip {clip:?} is nested too deep")]
    CompoundTooDeep { clip: ClipId },
    /// A shape clip's style has a field out of range (design `stickers-shapes.md` §3.3).
    #[error("shape clip {clip:?} has style field {field} out of range")]
    Shape {
        clip: ClipId,
        field: crate::shape::ShapeStyleField,
    },
    /// A tracked region breaks its rules (design `region-tracking.md` §3.1): a duplicate id, media
    /// that is not a video asset of the project, a number below 1 or used twice for its media and
    /// kind, a name that is not trimmed or not 1..=100 chars, samples that break
    /// `RegionTrack::check`, or more than `MAX_TRACKED_REGIONS` regions.
    #[error("tracked region {0:?} is invalid")]
    TrackedRegion(crate::tracking::TrackedRegionId),
    /// A motion path of this media breaks its rules (design `motion-analysis.md` §3): not a video of
    /// the project, `MotionPath::check`, or more than `MAX_MOTION_PATHS` paths.
    #[error("a motion path of media {0} is invalid")]
    MotionPath(MediaId),
    /// A removal breaks its rules (design `object-removal.md` §5): a repeated id or patch, not videos
    /// of the project, `ObjectRemoval::check`, or more than `MAX_REMOVALS`.
    #[error("object removal {0:?} is invalid")]
    ObjectRemoval(crate::removal::ObjectRemovalId),
    /// An enhanced version breaks its rules (design `video-upscaling.md` §5): a repeated id or file, not
    /// videos of the project, `Upscale::check`, or more than `MAX_UPSCALES`.
    #[error("upscale {0:?} is invalid")]
    Upscale(crate::upscale::UpscaleId),
    /// Only videos and freeze frames can be stabilised.
    #[error("clip {0:?} cannot be stabilised")]
    Stabilize(ClipId),
    /// An object cutout breaks its rules (design `local-cutout.md` §3): not on a video clip without a
    /// loop or a freeze frame, a region that is missing, of another media or not of kind `object`,
    /// more than [`crate::cutout::MAX_CUTOUT_MARKS`] marks, or a mark out of range.
    #[error("clip {0:?} has an invalid cutout")]
    Cutout(ClipId),
    /// A track volume that is not finite or outside `0..=MAX_TRACK_VOLUME` (F2.81).
    #[error("track {0:?} has a volume out of range")]
    TrackVolume(TrackId),
    /// A track's pan, equaliser, compressor or ducking is out of range.
    #[error("track {0:?} has audio settings out of range")]
    TrackAudio(TrackId),
    /// A master volume that is not finite or outside `0..=MAX_TRACK_VOLUME` (F2.81).
    #[error("the master volume is out of range")]
    MasterVolume,
}

impl ProjectSettings {
    /// Checks the ranges every project must satisfy. Used by load, new project and
    /// [`crate::command::SetProjectSettings`]. Flick alignment of the frame rate is already
    /// guaranteed by [`crate::FrameRate`].
    pub fn validate(&self) -> Result<(), ValidationError> {
        let size_ok = |v: u32| v.is_multiple_of(2) && CANVAS_SIZE_RANGE.contains(&v);
        if !size_ok(self.width) || !size_ok(self.height) {
            return Err(ValidationError::CanvasSize {
                width: self.width,
                height: self.height,
            });
        }
        let (num, den) = (self.frame_rate.num(), self.frame_rate.den());
        // 1 <= num/den <= MAX_FPS, in integers (u64: `MAX_FPS * den` overflows u32).
        if num < den || u64::from(num) > u64::from(MAX_FPS) * u64::from(den) {
            return Err(ValidationError::FrameRateRange { num, den });
        }
        if !SAMPLE_RATES.contains(&self.sample_rate) {
            return Err(ValidationError::SampleRate(self.sample_rate));
        }
        Ok(())
    }
}

impl Project {
    /// Checks every invariant (ADR-0002 §3, design `timeline-editing.md` §3.4): settings ranges, a
    /// non-blank name, unique ids, clips that have a positive duration, lie within
    /// `0..=MAX_IPC_FLICKS` and are sorted and non-overlapping on each track, the track sections
    /// around the main track, clip sources and props that fit their track and media, a contiguous
    /// main track while magnetic, links, groups, the canvas background and the track and master volumes. Clip times need not lie on
    /// the frame grid, so a frame-rate change never makes a project invalid. Media assets are
    /// checked by [`validate_media`]; their ids are unique among media (uuid v7 makes a clash with
    /// a track or clip id practically impossible). The timeline of a compound is checked like the
    /// main one, with ids unique in the whole project; links, groups and markers are per timeline.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.name.trim().is_empty() {
            return Err(ValidationError::EmptyName);
        }
        self.settings.validate()?;
        validate_media(&self.media)?;

        let mut ids = HashSet::new();
        let mut unique = |id: Uuid| {
            if ids.insert(id) {
                Ok(())
            } else {
                Err(ValidationError::DuplicateId(id))
            }
        };
        unique(self.id.0)?;
        unique_ids(self.timeline(), &mut unique)?;
        validate_markers(&self.markers, MAX_IPC_FLICKS)?;
        let mut luts = HashSet::new();
        for lut in &self.luts {
            if !luts.insert(lut.id) || lut.name.trim().is_empty() {
                return Err(ValidationError::Lut(lut.id));
            }
        }
        let mut instances = HashSet::new();
        for clip in self.all_clips() {
            for instance in &clip.effects {
                if !instances.insert(instance.id) {
                    return Err(ValidationError::DuplicateEffect(instance.id));
                }
                if instance.lut.is_some_and(|id| !luts.contains(&id)) {
                    return Err(ValidationError::ClipEffects { clip: clip.id });
                }
            }
        }

        if !crate::props::track_volume_valid(self.master_volume) {
            return Err(ValidationError::MasterVolume);
        }
        let media: HashMap<MediaId, &crate::media::MediaAsset> =
            self.media.iter().map(|m| (m.id, m)).collect();
        validate_timeline(self.timeline(), self.magnetic, &media, 0)?;
        let background_ok = match self.background {
            CanvasBackground::Color { .. } => true,
            CanvasBackground::Blur { amount } => (0.0..=1.0).contains(&amount),
            CanvasBackground::Image { media: id } => {
                media.get(&id).is_some_and(|m| m.kind == MediaKind::Image)
            }
        };
        if !background_ok {
            return Err(ValidationError::Background);
        }
        validate_tracked_regions(&self.tracked_regions, &media)?;
        let bad_cutout = |c: &&Clip| c.cutout().is_some_and(|s| !self.cutout_fits(c, s));
        if let Some(clip) = self.all_clips().find(bad_cutout) {
            return Err(ValidationError::Cutout(clip.id));
        }
        let bad_path = self.motion_paths.iter().enumerate().find(|(index, path)| {
            *index >= crate::motion::MAX_MOTION_PATHS
                || !path.check()
                || media
                    .get(&path.media)
                    .is_none_or(|m| m.kind != MediaKind::Video)
        });
        if let Some((_, path)) = bad_path {
            return Err(ValidationError::MotionPath(path.media));
        }
        if !self.metadata.is_tidy() {
            return Err(ValidationError::Metadata);
        }
        let mut removals = HashSet::new();
        let mut patches = HashSet::new();
        let video = |id: &MediaId| media.get(id).is_some_and(|m| m.kind == MediaKind::Video);
        for (index, removal) in self.object_removals.iter().enumerate() {
            let ok = index < crate::removal::MAX_REMOVALS
                && removals.insert(removal.id)
                && patches.insert(removal.patch)
                && removal.media != removal.patch
                && video(&removal.media)
                && video(&removal.patch)
                && removal.check();
            if !ok {
                return Err(ValidationError::ObjectRemoval(removal.id));
            }
        }
        let mut upscales = HashSet::new();
        for (index, upscale) in self.upscales.iter().enumerate() {
            let ok = index < crate::upscale::MAX_UPSCALES
                && upscales.insert(upscale.id)
                && patches.insert(upscale.enhanced)
                && upscale.media != upscale.enhanced
                && video(&upscale.media)
                && video(&upscale.enhanced)
                && upscale.check();
            if !ok {
                return Err(ValidationError::Upscale(upscale.id));
            }
        }
        Ok(())
    }
}

/// Hands every track and clip id of `timeline`, at any depth, to `unique`.
fn unique_ids(
    timeline: TimelineRef<'_>,
    unique: &mut dyn FnMut(Uuid) -> Result<(), ValidationError>,
) -> Result<(), ValidationError> {
    for track in timeline.tracks {
        unique(track.id.0)?;
        for clip in &track.clips {
            unique(clip.id.0)?;
            if let Some(nested) = clip.source.timeline() {
                unique_ids(nested.view(), unique)?;
            }
        }
    }
    Ok(())
}

/// The invariants of one timeline and of the compounds in it. `depth` counts the compounds
/// around it.
fn validate_timeline(
    timeline: TimelineRef<'_>,
    magnetic: bool,
    media: &HashMap<MediaId, &crate::media::MediaAsset>,
    depth: usize,
) -> Result<(), ValidationError> {
    let volume_ok = |t: &&Track| crate::props::track_volume_valid(t.volume);
    if let Some(track) = timeline.tracks.iter().find(|t| !volume_ok(t)) {
        return Err(ValidationError::TrackVolume(track.id));
    }
    if let Some(track) = timeline.tracks.iter().find(|t| t.audio.check().is_err()) {
        return Err(ValidationError::TrackAudio(track.id));
    }
    let main = timeline.validate_sections()?;
    for track in timeline.tracks {
        validate_clip_times(track)?;
        for clip in &track.clips {
            validate_clip(track.kind, clip, media)?;
            validate_markers(&clip.markers, clip.duration.flicks())?;
            if let Some(nested) = clip.source.timeline() {
                if depth == crate::model::MAX_COMPOUND_DEPTH {
                    return Err(ValidationError::CompoundTooDeep { clip: clip.id });
                }
                validate_markers(&nested.markers, MAX_IPC_FLICKS)?;
                validate_timeline(nested.view(), nested.magnetic, media, depth + 1)?;
            }
        }
        validate_transitions(track)?;
    }
    if magnetic {
        let mut end = Time::ZERO;
        for clip in &main.clips {
            if clip.start != end {
                return Err(ValidationError::MainTrackNotContiguous { clip: clip.id });
            }
            end = clip.end();
        }
    }
    timeline.validate_links()?;
    timeline.validate_groups()
}

impl<'a> TimelineRef<'a> {
    /// Overlay tracks (video, text), then the main video track, then audio tracks. Returns the
    /// main track.
    fn validate_sections(self) -> Result<&'a Track, ValidationError> {
        let main = self
            .main_index()
            .filter(|&i| self.tracks[i].kind == TrackKind::Video)
            .ok_or(ValidationError::MainTrack(self.main_track))?;
        for (index, track) in self.tracks.iter().enumerate() {
            let fits = match index.cmp(&main) {
                std::cmp::Ordering::Less => track.kind != TrackKind::Audio,
                std::cmp::Ordering::Equal => true,
                std::cmp::Ordering::Greater => track.kind == TrackKind::Audio,
            };
            if !fits {
                return Err(ValidationError::TrackSection(track.id));
            }
        }
        Ok(&self.tracks[main])
    }

    /// Every link is used by at least two clips, on pairwise different tracks.
    fn validate_links(self) -> Result<(), ValidationError> {
        let mut groups: HashMap<LinkId, Vec<TrackId>> = HashMap::new();
        for track in self.tracks {
            for link in track.clips.iter().filter_map(|c| c.link) {
                let tracks = groups.entry(link).or_default();
                if tracks.contains(&track.id) {
                    return Err(ValidationError::LinkSameTrack(link));
                }
                tracks.push(track.id);
            }
        }
        match groups.into_iter().find(|(_, tracks)| tracks.len() < 2) {
            Some((link, _)) => Err(ValidationError::LinkTooSmall(link)),
            None => Ok(()),
        }
    }

    /// Every group has at least two clips, on any tracks.
    fn validate_groups(self) -> Result<(), ValidationError> {
        let mut counts: HashMap<GroupId, usize> = HashMap::new();
        for group in self.clips().filter_map(|c| c.group) {
            *counts.entry(group).or_default() += 1;
        }
        match counts.into_iter().find(|(_, count)| *count < 2) {
            Some((group, _)) => Err(ValidationError::GroupTooSmall(group)),
            None => Ok(()),
        }
    }
}

/// The rules of [`ValidationError::TrackedRegion`].
fn validate_tracked_regions(
    regions: &[crate::tracking::TrackedRegion],
    media: &HashMap<MediaId, &crate::media::MediaAsset>,
) -> Result<(), ValidationError> {
    use crate::tracking::{MAX_TRACKED_REGIONS, TrackedRegion};
    let mut ids = HashSet::new();
    let mut numbers = HashSet::new();
    for region in regions {
        let ok = ids.insert(region.id)
            && media
                .get(&region.media)
                .is_some_and(|m| region.kind.fits(m.kind))
            && region.number >= 1
            && numbers.insert((region.media, region.kind, region.number))
            && region.name.as_deref().is_none_or(TrackedRegion::name_valid)
            && region.track.check();
        if !ok {
            return Err(ValidationError::TrackedRegion(region.id));
        }
    }
    if let Some(extra) = regions.get(MAX_TRACKED_REGIONS) {
        return Err(ValidationError::TrackedRegion(extra.id));
    }
    Ok(())
}

/// Markers sorted by time, with unique ids, inside `0..=max` flicks (the timeline or the clip).
fn validate_markers(markers: &[crate::model::Marker], max: i64) -> Result<(), ValidationError> {
    let mut ids = HashSet::new();
    let mut previous: Option<Time> = None;
    for marker in markers {
        if !ids.insert(marker.id.0) {
            return Err(ValidationError::DuplicateMarker(marker.id));
        }
        let in_range = marker.time.flicks() >= 0 && marker.time.flicks() <= max;
        if !in_range || previous.is_some_and(|p| p > marker.time) {
            return Err(ValidationError::Marker(marker.id));
        }
        previous = Some(marker.time);
    }
    Ok(())
}

/// Positive durations, times within the IPC range, sorted and non-overlapping.
fn validate_clip_times(track: &Track) -> Result<(), ValidationError> {
    let mut previous: Option<&Clip> = None;
    for clip in &track.clips {
        if clip.duration.flicks() <= 0 {
            return Err(ValidationError::ClipNotPositive { clip: clip.id });
        }
        if clip.start.flicks() < 0 {
            return Err(ValidationError::ClipNegativeStart { clip: clip.id });
        }
        let in_range = clip
            .start
            .flicks()
            .checked_add(clip.duration.flicks())
            .is_some_and(|end| end <= MAX_IPC_FLICKS);
        if !in_range {
            return Err(ValidationError::TimeOutOfRange { clip: clip.id });
        }
        if let Some(previous) = previous {
            if clip.start < previous.start {
                return Err(ValidationError::ClipsOutOfOrder {
                    track: track.id,
                    clip: clip.id,
                });
            }
            if previous.end() > clip.start {
                return Err(ValidationError::ClipsOverlap {
                    track: track.id,
                    first: previous.id,
                    second: clip.id,
                });
            }
        }
        previous = Some(clip);
    }
    Ok(())
}

/// The transitions of `track` (design `effects.md` §4.2), once its clip times are known valid.
fn validate_transitions(track: &Track) -> Result<(), ValidationError> {
    let mut incoming = Time::ZERO;
    for (index, clip) in track.clips.iter().enumerate() {
        let error = ValidationError::ClipTransition { clip: clip.id };
        let outgoing = match &clip.transition {
            None => Time::ZERO,
            Some(transition) => {
                let finite = transition
                    .params
                    .values()
                    .all(crate::effects::ParamValue::is_finite);
                let ok = crate::transition::has_cut(track, index)
                    && transition.duration > Time::ZERO
                    && transition.effect.version >= 1
                    && finite;
                if !ok {
                    return Err(error);
                }
                transition.before_cut()
            }
        };
        if incoming.flicks().saturating_add(outgoing.flicks()) > clip.duration.flicks() {
            return Err(error);
        }
        incoming = clip
            .transition
            .as_ref()
            .map_or(Time::ZERO, crate::transition::Transition::after_cut);
    }
    Ok(())
}

/// The effect stack of `clip` (task 0540 §J): structure only, the catalogue decides `missing`.
fn validate_effects(clip: &Clip) -> Result<(), ValidationError> {
    if clip.effects.is_empty() {
        return Ok(());
    }
    let error = ValidationError::ClipEffects { clip: clip.id };
    let adjustment = matches!(clip.source, ClipSource::Adjustment {});
    if clip.visual.is_none() && !adjustment {
        return Err(error);
    }
    for instance in &clip.effects {
        let ok = instance.effect.version >= 1
            && crate::props::check_animated(&instance.mix, clip.duration, "mix", |m| {
                (0.0..=1.0).contains(m)
            })
            .is_ok()
            && instance.params.values().all(|animated| {
                crate::props::check_animated(animated, clip.duration, "param", |value| {
                    value.is_finite()
                })
                .is_ok()
            });
        if !ok {
            return Err(error);
        }
    }
    Ok(())
}

/// The clip/track compatibility table (§3.3), the media references and ranges, and the props.
fn validate_clip(
    kind: TrackKind,
    clip: &Clip,
    media: &HashMap<MediaId, &crate::media::MediaAsset>,
) -> Result<(), ValidationError> {
    let mismatch = ValidationError::ClipTrackMismatch {
        clip: clip.id,
        kind,
    };
    // `visual` is Some exactly on video, text and caption tracks; audio-track clips always make
    // sound; adjustment clips (task 0540 §J) have neither.
    let draws = matches!(
        kind,
        TrackKind::Video | TrackKind::Text | TrackKind::Caption
    );
    if clip.visual.is_some() != draws || (kind == TrackKind::Audio && clip.audio.is_none()) {
        return Err(mismatch);
    }
    match (&clip.source, kind) {
        (ClipSource::Adjustment {}, TrackKind::Adjustment) => {
            if clip.audio.is_some() {
                return Err(mismatch);
            }
        }
        (ClipSource::Color { .. }, TrackKind::Video) => {
            if clip.audio.is_some() {
                return Err(mismatch);
            }
        }
        (ClipSource::Shape { style }, TrackKind::Video) => {
            if clip.audio.is_some() {
                return Err(mismatch);
            }
            style.check().map_err(|field| ValidationError::Shape {
                clip: clip.id,
                field,
            })?;
        }
        (
            ClipSource::Text {
                content,
                style,
                words,
                spans,
            },
            TrackKind::Text | TrackKind::Caption,
        ) => {
            if clip.audio.is_some() {
                return Err(mismatch);
            }
            if content.len() > crate::text::MAX_TEXT_LEN {
                return Err(ValidationError::TextTooLong { clip: clip.id });
            }
            style.check().map_err(|field| ValidationError::TextStyle {
                clip: clip.id,
                field,
            })?;
            if !crate::captions::words_valid(content, words, clip.duration) {
                return Err(ValidationError::CaptionWords { clip: clip.id });
            }
            if crate::text::spans_valid(content, spans).is_err() {
                return Err(ValidationError::TextSpans { clip: clip.id });
            }
        }
        (
            ClipSource::Media {
                media: id,
                source_in,
                speed,
                reverse,
                loop_len,
                curve,
            },
            TrackKind::Video | TrackKind::Audio,
        ) => {
            let id = *id;
            let asset = media.get(&id).ok_or(ValidationError::ClipMediaMissing {
                clip: clip.id,
                media: id,
            })?;
            let has_audio = asset.kind != MediaKind::Image && !asset.info.audio.is_empty();
            let kind_ok = match kind {
                TrackKind::Video => asset.kind != MediaKind::Audio,
                _ => has_audio,
            };
            if !kind_ok || (clip.audio.is_some() && !has_audio) {
                return Err(ValidationError::ClipMediaMismatch {
                    clip: clip.id,
                    media: id,
                });
            }
            if let Some(curve) = curve {
                let curve_ok = curve.is_valid()
                    && *speed == Speed::NORMAL
                    && loop_len.is_none()
                    && asset.kind != MediaKind::Image;
                if !curve_ok {
                    return Err(ValidationError::SpeedCurve { clip: clip.id });
                }
            }
            if let Some(len) = loop_len {
                let loop_ok = asset.kind == MediaKind::Video
                    && asset.info.animated
                    && asset.info.audio.is_empty()
                    && clip.audio.is_none()
                    && asset
                        .info
                        .duration
                        .is_some_and(|d| *len > Time::ZERO && *len <= d)
                    && *source_in >= Time::ZERO
                    && *source_in < *len
                    && *speed == Speed::NORMAL
                    && !reverse;
                if !loop_ok {
                    return Err(ValidationError::ClipLoop { clip: clip.id });
                }
                return Ok(());
            }
            let range_ok = if asset.kind == MediaKind::Image {
                *source_in == Time::ZERO && *speed == Speed::NORMAL && !reverse
            } else {
                match asset.info.duration {
                    None => *source_in == Time::ZERO,
                    // `source_end` saturates instead of overflowing, so a huge speed x
                    // duration is out of range too.
                    Some(duration) => {
                        *source_in >= Time::ZERO
                            && clip.source_end().is_some_and(|end| end <= duration)
                    }
                }
            };
            if !range_ok {
                return Err(ValidationError::SourceRange { clip: clip.id });
            }
        }
        // Its content is checked by `validate_timeline`.
        (
            ClipSource::Compound {
                source_in,
                speed,
                curve,
                ..
            },
            TrackKind::Video,
        ) => {
            if clip.audio.is_none() {
                return Err(mismatch);
            }
            if curve
                .as_ref()
                .is_some_and(|c| !c.is_valid() || *speed != Speed::NORMAL)
            {
                return Err(ValidationError::SpeedCurve { clip: clip.id });
            }
            let end = clip.source_end().unwrap_or(Time::ZERO);
            if *source_in < Time::ZERO || end.flicks() > MAX_IPC_FLICKS {
                return Err(ValidationError::SourceRange { clip: clip.id });
            }
        }
        // Invariant 8: a still of a video, on a video track, without sound.
        (
            &ClipSource::Freeze {
                media: id,
                source_time,
            },
            TrackKind::Video,
        ) => {
            let asset = media.get(&id).ok_or(ValidationError::ClipMediaMissing {
                clip: clip.id,
                media: id,
            })?;
            if asset.kind != MediaKind::Video || asset.info.video.is_none() || clip.audio.is_some()
            {
                return Err(ValidationError::ClipMediaMismatch {
                    clip: clip.id,
                    media: id,
                });
            }
            let range_ok = match asset.info.duration {
                None => source_time == Time::ZERO,
                Some(duration) => Time::ZERO <= source_time && source_time < duration,
            };
            if !range_ok {
                return Err(ValidationError::SourceRange { clip: clip.id });
            }
        }
        _ => return Err(mismatch),
    }
    // In/out/combo animations are structure-checked here; whether the package exists is the
    // catalogue's business (design `effects.md` §4.2, §4.6).
    if !clip.animations.is_empty() {
        let animations = &clip.animations;
        let combo_conflict =
            animations.combo.is_some() && (animations.r#in.is_some() || animations.out.is_some());
        let slots_valid = [
            crate::effects::AnimationSlot::In,
            crate::effects::AnimationSlot::Out,
            crate::effects::AnimationSlot::Combo,
        ]
        .into_iter()
        .all(|slot| {
            animations.slot(slot).is_none_or(|animation| {
                animation.duration > Time::ZERO && animation.effect.version >= 1
            })
        });
        if clip.visual.is_none() || combo_conflict || !slots_valid {
            return Err(ValidationError::ClipAnimations { clip: clip.id });
        }
    }
    validate_effects(clip)?;
    let property = |property| ValidationError::PropertyRange {
        clip: clip.id,
        property,
    };
    if let Some(visual) = &clip.visual {
        visual.check(clip.duration).map_err(property)?;
        let steady = match &clip.source {
            ClipSource::Media {
                media: id,
                loop_len: None,
                ..
            }
            | ClipSource::Freeze { media: id, .. } => {
                media.get(id).is_some_and(|m| m.kind == MediaKind::Video)
            }
            _ => false,
        };
        if visual.stabilize.is_some() && !steady {
            return Err(ValidationError::Stabilize(clip.id));
        }
    }
    if let Some(audio) = &clip.audio {
        audio.check(clip.duration).map_err(property)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ClipFields;
    use crate::time::FrameRate;

    fn clip(start: i64, duration: i64) -> Clip {
        Clip::color(
            "Clip",
            Time(start),
            Time(duration),
            crate::model::Rgba8::BLACK,
        )
    }

    /// A valid project with `clips` on its (non-magnetic) main track, the first track.
    fn with_clips(clips: Vec<Clip>) -> Project {
        let mut project = Project::new("Test");
        project.magnetic = false;
        project.tracks[0].clips = clips;
        project
    }

    fn settings(width: u32, height: u32, rate: (u32, u32), sample_rate: u32) -> ProjectSettings {
        ProjectSettings {
            width,
            height,
            frame_rate: FrameRate::new(rate.0, rate.1).expect("aligned rate"),
            sample_rate,
        }
    }

    #[test]
    fn a_new_project_is_valid() {
        assert_eq!(Project::new("Test").validate(), Ok(()));
        assert_eq!(
            with_clips(vec![clip(0, 10), clip(10, 5), clip(20, 1)]).validate(),
            Ok(())
        );
    }

    #[test]
    fn validates_clip_animation_structure() {
        use std::str::FromStr;

        use crate::effects::{ClipAnimation, EffectId, EffectRef};

        let effect = |version| EffectRef {
            id: EffectId::from_str("fade-in").unwrap(),
            version,
        };
        let mut project = with_clips(vec![clip(0, 1000)]);
        let animations = &mut project.tracks[0].clips[0].animations;
        animations.r#in = Some(ClipAnimation {
            effect: effect(1),
            duration: Time(100),
        });
        assert_eq!(project.validate(), Ok(()));

        // A non-positive duration.
        project.tracks[0].clips[0].animations.r#in = Some(ClipAnimation {
            effect: effect(1),
            duration: Time::ZERO,
        });
        assert!(matches!(
            project.validate(),
            Err(ValidationError::ClipAnimations { .. })
        ));

        // An effect version below 1.
        project.tracks[0].clips[0].animations.r#in = Some(ClipAnimation {
            effect: effect(0),
            duration: Time(100),
        });
        assert!(matches!(
            project.validate(),
            Err(ValidationError::ClipAnimations { .. })
        ));

        // A combo together with an in animation.
        let clip = &mut project.tracks[0].clips[0];
        clip.animations.r#in = Some(ClipAnimation {
            effect: effect(1),
            duration: Time(100),
        });
        clip.animations.combo = Some(ClipAnimation {
            effect: effect(1),
            duration: Time(100),
        });
        assert!(matches!(
            project.validate(),
            Err(ValidationError::ClipAnimations { .. })
        ));
    }

    #[test]
    fn rejects_duplicate_ids_across_kinds() {
        let mut project = Project::new("Test");
        let id = project.tracks[0].id.0;
        project.tracks[1].id.0 = id;
        assert_eq!(project.validate(), Err(ValidationError::DuplicateId(id)));

        let mut project = with_clips(vec![clip(0, 10)]);
        project.tracks[0].clips[0].id.0 = project.id.0;
        assert_eq!(
            project.validate(),
            Err(ValidationError::DuplicateId(project.id.0))
        );
    }

    #[test]
    fn rejects_blank_names() {
        assert_eq!(
            Project::new(" \t").validate(),
            Err(ValidationError::EmptyName)
        );
    }

    #[test]
    fn rejects_clips_without_a_positive_duration() {
        for duration in [0, -1] {
            let project = with_clips(vec![clip(0, duration)]);
            let id = project.tracks[0].clips[0].id;
            assert_eq!(
                project.validate(),
                Err(ValidationError::ClipNotPositive { clip: id })
            );
        }
    }

    #[test]
    fn rejects_clips_before_zero() {
        let project = with_clips(vec![clip(-1, 10)]);
        let id = project.tracks[0].clips[0].id;
        assert_eq!(
            project.validate(),
            Err(ValidationError::ClipNegativeStart { clip: id })
        );
    }

    #[test]
    fn rejects_times_beyond_the_ipc_range() {
        assert_eq!(
            with_clips(vec![clip(MAX_IPC_FLICKS - 10, 10)]).validate(),
            Ok(())
        );
        for (start, duration) in [(MAX_IPC_FLICKS - 10, 11), (i64::MAX, 1), (1, i64::MAX)] {
            let project = with_clips(vec![clip(start, duration)]);
            let id = project.tracks[0].clips[0].id;
            assert_eq!(
                project.validate(),
                Err(ValidationError::TimeOutOfRange { clip: id }),
                "{start} + {duration}"
            );
        }
    }

    #[test]
    fn rejects_unsorted_clips() {
        let project = with_clips(vec![clip(20, 5), clip(0, 5)]);
        let track = &project.tracks[0];
        assert_eq!(
            project.validate(),
            Err(ValidationError::ClipsOutOfOrder {
                track: track.id,
                clip: track.clips[1].id
            })
        );
    }

    #[test]
    fn rejects_overlapping_clips() {
        let project = with_clips(vec![clip(0, 11), clip(10, 5)]);
        let track = &project.tracks[0];
        assert_eq!(
            project.validate(),
            Err(ValidationError::ClipsOverlap {
                track: track.id,
                first: track.clips[0].id,
                second: track.clips[1].id
            })
        );
    }

    #[test]
    fn clips_on_different_tracks_may_overlap() {
        let mut project = with_clips(vec![clip(0, 10)]);
        let mut overlay = Track::new(TrackKind::Video, "Video 2");
        overlay.clips = vec![clip(5, 10)];
        project.tracks.insert(0, overlay);
        assert_eq!(project.validate(), Ok(()));
    }

    #[test]
    fn clip_times_need_not_lie_on_the_frame_grid() {
        assert_eq!(with_clips(vec![clip(1, 7)]).validate(), Ok(()));
    }

    #[test]
    fn canvas_size_edges() {
        for (w, h) in [(16, 16), (8192, 8192), (1080, 1920)] {
            assert_eq!(settings(w, h, (30, 1), 48_000).validate(), Ok(()));
        }
        for (w, h) in [
            (14, 16),
            (16, 14),
            (8194, 1080),
            (1920, 8194),
            (1921, 1080),
            (0, 0),
        ] {
            assert_eq!(
                settings(w, h, (30, 1), 48_000).validate(),
                Err(ValidationError::CanvasSize {
                    width: w,
                    height: h
                }),
                "{w}x{h}"
            );
        }
    }

    #[test]
    fn frame_rate_edges() {
        for rate in [
            (1, 1),
            (240, 1),
            (24000, 1001),
            (30000, 1001),
            (60000, 1001),
        ] {
            assert_eq!(settings(1920, 1080, rate, 48_000).validate(), Ok(()));
        }
        // 1/2 fps and 250 fps are flick-aligned but out of range.
        for (num, den) in [(1, 2), (250, 1), (480, 1)] {
            assert_eq!(
                settings(1920, 1080, (num, den), 48_000).validate(),
                Err(ValidationError::FrameRateRange { num, den })
            );
        }
    }

    #[test]
    fn sample_rate_edges() {
        for rate in SAMPLE_RATES {
            assert_eq!(settings(1920, 1080, (30, 1), rate).validate(), Ok(()));
        }
        assert_eq!(
            settings(1920, 1080, (30, 1), 22_050).validate(),
            Err(ValidationError::SampleRate(22_050))
        );
    }

    #[test]
    fn project_validation_includes_settings() {
        let mut project = Project::new("Test");
        project.settings.sample_rate = 96_000;
        assert_eq!(project.validate(), Err(ValidationError::SampleRate(96_000)));
    }

    #[test]
    fn project_validation_includes_media() {
        use crate::media::{MediaProblem, samples};

        let mut project = Project::new("Test");
        project.media.push(samples::video(1));
        assert_eq!(project.validate(), Ok(()));
        let mut broken = samples::audio(2);
        broken.path.absolute.clear();
        let id = broken.id;
        project.media.push(broken);
        assert_eq!(
            project.validate(),
            Err(ValidationError::Media(MediaValidationError {
                id,
                problem: MediaProblem::EmptyPath,
            }))
        );
    }

    /// Overlay text and video tracks, the main track with a media clip linked to its detached
    /// audio, and an audio track: everything valid.
    fn timeline() -> Project {
        use crate::media::samples;
        use crate::model::{ClipSource, LinkId};
        use crate::props::AudioProps;

        let mut project = Project::new("Timeline");
        let (video, song, photo) = (samples::video(1), samples::audio(2), samples::image(3));
        let link = LinkId::new();
        let media = |name: &str, media: MediaId, source_in: i64, duration: i64| {
            Clip::from(ClipFields {
                source: ClipSource::media_at(media, Time(source_in)),
                ..clip_named(name, 0, duration).into()
            })
        };
        let mut main_clip = media("Main", video.id, 10, 1000);
        main_clip.link = Some(link);
        let mut detached = media("Detached", video.id, 10, 1000);
        detached.link = Some(link);
        detached.visual = None;
        detached.audio = Some(AudioProps::default());
        let mut music = media("Song", song.id, 0, 2000);
        music.visual = None;
        music.audio = Some(AudioProps::default());
        let mut text = Track::new(TrackKind::Text, "Text 1");
        text.clips = vec![Clip::text("Title", Time(0), Time(500), "Hello")];
        let mut overlay = Track::new(TrackKind::Video, "Video 2");
        overlay.clips = vec![media("Photo", photo.id, 0, 7000)];
        project.tracks[0].clips = vec![main_clip, clip(1000, 50)];
        project.tracks[1].clips = vec![detached];
        let mut music_track = Track::new(TrackKind::Audio, "Audio 2");
        music_track.clips = vec![music];
        project.tracks.insert(0, overlay);
        project.tracks.insert(0, text);
        project.tracks.push(music_track);
        project.media = vec![video, song, photo];
        project.background = CanvasBackground::Image {
            media: project.media[2].id,
        };
        project
    }

    fn clip_named(name: &str, start: i64, duration: i64) -> Clip {
        Clip::color(
            name,
            Time(start),
            Time(duration),
            crate::model::Rgba8::BLACK,
        )
    }

    /// The clip named `name`, to break in a test.
    fn named<'a>(project: &'a mut Project, name: &str) -> &'a mut Clip {
        project
            .tracks
            .iter_mut()
            .flat_map(|t| t.clips.iter_mut())
            .find(|c| c.name == name)
            .expect("clip exists")
    }

    #[test]
    fn the_timeline_sample_is_valid() {
        assert_eq!(timeline().validate(), Ok(()));
    }

    #[test]
    fn main_track_must_be_an_existing_video_track() {
        let mut project = timeline();
        project.main_track = TrackId::new();
        assert_eq!(
            project.validate(),
            Err(ValidationError::MainTrack(project.main_track))
        );
        let mut project = timeline();
        project.main_track = project.tracks[0].id; // the text track
        assert_eq!(
            project.validate(),
            Err(ValidationError::MainTrack(project.main_track))
        );
    }

    #[test]
    fn tracks_must_be_in_section_order() {
        let mut project = timeline();
        let audio = project.tracks.pop().unwrap();
        let id = audio.id;
        project.tracks.insert(0, audio);
        assert_eq!(project.validate(), Err(ValidationError::TrackSection(id)));

        let mut project = timeline();
        let text = project.tracks.remove(0);
        let id = text.id;
        project.tracks.push(text);
        assert_eq!(project.validate(), Err(ValidationError::TrackSection(id)));
    }

    #[test]
    fn text_clips_must_have_a_valid_style_and_length() {
        use crate::model::ClipSource;

        let mut project = timeline();
        let title = named(&mut project, "Title");
        let id = title.id;
        if let ClipSource::Text { style, .. } = &mut title.source {
            style.shadow.blur = f32::NAN;
        }
        assert_eq!(
            project.validate(),
            Err(ValidationError::TextStyle {
                clip: id,
                field: "shadow.blur"
            })
        );
        let mut project = timeline();
        let title = named(&mut project, "Title");
        let id = title.id;
        if let ClipSource::Text { content, .. } = &mut title.source {
            *content = "a".repeat(crate::text::MAX_TEXT_LEN + 1);
        }
        assert_eq!(
            project.validate(),
            Err(ValidationError::TextTooLong { clip: id })
        );
        // Empty content is fine: the clip keeps a selectable box.
        let mut project = timeline();
        let title = named(&mut project, "Title");
        if let ClipSource::Text { content, .. } = &mut title.source {
            content.clear();
        }
        assert_eq!(project.validate(), Ok(()));
    }

    #[test]
    fn clip_sources_and_props_must_fit_the_track() {
        type Edit = fn(&mut Clip);
        let cases: [(&str, Edit); 5] = [
            ("Title", |c| c.visual = None),
            ("Photo", |c| {
                c.audio = Some(crate::props::AudioProps::default())
            }),
            ("Song", |c| c.audio = None),
            ("Detached", |c| {
                c.visual = Some(crate::props::VisualProps::default())
            }),
            ("Title", |c| {
                c.source = crate::model::ClipSource::Color {
                    color: crate::model::Rgba8::BLACK,
                }
            }),
        ];
        for (name, edit) in cases {
            let mut project = timeline();
            let clip = named(&mut project, name);
            edit(clip);
            let id = clip.id;
            let err = project.validate().unwrap_err();
            assert!(
                matches!(&err, ValidationError::ClipTrackMismatch { clip, .. } if *clip == id)
                    || matches!(&err, ValidationError::ClipMediaMismatch { clip, .. } if *clip == id),
                "{name}: {err:?}"
            );
        }
        // A colour card on an audio track.
        let mut project = timeline();
        let mut card = clip(5000, 10);
        card.visual = None;
        card.audio = Some(crate::props::AudioProps::default());
        let id = card.id;
        project.tracks.last_mut().unwrap().clips.push(card);
        assert_eq!(
            project.validate(),
            Err(ValidationError::ClipTrackMismatch {
                clip: id,
                kind: TrackKind::Audio
            })
        );
    }

    #[test]
    fn media_clips_must_match_their_media() {
        use crate::model::ClipSource;

        let mut project = timeline();
        let missing = MediaId::new();
        let clip = named(&mut project, "Photo");
        clip.source = ClipSource::media_at(missing, Time::ZERO);
        let id = clip.id;
        assert_eq!(
            project.validate(),
            Err(ValidationError::ClipMediaMissing {
                clip: id,
                media: missing
            })
        );

        // Audio-only media on a video track.
        let mut project = timeline();
        let song = project.media[1].id;
        let clip = named(&mut project, "Photo");
        clip.source = ClipSource::media_at(song, Time::ZERO);
        let id = clip.id;
        assert_eq!(
            project.validate(),
            Err(ValidationError::ClipMediaMismatch {
                clip: id,
                media: song
            })
        );

        // A video without audio cannot have audio props.
        let mut project = timeline();
        project.media[0].info.audio.clear();
        let video = project.media[0].id;
        let err = project.validate().unwrap_err();
        assert!(
            matches!(err, ValidationError::ClipMediaMismatch { media, .. } if media == video),
            "{err:?}"
        );
    }

    #[test]
    fn source_ranges_must_lie_inside_the_media() {
        use crate::model::ClipSource;

        let five_seconds = Time::from_seconds(5).flicks();
        let cases: [(&str, i64, i64, bool); 6] = [
            ("Main", 0, five_seconds, true),
            ("Main", 1, five_seconds, false),
            ("Main", -1, 10, false),
            ("Photo", 0, 1 << 40, true),
            ("Photo", 1, 10, false),
            ("Song", 0, Time::from_seconds(3).flicks() + 1, false),
        ];
        for (name, source_in, duration, ok) in cases {
            let mut project = timeline();
            project.magnetic = false;
            for clip in project.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()) {
                clip.link = None;
            }
            let clip = named(&mut project, name);
            if let ClipSource::Media { source_in: s, .. } = &mut clip.source {
                *s = Time(source_in);
            }
            clip.start = Time(1 << 41);
            clip.duration = Time(duration);
            let id = clip.id;
            for track in &mut project.tracks {
                track.clips.sort_by_key(|c| c.start);
            }
            let expected = if ok {
                Ok(())
            } else {
                Err(ValidationError::SourceRange { clip: id })
            };
            assert_eq!(
                project.validate(),
                expected,
                "{name} {source_in} {duration}"
            );
        }
    }

    #[test]
    fn source_ranges_use_the_speed_and_images_play_at_normal_speed() {
        use crate::model::ClipSource;
        use crate::time::Speed;

        let s = Time::from_seconds;
        // (clip, duration, speed percent, reverse, valid): the video and the song are 5 s and 3 s.
        let cases: [(&str, Time, u16, bool, bool); 7] = [
            ("Detached", s(2), 250, false, true),
            ("Detached", s(2), 250, true, true),
            ("Detached", s(2) + Time(1), 250, true, false),
            ("Song", s(30), 10, false, true),
            ("Song", s(1), 10_000, false, false),
            ("Photo", s(9), 200, false, false),
            ("Photo", s(9), 100, true, false),
        ];
        for (name, duration, percent, reverse_on, ok) in cases {
            let mut project = timeline();
            project.magnetic = false;
            for clip in project.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()) {
                clip.link = None;
            }
            let clip = named(&mut project, name);
            if let ClipSource::Media {
                source_in,
                speed,
                reverse,
                ..
            } = &mut clip.source
            {
                *source_in = Time::ZERO;
                *speed = Speed::new(percent).unwrap();
                *reverse = reverse_on;
            }
            clip.duration = duration;
            let id = clip.id;
            let expected = if ok {
                Ok(())
            } else {
                Err(ValidationError::SourceRange { clip: id })
            };
            assert_eq!(
                project.validate(),
                expected,
                "{name} {percent} {reverse_on}"
            );
        }
    }

    #[test]
    fn freeze_frames_are_stills_of_video_on_video_tracks() {
        use crate::model::ClipSource;

        let freeze = |project: &Project, media: usize, source_time: i64| {
            Clip::from(ClipFields {
                source: ClipSource::Freeze {
                    media: project.media[media].id,
                    source_time: Time(source_time),
                },
                ..clip_named("Freeze", 1 << 41, 100).into()
            })
        };
        let five = Time::from_seconds(5).flicks();
        let mut project = timeline();
        project.magnetic = false;
        let main = project.main_index().unwrap();
        let place = |project: &mut Project, track: usize, clip: Clip| {
            let id = clip.id;
            project.tracks[track].clips.push(clip);
            id
        };
        let mut ok = project.clone();
        let clip = freeze(&ok, 0, five - 1);
        place(&mut ok, main, clip);
        assert_eq!(ok.validate(), Ok(()));

        let cases = [(0, five, "at the media's end"), (0, -1, "before the media")];
        for (media, time, why) in cases {
            let mut broken = project.clone();
            let clip = freeze(&broken, media, time);
            let id = place(&mut broken, main, clip);
            assert_eq!(
                broken.validate(),
                Err(ValidationError::SourceRange { clip: id }),
                "{why}"
            );
        }
        for media in [1, 2] {
            let mut broken = project.clone();
            let clip = freeze(&broken, media, 0);
            let id = place(&mut broken, main, clip);
            let media = broken.media[media].id;
            assert_eq!(
                broken.validate(),
                Err(ValidationError::ClipMediaMismatch { clip: id, media }),
                "a freeze needs a video"
            );
        }
        let mut broken = project.clone();
        let mut clip = freeze(&broken, 0, 0);
        clip.audio = Some(crate::props::AudioProps::default());
        let id = place(&mut broken, main, clip);
        assert_eq!(
            broken.validate(),
            Err(ValidationError::ClipMediaMismatch {
                clip: id,
                media: broken.media[0].id
            }),
            "a freeze has no sound"
        );
        let mut broken = project.clone();
        let mut clip = freeze(&broken, 0, 0);
        clip.visual = None;
        clip.audio = Some(crate::props::AudioProps::default());
        let audio = broken.tracks.len() - 1;
        let id = place(&mut broken, audio, clip);
        assert_eq!(
            broken.validate(),
            Err(ValidationError::ClipTrackMismatch {
                clip: id,
                kind: TrackKind::Audio
            }),
            "freeze frames live on video tracks"
        );
    }

    #[test]
    fn magnetic_main_track_is_contiguous_from_zero() {
        let mut project = timeline();
        let main = project.main_index().unwrap();
        project.tracks[main].clips[1].start = Time(1001);
        let id = project.tracks[main].clips[1].id;
        assert_eq!(
            project.validate(),
            Err(ValidationError::MainTrackNotContiguous { clip: id })
        );
        project.magnetic = false;
        assert_eq!(project.validate(), Ok(()));

        let mut project = with_clips(vec![clip(1, 10)]);
        project.magnetic = true;
        let id = project.tracks[0].clips[0].id;
        assert_eq!(
            project.validate(),
            Err(ValidationError::MainTrackNotContiguous { clip: id })
        );
    }

    #[test]
    fn links_need_two_clips_on_different_tracks() {
        let mut project = timeline();
        let link = named(&mut project, "Main").link.unwrap();
        named(&mut project, "Detached").link = None;
        assert_eq!(project.validate(), Err(ValidationError::LinkTooSmall(link)));

        let mut project = timeline();
        let link = named(&mut project, "Main").link.unwrap();
        let main = project.main_index().unwrap();
        project.tracks[main].clips[1].link = Some(link);
        assert_eq!(
            project.validate(),
            Err(ValidationError::LinkSameTrack(link))
        );
    }

    #[test]
    fn groups_need_two_clips_on_any_tracks() {
        let mut project = timeline();
        let group = GroupId::new();
        named(&mut project, "Main").group = Some(group);
        assert_eq!(
            project.validate(),
            Err(ValidationError::GroupTooSmall(group))
        );
        let main = project.main_index().unwrap();
        project.tracks[main].clips[1].group = Some(group);
        assert_eq!(project.validate(), Ok(()), "members may share a track");
    }

    #[test]
    fn property_ranges_are_checked() {
        let mut project = timeline();
        let clip = named(&mut project, "Photo");
        clip.visual.as_mut().unwrap().opacity.value = 2.0;
        let id = clip.id;
        assert_eq!(
            project.validate(),
            Err(ValidationError::PropertyRange {
                clip: id,
                property: "opacity"
            })
        );
        let mut project = timeline();
        let clip = named(&mut project, "Song");
        clip.audio.as_mut().unwrap().fade_in = Time(1500);
        clip.audio.as_mut().unwrap().fade_out = Time(501);
        let id = clip.id;
        assert_eq!(
            project.validate(),
            Err(ValidationError::PropertyRange {
                clip: id,
                property: "fades"
            })
        );
    }

    #[test]
    fn background_is_checked() {
        let mut project = timeline();
        project.background = CanvasBackground::Image {
            media: project.media[0].id,
        };
        assert_eq!(project.validate(), Err(ValidationError::Background));
        project.background = CanvasBackground::Blur { amount: 1.5 };
        assert_eq!(project.validate(), Err(ValidationError::Background));
        project.background = CanvasBackground::Blur { amount: f32::NAN };
        assert_eq!(project.validate(), Err(ValidationError::Background));
        project.background = CanvasBackground::Blur { amount: 0.4 };
        assert_eq!(project.validate(), Ok(()));
    }
}
