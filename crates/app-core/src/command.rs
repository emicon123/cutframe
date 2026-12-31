//! Edit commands. Every change to a [`Project`] is a command so it can be undone.

mod animation;
mod arrange;
mod attributes;
mod audio;
mod auto_edit;
mod background;
mod beats;
mod captions;
mod clipboard;
mod clips;
mod compound;
mod cut;
mod cutout;
mod effects;
mod freeze;
mod highlights;
mod keyframes;
mod layout;
mod linking;
mod markers;
mod metadata;
mod motion;
mod properties;
mod removal;
mod remove_ranges;
mod restore;
#[cfg(test)]
mod sequence_tests;
mod shape;
mod speech;
mod speed;
mod sync;
#[cfg(test)]
pub(crate) mod test_support;
mod text;
mod tracking;
mod tracks;
mod transitions;
mod upscale;

pub use animation::{SetClipAnimation, SetClipAnimationDuration};
pub use arrange::{Edge, MoveClips, TrimClip};
pub use attributes::{ApplyClipAttributes, ClipAttributes};
pub use audio::{ReduceNoise, ScaleClipVolumes, SetTrackAudio};
pub use auto_edit::build_auto_edit;
pub use background::SetCanvasBackground;
pub use beats::{BeatCutMode, BeatCutReport, SetBeatMarkers, cut_to_beats};
pub(crate) use captions::round_to_frame;
pub use captions::{
    AddCaptions, CAPTION_POSITION_RANGE, CaptionOrigin, MergeCaptions, SplitCaption,
};
pub use clipboard::{ClipboardContent, ClipboardItem, PasteClips};
pub use clips::media_clip;
pub use clips::{
    AddClips, AddVoiceover, NewClipSource, Placement, RemoveClipsOfMedia, ReplaceClipMedia,
    TrackTarget,
};
pub(crate) use compound::InTimeline;
pub use compound::{CombineClips, UncombineClip};
pub use cut::{DeleteClips, DeleteGap, SetMagnetic, Side, SplitClips, TrimToPlayhead};
pub use cutout::{AddCutoutMarks, ClearCutoutMarks, SetCutoutSubject};
pub use effects::{
    AddAdjustmentClip, AddEffect, AddFaceBlurs, AddLut, ApplyEffectToAll, AttachParams,
    AttachTrackedRegion, EffectInstanceRef, MASK, MoveEffect, PRIVACY_BLUR, PRIVACY_BLUR_CENTER,
    PRIVACY_BLUR_HEIGHT, PRIVACY_BLUR_WIDTH, RemoveEffects, ResetEffect, SetEffectEnabled,
    SetEffectLut, SetEffectParam, SetLutPath,
};
pub use freeze::InsertFreezeFrame;
pub use highlights::{HighlightCopies, copy_highlights};
pub use keyframes::{
    AnimRef, AnimTarget, ClearAnimation, KeyframeRef, MIX_PARAM, MoveKeyframes, RemoveKeyframes,
    SetKeyframeEasing, SetVolumeKeyframe, ToggleKeyframe,
};
pub use layout::{ApplySplitLayout, Cell, SplitLayout};
pub use linking::{DetachAudio, GroupClips, LinkClips, UngroupClips, UnlinkClips};
pub use markers::{AddMarker, MarkerTarget, RemoveMarker, RenameClip, SetClipColor, UpdateMarker};
pub use metadata::SetProjectMetadata;
pub(crate) use motion::frame_after_cut;
pub use motion::{AutoReframe, RemoveStabilization, StabilizeClip, split_at_scene_cuts};
pub use properties::{
    PropertyKey, PropertyValue, ResetClipProperties, SetClipProperty, keyframe_time,
};
pub use removal::{RemoveObject, ShowObjectRemoval};
pub use remove_ranges::{CutKind, RemoveTimeRanges, cut_scope};
pub use restore::RestoreVersion;
pub use shape::{SetShapeStyle, ShapeStyleValue};
pub use speech::{AddSpeech, SpeechClip};
pub use speed::{SetClipReverse, SetClipSpeed, SetSpeedCurve};
pub use sync::{SyncClips, SyncPlan, SyncTo, sync_plan};
pub use text::{SetText, SetTextSpanStyle, SetTextStyle, TextStyleValue};
pub use tracking::{
    AddFoundFaces, AddTrackedRegion, FollowTrackedRegion, RemoveTrackedRegion, RenameTrackedRegion,
    next_region_number,
};
pub use tracks::{
    MoveTrack, SetMasterLimiter, SetMasterVolume, SetTrackFlag, SetTrackVolume, TrackFlag,
};
pub use transitions::{SetTransition, SetTransitionDuration, SetTransitionParam, TransitionChoice};
pub use upscale::{ApplyUpscale, RemoveUpscales, ShowUpscale};

use serde::{Deserialize, Serialize};

use crate::media::{MediaAsset, MediaId, MediaKind, MediaProblem, validate_asset};
use crate::model::{CanvasBackground, Project, ProjectSettings, Track, TrackId, TrackKind};
use crate::validate::ValidationError;

/// Stable key naming an undo/redo history entry, e.g. for an "Undo Add Track" menu item.
///
/// This is not display text: the UI translates the key (ADR-0003 §5, ADR-0006 §5). Keys are API,
/// so a variant is never renamed or reused for a different action; add a new one instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum HistoryLabel {
    AddTrack,
    RemoveTrack,
    RenameTrack,
    RenameProject,
    SetProjectSettings,
    /// One import job: every file it added.
    ImportMedia,
    /// Removing media items from the project (one or several at once).
    RemoveMedia,
    /// Pointing media at another file: one relinked item, or every item a folder relink found.
    RelinkMedia,
    /// Putting media or colour cards on the timeline (one drop, `+` click or insert).
    AddClips,
    /// Dragging clips in time or to another track (one drag or nudge).
    MoveClips,
    /// Dragging a clip edge (one drag or nudge).
    TrimClip,
    /// Splitting clips at the playhead (Ctrl+B).
    SplitClips,
    /// Deleting clips (Delete); closes the gap on the magnetic main track.
    DeleteClips,
    /// Deleting clips and closing the gaps they leave (Shift+Delete).
    RippleDeleteClips,
    /// Cutting clips to the clipboard (Ctrl+X).
    CutClips,
    /// Closing a gap on one track.
    DeleteGap,
    /// Deleting the part of clips left or right of the playhead (Q / W).
    TrimToPlayhead,
    /// Turning the magnetic main track on or off.
    SetMagnetic,
    /// Pasting the clipboard (Ctrl+V).
    PasteClips,
    /// Duplicating clips (Ctrl+D).
    DuplicateClips,
    /// Linking clips so they move, trim, split and delete together (the link toggle's "on").
    LinkClips,
    /// Clearing the link of clips (the link toggle's "off").
    UnlinkClips,
    /// Combining clips into one compound clip (Alt+G, F2.90).
    CombineClips,
    /// Putting the clips of a compound back on the timeline (Alt+Shift+G).
    UncombineClip,
    /// Moving the sound of video clips onto an audio track.
    DetachAudio,
    /// Pointing a clip at other media, keeping its place and props.
    ReplaceClipMedia,
    /// Muting or unmuting a track.
    SetTrackMuted,
    /// Hiding or showing a track.
    SetTrackHidden,
    /// Locking or unlocking a track.
    SetTrackLocked,
    /// Reordering a track within its section.
    MoveTrack,
    /// Setting one clip property in the inspector (one drag, typed value or toggle).
    SetClipProperty,
    /// Changing the speed of clips (one drag, typed value or preset).
    SetClipSpeed,
    /// Giving clips a speed curve (one drag of a point, or a preset).
    SetSpeedCurve,
    /// Turning reverse playback of clips on or off.
    SetClipReverse,
    /// Inserting a freeze frame of the frame under the playhead.
    InsertFreezeFrame,
    /// Putting clip properties back to their defaults (one property, or "reset all").
    ResetClipProperties,
    /// Changing the canvas background (one pick, typed value or blur slider drag).
    SetCanvasBackground,
    /// Adding titles (the `T` key, the Text button, Edit -> Add text).
    AddText,
    /// Editing the content of a title (one editing session in the docked editor or inspector).
    SetText,
    /// Styling titles (one drag, typed value, toggle or pick).
    SetTextStyle,
    /// Formatting part of a title's text (one button, shortcut or colour drag, F2.14).
    SetTextFormat,
    /// Adding a shape (the Shape menu or Edit -> Add shape).
    AddShape,
    /// Styling shapes (one drag, typed value, toggle or pick).
    SetShapeStyle,
    /// Adding a timeline or clip marker (F2.88, F2.89).
    AddMarker,
    /// Removing a timeline or clip marker.
    RemoveMarker,
    /// Changing a marker's time, label or colour.
    UpdateMarker,
    /// Renaming a clip (F2.92).
    RenameClip,
    /// Setting or clearing a clip's label colour (F2.92).
    SetClipColor,
    /// Setting a clip's length numerically (F2.94).
    SetClipDuration,
    /// Dragging a clip edge with ripple trim on (F2.99).
    RippleTrimClip,
    /// Pasting copied visual and audio attributes onto clips (F2.96).
    PasteAttributes,
    /// Auto captions: the whole transcription result as one new caption track.
    AddCaptions,
    /// A subtitle file imported as one new caption track.
    ImportSubtitles,
    /// Splitting one caption line in two (captions panel).
    SplitCaption,
    /// Merging consecutive caption lines into one (captions panel).
    MergeCaptions,
    /// Adding or removing keyframes at the playhead (the diamond button).
    ToggleKeyframe,
    /// Dragging keyframes in time (one drag on the timeline).
    MoveKeyframes,
    /// Choosing the easing of keyframes.
    SetKeyframeEasing,
    /// Deleting keyframes.
    RemoveKeyframes,
    /// Dropping all keyframes of properties ("Remove animation").
    ClearAnimation,
    /// Choosing or clearing a clip's in, out or combo animation (F2.48-F2.50, F2.52).
    SetClipAnimation,
    /// Changing the duration of a clip's animation (F2.51).
    SetClipAnimationDuration,
    /// Putting a filter, adjustment or effect on clips (a library drop or tile click, a preset).
    AddEffect,
    /// Removing effect instances ("None" in the filter grid, the remove button).
    RemoveEffects,
    /// Moving an effect up or down its clip's stack (F2.41).
    MoveEffect,
    /// The eye toggle of effect instances.
    SetEffectEnabled,
    /// Changing one effect parameter or intensity (one drag, typed value or toggle).
    SetEffectParam,
    /// Putting an effect's parameters and intensity back to their defaults.
    ResetEffect,
    /// Adding an adjustment layer clip.
    AddAdjustmentClip,
    /// Auto adjust: the analysed white balance, exposure and levels (F2.32).
    AutoAdjust,
    /// Copying a filter or adjustment to every clip on video tracks (F2.33).
    ApplyEffectToAll,
    /// Importing a `.cube` LUT and applying it (F2.36).
    ImportLut,
    /// Choosing or clearing the LUT of adjustments.
    SetEffectLut,
    /// Pointing a project LUT at another file.
    RelinkLut,
    /// Putting a transition on cuts, replacing or removing it (a library drop or click, "apply to
    /// all cuts").
    SetTransition,
    /// Dragging a transition's edges (one drag or typed value).
    SetTransitionDuration,
    /// Changing one transition parameter (one drag, typed value or toggle).
    SetTransitionParam,
    /// Placing clips in a split-screen layout (F2.69).
    ApplySplitLayout,
    /// Tracked blurs on every face found in a clip (F3.39): all instances of one run.
    BlurFaces,
    /// Storing the faces found in a clip, to choose from (task 0775).
    FindFaces,
    /// Storing an object tracked from a box drawn on the preview (F3.38, task 0766).
    TrackObject,
    /// Renaming a tracked object.
    RenameTrackedObject,
    /// Deleting a tracked object (followers keep their keyframes).
    RemoveTrackedObject,
    /// A `privacy-blur` following a tracked object.
    BlurTrackedObject,
    /// A clip's position or an effect's point keyed to a tracked object.
    FollowObject,
    /// Changing a track's volume (one drag or typed value, F2.81).
    SetTrackVolume,
    /// Changing the master volume (one drag or typed value, F2.81).
    SetMasterVolume,
    /// Turning the master limiter on or off (design `audio-polish.md` §3.4).
    SetMasterLimiter,
    /// A recorded voiceover take: its media, a new audio track and its clip (F2.78).
    RecordVoiceover,
    /// Writing the sound of media items to new audio files and adding them (F2.77).
    ExtractAudio,
    /// Grouping clips so they select, move, delete and copy together (F2.91).
    GroupClips,
    /// Dissolving the groups of clips.
    UngroupClips,
    /// Cutting pauses out of the timeline (F3.12).
    RemoveSilences,
    /// Cutting words picked in the transcript (F3.10).
    CutWords,
    /// Cutting filler words (F3.11).
    RemoveFillerWords,
    /// Changing a track's pan, equaliser, compressor or ducking (one drag or toggle, F3.24).
    SetTrackAudio,
    /// Measuring the background noise of clips and turning it down (F3.14).
    ReduceNoise,
    /// Bringing clips or the whole timeline to a loudness target (F3.13).
    NormalizeLoudness,
    /// Reading titles or captions aloud: the speech files, tracks and clips of one run (F3.09).
    TextToSpeech,
    /// Beat markers on a music clip, found by the beat detection (F3.20).
    DetectBeats,
    /// Removing the beat markers of a clip.
    ClearBeats,
    /// Cutting the main track to the beat markers (F3.21).
    CutToBeat,
    /// Splitting a clip where its video cuts to another scene (F3.41).
    SplitAtSceneCuts,
    /// Stabilising a clip, or changing how strongly (F3.34).
    StabilizeClip,
    /// Turning the stabilisation of a clip off.
    RemoveStabilization,
    /// Filling the canvas with clips and following their subject (F3.40).
    AutoReframe,
    /// Taking a tracked object out of a video (F4.03), or doing so again.
    RemoveObject,
    /// Showing an object that was taken out.
    RestoreObject,
    /// Moving clips to where their sound matches another clip's (F3.58).
    SyncByAudio,
    /// Going back to a saved version of the project (F3.59).
    RestoreVersion,
    /// Choosing what a clip's cutout shows, people or a tracked object (F4.01, F4.02).
    SetCutout,
    /// One stroke of the cutout brush, or clearing its marks (F4.02).
    CutoutMarks,
    /// Changing the YouTube title, description, hashtags or chapters (F4.20).
    SetProjectMetadata,
    /// Copying the chosen best parts of a clip to the end of the main track (F4.12).
    AddHighlights,
    /// A first cut of selected media to a song (F4.13).
    AutoEdit,
    /// Showing a video with the larger picture made for it (F4.05).
    Upscale,
    /// Showing the original of a video that was made larger.
    ShowOriginal,
    /// Taking the larger versions of a video out of the project.
    RemoveUpscale,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CommandError {
    #[error("track {0} does not exist")]
    TrackNotFound(TrackId),
    #[error("name must not be empty")]
    EmptyName,
    #[error("media {0} is already in the project")]
    DuplicateMedia(MediaId),
    #[error("media {0} is not in the project")]
    MediaNotFound(MediaId),
    /// Clips still use the media; remove them first (from task 0260 on, the remove-media batch
    /// does that in the same history entry).
    #[error("media {0} is used by clips")]
    MediaInUse(MediaId),
    /// The cutout of a clip still refers to the tracked region.
    #[error("tracked region {0:?} is used by a cutout")]
    RegionInUse(crate::tracking::TrackedRegionId),
    /// A relink to a file of another kind (e.g. a video asset to an audio file).
    #[error("media {id} is {expected:?}, the new file is {got:?}")]
    MediaKindMismatch {
        id: MediaId,
        expected: MediaKind,
        got: MediaKind,
    },
    #[error("media {id} is invalid: {problem}")]
    InvalidMedia { id: MediaId, problem: MediaProblem },
    /// A gesture is open; commit or cancel it before running another edit (ADR-0006 §3).
    #[error("a gesture is in progress")]
    GestureInProgress,
    /// A gesture update or commit was a different kind of edit than the open gesture.
    #[error("gesture {open:?} is open, got {got:?}")]
    GestureMismatch {
        open: HistoryLabel,
        got: HistoryLabel,
    },
    /// Project settings outside the supported ranges ([`ProjectSettings::validate`]).
    #[error("invalid project settings: {0}")]
    InvalidSettings(ValidationError),
    /// The YouTube texts break their limits (F4.20).
    #[error("{0}")]
    InvalidMetadata(crate::metadata::MetadataError),
    /// A history jump to a point that is not in the history ([`crate::Document::jump_to`]).
    #[error("history point {index} is out of range (0..={len})")]
    HistoryOutOfRange { index: usize, len: usize },
    #[error("clip {0} does not exist")]
    ClipNotFound(crate::model::ClipId),
    /// The main track cannot be removed or moved.
    #[error("the main track cannot be removed or moved")]
    MainTrack,
    /// The edit would change a clip on a locked track.
    #[error("track {0} is locked; unlock it first")]
    TrackLocked(TrackId),
    /// The clip would overlap another clip on its track.
    #[error("the clip would overlap another clip")]
    Overlap,
    /// The clip cannot live on that track (e.g. audio-only media on a video track).
    #[error("that kind of clip does not go on that kind of track")]
    TrackKindMismatch,
    /// An edit was given nothing to work on (e.g. no sources to add).
    #[error("nothing to edit")]
    NothingToEdit,
    /// A split found no clip whose interior contains the split time (with both halves at least
    /// one frame long).
    #[error("no clip to split there")]
    NothingToSplit,
    /// A delete-gap found no gap at that time on the track.
    #[error("no gap there")]
    NoGap,
    /// A link needs at least two clips, each on a different track.
    #[error("a link needs two or more clips on different tracks")]
    InvalidLink,
    /// The replacement media is shorter than the clip.
    #[error("the media is shorter than the clip")]
    MediaTooShort,
    /// None of the listed clips has the property, or the edit does not apply to them (e.g. a
    /// speed for an image, a freeze frame of a colour card).
    #[error("the edit does not apply to these clips")]
    PropertyNotApplicable,
    /// A value outside its range (e.g. a volume above 4, a negative fade, a speed that would make
    /// a clip shorter than one frame).
    #[error("the value is out of range")]
    InvalidValue,
    /// The edit would leave an invalid project (e.g. past the largest supported time). Commands
    /// that build clips check their result, so this never leaves the project broken.
    #[error("the edit would make the project invalid: {0}")]
    InvalidResult(ValidationError),
    /// A marker with this id is not in the list it was looked up in.
    #[error("marker {0} does not exist")]
    MarkerNotFound(crate::model::MarkerId),
    /// A marker with this id is already in the list.
    #[error("marker {0} already exists")]
    MarkerExists(crate::model::MarkerId),
    /// A marker time outside the timeline or the clip.
    #[error("the marker time is outside the timeline or the clip")]
    MarkerOutOfRange,
    /// A keyframe edit at a time outside the clip.
    #[error("the keyframe time is outside the clip")]
    KeyframeOutOfRange,
    /// No keyframe at that time of that property.
    #[error("no keyframe of {target:?} at {time:?} on clip {clip}")]
    KeyframeNotFound {
        clip: crate::model::ClipId,
        target: AnimTarget,
        time: crate::time::Time,
    },
    /// Moved keyframes would land on another keyframe of the same property.
    #[error("the keyframe would land on another keyframe")]
    KeyframeCollision,
    /// No effect instance with this id on the clip it was looked up on.
    #[error("effect instance {0} does not exist")]
    EffectNotFound(crate::effects::EffectInstanceId),
    /// No project LUT with this id.
    #[error("LUT {0} does not exist")]
    LutNotFound(crate::model::LutId),
    /// The clips cannot become one compound (none draws, or the selected main-track clips are not
    /// neighbours), or a compound has no picture clip to put back on the main track.
    #[error("the clips cannot be combined or uncombined")]
    NotCombinable,
    /// A compound with a speed, a speed curve or reverse cannot be uncombined.
    #[error("a compound clip with changed speed cannot be uncombined")]
    CompoundRetimed,
}

/// A reversible edit.
///
/// `apply` may record whatever it needs (e.g. the removed track) so that `revert` restores the
/// project exactly. `revert` is only called after a successful `apply` on the same project state,
/// so it cannot fail.
pub trait Command: Send + Sync + std::fmt::Debug {
    /// Key of the history entry this command creates. The UI turns it into text.
    fn label(&self) -> HistoryLabel;
    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError>;
    fn revert(&mut self, project: &mut Project);
    /// What `project` is while a compound clip is open.
    fn scope(&self) -> CommandScope {
        CommandScope::Timeline
    }
}

/// Which tracks a command gets while a compound clip is open (design
/// `compound-group-speed-curves.md` §4.2). The other fields of the project are the same for both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandScope {
    /// The tracks of the open compound.
    Timeline,
    /// The whole project: commands about media used anywhere.
    Project,
}

/// Several commands recorded as one history entry, e.g. "delete selection" (ADR-0006 §1).
///
/// Children are applied in order and reverted in reverse. If a child fails, the children already
/// applied are reverted and the batch returns that child's error, leaving the project unchanged.
#[derive(Debug)]
pub struct Batch {
    label: HistoryLabel,
    commands: Vec<Box<dyn Command>>,
}

impl Batch {
    pub fn new(label: HistoryLabel, commands: Vec<Box<dyn Command>>) -> Self {
        Self { label, commands }
    }
}

impl Command for Batch {
    fn label(&self) -> HistoryLabel {
        self.label
    }

    /// `Project` when any child is.
    fn scope(&self) -> CommandScope {
        let mut scopes = self.commands.iter().map(|c| c.scope());
        scopes
            .find(|&scope| scope == CommandScope::Project)
            .unwrap_or(CommandScope::Timeline)
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        for applied in 0..self.commands.len() {
            if let Err(err) = self.commands[applied].apply(project) {
                for command in self.commands[..applied].iter_mut().rev() {
                    command.revert(project);
                }
                return Err(err);
            }
        }
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        for command in self.commands.iter_mut().rev() {
            command.revert(project);
        }
    }
}

/// Inserts a new empty track at `index`, clamped into the section that fits `kind` (video and text:
/// the overlay section above the main track; audio: below it). `None` is the bottom of that
/// section.
#[derive(Debug)]
pub struct AddTrack {
    id: TrackId,
    kind: TrackKind,
    index: Option<usize>,
    inserted_at: Option<usize>,
}

impl AddTrack {
    /// The track id is fixed here, so the caller knows it before `apply` and redo recreates the
    /// same id (later commands in the redo stack may refer to it).
    pub fn new(kind: TrackKind, index: Option<usize>) -> Self {
        Self {
            id: TrackId::new(),
            kind,
            index,
            inserted_at: None,
        }
    }

    pub fn track_id(&self) -> TrackId {
        self.id
    }
}

impl Command for AddTrack {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::AddTrack
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let mut track = Track::new(self.kind, project.next_track_name(self.kind));
        track.id = self.id;
        let index = crate::timeline::section_index(project, self.kind, self.index);
        project.tracks.insert(index, track);
        self.inserted_at = Some(index);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(index) = self.inserted_at.take() {
            project.tracks.remove(index);
        }
    }
}

/// Removes a track with all its clips. Links and groups left with one clip are cleared. The main
/// track cannot be removed ([`CommandError::MainTrack`]).
#[derive(Debug)]
pub struct RemoveTrack {
    id: TrackId,
    previous: Option<Vec<Track>>,
}

impl RemoveTrack {
    pub fn new(id: TrackId) -> Self {
        Self { id, previous: None }
    }
}

impl Command for RemoveTrack {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RemoveTrack
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let index = project
            .track_index(self.id)
            .ok_or(CommandError::TrackNotFound(self.id))?;
        if self.id == project.main_track {
            return Err(CommandError::MainTrack);
        }
        self.previous = Some(project.tracks.clone());
        project.tracks.remove(index);
        crate::timeline::normalize_links(project);
        crate::timeline::normalize_groups(project);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(tracks) = self.previous.take() {
            project.tracks = tracks;
        }
    }
}

/// Renames a track.
#[derive(Debug)]
pub struct RenameTrack {
    id: TrackId,
    name: String,
    previous: Option<String>,
}

impl RenameTrack {
    pub fn new(id: TrackId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            previous: None,
        }
    }
}

impl Command for RenameTrack {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RenameTrack
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(CommandError::EmptyName);
        }
        let index = project
            .track_index(self.id)
            .ok_or(CommandError::TrackNotFound(self.id))?;
        self.previous = Some(std::mem::replace(
            &mut project.tracks[index].name,
            name.to_owned(),
        ));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let (Some(previous), Some(index)) = (self.previous.take(), project.track_index(self.id))
        {
            project.tracks[index].name = previous;
        }
    }
}

/// Renames the project.
#[derive(Debug)]
pub struct RenameProject {
    name: String,
    previous: Option<String>,
}

impl RenameProject {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            previous: None,
        }
    }
}

impl Command for RenameProject {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RenameProject
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(CommandError::EmptyName);
        }
        self.previous = Some(std::mem::replace(&mut project.name, name.to_owned()));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(previous) = self.previous.take() {
            project.name = previous;
        }
    }
}

/// Replaces the project settings (canvas size, frame rate, sample rate) as one history entry.
///
/// Clips are never touched: their flick times stay bit-exact, and they need not lie on the new
/// frame grid. The aspect ratio is derived from the canvas size, not stored.
#[derive(Debug)]
pub struct SetProjectSettings {
    new: ProjectSettings,
    old: Option<ProjectSettings>,
}

impl SetProjectSettings {
    pub fn new(settings: ProjectSettings) -> Self {
        Self {
            new: settings,
            old: None,
        }
    }
}

impl Command for SetProjectSettings {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetProjectSettings
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        self.new.validate().map_err(CommandError::InvalidSettings)?;
        self.old = Some(std::mem::replace(&mut project.settings, self.new));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(old) = self.old.take() {
            project.settings = old;
        }
    }
}

/// Appends imported media assets (one import job = one history entry, design §3).
///
/// The ids are fixed when the job builds the command, so redo recreates the same ids. Fails,
/// changing nothing, if an id is already in the project or repeats within `assets`, or if an asset
/// breaks a media invariant.
#[derive(Debug)]
pub struct AddMedia {
    assets: Vec<MediaAsset>,
}

impl AddMedia {
    pub fn new(assets: Vec<MediaAsset>) -> Self {
        Self { assets }
    }

    pub fn ids(&self) -> impl Iterator<Item = MediaId> + '_ {
        self.assets.iter().map(|a| a.id)
    }
}

impl Command for AddMedia {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::ImportMedia
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let mut ids: std::collections::HashSet<MediaId> =
            project.media.iter().map(|m| m.id).collect();
        for asset in &self.assets {
            if !ids.insert(asset.id) {
                return Err(CommandError::DuplicateMedia(asset.id));
            }
            validate_asset(asset).map_err(|problem| CommandError::InvalidMedia {
                id: asset.id,
                problem,
            })?;
        }
        project.media.extend(self.assets.iter().cloned());
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        let ids: std::collections::HashSet<MediaId> = self.ids().collect();
        project.media.retain(|m| !ids.contains(&m.id));
    }
}

/// Removes media assets. Fails with [`CommandError::MediaInUse`] while a clip or the canvas
/// background references one of them, and with [`CommandError::MediaNotFound`] for an id that is not in the project. Revert
/// puts every asset back at its original position.
#[derive(Debug)]
pub struct RemoveMedia {
    ids: Vec<MediaId>,
    /// (index in `project.media` before the removal, asset), ascending by index.
    removed: Vec<(usize, MediaAsset)>,
    /// The removed media's tracked regions, (index before the removal, region), ascending.
    regions: Vec<(usize, crate::tracking::TrackedRegion)>,
    /// Their motion paths, likewise.
    paths: Vec<(usize, crate::motion::MotionPath)>,
    /// The removals of their objects, likewise; the patches are among `removed`.
    removals: Vec<(usize, crate::removal::ObjectRemoval)>,
    /// Their enhanced versions, likewise; the files are among `removed`.
    upscales: Vec<(usize, crate::upscale::Upscale)>,
}

impl RemoveMedia {
    /// Repeated ids count once.
    pub fn new(ids: Vec<MediaId>) -> Self {
        let mut unique = Vec::with_capacity(ids.len());
        for id in ids {
            if !unique.contains(&id) {
                unique.push(id);
            }
        }
        Self {
            ids: unique,
            removed: Vec::new(),
            regions: Vec::new(),
            paths: Vec::new(),
            removals: Vec::new(),
            upscales: Vec::new(),
        }
    }
}

/// How many clips of the project, inside compounds too, reference media `id` (the media panel's "used in timeline" count).
pub fn media_users(project: &Project, id: MediaId) -> usize {
    project.media_users(id)
}

/// Takes the items that `gone` out of `items`: (index before, item), ascending, to be inserted again
/// in this order.
fn take<T>(items: &mut Vec<T>, gone: impl Fn(&T) -> bool) -> Vec<(usize, T)> {
    let (taken, kept): (Vec<_>, Vec<_>) = std::mem::take(items)
        .into_iter()
        .enumerate()
        .partition(|(_, item)| gone(item));
    *items = kept.into_iter().map(|(_, item)| item).collect();
    taken
}

impl Command for RemoveMedia {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RemoveMedia
    }

    fn scope(&self) -> CommandScope {
        CommandScope::Project
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let mut indices = Vec::with_capacity(self.ids.len());
        for &id in &self.ids {
            let index = project
                .media
                .iter()
                .position(|m| m.id == id)
                .ok_or(CommandError::MediaNotFound(id))?;
            let background = project.background == CanvasBackground::Image { media: id };
            if background || media_users(project, id) > 0 {
                return Err(CommandError::MediaInUse(id));
            }
            // A patch or an enhanced version goes with its video.
            let made = project.object_removals.iter().map(|r| (r.patch, r.media));
            let mut made = made.chain(project.upscales.iter().map(|u| (u.enhanced, u.media)));
            if made.any(|(file, video)| file == id && !self.ids.contains(&video)) {
                return Err(CommandError::MediaInUse(id));
            }
            indices.push(index);
        }
        let made = project.object_removals.iter().map(|r| (r.patch, r.media));
        let made = made.chain(project.upscales.iter().map(|u| (u.enhanced, u.media)));
        for (file, _) in made.filter(|(_, video)| self.ids.contains(video)) {
            let file = project.media.iter().position(|m| m.id == file);
            indices.extend(file.filter(|index| !indices.contains(index)));
        }
        indices.sort_unstable();
        self.removed = indices
            .iter()
            .rev()
            .map(|&index| (index, project.media.remove(index)))
            .collect();
        self.removed.reverse();
        // The tracked regions and motion paths of removed media go with it (designs
        // `region-tracking.md` §3.5, `motion-analysis.md` §3).
        self.regions = take(&mut project.tracked_regions, |region| {
            self.ids.contains(&region.media)
        });
        self.paths = take(&mut project.motion_paths, |path| {
            self.ids.contains(&path.media)
        });
        self.removals = take(&mut project.object_removals, |removal| {
            self.ids.contains(&removal.media)
        });
        self.upscales = take(&mut project.upscales, |upscale| {
            self.ids.contains(&upscale.media)
        });
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        for (index, upscale) in std::mem::take(&mut self.upscales) {
            project.upscales.insert(index, upscale);
        }
        for (index, removal) in std::mem::take(&mut self.removals) {
            project.object_removals.insert(index, removal);
        }
        for (index, region) in std::mem::take(&mut self.regions) {
            project.tracked_regions.insert(index, region);
        }
        for (index, path) in std::mem::take(&mut self.paths) {
            project.motion_paths.insert(index, path);
        }
        for (index, asset) in std::mem::take(&mut self.removed) {
            project.media.insert(index, asset);
        }
    }
}

/// Points media at another file (relink, design §6.6): replaces the asset with the same id by
/// `relinked`, which carries the new path, fingerprint and probe info. The id, the kind and the
/// asset's position stay, so everything that references the id keeps working. Fails, changing
/// nothing, for an id that is not in the project ([`CommandError::MediaNotFound`]), another kind
/// ([`CommandError::MediaKindMismatch`]) or an invalid asset. Several relinks of one action (a
/// folder relink) go into one [`Batch`] labelled [`HistoryLabel::RelinkMedia`].
#[derive(Debug)]
pub struct RelinkMedia {
    relinked: MediaAsset,
    /// The asset before `apply`, for `revert`.
    previous: Option<MediaAsset>,
}

impl RelinkMedia {
    pub fn new(relinked: MediaAsset) -> Self {
        Self {
            relinked,
            previous: None,
        }
    }

    pub fn id(&self) -> MediaId {
        self.relinked.id
    }
}

impl Command for RelinkMedia {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RelinkMedia
    }

    /// Clips anywhere may use the media, and none is changed.
    fn scope(&self) -> CommandScope {
        CommandScope::Project
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let id = self.relinked.id;
        let slot = project
            .media
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or(CommandError::MediaNotFound(id))?;
        if slot.kind != self.relinked.kind {
            return Err(CommandError::MediaKindMismatch {
                id,
                expected: slot.kind,
                got: self.relinked.kind,
            });
        }
        validate_asset(&self.relinked)
            .map_err(|problem| CommandError::InvalidMedia { id, problem })?;
        self.previous = Some(std::mem::replace(slot, self.relinked.clone()));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(previous) = self.previous.take()
            && let Some(slot) = project.media.iter_mut().find(|m| m.id == previous.id)
        {
            *slot = previous;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_reversible(mut command: impl Command, project: &Project) -> Project {
        let mut edited = project.clone();
        command.apply(&mut edited).expect("apply");
        let after_apply = edited.clone();
        command.revert(&mut edited);
        assert_eq!(
            &edited,
            project,
            "{:?} revert must restore the original",
            command.label()
        );
        command.apply(&mut edited).expect("re-apply");
        assert_eq!(
            edited,
            after_apply,
            "{:?} re-apply must reproduce the edit",
            command.label()
        );
        after_apply
    }

    #[test]
    fn add_track_is_reversible_and_keeps_id_on_redo() {
        let project = Project::new("Test");
        let command = AddTrack::new(TrackKind::Video, Some(0));
        let id = command.track_id();
        let after = assert_reversible(command, &project);
        assert_eq!(after.tracks.len(), 3);
        assert_eq!(after.tracks[0].id, id);
        assert_eq!(after.tracks[0].name, "Video 2");
    }

    #[test]
    fn remove_track_is_reversible() {
        let project = Project::new("Test");
        let id = project.tracks[1].id;
        let after = assert_reversible(RemoveTrack::new(id), &project);
        assert!(after.track(id).is_none());
    }

    #[test]
    fn the_main_track_cannot_be_removed() {
        let mut project = Project::new("Test");
        let before = project.clone();
        assert_eq!(
            RemoveTrack::new(project.main_track).apply(&mut project),
            Err(CommandError::MainTrack)
        );
        assert_eq!(project, before);
    }

    #[test]
    fn add_track_clamps_into_the_kind_section() {
        let mut project = Project::new("Test");
        // Tracks: Video 1 (main), Audio 1.
        let cases = [
            (TrackKind::Audio, Some(0), 1),
            (TrackKind::Audio, None, 3),
            (TrackKind::Video, Some(9), 0),
            (TrackKind::Text, None, 1),
            (TrackKind::Video, Some(0), 0),
        ];
        for (kind, index, expected) in cases {
            let command = AddTrack::new(kind, index);
            let id = command.track_id();
            project = assert_reversible(command, &project);
            assert_eq!(
                project.track_index(id),
                Some(expected),
                "{kind:?} {index:?}"
            );
            assert_eq!(project.validate(), Ok(()));
        }
    }

    #[test]
    fn remove_missing_track_fails() {
        let mut project = Project::new("Test");
        let missing = TrackId::new();
        assert_eq!(
            RemoveTrack::new(missing).apply(&mut project),
            Err(CommandError::TrackNotFound(missing))
        );
    }

    #[test]
    fn rename_track_is_reversible_and_trims() {
        let project = Project::new("Test");
        let id = project.tracks[1].id;
        let after = assert_reversible(RenameTrack::new(id, "  Music "), &project);
        assert_eq!(after.track(id).map(|t| t.name.as_str()), Some("Music"));
    }

    #[test]
    fn rename_rejects_empty_names() {
        let mut project = Project::new("Test");
        assert_eq!(
            RenameProject::new("   ").apply(&mut project),
            Err(CommandError::EmptyName)
        );
    }

    #[test]
    fn commands_report_their_history_label() {
        let project = Project::new("Test");
        let id = project.tracks[0].id;
        assert_eq!(
            AddTrack::new(TrackKind::Video, None).label(),
            HistoryLabel::AddTrack
        );
        assert_eq!(RemoveTrack::new(id).label(), HistoryLabel::RemoveTrack);
        assert_eq!(RenameTrack::new(id, "A").label(), HistoryLabel::RenameTrack);
        assert_eq!(RenameProject::new("A").label(), HistoryLabel::RenameProject);
        assert_eq!(
            SetProjectSettings::new(ProjectSettings::default()).label(),
            HistoryLabel::SetProjectSettings
        );
    }

    /// The serialized keys are what the UI translates; renaming one breaks its translations.
    #[test]
    fn history_labels_serialize_as_stable_camel_case_keys() {
        let keys = [
            (HistoryLabel::AddTrack, "addTrack"),
            (HistoryLabel::RemoveTrack, "removeTrack"),
            (HistoryLabel::RenameTrack, "renameTrack"),
            (HistoryLabel::RenameProject, "renameProject"),
            (HistoryLabel::SetProjectSettings, "setProjectSettings"),
            (HistoryLabel::ImportMedia, "importMedia"),
            (HistoryLabel::GroupClips, "groupClips"),
            (HistoryLabel::UngroupClips, "ungroupClips"),
            (HistoryLabel::RemoveSilences, "removeSilences"),
            (HistoryLabel::CutWords, "cutWords"),
            (HistoryLabel::RemoveFillerWords, "removeFillerWords"),
            (HistoryLabel::TextToSpeech, "textToSpeech"),
            (HistoryLabel::DetectBeats, "detectBeats"),
            (HistoryLabel::ClearBeats, "clearBeats"),
            (HistoryLabel::CutToBeat, "cutToBeat"),
            (HistoryLabel::SplitAtSceneCuts, "splitAtSceneCuts"),
            (HistoryLabel::StabilizeClip, "stabilizeClip"),
            (HistoryLabel::RemoveStabilization, "removeStabilization"),
            (HistoryLabel::AutoReframe, "autoReframe"),
            (HistoryLabel::RemoveObject, "removeObject"),
            (HistoryLabel::RestoreObject, "restoreObject"),
            (HistoryLabel::SyncByAudio, "syncByAudio"),
            (HistoryLabel::RestoreVersion, "restoreVersion"),
            (HistoryLabel::CombineClips, "combineClips"),
            (HistoryLabel::UncombineClip, "uncombineClip"),
            (HistoryLabel::SetProjectMetadata, "setProjectMetadata"),
            (HistoryLabel::Upscale, "upscale"),
            (HistoryLabel::ShowOriginal, "showOriginal"),
            (HistoryLabel::RemoveUpscale, "removeUpscale"),
        ];
        for (label, key) in keys {
            assert_eq!(serde_json::to_value(label).unwrap(), key);
        }
    }

    #[test]
    fn batch_is_reversible_and_keeps_its_label() {
        let project = Project::new("Test");
        let id = project.tracks[0].id;
        let batch = Batch::new(
            HistoryLabel::RenameTrack,
            vec![
                Box::new(RenameTrack::new(id, "First")),
                Box::new(RenameTrack::new(id, "Second")),
                Box::new(RenameProject::new("Renamed")),
            ],
        );
        assert_eq!(batch.label(), HistoryLabel::RenameTrack);
        let after = assert_reversible(batch, &project);
        assert_eq!(after.track(id).map(|t| t.name.as_str()), Some("Second"));
        assert_eq!(after.name, "Renamed");
    }

    #[test]
    fn batch_rolls_back_applied_children_when_one_fails() {
        let project = Project::new("Test");
        let first = project.tracks[1].id;
        let missing = TrackId::new();
        let mut batch = Batch::new(
            HistoryLabel::RemoveTrack,
            vec![
                Box::new(RenameProject::new("Renamed")),
                Box::new(RemoveTrack::new(first)),
                Box::new(RemoveTrack::new(missing)),
                Box::new(RenameProject::new("Never applied")),
            ],
        );
        let mut edited = project.clone();
        assert_eq!(
            batch.apply(&mut edited),
            Err(CommandError::TrackNotFound(missing))
        );
        assert_eq!(edited, project);
    }

    fn vertical_60fps() -> ProjectSettings {
        ProjectSettings {
            width: 1080,
            height: 1920,
            frame_rate: crate::time::FrameRate::FPS_60,
            sample_rate: 44_100,
        }
    }

    #[test]
    fn set_project_settings_is_reversible_and_leaves_clips_alone() {
        let mut project = Project::new("Test");
        project.magnetic = false;
        project.tracks[0].clips.push(crate::model::Clip::color(
            "Odd",
            // Not on the 30 or 60 fps grid.
            crate::time::Time(12_345_677),
            crate::time::Time(98_765_431),
            crate::model::Rgba8::BLACK,
        ));
        let after = assert_reversible(SetProjectSettings::new(vertical_60fps()), &project);
        assert_eq!(after.settings, vertical_60fps());
        assert_eq!(after.tracks, project.tracks, "clips are bit-identical");
    }

    #[test]
    fn set_project_settings_rejects_invalid_settings() {
        let mut project = Project::new("Test");
        let before = project.clone();
        let invalid = ProjectSettings {
            width: 1921,
            ..ProjectSettings::default()
        };
        assert_eq!(
            SetProjectSettings::new(invalid).apply(&mut project),
            Err(CommandError::InvalidSettings(ValidationError::CanvasSize {
                width: 1921,
                height: 1080
            }))
        );
        assert_eq!(project, before);
    }

    #[test]
    fn add_media_is_reversible_and_keeps_ids_on_redo() {
        use crate::media::samples;
        let mut project = Project::new("Test");
        project.media.push(samples::image(9));
        let assets = vec![samples::video(1), samples::audio(2)];
        let ids: Vec<_> = assets.iter().map(|a| a.id).collect();
        let command = AddMedia::new(assets);
        assert_eq!(command.label(), HistoryLabel::ImportMedia);
        let after = assert_reversible(command, &project);
        let after_ids: Vec<_> = after.media.iter().map(|m| m.id).collect();
        assert_eq!(after_ids, [vec![project.media[0].id], ids].concat());
    }

    #[test]
    fn add_media_rejects_duplicate_ids_and_changes_nothing() {
        use crate::media::samples;
        let mut project = Project::new("Test");
        let existing = samples::video(1);
        project.media.push(existing.clone());
        let original = project.clone();

        let mut again = existing.clone();
        again.path.absolute = "C:\\elsewhere.mp4".into();
        let mut edited = project.clone();
        assert_eq!(
            AddMedia::new(vec![samples::audio(2), again]).apply(&mut edited),
            Err(CommandError::DuplicateMedia(existing.id))
        );

        let twice = samples::audio(3);
        let mut edited = project.clone();
        let err = AddMedia::new(vec![twice.clone(), twice.clone()]).apply(&mut edited);
        assert_eq!(err, Err(CommandError::DuplicateMedia(twice.id)));

        // `Document::execute` applies to a draft, so a failed apply leaves the project untouched.
        let mut doc = crate::Document::new(project);
        assert!(
            doc.execute(Box::new(AddMedia::new(vec![twice.clone(), twice])))
                .is_err()
        );
        assert_eq!(*doc.project(), original);
        assert!(!doc.can_undo());
    }

    #[test]
    fn add_media_rejects_invalid_assets() {
        use crate::media::samples;
        let mut project = Project::new("Test");
        let mut broken = samples::video(1);
        broken.fingerprint.hash = "nope".into();
        assert_eq!(
            AddMedia::new(vec![broken.clone()]).apply(&mut project),
            Err(CommandError::InvalidMedia {
                id: broken.id,
                problem: MediaProblem::InvalidHash
            })
        );
    }

    #[test]
    fn remove_media_is_reversible_and_restores_positions() {
        use crate::media::samples;
        let mut project = Project::new("Test");
        project.media = vec![
            samples::video(1),
            samples::audio(2),
            samples::image(3),
            samples::video(4),
        ];
        let ids = [project.media[3].id, project.media[1].id];
        let command = RemoveMedia::new(vec![ids[0], ids[1], ids[0]]);
        assert_eq!(command.label(), HistoryLabel::RemoveMedia);
        let after = assert_reversible(command, &project);
        let left: Vec<_> = after.media.iter().map(|m| m.id).collect();
        assert_eq!(left, [project.media[0].id, project.media[2].id]);
    }

    #[test]
    fn remove_media_rejects_unknown_ids_and_changes_nothing() {
        use crate::media::samples;
        let mut project = Project::new("Test");
        project.media = vec![samples::video(1), samples::audio(2)];
        let unknown = MediaId::new();
        let mut doc = crate::Document::new(project.clone());
        assert_eq!(
            doc.execute(Box::new(RemoveMedia::new(vec![
                project.media[0].id,
                unknown
            ]))),
            Err(CommandError::MediaNotFound(unknown))
        );
        assert_eq!(*doc.project(), project);
        assert!(!doc.can_undo());
    }

    #[test]
    fn media_used_by_clips_or_the_background_cannot_be_removed() {
        use crate::media::samples;
        use crate::model::{Clip, ClipFields, ClipSource, Rgba8};
        use crate::time::Time;

        let mut project = Project::new("Test");
        project.media = vec![samples::video(1), samples::image(2), samples::audio(3)];
        let (video, image, song) = (
            project.media[0].id,
            project.media[1].id,
            project.media[2].id,
        );
        let clip = |media| {
            Clip::from(ClipFields {
                source: ClipSource::media_at(media, Time::ZERO),
                ..Clip::color("C", Time::ZERO, Time(10), Rgba8::BLACK).into()
            })
        };
        project.tracks[0].clips = vec![
            clip(video),
            Clip::from(ClipFields {
                start: Time(10),
                ..clip(video).into()
            }),
        ];
        project.background = CanvasBackground::Image { media: image };
        assert_eq!(project.validate(), Ok(()));
        assert_eq!(media_users(&project, video), 2);
        assert_eq!(
            media_users(&project, image),
            0,
            "the background is not a clip"
        );
        assert_eq!(media_users(&project, song), 0);

        for id in [video, image] {
            let mut doc = crate::Document::new(project.clone());
            assert_eq!(
                doc.execute(Box::new(RemoveMedia::new(vec![song, id]))),
                Err(CommandError::MediaInUse(id))
            );
            assert_eq!(*doc.project(), project);
        }
        let after = assert_reversible(RemoveMedia::new(vec![song]), &project);
        assert_eq!(after.media.len(), 2);
    }

    /// `asset` at another path with other content (as a relink with `allow_mismatch` makes it).
    fn moved(asset: &MediaAsset, seed: u8) -> MediaAsset {
        let mut relinked = asset.clone();
        relinked.path = crate::media::MediaPath::absolute(format!("D:\\moved\\{seed}.mp4"));
        relinked.fingerprint.hash = format!("{seed:02x}").repeat(16);
        relinked.fingerprint.size += 1;
        relinked
    }

    #[test]
    fn relink_media_is_reversible_and_keeps_id_and_position() {
        use crate::media::samples;
        let mut project = Project::new("Test");
        project.media = vec![samples::video(1), samples::audio(2), samples::image(3)];
        let relinked = moved(&project.media[1], 0xaa);
        let command = RelinkMedia::new(relinked.clone());
        assert_eq!(command.label(), HistoryLabel::RelinkMedia);
        assert_eq!(command.id(), project.media[1].id);
        let after = assert_reversible(command, &project);
        assert_eq!(after.media[1], relinked);
        assert_eq!(after.media[0], project.media[0]);
        assert_eq!(after.media[2], project.media[2]);
    }

    #[test]
    fn relink_media_rejects_unknown_ids_other_kinds_and_invalid_assets() {
        use crate::media::samples;
        let mut project = Project::new("Test");
        project.media = vec![samples::video(1)];
        let before = project.clone();

        let unknown = samples::video(2);
        assert_eq!(
            RelinkMedia::new(unknown.clone()).apply(&mut project),
            Err(CommandError::MediaNotFound(unknown.id))
        );

        let mut audio = samples::audio(3);
        audio.id = project.media[0].id;
        assert_eq!(
            RelinkMedia::new(audio.clone()).apply(&mut project),
            Err(CommandError::MediaKindMismatch {
                id: audio.id,
                expected: MediaKind::Video,
                got: MediaKind::Audio,
            })
        );

        let mut broken = moved(&project.media[0], 4);
        broken.path.absolute.clear();
        assert_eq!(
            RelinkMedia::new(broken.clone()).apply(&mut project),
            Err(CommandError::InvalidMedia {
                id: broken.id,
                problem: MediaProblem::EmptyPath
            })
        );
        assert_eq!(project, before);
    }

    #[test]
    fn a_folder_relink_is_one_history_entry() {
        use crate::media::samples;
        let mut project = Project::new("Test");
        project.media = vec![samples::video(1), samples::audio(2), samples::image(3)];
        let start = project.clone();
        let relinks: Vec<Box<dyn Command>> = [0, 2]
            .into_iter()
            .map(|i| Box::new(RelinkMedia::new(moved(&project.media[i], 0x10 + i as u8))) as _)
            .collect();
        let mut doc = crate::Document::new(project);
        doc.execute(Box::new(Batch::new(HistoryLabel::RelinkMedia, relinks)))
            .unwrap();
        assert_eq!(doc.undo_label(), Some(HistoryLabel::RelinkMedia));
        assert_eq!(doc.project().media[0], moved(&start.media[0], 0x10));
        assert_eq!(doc.project().media[1], start.media[1]);
        assert_eq!(doc.project().media[2], moved(&start.media[2], 0x12));
        assert!(doc.undo());
        assert_eq!(*doc.project(), start);
        assert!(!doc.can_undo());
        assert!(doc.redo());
        assert_eq!(doc.project().media[2], moved(&start.media[2], 0x12));

        // A failing child leaves the project as it was and records nothing.
        let mut wrong = samples::audio(9);
        wrong.id = start.media[0].id;
        let failing: Vec<Box<dyn Command>> = vec![
            Box::new(RelinkMedia::new(moved(&start.media[1], 0x20))),
            Box::new(RelinkMedia::new(wrong)),
        ];
        let before = doc.snapshot();
        assert!(
            doc.execute(Box::new(Batch::new(HistoryLabel::RelinkMedia, failing)))
                .is_err()
        );
        assert_eq!(doc.snapshot(), before);
    }

    #[test]
    fn rename_project_is_reversible() {
        let project = Project::new("Test");
        let after = assert_reversible(RenameProject::new("Holiday"), &project);
        assert_eq!(after.name, "Holiday");
    }

    mod props {
        use proptest::prelude::*;

        use super::*;
        use crate::Document;
        use crate::media::{samples, validate_media};

        #[derive(Debug, Clone)]
        enum Op {
            /// Import this many assets; `with_duplicate` repeats the first id, so the import fails.
            Import {
                count: usize,
                with_duplicate: bool,
            },
            /// Remove the assets at these positions (modulo the media count); `with_unknown` adds an
            /// id that is not in the project, so the removal fails.
            Remove {
                picks: Vec<usize>,
                with_unknown: bool,
            },
            /// Relink the assets at these positions (modulo the media count) as one batch;
            /// `wrong_kind` makes the last one another kind, so the whole batch fails.
            Relink {
                picks: Vec<usize>,
                wrong_kind: bool,
            },
            Undo,
            Redo,
        }

        fn op() -> impl Strategy<Value = Op> {
            prop_oneof![
                3 => (0usize..4, any::<bool>())
                    .prop_map(|(count, with_duplicate)| Op::Import { count, with_duplicate }),
                2 => (prop::collection::vec(0usize..8, 1..4), prop::bool::weighted(0.2))
                    .prop_map(|(picks, with_unknown)| Op::Remove { picks, with_unknown }),
                2 => (prop::collection::vec(0usize..8, 1..4), prop::bool::weighted(0.2))
                    .prop_map(|(picks, wrong_kind)| Op::Relink { picks, wrong_kind }),
                2 => Just(Op::Undo),
                1 => Just(Op::Redo),
            ]
        }

        proptest! {
            /// Random imports, removals and relinks with undo/redo keep the media invariants, never lose or reorder
            /// assets, and undoing everything restores the start state.
            #[test]
            fn imports_removals_and_relinks_with_undo_redo_keep_media_valid(ops in prop::collection::vec(op(), 0..40)) {
                let start = Project::new("Test");
                let mut doc = Document::new(start.clone());
                let mut seed = 0u8;
                for op in ops {
                    let before = doc.snapshot();
                    match op {
                        Op::Import { count, with_duplicate } => {
                            let mut assets: Vec<_> = (0..count)
                                .map(|i| {
                                    seed = seed.wrapping_add(1);
                                    match i % 3 {
                                        0 => samples::video(seed),
                                        1 => samples::audio(seed),
                                        _ => samples::image(seed),
                                    }
                                })
                                .collect();
                            if with_duplicate && let Some(first) = assets.first().cloned() {
                                assets.push(first);
                            }
                            let result = doc.execute(Box::new(AddMedia::new(assets.clone())));
                            if with_duplicate && count > 0 {
                                prop_assert!(result.is_err());
                                prop_assert_eq!(&doc.snapshot(), &before);
                            } else {
                                prop_assert!(result.is_ok());
                                prop_assert_eq!(&doc.project().media[before.media.len()..], &assets[..]);
                            }
                        }
                        Op::Remove { picks, with_unknown } => {
                            if before.media.is_empty() && !with_unknown {
                                continue;
                            }
                            let mut ids: Vec<MediaId> = if before.media.is_empty() {
                                Vec::new()
                            } else {
                                picks.iter().map(|p| before.media[p % before.media.len()].id).collect()
                            };
                            if with_unknown {
                                ids.push(MediaId::new());
                            }
                            let result = doc.execute(Box::new(RemoveMedia::new(ids.clone())));
                            if with_unknown {
                                prop_assert!(result.is_err());
                                prop_assert_eq!(&doc.snapshot(), &before);
                            } else {
                                prop_assert!(result.is_ok());
                                let kept: Vec<_> = before.media.iter().filter(|m| !ids.contains(&m.id)).cloned().collect();
                                prop_assert_eq!(&doc.project().media, &kept, "the others keep their order");
                            }
                        }
                        Op::Relink { picks, wrong_kind } => {
                            if before.media.is_empty() {
                                continue;
                            }
                            let mut targets: Vec<usize> = Vec::new();
                            for p in picks {
                                let index = p % before.media.len();
                                if !targets.contains(&index) {
                                    targets.push(index);
                                }
                            }
                            let mut relinked: Vec<MediaAsset> = targets
                                .iter()
                                .map(|&i| {
                                    seed = seed.wrapping_add(1);
                                    super::moved(&before.media[i], seed)
                                })
                                .collect();
                            if wrong_kind {
                                let last = relinked.last_mut().expect("at least one pick");
                                let id = last.id;
                                *last = if last.kind == MediaKind::Audio { samples::video(seed) } else { samples::audio(seed) };
                                last.id = id;
                            }
                            let commands: Vec<Box<dyn Command>> = relinked
                                .iter()
                                .map(|a| Box::new(RelinkMedia::new(a.clone())) as _)
                                .collect();
                            let result = doc.execute(Box::new(Batch::new(HistoryLabel::RelinkMedia, commands)));
                            if wrong_kind {
                                prop_assert!(result.is_err());
                                prop_assert_eq!(&doc.snapshot(), &before);
                            } else {
                                prop_assert!(result.is_ok());
                                let ids: Vec<_> = doc.project().media.iter().map(|m| m.id).collect();
                                let before_ids: Vec<_> = before.media.iter().map(|m| m.id).collect();
                                prop_assert_eq!(ids, before_ids, "relink keeps ids and order");
                                for (i, asset) in doc.project().media.iter().enumerate() {
                                    match targets.iter().position(|&t| t == i) {
                                        Some(k) => prop_assert_eq!(asset, &relinked[k]),
                                        None => prop_assert_eq!(asset, &before.media[i]),
                                    }
                                }
                            }
                        }
                        Op::Undo => { doc.undo(); }
                        Op::Redo => { doc.redo(); }
                    }
                    prop_assert_eq!(validate_media(&doc.project().media), Ok(()));
                }
                while doc.undo() {}
                prop_assert_eq!(doc.project(), &start);
            }
        }
    }
}
