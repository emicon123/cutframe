//! Commands callable from the UI. Keep handlers thin: validate, delegate, return.

use std::path::{Path, PathBuf};

use app_core::command::RestoreVersion;
use app_core::command::{AddCaptions, CaptionOrigin, MergeCaptions, SplitCaption};
use app_core::command::{
    AddClips, AddMarker, AddTrack, AnimRef, Batch, ClearAnimation, CombineClips, Command,
    CommandError, DeleteClips, DeleteGap, DetachAudio, Edge, GroupClips, HistoryLabel,
    InsertFreezeFrame, KeyframeRef, LinkClips, MarkerTarget, MoveClips, MoveKeyframes, MoveTrack,
    NewClipSource, PasteClips, Placement, PropertyKey, PropertyValue, RemoveClipsOfMedia,
    RemoveKeyframes, RemoveMarker, RemoveMedia, RemoveTrack, RenameClip, RenameProject,
    RenameTrack, ReplaceClipMedia, ResetClipProperties, SetCanvasBackground, SetClipAnimation,
    SetClipAnimationDuration, SetClipColor, SetClipProperty, SetClipReverse, SetClipSpeed,
    SetKeyframeEasing, SetMagnetic, SetMasterLimiter, SetMasterVolume, SetProjectMetadata,
    SetProjectSettings, SetShapeStyle, SetSpeedCurve, SetText, SetTextSpanStyle, SetTextStyle,
    SetTrackAudio, SetTrackFlag, SetTrackVolume, SetVolumeKeyframe, ShapeStyleValue, Side,
    SplitClips, TextStyleValue, ToggleKeyframe, TrackFlag, TrackTarget, TrimClip, TrimToPlayhead,
    UncombineClip, UngroupClips, UnlinkClips, UpdateMarker,
};
use app_core::command::{BeatCutMode, BeatCutReport, SetBeatMarkers};
use app_core::command::{CutKind, RemoveTimeRanges, RemoveTrackedRegion, RenameTrackedRegion};
use app_core::effects::{AnimationSlot, ClipAnimation, EffectId, EffectKind, EffectRef};
use app_core::serialization::{self, CURRENT_SCHEMA_VERSION};
use app_core::subtitles::{self, SubtitleFormat};
use app_core::tracking::TrackedRegionId;
use app_core::{
    AutoEditPlan, AutoEditSettings, BeatChoice, CanvasBackground, ClipId, Document, Easing,
    EditPhase, FillerLanguage, FillerMatch, FrameRate, HighlightList, HighlightSettings,
    MAX_IPC_FLICKS, Marker, MarkerId, MediaId, MetadataPatch, Project, ProjectId, ProjectSettings,
    Rgba8, SilenceSettings, SpeechTrack, Speed, SpeedCurveChoice, Time, TimeRange, TrackId,
    TrackKind, WordRef,
};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

use super::IpcError;
use super::events::{PlaybackTick, PreviewLayout};
use super::types::{
    AboutInfo, AddHighlightsRequest, AiClient, AiClientState, AppInfo, AttachRegionRequest,
    AutoReframeRequest, BuildProfile, CacheInfo, ClaudeExtension, ClipValues, ContentMatch,
    ContentQuery, ContentSearchStatus, CutoutModelInfo, CutoutStates, EffectInfo,
    ExportCapabilities, ExportCheck, ExportRange, ExportSettings, FaceBlurRequest,
    FollowRegionRequest, FontFamilyInfo, FontImport, JobId, JobList, McpClientConfigs, McpStatus,
    MetadataView, ObjectRemovalRequest, ObjectTrackingRequest, PlaybackTarget, PreviewCursor,
    PreviewMode, PreviewOverlay, PreviewQuality, PreviewRect, PreviewView, ProjectState,
    ProxyStates, RecentProject, RecoveryEntry, RegionBlurRequest, RenderCacheView, SeekMode,
    ShuttleKey, SpeechModel, SpeechModelInfo, SubtitleImport, TextTemplate, TranscriptionSettings,
    UpdateInfo, VoiceInfo,
};
use super::types::{AudioInput, InputChannel, RecorderInfo};
use crate::archive;
use crate::captions::{self, ModelStore, TranscriptionEnv};
use crate::cutout::Cutouts;
use crate::export;
use crate::import;
use crate::logging::LogDir;
use crate::media_paths;
use crate::preferences::{self, CURRENT_PREFERENCES_VERSION, Preferences, PreferencesError};
use crate::project_file;
use crate::recent::{self, RecentEntry, RecentStore};
use crate::relink;
use crate::sound_jobs::SoundJob;
use crate::state::{AppState, SaveSnapshot};
use crate::updater;
use crate::versions::{ProjectVersion, VersionStore};

/// Name of a project made by `new_project` and of the one open at startup.
pub const DEFAULT_PROJECT_NAME: &str = "Untitled project";

/// Current project state. Call once on startup; afterwards listen to `projectChanged`.
#[tauri::command]
#[specta::specta]
pub fn get_project(state: State<'_, AppState>) -> ProjectState {
    state.project_state()
}

/// Adds an empty track at `index` (top = 0) or at the bottom. Returns the new track's id.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn add_track(
    app: AppHandle,
    state: State<'_, AppState>,
    kind: TrackKind,
    index: Option<u32>,
) -> Result<TrackId, IpcError> {
    let command = AddTrack::new(kind, index.map(|i| i as usize));
    let id = command.track_id();
    state.edit(&app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(id)
}

/// Puts media items, colour cards or titles on the timeline as one undo step (`addClips`; `addText`
/// when every source is a title) and returns the new clips' ids, one per source in order (select
/// them). Several sources go one after another.
///
/// - `append`: end of the main track; audio-only media at the end of the first unlocked audio
///   track (created at the top of the audio section when there is none).
/// - `insert`: into the main track at the clip boundary nearest `at`; later main clips ripple and
///   the overlays, captions and audio over them follow (bumped to another track on collision).
/// - `drop`: on an existing track or a new one (`new.index` is clamped into the section that fits
///   the first clip) from `start`. On the magnetic main track a drop is an insert.
/// - `overlay`: from `at` on the topmost unlocked track of the clips' kind (video or text) in the
///   overlay section that is free over their whole range, else on a new track at the top. Adding
///   a title at the playhead uses this. Audio fails with `invalidEdit`.
///
/// Video clips take the media's whole length at 1x (with its sound when it has audio), images the
/// "image and freeze-frame duration" preference (snapped to the frame grid), colour cards 5 s and
/// titles 3 s (whole frames) with the given style or the default one.
///
/// In a new project whose frame rate nobody has chosen, the first video on the empty timeline also sets
/// the project's rate, in the same undo step, when it does not suit it; then, and for the first footage
/// of any other unsuitable rate, `frameRateNotice` follows `projectChanged`.
///
/// Fails with `overlap` for an occupied range, `trackLocked` for a locked
/// target, and `invalidEdit` for no sources, unknown media or tracks, a clip that does not fit the
/// track (e.g. audio-only media on a video track), or a time outside `0..=2^53` flicks.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn add_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    sources: Vec<NewClipSource>,
    placement: Placement,
) -> Result<Vec<ClipId>, IpcError> {
    if sources.is_empty() {
        return Err(IpcError::InvalidEdit("no clips to add".into()));
    }
    let time = match placement {
        Placement::Append => Time::ZERO,
        Placement::Insert { at } | Placement::Overlay { at } => at,
        Placement::Drop { start, .. } => start,
    };
    if !(0..=MAX_IPC_FLICKS).contains(&time.flicks()) {
        return Err(IpcError::InvalidEdit(format!(
            "time {} is outside 0..=2^53 flicks",
            time.flicks()
        )));
    }
    let preference = state.preferences().get().default_image_duration;
    let shown = state.snapshot().settings.frame_rate;
    let (ids, _) = state.edit_adding(&app, |project| {
        let rate = project.settings.frame_rate;
        // The UI chose the time on the grid it shows.
        let placement = if rate == shown {
            placement
        } else {
            placement.on_frames(rate)
        };
        let command = AddClips::new(sources.clone(), placement)
            .with_image_duration(still_duration(preference, rate));
        let ids = command.clip_ids().to_vec();
        Ok((Box::new(command), ids))
    })?;
    Ok(ids)
}

/// The length of a new image or freeze frame: the preference rounded to the nearest whole project
/// frame, at least one frame.
fn still_duration(preference: Time, rate: FrameRate) -> Time {
    let frame = rate.frame_duration().flicks();
    let frames = (preference.flicks() + frame / 2).div_euclid(frame).max(1);
    Time::from_frames(frames, rate)
}

/// Runs `command` as `phase`, or records nothing when it would not change the committed state
/// (`changes` is false, checked against the open gesture's base): a commit then closes a
/// gesture of the same kind back to its base without a history entry, and an update shows the
/// base. Returns `Some` when the project changed.
fn edit_if_changed(
    doc: &mut Document,
    phase: EditPhase,
    changes: bool,
    command: Box<dyn Command>,
) -> Result<Option<()>, CommandError> {
    if changes {
        return doc.edit(phase, command).map(Some);
    }
    match (doc.gesture_label(), phase) {
        (None, _) => Ok(None),
        (Some(open), EditPhase::Commit) if open == command.label() => {
            Ok(doc.gesture_cancel().then_some(()))
        }
        // An update back to the base value, or another kind of edit (`gestureMismatch`).
        _ => doc.edit(phase, command).map(Some),
    }
}

/// `time` if it is exact over IPC (within ±2^53 flicks, ADR-0003 §3), else `invalidEdit`.
fn ipc_time(time: Time) -> Result<Time, IpcError> {
    if time.flicks().unsigned_abs() > MAX_IPC_FLICKS.unsigned_abs() {
        return Err(IpcError::InvalidEdit(format!(
            "time {} is outside ±2^53 flicks",
            time.flicks()
        )));
    }
    Ok(time)
}

/// Moves clips by dragging, as an ADR-0006 gesture (`moveClips`): send `update` at most once per
/// animation frame, `commit` on pointer-up and `cancelGesture` on Escape, blur or lost capture.
/// The whole drag is one undo step.
///
/// `anchor` (the clip under the pointer, counted as listed) goes to the absolute `start`; the other
/// `clips` keep their offset from it, and clips linked to or grouped with them come along in time
/// on their own tracks. `track` is where the anchor's clips go: allowed only when every listed clip
/// and group member is on the anchor's track (or linked to one there), otherwise the move is
/// time-only and `track` is ignored. Pass the anchor's own track for a horizontal drag; `new.index` creates a track in the
/// section of the clip's kind. On the magnetic main track `start` picks the insertion slot (the
/// other clips whose midpoint lies before it) and the track repacks; the overlays, captions and
/// audio over moved main clips follow them. Tracks left empty are removed on `commit` only.
///
/// Errors: `overlap` (occupied spot, or a start before 0 off the magnetic main track),
/// `trackLocked`, and `invalidEdit` (unknown clip or track, a track of another kind, a time outside
/// ±2^53 flicks). A failed `update` keeps the last valid state; after a failed `commit` the
/// gesture is still open, so cancel it.
#[tauri::command]
#[specta::specta]
// Gesture updates are rejected (overlap) many times a second during a drag: debug, not warn.
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn move_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    anchor: ClipId,
    start: Time,
    track: TrackTarget,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command = MoveClips::new(
        clips,
        anchor,
        ipc_time(start)?,
        track,
        phase == EditPhase::Commit,
    );
    state.edit(&app, |doc| doc.edit(phase, Box::new(command)).map(Some))?;
    Ok(())
}

/// Drags one edge of a clip to the absolute `time`, as an ADR-0006 gesture (`trimClip`, same
/// lifecycle as `moveClips`). The edge is clamped, never rejected: to the media's source range
/// (`ClipView.sourceDuration`; none for images and colour cards), to at least one frame, to the
/// neighbouring clips (not on the magnetic main track) and to the same limits of linked clips whose
/// edge was at the same time, which trim with it. A start trim keeps the content in place
/// (`sourceIn` moves with the edge); on the magnetic main track the clip keeps its start instead,
/// its content shifts and the later clips ripple, with the clips over them following.
///
/// `ripple` (F2.99) extends that to any track: the later clips on the trimmed clip's track move
/// with the edge, and clips linked to them follow on their own tracks.
///
/// Errors: `trackLocked`, `overlap` (a ripple would push a clip into another), and `invalidEdit`
/// (unknown clip, a time outside ±2^53 flicks).
#[tauri::command]
#[specta::specta]
// Gesture updates are rejected (overlap) many times a second during a drag: debug, not warn.
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn trim_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    edge: Edge,
    time: Time,
    ripple: bool,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command =
        TrimClip::new(clip, edge, ipc_time(time)?, phase == EditPhase::Commit).with_ripple(ripple);
    state.edit(&app, |doc| doc.edit(phase, Box::new(command)).map(Some))?;
    Ok(())
}

/// `time` if it is a timeline position that crosses IPC exactly (`0..=2^53` flicks), else
/// `invalidEdit`.
fn ipc_position(time: Time) -> Result<Time, IpcError> {
    if !(0..=MAX_IPC_FLICKS).contains(&time.flicks()) {
        return Err(IpcError::InvalidEdit(format!(
            "time {} is outside 0..=2^53 flicks",
            time.flicks()
        )));
    }
    Ok(time)
}

/// Splits clips at `at` (Ctrl+B, `splitClips`) and returns the ids of the right halves (select
/// them), in track order. With `clips` empty, every clip under `at` on an unlocked track splits;
/// otherwise the listed clips and their linked members do. A clip splits only when both halves
/// are at least one project frame long; the right halves of a link group share a new link.
///
/// Errors: `trackLocked` (a listed clip or linked member on a locked track), `invalidEdit` (no clip
/// to split, unknown clip, a time outside `0..=2^53` flicks).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn split_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    at: Time,
) -> Result<Vec<ClipId>, IpcError> {
    let command = SplitClips::new(clips, ipc_position(at)?);
    let added = state.edit(&app, |doc| {
        let before = doc.snapshot();
        doc.execute(Box::new(command))?;
        Ok(Some(app_core::timeline::added_clips(
            &before,
            doc.project(),
        )))
    })?;
    Ok(added.unwrap_or_default())
}

/// Deletes clips with their linked and grouped clips (Delete: `ripple: false`, `deleteClips`; Shift+Delete:
/// `ripple: true`, `rippleDeleteClips`). On the magnetic main track Delete always closes the gap.
/// When main-track clips close up, the overlays, captions and audio over later clips follow, and
/// the ones entirely inside a deleted main clip are deleted with it. With `ripple` and no
/// main-track clip selected, each track that lost clips closes its gaps (linked members move too).
/// A plain Delete elsewhere leaves a gap. Tracks the delete emptied are removed.
///
/// Errors: `trackLocked`, `overlap` (a ripple would move a linked clip into another), and
/// `invalidEdit` (no clips, unknown clip).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn delete_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    ripple: bool,
) -> Result<(), IpcError> {
    let command = DeleteClips::new(clips, ripple);
    state.edit(&app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(())
}

/// Closes the gap that contains `at` on `track` (`deleteGap`): the later clips on that track and
/// their linked members move left by its length; on the main track the clips over them follow.
/// A gap is the free span before the first clip or between two clips, never after the last.
///
/// Errors: `trackLocked`, `overlap` (a linked clip would collide), `invalidEdit` (no gap at `at`,
/// unknown track, a time outside `0..=2^53` flicks).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn delete_gap(
    app: AppHandle,
    state: State<'_, AppState>,
    track: TrackId,
    at: Time,
) -> Result<(), IpcError> {
    let command = DeleteGap::new(track, ipc_position(at)?);
    state.edit(&app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(())
}

/// Deletes the part of clips left (Q, `side: left`) or right (W, `side: right`) of `at`
/// (`trimToPlayhead`). With `clips` empty, the main-track clip under `at` is trimmed. Clips that
/// `at` does not lie inside are skipped. Same clamping, linked members, ripple and following as
/// `trimClip`: on the magnetic main track a left trim keeps the clip's start, so the content that
/// was at `at` is now at the clip's start (move the playhead there).
///
/// Errors: `trackLocked`, `invalidEdit` (nothing to trim, unknown clip, a time outside
/// `0..=2^53` flicks).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn trim_to_playhead(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    at: Time,
    side: Side,
) -> Result<(), IpcError> {
    let command = TrimToPlayhead::new(clips, ipc_position(at)?, side);
    state.edit(&app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(())
}

/// Turns the magnetic main track on or off (`setMagnetic`). Turning it on closes every gap on the
/// main track, and the clips over moved main clips follow, in one undo step. Setting the value it
/// already has does nothing (no history entry, no event).
///
/// Errors: `trackLocked` (the main track is locked and would move, or a clip linked to a moved
/// main clip is on a locked track).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_magnetic(app: AppHandle, state: State<'_, AppState>, on: bool) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        if doc.project().magnetic == on {
            return Ok(None);
        }
        doc.execute(Box::new(SetMagnetic::new(on))).map(Some)
    })?;
    Ok(())
}

/// Adds a marker to the timeline (`target: project`, F2.88) or to a clip (`target: clip`, an offset
/// from its start, F2.89) and returns its id. Markers are kept in time order; the time must lie
/// inside the timeline (`0..=2^53` flicks) or the clip.
///
/// Errors: `trackLocked` (clip marker on a locked track), `invalidEdit` (unknown clip, a time
/// outside the range).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn add_marker(
    app: AppHandle,
    state: State<'_, AppState>,
    target: MarkerTarget,
    time: Time,
    label: String,
    color: Rgba8,
) -> Result<MarkerId, IpcError> {
    let command = AddMarker::new(target, Marker::new(ipc_time(time)?, label, color));
    let id = command.marker_id();
    state.edit(&app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(id)
}

/// Removes a timeline or clip marker (`removeMarker`). Errors: `trackLocked`, `invalidEdit` (unknown
/// clip or marker).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn remove_marker(
    app: AppHandle,
    state: State<'_, AppState>,
    target: MarkerTarget,
    marker: MarkerId,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(RemoveMarker::new(target, marker)))
            .map(Some)
    })?;
    Ok(())
}

/// Changes a marker's time, label or colour (`updateMarker`); `None` leaves that field alone. The
/// marker list is kept in time order. Errors: `trackLocked`, `invalidEdit` (unknown clip or marker,
/// a time outside the range).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn update_marker(
    app: AppHandle,
    state: State<'_, AppState>,
    target: MarkerTarget,
    marker: MarkerId,
    time: Option<Time>,
    label: Option<String>,
    color: Option<Rgba8>,
) -> Result<(), IpcError> {
    let mut command = UpdateMarker::new(target, marker);
    if let Some(time) = time {
        command = command.time(ipc_time(time)?);
    }
    if let Some(label) = label {
        command = command.label(label);
    }
    if let Some(color) = color {
        command = command.color(color);
    }
    state.edit(&app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(())
}

/// Renames a clip (`renameClip`, F2.92). The name is trimmed; an empty one is rejected. Errors:
/// `trackLocked`, `invalidEdit` (unknown clip, blank name).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn rename_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    name: String,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(RenameClip::new(clip, name))).map(Some)
    })?;
    Ok(())
}

/// Sets a clip's label colour (`setClipColor`, F2.92); `None` restores the track colour. Setting the
/// colour it already has does nothing (no history entry, no event). Errors: `trackLocked`,
/// `invalidEdit` (unknown clip).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_clip_color(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    color: Option<Rgba8>,
) -> Result<(), IpcError> {
    let command = SetClipColor::new(clip, color);
    state.edit(&app, |doc| {
        if !command.changes(doc.project())? {
            return Ok(None);
        }
        doc.execute(Box::new(command)).map(Some)
    })?;
    Ok(())
}

/// Sets a clip's length numerically (`setClipDuration`, F2.94) by trimming its end to
/// `start + duration`, with the same clamping as a dragged end edge (media source range, one frame,
/// neighbours). Errors: `trackLocked`, `overlap`, `invalidEdit` (unknown clip, a duration that is
/// not positive, a time outside `0..=2^53` flicks).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_clip_duration(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    duration: Time,
) -> Result<(), IpcError> {
    if duration <= Time::ZERO {
        return Err(IpcError::InvalidEdit(
            "the duration must be positive".into(),
        ));
    }
    let start = state
        .snapshot()
        .clip(clip)
        .map(|(_, clip)| clip.start)
        .ok_or_else(|| IpcError::InvalidEdit(format!("clip {clip:?} does not exist")))?;
    let end = start
        .flicks()
        .checked_add(duration.flicks())
        .map(Time::from_flicks)
        .ok_or_else(|| IpcError::InvalidEdit("the end is outside the timeline".into()))?;
    let command = TrimClip::new(clip, Edge::End, ipc_position(end)?, true)
        .with_label(HistoryLabel::SetClipDuration);
    state.edit(&app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(())
}

/// Copies a clip's visual and audio attributes to the app's attribute clipboard (F2.96). Not the
/// system clipboard; cleared when a project is created, opened or restored. No undo step, no event.
/// Errors: `invalidEdit` (unknown clip).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn copy_clip_attributes(state: State<'_, AppState>, clip: ClipId) -> Result<(), IpcError> {
    state.copy_clip_attributes(clip)
}

/// Pastes the attribute clipboard onto `clips` as one undo step (`pasteAttributes`, F2.96). Only
/// props a target can hold are applied: keyframes past its end and fades that do not fit are
/// dropped or shortened. Errors: `trackLocked`, `invalidEdit` (the clipboard is empty, no clips,
/// unknown clip, a value that does not fit).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn paste_clip_attributes(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
) -> Result<(), IpcError> {
    state.paste_clip_attributes(&app, clips)
}

/// Copies clips with their linked and grouped clips to the app's clip clipboard (Ctrl+C). Not the system
/// clipboard; cleared when a project is created, opened or restored. No undo step, no event.
///
/// Errors: `invalidEdit` (no clips, unknown clip).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn copy_clips(state: State<'_, AppState>, clips: Vec<ClipId>) -> Result<(), IpcError> {
    state.copy_clips(&clips)
}

/// Copies clips to the clip clipboard and deletes them, as one undo step (Ctrl+X, `cutClips`).
/// The delete is a plain Delete (it closes the gap on the magnetic main track). The clipboard
/// changes only if the delete succeeds. Errors as `deleteClips`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn cut_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
) -> Result<(), IpcError> {
    state.cut_clips(&app, clips)
}

/// Pastes the clip clipboard at `at` (Ctrl+V, `pasteClips`) and returns the new clips' ids
/// (select them), in clipboard order: track order, then time. Main-track clips go into the main
/// track (on the magnetic one at the clip boundary nearest `at`, with a ripple; the other pasted
/// clips keep their offsets to them). Other clips go to their original track at `at` plus their
/// offset when it is free and unlocked, else onto a new track above (video, text) or below
/// (audio) the main track. Pasted link groups get new links and pasted groups
/// new groups.
///
/// Errors: `invalidEdit` (the clipboard is empty, copied media was removed since, a time outside
/// `0..=2^53` flicks), `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn paste_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    at: Time,
) -> Result<Vec<ClipId>, IpcError> {
    state.paste_clips(&app, ipc_position(at)?)
}

/// Duplicates clips with their linked and grouped clips right after the latest end among them (Ctrl+D,
/// `duplicateClips`), like a paste there, without touching the clipboard. Returns the new clips'
/// ids (select them).
///
/// Errors: `invalidEdit` (no clips, unknown clip), `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn duplicate_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
) -> Result<Vec<ClipId>, IpcError> {
    let ids = state.edit(&app, |doc| {
        let command = PasteClips::duplicate(doc.project(), &clips)?;
        let ids = command.clip_ids().to_vec();
        doc.execute(Box::new(command))?;
        Ok(Some(ids))
    })?;
    Ok(ids.unwrap_or_default())
}

/// Links two or more clips on different tracks so they move, trim, split and delete together
/// (`linkClips`, the link toggle's "on"). Their previous links are replaced; a group left with one
/// clip loses its link.
///
/// Errors: `trackLocked`, `invalidEdit` (fewer than two clips, two clips on one track, unknown
/// clip).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn link_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(LinkClips::new(clips))).map(Some)
    })?;
    Ok(())
}

/// Clears the link of the listed clips (`unlinkClips`, the link toggle's "off"). Only these clips
/// leave their groups (send the whole group to unlink it); a group left with one clip loses its
/// link too.
///
/// Errors: `trackLocked`, `invalidEdit` (none of the clips is linked, unknown clip).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn unlink_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(UnlinkClips::new(clips))).map(Some)
    })?;
    Ok(())
}

/// Groups two or more clips on any tracks so they select, move, delete, cut, copy and duplicate
/// together (`groupClips`, F2.91). Linked clips join, and grouping a grouped clip merges the whole
/// groups. Trims, splits and property edits still apply per clip.
///
/// Errors: `trackLocked` (a member is on a locked track), `invalidEdit` (fewer than two clips,
/// unknown clip).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn group_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(GroupClips::new(clips))).map(Some)
    })?;
    Ok(())
}

/// Combines clips into one compound clip named `name` (the UI sends the localised name) and returns
/// its id (`combineClips`, F2.90). Linked and grouped clips join. The clips move into the compound
/// with their ids; nothing on screen or in the sound changes.
///
/// Errors: `trackLocked` (a clip is on a locked track), `invalidEdit` (no clip that draws, a cut
/// that cannot be opened, clips that cannot be put on one track, unknown clip).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn combine_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    name: String,
) -> Result<ClipId, IpcError> {
    let command = CombineClips::new(clips, name);
    let id = command.clip_id();
    state.edit(&app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(id)
}

/// Puts the clips the compound `clip` shows back on the timeline in its place and returns them
/// (`uncombineClip`, F2.90). Parts the compound hides are trimmed away, and what was set on the
/// compound itself (transform, effects, volume, fades, animations, markers) is dropped.
///
/// Errors: `trackLocked`, `invalidEdit` (unknown clip, not a compound, a compound with a speed, a
/// speed curve or reverse, or nothing inside that can take its place on the main track).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn uncombine_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
) -> Result<Vec<ClipId>, IpcError> {
    let added = state.edit(&app, |doc| {
        let before = doc.snapshot();
        doc.execute(Box::new(UncombineClip::new(clip)))?;
        Ok(Some(app_core::timeline::added_clips(
            &before,
            doc.project(),
        )))
    })?;
    Ok(added.unwrap_or_default())
}

/// Opens a compound clip for editing inside it: `path` holds the clip ids from the main timeline
/// inwards, `[]` goes back to the main timeline (F2.90). From then on `projectChanged` carries the
/// tracks, markers and duration of the open timeline and every edit acts there;
/// `project.openCompounds` says where that is. Saving, exporting and measuring still cover the
/// whole project. Not a history entry. Pauses playback and moves the playhead to the moment it
/// showed (0 when it was outside the clip). `path` being open already changes nothing.
///
/// Errors: `invalidEdit` (`path` does not lead to a compound, or a gesture is open).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn open_compound(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Vec<ClipId>,
) -> Result<(), IpcError> {
    state.open_compound(&app, path)
}

/// Dissolves the whole group of every listed clip (`ungroupClips`, F2.91); one member is enough.
/// Links stay.
///
/// Errors: `trackLocked` (a member is on a locked track), `invalidEdit` (none of the clips is
/// grouped, unknown clip).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn ungroup_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(UngroupClips::new(clips))).map(Some)
    })?;
    Ok(())
}

/// Moves the sound of video-track media clips onto audio tracks as one undo step
/// (`detachAudio`) and returns the new audio clips' ids, in track then time order. Each new clip
/// has the video clip's media, source range, time and audio props and is linked to it (joining
/// its existing group); the video clip no longer makes sound. It goes on the first unlocked audio
/// track where its range is free, else on a new audio track at the top of the audio section.
/// Clips without sound (images, colour cards, audio clips, already detached) are skipped.
///
/// Errors: `trackLocked`, `invalidEdit` (nothing to detach, unknown clip).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn detach_audio(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
) -> Result<Vec<ClipId>, IpcError> {
    let added = state.edit(&app, |doc| {
        let before = doc.snapshot();
        doc.execute(Box::new(DetachAudio::new(clips)))?;
        Ok(Some(app_core::timeline::added_clips(
            &before,
            doc.project(),
        )))
    })?;
    Ok(added.unwrap_or_default())
}

/// Points a clip at other media (`replaceClipMedia`), keeping its start, duration, link and props;
/// its name becomes the new media's file stem. `sourceIn` stays if the media is long enough from
/// there, else it becomes 0. The clip keeps making sound only if the new media has sound and the
/// clip's sound was not detached. Linked members are not changed.
///
/// Errors: `mediaTooShort` (the media is shorter than the clip), `trackLocked`, `invalidEdit`
/// (unknown clip or media; media that cannot live on the clip's track: audio-only media on a
/// video track, media without sound on an audio track, any media on a text track).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn replace_clip_media(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    media: MediaId,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(ReplaceClipMedia::new(clip, media)))
            .map(Some)
    })?;
    Ok(())
}

/// Sets one inspector property on every listed clip that has it (`setClipProperty`): visual
/// properties (`position`, `scale`, `rotation`, `opacity`, `crop`, `flip`, `fit`) on clips with
/// `visual`, audio properties (`volume`, `fadeIn`, `fadeOut`, `preservePitch`, `pan`) on clips
/// with `audio`; the others are skipped. Linked clips are not expanded (send the selection). Fades are
/// clamped per clip to its duration minus the other fade, so a drag stops at the limit.
///
/// Field values change one field of each clip's own value and keep the rest, for editing one
/// inspector field on a selection whose clips differ: `positionX`/`positionY`, `scaleX`/`scaleY`
/// (signed), `scaleXKeepRatio`/`scaleYKeepRatio` (the aspect lock: the other axis keeps each
/// clip's own ratio, clamped into the scale range), `rotateBy` (degrees added to each clip's
/// rotation, wrapped into -360..=360; relative to the rotation before a gesture, not cumulative),
/// `cropLeft`/`cropTop`/`cropRight`/`cropBottom` (>= 0, clamped per clip to leave
/// `CLIP_CROP_MIN_VISIBLE` next to the opposite inset), `flipHorizontal`/`flipVertical`.
///
/// Sliders are an ADR-0006 gesture (`update` per animation frame, `commit` on release,
/// `cancelGesture` on Escape); typed values and toggles are one `commit`. A value every clip
/// already has records nothing (no history entry; no event unless a gesture closes).
///
/// Errors: `trackLocked` (a clip that has the property is on a locked track), `invalidEdit` (no
/// listed clip has the property; a value out of range on any clip, which fails the whole edit:
/// volume 0..=4, pan -1..=1, opacity 0..=1, each scale axis 0.01..=100 in size (`CLIP_SCALE_MIN`,
/// `CLIP_SCALE_MAX`), crop insets >= 0 with left + right and top + bottom < 1, finite numbers,
/// fades >= 0; no clips, unknown clip, a time outside ±2^53 flicks; `at` outside a clip whose
/// property is animated). A failed `update` keeps the last valid value.
///
/// Keyframes (task 0520): pass the playhead as `at`. On a property that has keyframes the value
/// is written as the keyframe at `at` (quantised down to its project frame), created if there is
/// none; field values edit the value evaluated there. Static properties and the non-animatable
/// ones (`flip`, `fit`, fades, `preservePitch`, `pan`) ignore `at`. With `at: null` the static value is
/// set, which an animated property does not show.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_clip_property(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    value: PropertyValue,
    at: Option<Time>,
    phase: EditPhase,
) -> Result<(), IpcError> {
    if let PropertyValue::FadeIn(time) | PropertyValue::FadeOut(time) = value {
        ipc_time(time)?;
    }
    at.map(ipc_time).transpose()?;
    let command = SetClipProperty::new(clips, value).at(at);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Puts clip properties back to their defaults as one undo step (`resetClipProperties`, F1.84):
/// `properties: null` resets everything (position 0,0; scale 1,1; rotation 0; opacity 1; no
/// crop; no flip; fit `fit`; volume 1; no fades; preserve pitch on; pan 0), a list resets only those
/// keys. Applies to every listed clip that has the property (visual keys: clips with `visual`,
/// audio keys: clips with `audio`); keyframes of a reset property are dropped. Linked clips are
/// not expanded. Clips already at the defaults record nothing.
///
/// Errors: `trackLocked` (a clip that has a listed property is on a locked track), `invalidEdit`
/// (no listed clip has any listed property, no clips, an empty list, unknown clip).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn reset_clip_properties(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    properties: Option<Vec<PropertyKey>>,
) -> Result<(), IpcError> {
    let command = ResetClipProperties::new(clips, properties);
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// Places 2-4 clips in a split-screen layout (`applySplitLayout`, F2.69, design
/// `compositing.md` §6): bottom track first, each clip fills one cell (fit, rotation 0, crop
/// centred to the cell's aspect, scale, position; keyframes of those are replaced). One undo
/// step; nothing is recorded when nothing changes.
///
/// Errors: `invalidEdit` (no clips, an unknown clip, a clip count other than the layout's cells,
/// a clip without a picture), `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn apply_split_layout(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    layout: app_core::command::SplitLayout,
) -> Result<(), IpcError> {
    let command = app_core::command::ApplySplitLayout::new(clips, layout);
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// The chroma key's colour picker (`pickPreviewColor`, F2.66, design `compositing.md` §4): the
/// colour of `clip` alone, with its effects left out, at canvas pixel `point` (project pixels,
/// origin top left) of the frame at `at`. Renders off screen at most 960 px wide; no edit.
///
/// Errors: `invalidEdit` (unknown clip, a clip that draws nothing, a non-finite point),
/// `unavailable` (no GPU), `io` (nothing of the clip at that point, or its media is offline).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn pick_preview_color(
    state: State<'_, AppState>,
    clip: ClipId,
    at: Time,
    point: app_core::Vec2,
) -> Result<app_core::Rgba8, IpcError> {
    let at = ipc_time(at)?;
    if !(point.x.is_finite() && point.y.is_finite()) {
        return Err(IpcError::InvalidEdit("the point is not finite".into()));
    }
    let project = state.snapshot();
    if project.clip(clip).is_none_or(|(_, c)| c.visual.is_none()) {
        return Err(IpcError::InvalidEdit("the clip draws nothing".into()));
    }
    let gpu = state
        .preview
        .as_ref()
        .filter(|preview| preview.is_available())
        .and_then(|preview| preview.gpu())
        .ok_or_else(|| IpcError::Unavailable("no GPU for the colour picker".into()))?;
    tauri::async_runtime::spawn_blocking(move || {
        engine::render::pick_color(gpu, &project, clip, at, (point.x, point.y))
    })
    .await?
    .ok_or_else(|| IpcError::Io("no picture of the clip at that point".into()))
}

/// The keyframe diamond (`toggleKeyframe`, F2.57): per target, removes the keyframe at the
/// playhead `at` (a timeline time, quantised down to its project frame) or adds one there with the
/// value shown there. The first keyframe turns a property animated without a visible change;
/// removing the last one keeps its value as the static value. A target is `{ clip, target: {
/// kind: "clip", property } }` with `position`, `scale`, `rotation`, `opacity`, `crop` or
/// `volume`. One undo step.
///
/// Errors: `trackLocked`, `invalidEdit` (no targets, unknown clip, a property that is not
/// animatable or that the clip lacks, `at` outside a target's clip or outside ±2^53 flicks).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn toggle_keyframe(
    app: AppHandle,
    state: State<'_, AppState>,
    targets: Vec<AnimRef>,
    at: Time,
) -> Result<(), IpcError> {
    let at = ipc_time(at)?;
    let defaults = effect_targets(&state.snapshot(), &state.effects, &targets)?;
    let command = ToggleKeyframe::new(targets, at).with_defaults(defaults);
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// Drags keyframes in time (`moveKeyframes`, F2.58), an ADR-0006 gesture: `update` per animation
/// frame with the absolute `offset` from where the drag started, `commit` on release,
/// `cancelGesture` on Escape. `keys` name the keyframes as they were before the drag (clip-local
/// `time`). The offset is rounded to whole project frames and clamped per clip so its keyframes
/// stay inside the clip.
///
/// Errors: `trackLocked`, `invalidEdit` (no keys, unknown clip or keyframe, a property that is not
/// animatable, a keyframe landing on another keyframe of the same property, a time outside ±2^53
/// flicks). A failed `update` keeps the last valid state.
#[tauri::command]
#[specta::specta]
// Gesture updates are rejected (collision) many times a second during a drag: debug, not warn.
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn move_keyframes(
    app: AppHandle,
    state: State<'_, AppState>,
    keys: Vec<KeyframeRef>,
    offset: Time,
    phase: EditPhase,
) -> Result<(), IpcError> {
    for key in &keys {
        ipc_time(key.time)?;
    }
    let command = MoveKeyframes::new(keys, ipc_time(offset)?);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Drags one volume keyframe of `clip` on its volume line (`setVolumeKeyframe`, F2.80), an
/// ADR-0006 gesture: `update` per animation frame, `commit` on release, `cancelGesture` on
/// Escape. The keyframe at clip-local `key` (as it was before the drag) moves to clip-local
/// `time`, rounded to a project frame of the timeline and clamped into the clip, and takes
/// `value` (0..=4); its easing is kept. History entry: "Move keyframe" (`moveKeyframes`).
///
/// Errors: `trackLocked`, `invalidEdit` (unknown clip or keyframe, a clip without sound, a value
/// out of range or not finite, a keyframe already at the rounded time, a time outside ±2^53
/// flicks). A failed `update` keeps the last valid state.
#[tauri::command]
#[specta::specta]
// Gesture updates are rejected (collision) many times a second during a drag: debug, not warn.
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn set_volume_keyframe(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    key: Time,
    time: Time,
    value: f32,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command = SetVolumeKeyframe::new(clip, ipc_time(key)?, ipc_time(time)?, value);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Sets the easing of keyframes (`setKeyframeEasing`, F2.59, F2.60): the curve from each listed
/// keyframe to the next one. `linear`, `easeIn`, `easeOut`, `easeInOut`, `hold`, or `{ bezier: {
/// x1, y1, x2, y2 } }` (CSS `cubic-bezier`: `x` in 0..=1, `y` in -1..=2). One undo step.
///
/// Errors: `trackLocked`, `invalidEdit` (no keys, unknown clip or keyframe, a property that is not
/// animatable, a Bézier point out of range).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_keyframe_easing(
    app: AppHandle,
    state: State<'_, AppState>,
    keys: Vec<KeyframeRef>,
    easing: Easing,
) -> Result<(), IpcError> {
    for key in &keys {
        ipc_time(key.time)?;
    }
    let command = SetKeyframeEasing::new(keys, easing);
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// Deletes keyframes (`removeKeyframes`, F2.57, F2.58). A property that loses its last keyframe
/// keeps the value of the earliest removed one as its static value. One undo step.
///
/// Errors: `trackLocked`, `invalidEdit` (no keys, unknown clip or keyframe, a property that is not
/// animatable).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn remove_keyframes(
    app: AppHandle,
    state: State<'_, AppState>,
    keys: Vec<KeyframeRef>,
) -> Result<(), IpcError> {
    for key in &keys {
        ipc_time(key.time)?;
    }
    let command = RemoveKeyframes::new(keys);
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// "Remove animation" (`clearAnimation`): drops every keyframe of the targets; each static value
/// becomes the value at the playhead `at` (clamped into the clip), so the picture there does not
/// change. Targets without keyframes record nothing. One undo step.
///
/// Errors: `trackLocked`, `invalidEdit` (no targets, unknown clip, a property that is not
/// animatable or that the clip lacks, `at` outside ±2^53 flicks).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn clear_animation(
    app: AppHandle,
    state: State<'_, AppState>,
    targets: Vec<AnimRef>,
    at: Time,
) -> Result<(), IpcError> {
    let command = ClearAnimation::new(targets, ipc_time(at)?);
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// A clip's animatable properties evaluated at the timeline time `at` (`evaluateClip`), for the
/// inspector while the playhead moves: the UI never interpolates. `at` is quantised down to its
/// project frame like the render plan, values are clamped into range as the renderer and the
/// mixer use them, and outside the clip the edge values hold. Reads the published snapshot
/// (an open gesture's live state included) without locking the document: cheap and synchronous.
/// Call it at most once per animation frame while paused or scrubbing, and about every 100 ms
/// while playing.
///
/// Errors: `invalidEdit` (unknown clip, `at` outside ±2^53 flicks).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn evaluate_clip(
    state: State<'_, AppState>,
    clip: ClipId,
    at: Time,
) -> Result<ClipValues, IpcError> {
    let at = ipc_time(at)?;
    let project = state.snapshot();
    let (_, found) = project
        .clip(clip)
        .ok_or_else(|| IpcError::from(CommandError::ClipNotFound(clip)))?;
    let rate = project.settings.frame_rate;
    let local = Time::from_frames(at.to_frames(rate), rate) - found.start;
    Ok(ClipValues {
        visual: found.visual.as_ref().map(|v| v.values_at(local)),
        volume: found.audio.as_ref().map(|a| a.volume_at(local)),
        effects: found
            .effects
            .iter()
            .map(|e| e.values_at(state.effects.check_instance(e).ok(), local))
            .collect(),
    })
}

/// Sets what fills the canvas behind the main track (`setCanvasBackground`, F1.76): a `color`,
/// `blur` (the main-track clip's own picture, blurred, `amount` 0..=1; black where no main clip
/// is showing) or an `image` media item drawn with fill. The colour picker and the blur slider are
/// ADR-0006 gestures (`update` per animation frame, `commit` on release, `cancelGesture` on
/// Escape); a pick is one `commit`. The background the project already has records nothing.
///
/// Errors: `invalidEdit` (a blur amount outside 0..=1, unknown media, media that is not an
/// image). A failed `update` keeps the last valid background.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_canvas_background(
    app: AppHandle,
    state: State<'_, AppState>,
    background: CanvasBackground,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command = SetCanvasBackground::new(background);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Sets the speed (in percent: 100 = 1x, 10..=10000) of clips and their linked members
/// (`setClipSpeed`). Only video and audio media clips change; images, freeze frames, colour and
/// text clips are skipped. Each keeps its start and its used source range, so its duration becomes
/// the range divided by the speed; on the magnetic main track the later clips ripple and the
/// overlays, captions and audio over them follow (B-roll stays over the same moment of a sped-up
/// clip). The new duration is in the next `projectChanged`. Fades shrink to fit. A speed curve
/// (`setSpeedCurve`) is removed.
///
/// The slider is an ADR-0006 gesture like `moveClips`; presets and typed values are one `commit`.
/// A speed every clip already has records nothing. An out-of-range speed fails argument parsing,
/// so clamp before sending.
///
/// Errors: `overlap` (a clip off the magnetic main track would run into its neighbour; during a
/// drag the last valid state stays), `trackLocked`, `invalidEdit` (no video or audio clip among
/// them, a clip that would get shorter than one frame, no clips, unknown clip).
#[tauri::command]
#[specta::specta]
// Gesture updates are rejected (overlap) many times a second during a drag: debug, not warn.
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn set_clip_speed(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    speed: Speed,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command = SetClipSpeed::new(clips, speed);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Gives clips and their linked members a speed curve (`setSpeedCurve`): a preset
/// (`SPEED_CURVE_PRESETS` has their points) or `2..=16` points of the user's own, `x` from 0 (the
/// clip's start) to 10 000 (its end) in steps of at least 100, `speed` 10..=1000 percent, linear
/// between points. Like `setClipSpeed`, each clip keeps its start and its used source range and
/// gets the duration that plays the range; later clips ripple, and what lies over the clips and
/// their keyframes and markers follow their moment. `ClipView.speedCurve` has the result;
/// `setClipSpeed` goes back to a constant speed.
///
/// Dragging a point is an ADR-0006 gesture with the whole curve in every call; a preset is one
/// `commit`. A curve every clip already has records nothing.
///
/// Errors: `overlap`, `trackLocked`, `invalidEdit` (points outside the limits above, no video or
/// audio clip among them, a clip that would get shorter than one frame, no clips, unknown clip).
#[tauri::command]
#[specta::specta]
// Gesture updates are rejected (overlap) many times a second during a drag: debug, not warn.
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn set_speed_curve(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    curve: SpeedCurveChoice,
    phase: EditPhase,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        let command = SetSpeedCurve::new(clips, &curve)?;
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Plays clips and their linked members backwards, or forwards again (`setClipReverse`). Only
/// video and audio media clips change; start, duration and used source range stay, nothing moves.
/// A value every clip already has records nothing.
///
/// Errors: `trackLocked`, `invalidEdit` (no video or audio clip among them, no clips, unknown
/// clip).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_clip_reverse(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    reverse: bool,
) -> Result<(), IpcError> {
    let command = SetClipReverse::new(clips, reverse);
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// Inserts a freeze frame of the frame shown at `at` (`insertFreezeFrame`, Shift+F) and returns
/// its clip id (select it). `clip` is the video clip to freeze, or `null` for the main-track clip
/// under `at`. The freeze lasts the "image and freeze-frame duration" preference (snapped to the
/// frame grid) and shows exactly the frame the preview shows at `at`. Inside the clip it splits
/// the clip (and its linked clips) at the playhead frame and goes between the halves; in the
/// clip's first frame it goes before the clip, in its last frame after it. On the main track the
/// later clips ripple and the clips over them follow (detached audio of the right half moves too,
/// leaving silence under the freeze); on an overlay track that track's later clips move right.
/// The freeze has the clip's visual props, no sound and no link.
///
/// Errors: `overlap` (a moved overlay clip would run into another), `trackLocked`, `invalidEdit`
/// (no clip under `at`, not a video clip on a video track, unknown clip, a time outside
/// `0..=2^53` flicks).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn insert_freeze_frame(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: Option<ClipId>,
    at: Time,
) -> Result<ClipId, IpcError> {
    let at = ipc_position(at)?;
    let preference = state.preferences().get().default_image_duration;
    let id = state.edit(&app, |doc| {
        let duration = still_duration(preference, doc.project().settings.frame_rate);
        let command = InsertFreezeFrame::new(clip, at, duration);
        let id = command.clip_id();
        doc.execute(Box::new(command))?;
        Ok(Some(id))
    })?;
    id.ok_or_else(|| IpcError::Internal("the freeze frame was not inserted".into()))
}

/// Turns a track's mute, hide or lock flag on or off (`setTrackMuted`, `setTrackHidden`,
/// `setTrackLocked`). Works on every track, the main track and locked tracks included. Setting
/// the value the flag already has does nothing (no history entry, no event). Muted and hidden
/// only affect playback and export; a locked track rejects edits of its clips (`trackLocked`)
/// and its clips never follow the main track.
///
/// Errors: `invalidEdit` (unknown track).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_track_flag(
    app: AppHandle,
    state: State<'_, AppState>,
    track: TrackId,
    flag: TrackFlag,
    value: bool,
) -> Result<(), IpcError> {
    let command = SetTrackFlag::new(track, flag, value);
    state.edit(&app, |doc| {
        if !command.changes(doc.project())? {
            return Ok(None);
        }
        doc.execute(Box::new(command)).map(Some)
    })?;
    Ok(())
}

/// Sets a track's volume (`setTrackVolume`, F2.81): the linear gain of every voice of the track,
/// 0..=4 (1 = unchanged). An ADR-0006 gesture (`update` per animation frame, `commit` on release
/// or for a typed value, `cancelGesture` on Escape). A mix control like mute: it works on locked
/// tracks and the main track. The current value records nothing.
///
/// Errors: `invalidEdit` (unknown track, a value out of range or not finite).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_track_volume(
    app: AppHandle,
    state: State<'_, AppState>,
    track: TrackId,
    volume: f32,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command = SetTrackVolume::new(track, volume);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Sets a track's mixer strip (`setTrackAudio`, F3.24, design `pro-audio.md` §3.4): pan,
/// equaliser, compressor and its part in ducking, as a whole. A gesture like `setTrackVolume`,
/// also on locked tracks and the main track. The current settings record nothing.
///
/// Errors: `invalidEdit` (unknown track, a value out of range or not finite).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_track_audio(
    app: AppHandle,
    state: State<'_, AppState>,
    track: TrackId,
    audio: app_core::TrackAudio,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command = SetTrackAudio::new(track, audio);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Sets the master volume (`setMasterVolume`, F2.81): the linear gain of the whole mix, 0..=4
/// (1 = unchanged). A gesture like `setTrackVolume`. The current value records nothing.
///
/// Errors: `invalidEdit` (a value out of range or not finite).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_master_volume(
    app: AppHandle,
    state: State<'_, AppState>,
    volume: f32,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command = SetMasterVolume::new(volume);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Turns the master true-peak limiter (ceiling −1 dBTP) on or off (`setMasterLimiter`, design
/// `audio-polish.md` §3.4). One history entry; the current value records nothing (no entry, no
/// event).
///
/// Errors: none in practice (`internal` on a poisoned state).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_master_limiter(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), IpcError> {
    let command = SetMasterLimiter::new(enabled);
    state.edit(&app, |doc| {
        if !command.changes(doc.project()) {
            return Ok(None);
        }
        doc.execute(Box::new(command)).map(Some)
    })?;
    Ok(())
}

/// Moves a track to `index` (top = 0; the index it has afterwards), clamped into its own
/// section: overlay (video, text) tracks stay above the main track, audio tracks below it
/// (`moveTrack`). Clips keep their times. Locked, muted and hidden tracks move too. A move to
/// where the track already is does nothing (no history entry, no event).
///
/// Errors: `invalidEdit` (the main track, unknown track).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn move_track(
    app: AppHandle,
    state: State<'_, AppState>,
    track: TrackId,
    index: u32,
) -> Result<(), IpcError> {
    let command = MoveTrack::new(track, index as usize);
    state.edit(&app, |doc| {
        if !command.changes(doc.project())? {
            return Ok(None);
        }
        doc.execute(Box::new(command)).map(Some)
    })?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn remove_track(
    app: AppHandle,
    state: State<'_, AppState>,
    id: TrackId,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(RemoveTrack::new(id))).map(Some)
    })?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn rename_track(
    app: AppHandle,
    state: State<'_, AppState>,
    id: TrackId,
    name: String,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(RenameTrack::new(id, name))).map(Some)
    })?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn rename_project(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(RenameProject::new(name))).map(Some)
    })?;
    Ok(())
}

/// Sets some or all of the YouTube title, description, hashtags and chapters
/// (`setProjectMetadata`, F4.20); a field that is `null` or left out keeps its value. The texts are
/// tidied (trimmed, hashtags without `#` and repeats, chapters in time order). One history entry;
/// values the project already has record nothing. Returns the texts as they are now.
///
/// Errors: `invalidEdit` (a text over YouTube's limit, a chapter without a title, two chapters in
/// one second).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_project_metadata(
    app: AppHandle,
    state: State<'_, AppState>,
    patch: MetadataPatch,
) -> Result<MetadataView, IpcError> {
    edit_metadata(&app, &state, patch)
}

/// `set_project_metadata`, shared with the MCP tool.
pub(crate) fn edit_metadata(
    app: &AppHandle,
    state: &AppState,
    patch: MetadataPatch,
) -> Result<MetadataView, IpcError> {
    let command = SetProjectMetadata::new(patch);
    let mut view = None;
    state.edit(app, |doc| {
        let changes = command.changes(doc.project())?;
        if changes {
            doc.execute(Box::new(command))?;
        }
        view = Some(MetadataView::new(doc.root()));
        Ok(changes.then_some(()))
    })?;
    view.ok_or_else(|| IpcError::Internal("the edit did not run".into()))
}

/// Edits the content of a title (F2.02, F2.03) as an ADR-0006 gesture: the docked editor and the
/// inspector field send `update` at most once per animation frame while typing, `commit` on blur
/// or Ctrl+Enter (one history entry `setText`), and `cancel_gesture` on Escape. Line breaks are
/// `"\n"`; empty content is allowed. Content equal to the committed one records nothing.
///
/// Errors: `trackLocked`, `invalidEdit` (unknown clip, not a text clip, more than 10 000 bytes).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_text(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    content: String,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command = SetText::new(clip, content);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Sets one style field (or the whole style) on every listed title (F2.04-F2.12); clips that are
/// not titles are skipped. Sliders are gestures (`update` per frame, `commit` on release); toggles,
/// selects and typed values send one `commit`. On a mixed selection send the primary clip's
/// sub-style (`fill`, `stroke`, `shadow`, `background`, `glow`) with the edited field changed.
/// A value every clip already has records nothing.
///
/// Errors: `trackLocked`, `invalidEdit` (no text clip listed, empty list, unknown clip, value out
/// of range: see the ranges on `TextStyle`).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_text_style(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    value: TextStyleValue,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command = SetTextStyle::new(clips, value);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Formats a byte range of one title's typed content (F2.14, design `text-advanced.md` §4).
/// `start..end` are UTF-8 byte offsets on char boundaries (the UI converts from the textarea's
/// UTF-16 selection). The colour picker drags as a gesture (`update` per frame, `commit` on
/// release, `cancelGesture` on Escape); buttons send one `commit`. Commit an open `setText`
/// gesture first: a gesture of another kind is rejected. A change that changes nothing records
/// nothing.
///
/// Errors: `trackLocked`, `invalidEdit` (unknown clip, not a title, bad range, value out of
/// range, too many spans).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_text_span_style(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    start: u32,
    end: u32,
    value: app_core::text::SpanStyleValue,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command = SetTextSpanStyle::new(clip, start..end, value);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Adds a 3 s title from `template` (F2.19) at `at` on the topmost free text track (or a new
/// one), with its animations at their packages' default durations and its position: one
/// `addText` history entry. Returns the new clip.
///
/// Errors: `invalidEdit` (bad style or text, an unknown package, not an animation or without the
/// slot, two animations for one slot or a combo with an in/out, `at` outside 0..=2^53),
/// `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn add_text_template(
    app: AppHandle,
    state: State<'_, AppState>,
    template: TextTemplate,
    at: Time,
) -> Result<ClipId, IpcError> {
    let rate = state.snapshot().settings.frame_rate;
    let (command, id) = text_template_command(&state.effects, rate, template, at, None)?;
    state.edit(&app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(id)
}

/// The edit of [`add_text_template`] and the id of its clip: a title of `duration` (`None`: 3 s) at
/// `at`, in a project of `rate`. Also the MCP tool's (design `mcp-server.md` §6.8).
pub(crate) fn text_template_command(
    catalog: &app_core::effects::EffectCatalog,
    rate: FrameRate,
    template: TextTemplate,
    at: Time,
    duration: Option<Time>,
) -> Result<(Batch, ClipId), IpcError> {
    if !(0..=MAX_IPC_FLICKS).contains(&at.flicks()) {
        return Err(IpcError::InvalidEdit(format!(
            "time {} is outside 0..=2^53 flicks",
            at.flicks()
        )));
    }
    let slots: Vec<AnimationSlot> = template.animations.iter().map(|a| a.slot).collect();
    let repeated = slots
        .iter()
        .enumerate()
        .any(|(i, slot)| slots[..i].contains(slot));
    let combo_with_in_out = slots.contains(&AnimationSlot::Combo) && slots.len() > 1;
    if repeated || combo_with_in_out {
        return Err(IpcError::InvalidEdit(
            "a template has at most one animation per slot, and a combo alone".into(),
        ));
    }
    let mut add = AddClips::new(
        vec![NewClipSource::Text {
            content: template.content,
            style: Some(template.style),
        }],
        Placement::Overlay { at },
    );
    if let Some(duration) = duration {
        add = add.with_still_duration(duration);
    }
    let id = add.clip_ids()[0];
    let mut commands: Vec<Box<dyn Command>> = vec![Box::new(add)];
    for animation in template.animations {
        let slot = animation.slot;
        let animation = resolve_animation(catalog, rate, animation.effect, slot, None)?;
        commands.push(Box::new(SetClipAnimation::new(
            vec![id],
            slot,
            Some(animation),
        )));
    }
    if let Some(position) = template.position {
        commands.push(Box::new(SetClipProperty::new(
            vec![id],
            PropertyValue::Position(position),
        )));
    }
    Ok((Batch::new(HistoryLabel::AddText, commands), id))
}

/// Sets one style field (or the whole style) on every listed shape clip (F2.75); clips that are
/// not shapes are skipped. Sliders are gestures (`update` per frame, `commit` on release);
/// toggles, selects and typed values send one `commit`. On a mixed selection send the primary
/// clip's sub-style with the edited field changed. A value every clip already has records
/// nothing.
///
/// Errors: `trackLocked`, `invalidEdit` (no shape clip listed, empty list, unknown clip, a value
/// out of range, a result without paint: see the ranges on `ShapeStyle`).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_shape_style(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    value: ShapeStyleValue,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command = SetShapeStyle::new(clips, value);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Every font family for the font picker, sorted case-insensitively by name: bundled, imported
/// (`<app data>/fonts/`) and system fonts. Waits for the start-up font scan. Fetch it again after
/// `import_fonts`. A title whose family is not in the list renders with "Noto Sans" (show a
/// missing-font badge).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn list_fonts(state: State<'_, AppState>) -> Result<Vec<FontFamilyInfo>, IpcError> {
    let library = state.fonts.full().await?;
    Ok(library
        .families
        .iter()
        .map(FontFamilyInfo::from_engine)
        .collect())
}

/// Copies font files (`.ttf`, `.otf`, `.ttc`) into `<app data>/fonts/` (deduplicated by content;
/// a name clash gets a numeric suffix) and adds them to the font library. Not an undoable edit:
/// fonts are app data, not part of the project. Per-file failures are in `rejected`.
///
/// Errors: `io` (the fonts folder cannot be created or written).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn import_fonts(app: AppHandle, paths: Vec<String>) -> Result<FontImport, IpcError> {
    import_font_files(&app, paths.into_iter().map(PathBuf::from).collect()).await
}

/// The file dialog for `import_fonts` (multi-select, filtered to `.ttf .otf .ttc`); `null` when
/// cancelled. `filterLabel` is the translated name of the file-type filter.
///
/// Errors: as `import_fonts`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn import_fonts_dialog(
    app: AppHandle,
    filter_label: String,
) -> Result<Option<FontImport>, IpcError> {
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    let mut dialog = app
        .dialog()
        .file()
        .add_filter(filter_label, &["ttf", "otf", "ttc"]);
    if let Some(window) = app.get_webview_window(crate::MAIN_WINDOW) {
        dialog = dialog.set_parent(&window);
    }
    dialog.pick_files(move |files| {
        tx.try_send(files).ok();
    });
    let Some(files) = rx.recv().await.flatten() else {
        return Ok(None);
    };
    let paths: Vec<PathBuf> = files
        .into_iter()
        .filter_map(|file| file.into_path().ok())
        .collect();
    if paths.is_empty() {
        return Ok(None);
    }
    import_font_files(&app, paths).await.map(Some)
}

/// The folder of the imported fonts.
fn imported_fonts_dir(app: &AppHandle) -> Result<PathBuf, IpcError> {
    let data = app.path().app_data_dir()?;
    Ok(data.join(crate::fonts::IMPORTED_FONTS_DIR))
}

/// Copies and loads `paths` off the async runtime (hashing and the library rebuild block), then
/// redraws the preview so titles with a newly available family re-render.
async fn import_font_files(app: &AppHandle, paths: Vec<PathBuf>) -> Result<FontImport, IpcError> {
    let into = imported_fonts_dir(app)?;
    let state = app.state::<AppState>();
    let fonts = state.fonts.clone();
    let report = tauri::async_runtime::spawn_blocking(move || {
        fonts.wait_ready();
        fonts.handle.import(&paths, &into)
    })
    .await
    .map_err(|err| IpcError::Internal(err.to_string()))?
    .map_err(|err| IpcError::Io(err.to_string()))?;
    state.redraw_preview();
    Ok(FontImport::from_engine(report))
}

/// Cancels the open gesture (ADR-0006) and restores the state before it; records nothing. Call it
/// on Escape, lost pointer capture, window blur and at startup. Does nothing if no gesture is open.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn cancel_gesture(app: AppHandle, state: State<'_, AppState>) -> Result<(), IpcError> {
    state.edit(&app, |doc| Ok(doc.gesture_cancel().then_some(())))?;
    Ok(())
}

/// Returns `false` if there was nothing to undo. While a gesture is open, cancels it instead.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn undo(app: AppHandle, state: State<'_, AppState>) -> Result<bool, IpcError> {
    Ok(state
        .edit(&app, |doc| Ok(doc.undo().then_some(())))?
        .is_some())
}

/// Returns `false` if there was nothing to redo. While a gesture is open, cancels it instead.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn redo(app: AppHandle, state: State<'_, AppState>) -> Result<bool, IpcError> {
    Ok(state
        .edit(&app, |doc| Ok(doc.redo().then_some(())))?
        .is_some())
}

/// Moves through the history until `index` entries are applied (`history.current` becomes
/// `index`): the same as that many undo or redo steps, with one `projectChanged`. An open gesture
/// is cancelled first. Returns `false` if nothing changed (already there). Fails with
/// `invalidEdit` if `index > history.entries.length`; then nothing changes.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn jump_to_history(
    app: AppHandle,
    state: State<'_, AppState>,
    index: u32,
) -> Result<bool, IpcError> {
    Ok(state
        .edit(&app, |doc| Ok(doc.jump_to(index as usize)?.then_some(())))?
        .is_some())
}

/// App version and the GPU capability report. Call once at startup; afterwards listen to
/// `appInfoChanged`.
#[tauri::command]
#[specta::specta]
pub fn get_app_info(app: AppHandle, state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: app.package_info().version.to_string(),
        gpu: state.preview.as_ref().map(|p| (&*p.gpu_info()).into()),
        preview_mode: state
            .preview
            .as_ref()
            .map_or(PreviewMode::Unavailable, |p| p.mode()),
    }
}

/// Version, build, FFmpeg and log folder for the About dialog. Static: call when the dialog opens.
#[tauri::command]
#[specta::specta]
pub fn get_about_info(log_dir: State<'_, LogDir>) -> AboutInfo {
    about_info(&engine::media::FfmpegInfo::linked(), log_dir.0.as_deref())
}

fn about_info(ffmpeg: &engine::media::FfmpegInfo, log_dir: Option<&Path>) -> AboutInfo {
    AboutInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        build_profile: BuildProfile::current(),
        commit: option_env!("CUTFRAME_COMMIT").map(str::to_owned),
        ffmpeg_version: ffmpeg.version.clone(),
        ffmpeg_license: ffmpeg.license().to_owned(),
        log_dir: log_dir.map(|dir| dir.to_string_lossy().into_owned()),
    }
}

/// Opens the log folder in the file manager (Explorer), creating it if needed. Fails with
/// `unavailable` when there is no log folder (stdout only) or the shell cannot open it, `io` when
/// the folder cannot be created.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn open_logs_folder(log_dir: State<'_, LogDir>) -> Result<(), IpcError> {
    let dir = log_dir
        .0
        .clone()
        .ok_or_else(|| IpcError::Unavailable("logging to a file is off".into()))?;
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::create_dir_all(&dir).map_err(|err| IpcError::io(&err))?;
        tauri_plugin_opener::open_path(&dir, None::<&str>)
            .map_err(|err| IpcError::Unavailable(format!("cannot open {}: {err}", dir.display())))
    })
    .await?
}

/// Reports where the preview area is. In `native` mode the GPU window follows this rectangle.
/// An empty rectangle hides the preview; a non-empty one never shows a preview that
/// `set_preview_visible(false)` hid.
#[tauri::command]
#[specta::specta]
pub fn set_preview_rect(app: AppHandle, state: State<'_, AppState>, rect: PreviewRect) {
    if let Some(preview) = &state.preview {
        preview.set_rect(&app, rect);
    }
}

/// Requests the preview shown (`true`) or hidden (`false`). The preview starts hidden: request
/// visible when the preview area mounts and hidden when it unmounts or a dialog overlaps it. It is
/// on screen only while requested and the last `set_preview_rect` was non-empty.
#[tauri::command]
#[specta::specta]
pub fn set_preview_visible(app: AppHandle, state: State<'_, AppState>, visible: bool) {
    if let Some(preview) = &state.preview {
        preview.set_visible(&app, visible);
    }
}

/// The cursor over the native preview window (ADR-0005 amendment 2026-12-15): mirror the CSS
/// cursor the preview's pointer handling sets. Stored and shown whenever the mouse is over the
/// preview, at once if it is there now (or the preview has the mouse captured). Windows only: a
/// no-op elsewhere, where the CSS cursor applies. Fire-and-forget.
#[tauri::command]
#[specta::specta]
pub fn set_preview_cursor(app: AppHandle, cursor: PreviewCursor) {
    crate::preview::set_cursor(&app, cursor);
}

/// The preview's resolution (render-graph.md §8): the preview composites at the size it is
/// shown at (at most the project canvas), divided by 1 (`full`), 2 (`half`) or 4 (`quarter`).
/// A UI preference: send it on startup and when it changes. Takes effect on the next frame, also
/// while playing. Fire-and-forget; nothing happens without a preview engine.
#[tauri::command]
#[specta::specta]
pub fn set_preview_quality(state: State<'_, AppState>, quality: PreviewQuality) {
    if let Some(preview) = &state.preview {
        preview.set_quality(quality.into());
    }
}

/// The preview's zoom and pan (render-graph.md §8): `fit` shows the whole canvas letterboxed;
/// `percent` shows canvas pixels at that percentage of screen pixels (clamped to
/// `PREVIEW_ZOOM_MIN_PERCENT..=PREVIEW_ZOOM_MAX_PERCENT`), with `panX`/`panY` (canvas fractions
/// from the centre, clamped to -0.5..=0.5) at the centre of the preview area, black outside the
/// canvas. Takes effect on the next frame. Fire-and-forget; nothing happens without a preview
/// engine. Full screen needs no command: the native preview follows `setPreviewRect`.
#[tauri::command]
#[specta::specta]
pub fn set_preview_view(state: State<'_, AppState>, view: PreviewView) {
    if let Some(preview) = &state.preview {
        preview.set_view(view.into());
    }
}

/// What the engine draws over the paused preview (preview-manipulation.md §4): outlines on the
/// selected clips' layers, corner and rotation handles on the handle clip (see
/// `PreviewLayout.handles`), and the snapping guides of a move. Send it when the selection
/// changes, on every guide change during a move (at most once per animation frame), when the
/// `devicePixelRatio` changes and on startup / webview reload. Nothing is drawn during playback.
/// Fire-and-forget; nothing happens without a preview engine.
#[tauri::command]
#[specta::specta]
pub fn set_preview_overlay(state: State<'_, AppState>, overlay: PreviewOverlay) {
    if let Some(preview) = &state.preview {
        preview.set_overlay(overlay.into());
    }
}

/// The last `previewLayout` the engine emitted. Call once on startup (and after a webview
/// reload); afterwards listen to `previewLayout`. Without a preview engine (or before the first
/// paused frame): an empty layout.
#[tauri::command]
#[specta::specta]
pub fn get_preview_layout(state: State<'_, AppState>) -> PreviewLayout {
    state.preview_layout()
}

/// Hover skimming (playback.md §4.2): while paused, the preview shows `time` (clamped to the
/// range of what plays; media time while a media item plays) instead of the playhead, without
/// sound; `null` shows the playhead again (send it when the pointer leaves the timeline). Moves
/// no playhead, makes no seek generation and sends no `playbackTick` (ticks keep reporting the
/// playhead). Ignored while playing; play, a target change and a new project clear it; seek and
/// step do not. Fails with `invalidEdit` for a time outside ±2^53 flicks; does nothing without a
/// preview engine. Never blocks.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_skim(state: State<'_, AppState>, time: Option<Time>) -> Result<(), IpcError> {
    state.set_skim(time)
}

/// What the preview plays (playback.md §8, source preview): `media` plays one media item on its
/// own (picture fitted, its default audio stream, its own length and frame rate; an image is
/// shown still for 5 s; offline media shows the offline placeholder) and every transport command
/// (`togglePlayback`, `seek`, `stepFrames`, `shuttle`, `setLoop`) works in its media time;
/// `timeline` plays the timeline again at the playhead it had before. A change pauses, clears
/// the skim and makes a new seek generation, which is returned (ignore older ticks); the tick
/// carries the new `target`. The same target again changes nothing and returns the current
/// generation. Fails with `invalidEdit` for media that is not in the project and with
/// `unavailable` without a preview engine. A new or opened project plays the timeline. Never
/// blocks.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_playback_target(
    state: State<'_, AppState>,
    target: PlaybackTarget,
) -> Result<u32, IpcError> {
    state.set_playback_target(target)
}

/// Moves the playhead to `time` and redraws the preview: `scrub` while the playhead is dragged
/// (pauses playback, plays a short audio snippet), `exact` for a click, Home/End and the end of a
/// drag (while playing, playback continues from there). `time` is clamped to `0..=` the timeline
/// duration. Returns the seek generation, which increases with every seek and step: ignore
/// `playbackTick`s with an older `seek`. Fails with `invalidEdit` for a time outside ±2^53 flicks
/// and with `unavailable` when there is no preview engine. Never blocks.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn seek(state: State<'_, AppState>, time: Time, mode: SeekMode) -> Result<u32, IpcError> {
    state.seek(time, mode.into())
}

/// Space and the Play button: plays at 1x from the playhead (from 0 when the playhead is on the
/// last frame or past it), or pauses. Pausing puts the playhead on the start of the frame on
/// screen. An empty timeline does not play. The new state arrives as a `playbackTick`. Fails
/// with `unavailable` when there is no preview engine. Never blocks.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn toggle_playback(state: State<'_, AppState>) -> Result<(), IpcError> {
    state.toggle_playback()
}

/// Pauses (on the start of the frame on screen); nothing happens when already paused. Fails with
/// `unavailable` when there is no preview engine.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn pause_playback(state: State<'_, AppState>) -> Result<(), IpcError> {
    state.pause_playback()
}

/// J/K/L. `forward` plays at 1x from pause or reverse, else doubles the speed up to 8x;
/// `reverse` mirrors it with negative rates (from pause at 0 nothing happens); `pause` pauses.
/// Only 1x has sound. Fails with `unavailable` when there is no preview engine.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn shuttle(state: State<'_, AppState>, key: ShuttleKey) -> Result<(), IpcError> {
    state.shuttle(key.into())
}

/// Left/Right (`frames` = -1, 1; with Shift -10, 10): pauses, then moves the playhead by whole
/// frames from the current frame, clamped to the first and last frame. Returns the new seek
/// generation, like `seek`. Fails with `unavailable` when there is no preview engine.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn step_frames(state: State<'_, AppState>, frames: i32) -> Result<u32, IpcError> {
    state.step_frames(frames)
}

/// The loop button: while on, playback wraps from the end of the timeline to 0. A setting of
/// this session (not saved). Confirmed by a `playbackTick`.
#[tauri::command]
#[specta::specta]
pub fn set_loop(state: State<'_, AppState>, on: bool) {
    state.set_loop(on);
}

/// The transport now, as in `playbackTick`. Call once on startup (and after a webview reload);
/// afterwards listen to `playbackTick`. Without a preview engine: paused at 0.
#[tauri::command]
#[specta::specta]
pub fn get_playback(state: State<'_, AppState>) -> PlaybackTick {
    state.playback_tick()
}

/// Replaces the open project with an empty one (default tracks) with `settings`, or the default
/// settings. The history is cleared and the project is clean. Ask about unsaved changes first.
/// Without `settings` the first video may still set the frame rate (`addClips`).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn new_project(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: Option<ProjectSettings>,
) -> Result<(), IpcError> {
    let rate_open = settings.is_none();
    start_project(&app, &state, DEFAULT_PROJECT_NAME, settings, rate_open)
}

/// [`new_project`] under a given name. `rate_open`: nobody has chosen the frame rate, so the first
/// footage may set it ([`AppState::edit_adding`]).
pub(crate) fn start_project(
    app: &AppHandle,
    state: &AppState,
    name: &str,
    settings: Option<ProjectSettings>,
    rate_open: bool,
) -> Result<(), IpcError> {
    let mut project = Project::new(name);
    if let Some(settings) = settings {
        settings
            .validate()
            .map_err(|err| IpcError::InvalidEdit(err.to_string()))?;
        project.settings = settings;
    }
    state.set_luts(Vec::new());
    state.replace_project(app, project, None, CURRENT_SCHEMA_VERSION, rate_open)
}

/// Opens the project file at `path` (absolute) in place of the open project. The history is
/// cleared and the project is clean. The extension is not checked: the content decides. On error
/// the open project is unchanged. Ask about unsaved changes first.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn open_project(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<(), IpcError> {
    let path = std::path::absolute(PathBuf::from(path)).map_err(|err| IpcError::io(&err))?;
    open_project_file(&app, &state, path, || Ok(())).await
}

/// Opens the project file at `path`: [`open_project`], with `may_replace` asked once the file has
/// been read, right before the open project is replaced (reading takes a while, and the user can
/// edit meanwhile). Its error leaves the open project unchanged.
pub(crate) async fn open_project_file(
    app: &AppHandle,
    state: &AppState,
    path: PathBuf,
    may_replace: impl FnOnce() -> Result<(), IpcError>,
) -> Result<(), IpcError> {
    let fonts = state.fonts.clone();
    let imported_fonts = imported_fonts_dir(app)?;
    let (path, loaded) = tauri::async_runtime::spawn_blocking(move || {
        let loaded = project_file::read_project_file(&path).map(|mut loaded| {
            // ADR-0002 §7: media next to the project (relative path) wins over the absolute path.
            media_paths::resolve_paths(&mut loaded.project, &path);
            // The project's LUTs (task 0540 §B); a missing or broken file is left out.
            let luts = crate::luts::read_all(&loaded.project);
            add_archived_fonts(&fonts, &loaded.project, &path, &imported_fonts);
            (loaded, luts)
        });
        (path, loaded)
    })
    .await?;
    let (loaded, luts) = loaded?;
    may_replace()?;
    let entry = RecentEntry::new(&loaded.project, &path);
    state.set_luts(luts);
    state.replace_project(
        app,
        loaded.project,
        Some(path),
        loaded.source_version,
        false,
    )?;
    // Missing or changed media files, in the background.
    state.check_media();
    // Previews missing from the cache (another machine, an evicted or cleared cache).
    state.prefetch_previews(None);
    state.record_recent(entry).await;
    Ok(())
}

/// Adds the fonts of the archive around the project at `file` that `project` misses (design
/// `versions-archive.md` §4.3). Never a reason not to open the project: failures are logged.
fn add_archived_fonts(fonts: &crate::fonts::Fonts, project: &Project, file: &Path, into: &Path) {
    // Waits for the font scan only when there is a folder to look at.
    if !file.with_file_name(archive::FONTS_DIR).is_dir() {
        return;
    }
    fonts.wait_ready();
    let missing = archive::missing_fonts(project, file, &fonts.handle.library());
    if missing.is_empty() {
        return;
    }
    match fonts.handle.import(&missing, into) {
        Ok(report) => tracing::info!(families = ?report.families, "fonts of the archive added"),
        Err(err) => tracing::warn!(%err, "cannot add the fonts of the archive"),
    }
}

/// Saves to the open project's file. Returns `false` if the project has no file yet: nothing was
/// written and the UI runs Save As. Not an undo step.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn save_project(app: AppHandle, state: State<'_, AppState>) -> Result<bool, IpcError> {
    let _saving = state.save_lock().lock().await;
    let snapshot = state.save_snapshot();
    let Some(path) = snapshot.file_path.clone() else {
        return Ok(false);
    };
    write(&app, &state, snapshot, path).await?;
    Ok(true)
}

/// Saves to `path` (absolute; `.cutframe` is appended when it has no extension) and makes it the
/// project's file. Not an undo step.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn save_project_as(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<(), IpcError> {
    let path = std::path::absolute(PathBuf::from(path)).map_err(|err| IpcError::io(&err))?;
    let path = project_file::with_project_extension(path);
    let _saving = state.save_lock().lock().await;
    let snapshot = state.save_snapshot();
    write(&app, &state, snapshot, path).await
}

/// Serializes `snapshot` and writes it to `path`. Blocking.
pub(crate) fn write_file(snapshot: &SaveSnapshot, path: &Path) -> std::io::Result<()> {
    // Media paths relative to this file (ADR-0002 §7); the open document is not changed.
    let project = media_paths::with_relative_paths(&snapshot.project, Some(path));
    let json = serialization::to_json(&project);
    project_file::write_project_file(path, &json, snapshot.backup_of_version(path))
}

/// Writes `snapshot` off the main thread, then marks it saved.
async fn write(
    app: &AppHandle,
    state: &AppState,
    snapshot: SaveSnapshot,
    path: PathBuf,
) -> Result<(), IpcError> {
    let to_write = snapshot.clone();
    let (path, written) = tauri::async_runtime::spawn_blocking(move || {
        let written = write_file(&to_write, &path);
        (path, written)
    })
    .await?;
    written.map_err(|err| IpcError::io(&err))?;
    let mut entry = RecentEntry::new(&snapshot.project, &path);
    keep_version(app, &snapshot, path.clone()).await;
    state.mark_saved(app, &snapshot, path)?;
    // An export cover made before the project had a file (task 0650).
    entry.custom_cover = state.take_cover_override(snapshot.project.id);
    state.record_recent(entry).await;
    Ok(())
}

/// Keeps an automatic version after a save when one is due (design `versions-archive.md` §3.2).
/// The save has succeeded: a failure here is only logged.
async fn keep_version(app: &AppHandle, snapshot: &SaveSnapshot, path: PathBuf) {
    let project = std::sync::Arc::clone(&snapshot.project);
    let store = versions(app, project.id);
    let kept = tauri::async_runtime::spawn_blocking(move || {
        store?
            .record_save(&project, &path, std::time::SystemTime::now())
            .map_err(|err| IpcError::io(&err))
    })
    .await
    .map_err(IpcError::from)
    .flatten();
    if let Err(err) = kept {
        tracing::warn!(%err, "cannot keep a version of the saved project");
    }
}

/// The versions of `project`.
fn versions(app: &AppHandle, project: ProjectId) -> Result<VersionStore, IpcError> {
    Ok(VersionStore::new(&app.path().app_data_dir()?, project))
}

/// The saved versions of the open project, newest first (F3.59): the ones the user named, those
/// kept by saves and those a restore replaced.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn list_project_versions(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<ProjectVersion>, IpcError> {
    let store = versions(&app, state.root_snapshot().id)?;
    tauri::async_runtime::spawn_blocking(move || store.list())
        .await?
        .map_err(|err| IpcError::io(&err))
}

/// Keeps the open project as it is now, unsaved edits included, as a version called `name`. It
/// stays until it is deleted. Does not save the project and is not an undo step.
///
/// Errors: `invalidEdit` (a blank name or one over 100 characters), `io`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn create_project_version(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<ProjectVersion, IpcError> {
    let snapshot = state.save_snapshot();
    let store = versions(&app, snapshot.project.id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let now = std::time::SystemTime::now();
        store.create(&snapshot.project, snapshot.file_path.as_deref(), &name, now)
    })
    .await?
}

/// Replaces the open project with its version `id`, as one undo step (`restoreVersion`). The
/// file on disk stays as it is until the next save. The replaced state is kept as a version
/// first. Media relinked since then keeps its new place.
///
/// Errors: `fileNotFound` (no such version), those of `openProject`, `io` (the replaced state
/// could not be kept; nothing changed), `invalidEdit` (another project was opened meanwhile).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn restore_project_version(
    app: AppHandle,
    state: State<'_, AppState>,
    id: Uuid,
) -> Result<(), IpcError> {
    let snapshot = state.save_snapshot();
    let store = versions(&app, snapshot.project.id)?;
    let (version, luts) = tauri::async_runtime::spawn_blocking(move || {
        let mut version = store.load(id)?.project;
        let file = snapshot.file_path.as_deref();
        if let Some(file) = file {
            media_paths::resolve_paths(&mut version, file);
        }
        store
            .record_before_restore(&snapshot.project, file, std::time::SystemTime::now())
            .map_err(|err| IpcError::io(&err))?;
        let luts = crate::luts::read_all(&version);
        Ok::<_, IpcError>((version, luts))
    })
    .await??;
    // Added, not replaced: undo needs the LUTs of the state before.
    for (id, lut) in luts {
        if !state.luts.contains(id) {
            state.insert_lut(id, lut);
        }
    }
    state.edit(&app, |doc| {
        doc.execute(Box::new(RestoreVersion::new(version)))
            .map(Some)
    })?;
    // The version may use media that was removed since, and may be gone from the disk.
    state.check_media();
    state.prefetch_previews(None);
    Ok(())
}

/// Deletes version `id` of the open project. One that is gone already is fine.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn delete_project_version(
    app: AppHandle,
    state: State<'_, AppState>,
    id: Uuid,
) -> Result<(), IpcError> {
    let store = versions(&app, state.root_snapshot().id)?;
    tauri::async_runtime::spawn_blocking(move || store.delete(id))
        .await?
        .map_err(|err| IpcError::io(&err))
}

/// Starts collecting the open project as it is now, unsaved edits included, into a new folder
/// named after it inside `folder` (absolute): the project file and a copy of every media file,
/// LUT and imported font it uses (F3.60). The open project stays as it is. Progress comes as
/// `jobProgress` with stage `copyingFiles` (bytes), then `archiveReport` and `jobFinished`;
/// `cancelJob` stops it and deletes the new folder, as a failure does.
///
/// Errors: `busy` (one is running), `invalidEdit` (`folder` is not absolute). The job fails with
/// `diskFull` or `io`; a file that is not there is no failure but listed in the report.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_archive(
    app: AppHandle,
    state: State<'_, AppState>,
    folder: String,
) -> Result<JobId, IpcError> {
    let project = state.save_snapshot().project;
    let fonts = state.fonts.clone();
    let imported = imported_fonts_dir(&app)?;
    let contents = tauri::async_runtime::spawn_blocking(move || {
        fonts.wait_ready();
        let library = fonts.handle.library();
        let fonts = library.files_in(&imported, &project.font_families());
        archive::Contents { project, fonts }
    })
    .await?;
    archive::start(
        &state.jobs,
        &state.archive,
        std::sync::Arc::clone(&state.exported_files),
        contents,
        PathBuf::from(folder),
    )
}

/// Changes canvas size, frame rate and sample rate as one undoable entry. Clip times are kept
/// exactly. Settings equal to the current ones change nothing and record nothing. Out-of-range
/// settings fail with `invalidEdit`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_project_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: ProjectSettings,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        if doc.project().settings == settings {
            return Ok(None);
        }
        doc.execute(Box::new(SetProjectSettings::new(settings)))
            .map(Some)
    })?;
    Ok(())
}

/// Autosaves left by instances that did not exit cleanly and that are newer than their project
/// file, newest first. Prunes corrupt and stale entries as a side effect. A missing recovery
/// directory gives an empty list. Call once at startup.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn list_recovery(state: State<'_, AppState>) -> Result<Vec<RecoveryEntry>, IpcError> {
    let store = state.recovery().clone();
    let entries = tauri::async_runtime::spawn_blocking(move || store.list_orphans())
        .await?
        .map_err(|err| IpcError::io(&err))?;
    Ok(entries.into_iter().map(RecoveryEntry::from).collect())
}

/// Opens recovery entry `id` in place of the open project: the history is empty, the project is
/// dirty until saved, and `filePath` is the original file (or none). Emits `projectChanged`. Fails
/// with `fileNotFound` when no such entry can be restored (gone, or owned by a running instance).
/// Ask about unsaved changes first.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn restore_recovery(
    app: AppHandle,
    state: State<'_, AppState>,
    id: Uuid,
) -> Result<(), IpcError> {
    let store = state.recovery().clone();
    let restored = tauri::async_runtime::spawn_blocking(move || {
        store.load(id).map(|mut restored| {
            if let Some(file) = &restored.file_path {
                media_paths::resolve_paths(&mut restored.project, file);
            }
            let luts = crate::luts::read_all(&restored.project);
            (restored, luts)
        })
    })
    .await??;
    let (restored, luts) = restored;
    state.set_luts(luts);
    state.replace_restored(&app, restored, id)?;
    state.check_media();
    // A restored project may hold media whose previews are not cached yet.
    state.prefetch_previews(None);
    Ok(())
}

/// Deletes recovery entry `id`. Unknown or already deleted ids are fine; an entry of a running
/// instance is never touched.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn discard_recovery(state: State<'_, AppState>, id: Uuid) -> Result<(), IpcError> {
    let store = state.recovery().clone();
    tauri::async_runtime::spawn_blocking(move || store.discard(id))
        .await?
        .map_err(|err| IpcError::io(&err))
}

/// Closes the main window without asking again. Call it after the prompt that `quitRequested`
/// started (Save succeeded, or Don't save; the running export was cancelled). A still running
/// export is cancelled here too.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn confirm_close(app: AppHandle) -> Result<(), IpcError> {
    if let Some(state) = app.try_state::<AppState>() {
        state.exports.cancel(&state.jobs);
        state.transcription.cancel(&state.jobs);
        state.archive.cancel(&state.jobs);
    }
    let window = app
        .get_webview_window(crate::MAIN_WINDOW)
        .ok_or_else(|| IpcError::Internal("main window not found".into()))?;
    // `destroy` does not raise `CloseRequested` again.
    window.destroy()?;
    Ok(())
}

/// Starts importing `paths` (files or folders) and returns the job id at once. Progress comes as
/// `jobProgress`, per-file outcomes as `mediaJobReport`, the end as `jobFinished`; all files that
/// import successfully are added as one undo step (`importMedia`). Fails with `invalidEdit` for an
/// empty list.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn import_media(state: State<'_, AppState>, paths: Vec<String>) -> Result<JobId, IpcError> {
    if paths.is_empty() {
        return Err(IpcError::InvalidEdit("no paths to import".into()));
    }
    Ok(import::start(
        &state.jobs,
        paths.into_iter().map(PathBuf::from).collect(),
    ))
}

/// Writes the sound of each media item to a 16-bit stereo WAV file and adds the files to the
/// media panel as one undo step (`extractAudio`, design `audio-basics.md` §5.4). The files go
/// next to the project (`<project folder>/<project name> audio/`), or to `Music/Cutframe` for a
/// project never saved. Progress is `jobProgress` (stage `extractingAudio`); `mediaJobReport`
/// (one entry per item, in order, `path` = the new file, or the source for a failure; a repeat
/// extraction is `alreadyImported` and its copy deleted) comes before `jobFinished`. Cancel
/// deletes the files written so far and adds nothing. Errors (before the job starts):
/// `invalidEdit` (empty list, unknown media, media without an audio stream).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn extract_audio(
    app: AppHandle,
    state: State<'_, AppState>,
    media: Vec<MediaId>,
) -> Result<JobId, IpcError> {
    let items = crate::extract_audio::items(&state.snapshot(), &media)?;
    let locations = crate::generated_media::Locations::of(&app)?;
    Ok(crate::extract_audio::start(&state.jobs, items, locations))
}

/// Measures the loudness of the whole timeline (design `audio-polish.md` §5.2.3): mixes it
/// through the master stage at the project sample rate, no encoding. Progress
/// (`measuringLoudness`) is samples done / samples. On success `loudness-report` comes just
/// before `job-finished` `Ok`. Starting it again while one runs cancels the running one. An empty
/// timeline reports a measurement with every value `None`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn measure_loudness(state: State<'_, AppState>) -> Result<JobId, IpcError> {
    Ok(state.measure_loudness())
}

/// Brings the whole timeline to `target` LUFS (−40..=−5) with the master volume (F3.13, design
/// `pro-audio.md` §5): measures it as the export mixes it, corrects and checks again, then sets
/// the volume as one history entry. On success `sound-job-report` with the loudness reached comes
/// just before `job-finished` `Ok`.
///
/// Errors: `busy` (one of the three sound jobs runs), `invalidEdit` (a target out of range).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn normalize_loudness(state: State<'_, AppState>, target: f32) -> Result<JobId, IpcError> {
    state.normalize_loudness(target)
}

/// Brings each of `clips` on its own to `target` LUFS (−40..=−5) with its volume, keyframes
/// included (F3.13): measured with its effects, without fades, track and master. Clips without
/// sound and on locked tracks are left out. One history entry; reports like `normalizeLoudness`.
///
/// Errors: `busy`, `invalidEdit` (a target out of range, no clip left).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn normalize_clips(
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    target: f32,
) -> Result<JobId, IpcError> {
    state.start_clip_sound_job(SoundJob::NormalizeClips { clips, target })
}

/// Learns the background noise of each of `clips` from its quietest passages and turns noise
/// reduction on (F3.14); an amount already set stays. Clips without a pause are skipped. One
/// history entry; reports like `normalizeLoudness`.
///
/// Errors: `busy`, `invalidEdit` (no clip with sound on an unlocked track).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn reduce_noise(state: State<'_, AppState>, clips: Vec<ClipId>) -> Result<JobId, IpcError> {
    state.start_clip_sound_job(SoundJob::ReduceNoise {
        clips,
        amount: None,
    })
}

/// The audio input devices for the Voiceover panel, the system default first (design
/// `audio-basics.md` §4). Errors: `unavailable` (the audio system failed).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn list_audio_inputs() -> Result<Vec<AudioInput>, IpcError> {
    tauri::async_runtime::spawn_blocking(crate::recorder::list_inputs)
        .await
        .map_err(|err| IpcError::Internal(err.to_string()))?
}

/// Opens `input` (`null` = the system default; an `AudioInput.id`) on `channel` for the
/// Voiceover panel and starts `recorderStatus` events (the input meter). Calling it again
/// switches the device or channel; an active take is discarded first. Errors: `unavailable` (no
/// such device, no input device, it failed to open), `microphoneBlocked` (the operating system
/// denied access: Windows privacy settings).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn open_recorder(
    app: AppHandle,
    input: Option<String>,
    channel: InputChannel,
) -> Result<RecorderInfo, IpcError> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<AppState>().recorder.open(&app, input, channel)
    })
    .await
    .map_err(|err| IpcError::Internal(err.to_string()))?
}

/// Closes the recorder (discarding an active take) and emits a `closed` `recorderStatus`.
/// Idempotent.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn close_recorder(app: AppHandle) -> Result<(), IpcError> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<AppState>().recorder.close(&app, true);
    })
    .await
    .map_err(|err| IpcError::Internal(err.to_string()))
}

/// Starts a take: writing begins now; playback pauses if it was playing. With
/// `playTimeline: true` it then plays the timeline from the playhead with loop off for the take
/// (restored afterwards); with `timelineSound: false` the timeline is silent during the take.
/// With `playTimeline: false` the transport stays paused (`timelineSound` is ignored) and the
/// take goes at the playhead. The take is written next to the project (`<project>
/// audio/Voiceover <date time>.wav`), or to `Music/Cutframe` for a project never saved. Errors:
/// `unavailable` (no recorder open, or its device was lost), `busy` (already recording), `io`
/// (cannot create the file).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn start_recording(
    app: AppHandle,
    state: State<'_, AppState>,
    timeline_sound: bool,
    play_timeline: bool,
) -> Result<(), IpcError> {
    state.recorder.start(&app, timeline_sound, play_timeline)
}

/// Ends the take: pauses playback, closes the file and starts a job that adds it on a new audio
/// track "Voiceover N" below the main track as one undo step (`recordVoiceover`), placed in sync
/// with what was heard (with the `recordingLatency` preference). When the microphone's and the
/// speakers' clocks drifted apart by 1 ms or more the job first resamples the take (stage
/// `aligningTake`), then probes it (stage `probing`). The recorder keeps monitoring. Errors: `unavailable` (not recording).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn stop_recording(app: AppHandle, state: State<'_, AppState>) -> Result<JobId, IpcError> {
    state.recorder.stop(&app)
}

/// Ends the take, pauses playback and deletes the file; nothing is added. Errors:
/// `unavailable` (not recording).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn discard_recording(app: AppHandle, state: State<'_, AppState>) -> Result<(), IpcError> {
    state.recorder.discard(&app)
}

/// Opens the native multi-select file dialog, filtered to `MEDIA_EXTENSIONS`, and starts an
/// import of the chosen files. `null` if the user cancelled the dialog. `filterLabel` is the
/// translated name of the file-type filter (Rust sends no user-facing text). The dialog runs
/// without holding the document.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn import_media_dialog(
    app: AppHandle,
    filter_label: String,
) -> Result<Option<JobId>, IpcError> {
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    let mut dialog = app
        .dialog()
        .file()
        .add_filter(filter_label, engine::media::MEDIA_EXTENSIONS);
    if let Some(window) = app.get_webview_window(crate::MAIN_WINDOW) {
        dialog = dialog.set_parent(&window);
    }
    dialog.pick_files(move |files| {
        tx.try_send(files).ok();
    });
    let Some(files) = rx.recv().await.flatten() else {
        return Ok(None);
    };
    let paths: Vec<PathBuf> = files
        .into_iter()
        .filter_map(|file| file.into_path().ok())
        .collect();
    if paths.is_empty() {
        return Ok(None);
    }
    let state = app.state::<AppState>();
    Ok(Some(import::start(&state.jobs, paths)))
}

/// Asks a job to stop; its `jobFinished` result is then an `Err` of kind `cancelled`. Unknown or
/// finished ids are ignored.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn cancel_job(state: State<'_, AppState>, id: JobId) -> Result<(), IpcError> {
    state.jobs.cancel(id);
    Ok(())
}

/// The unfinished jobs in start order; later changes come as `jobsChanged`.
#[tauri::command]
#[specta::specta]
pub fn list_jobs(state: State<'_, AppState>) -> JobList {
    state.jobs.list()
}

/// Makes proxies (smaller copies for the preview) of `media`, ahead of automatic ones, and
/// returns the job ids at once (kind `proxy`, stage `makingProxy`). An item whose proxy is ready
/// gets no job; one that is already being made returns that job. Not an undo step. Fails with
/// `invalidEdit` (empty list, unknown id, media that cannot have a proxy), `unavailable` (no
/// preview engine, the file is offline or changed) or `busy` (the cache is being cleared). A job
/// can end with `diskFull`, `cacheFull`, `unavailable` (no encoder), `fileNotFound` or `io`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn generate_proxies(
    state: State<'_, AppState>,
    media: Vec<MediaId>,
) -> Result<Vec<JobId>, IpcError> {
    derived(&state)?.generate(&media)
}

/// Deletes the proxies of `media` and cancels jobs that make them; items without one are fine.
/// They are not made automatically again this session. Not an undo step. Fails with `invalidEdit`
/// (empty list, unknown id) or `unavailable` (no preview engine).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn remove_proxies(
    state: State<'_, AppState>,
    media: Vec<MediaId>,
) -> Result<(), IpcError> {
    let derived = std::sync::Arc::clone(derived(&state)?);
    tauri::async_runtime::spawn_blocking(move || derived.remove(&media)).await?
}

/// The proxy state of every media item; later changes come as `proxyStatesChanged`. Empty
/// without a preview engine.
#[tauri::command]
#[specta::specta]
pub fn get_proxy_states(state: State<'_, AppState>) -> ProxyStates {
    state
        .derived
        .as_ref()
        .map_or_else(ProxyStates::default, |derived| derived.states())
}

fn cutouts(state: &AppState) -> Result<std::sync::Arc<Cutouts>, IpcError> {
    let cutouts = state.cutouts.clone();
    cutouts.ok_or_else(|| IpcError::Unavailable("no preview engine, no cutouts".into()))
}

/// The models that make cutouts and whether each is downloaded (and how much of an interrupted
/// download is on disk). Fails with `unavailable` without a preview engine.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn list_cutout_models(
    state: State<'_, AppState>,
) -> Result<Vec<CutoutModelInfo>, IpcError> {
    let cutouts = cutouts(&state)?;
    Ok(tauri::async_runtime::spawn_blocking(move || cutouts.models()).await?)
}

/// Whether the cutouts of the project's clips are prepared, for every clip with an enabled effect
/// that reads one (`EffectInfo.matte`), and whether their faces are (`EffectInfo.faces`); later changes come as `cutoutStatesChanged`. Empty without a
/// preview engine.
#[tauri::command]
#[specta::specta]
pub fn get_cutout_states(state: State<'_, AppState>) -> CutoutStates {
    let cutouts = state.cutouts.as_ref();
    cutouts.map_or_else(CutoutStates::default, |cutouts| cutouts.states())
}

/// Prepares the missing cutouts of `clips` (empty: of every clip of the whole project that needs one,
/// without those whose media is offline); returns the job id at once (kind `cutout`). The project does
/// not change, so there is nothing to undo; what is finished stays when the job is cancelled, and the
/// next one goes on from there. The job waits while something is played, recorded or exported.
/// Progress: stage `downloadingModel` (only with a model missing), then `cuttingOut`. A clip that is
/// already prepared is fine.
///
/// Errors (immediate): `busy` (a cutout job runs), `invalidEdit` (an unknown clip or one that needs no
/// cutout, or no clip needs one), `unavailable` (media offline or changed; a model is not downloaded
/// and `allowDownload` is false; more than 60 minutes are missing; no preview engine). Job results:
/// `cancelled` (also when the project was closed or replaced, or the cache cleared), `network`,
/// `modelRejected`, `diskFull`, `cacheFull`, `io`, `unavailable` (the media file went offline or
/// changed meanwhile), `internal` (a model could not run).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_cutout(
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    allow_download: bool,
) -> Result<JobId, IpcError> {
    let cutouts = cutouts(&state)?;
    tauri::async_runtime::spawn_blocking(move || cutouts.start(&clips, allow_download)).await?
}

/// Looks for the faces of `clips` in the frames that a retouch effect (`EffectInfo.faces`) needs and that
/// were not looked at yet; an empty list means every clip of the whole project. Works like
/// `startCutout`, with the same errors, but the model is part of the app: nothing is downloaded. Job
/// kind `faceAnalysis`, stage `detectingFaces`. Runs next to a cutout job.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_face_analysis(
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
) -> Result<JobId, IpcError> {
    let cutouts = cutouts(&state)?;
    tauri::async_runtime::spawn_blocking(move || cutouts.start_faces(&clips)).await?
}

/// Sets what the cutout of a clip shows (`setCutout`); with `removeBackground` it also adds the
/// background removal, first of the clip's effects, unless it has one: one undo step. Switch the
/// removal off and on with the effect commands. Then call `startCutout`.
///
/// Errors: `trackLocked`, `invalidEdit` (an unknown clip or one that does not draw; an object that is
/// not a tracked object of the clip's media; a looped clip or a photo with an object; invalid marks;
/// nothing would change), `unavailable` (the background removal package is missing).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_cutout_subject(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    subject: app_core::cutout::CutoutSubject,
    remove_background: bool,
) -> Result<(), IpcError> {
    let effect = remove_background
        .then(|| background_removal(&state.effects))
        .transpose()?;
    state.edit(&app, |doc| {
        let command = app_core::command::SetCutoutSubject::new(clip, subject, effect);
        doc.execute(Box::new(command)).map(Some)
    })?;
    Ok(())
}

pub(crate) fn background_removal(
    catalog: &app_core::effects::EffectCatalog,
) -> Result<EffectRef, IpcError> {
    let missing = || IpcError::Unavailable("the background removal package is missing".into());
    let id: EffectId = app_core::effects::CUTOUT.parse().map_err(|_| missing())?;
    let version = catalog.get(&id).ok_or_else(missing)?.version;
    Ok(EffectRef { id, version })
}

/// Adds one brush stroke to an object cutout (`cutoutMarks`): `points` (1..=8) in the upright source
/// picture (0..1, y down), as the clip shows it at timeline time `at`. They move with the object and
/// hold for the whole clip. Everything has to be prepared again, so call `startCutout` afterwards.
///
/// Errors: `trackLocked`, `invalidEdit` (an unknown clip; not an object cutout; no or more than 8
/// points; `at` outside the clip or the time the object was tracked; a point further than one box
/// length from the object; more than 32 marks together).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn add_cutout_marks(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    at: Time,
    points: Vec<app_core::Vec2>,
    keep: bool,
) -> Result<(), IpcError> {
    let at = ipc_position(at)?;
    if points.len() > MAX_STROKE_MARKS {
        return Err(IpcError::InvalidEdit(format!(
            "more than {MAX_STROKE_MARKS} points"
        )));
    }
    state.edit(&app, |doc| {
        let command = app_core::command::AddCutoutMarks::new(clip, at, points, keep);
        doc.execute(Box::new(command)).map(Some)
    })?;
    Ok(())
}

/// The most marks one brush stroke gives.
const MAX_STROKE_MARKS: usize = 8;

/// Removes all brush marks of an object cutout (`cutoutMarks`). Errors: `trackLocked`, `invalidEdit`
/// (an unknown clip, or no marks).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn clear_cutout_marks(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        let command = app_core::command::ClearCutoutMarks::new(clip);
        doc.execute(Box::new(command)).map(Some)
    })?;
    Ok(())
}

/// Renders the heavy parts of the open timeline for the preview now, ahead of automatic work and
/// also when `autoRenderCache` is off. Returns the job at once (kind `renderCache`, stage
/// `renderingPreview`): the one already at it, or a new one, which ends quickly when nothing is
/// heavy or missing. Editing the timeline cancels it. Not an undo step. Fails with `unavailable`
/// (no preview engine) or `busy` (the cache is being cleared). The job can end with `cacheFull`,
/// `diskFull`, `unavailable` (no encoder, GPU lost), `fileNotFound` or `io`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn render_preview_cache(state: State<'_, AppState>) -> Result<JobId, IpcError> {
    derived(&state)?.render_now()
}

/// Deletes the rendered parts of the open timeline and cancels the job that makes them. They are
/// not made automatically again until the next import or open. Not an undo step. Fails with
/// `unavailable` (no preview engine).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn clear_preview_cache(state: State<'_, AppState>) -> Result<(), IpcError> {
    let derived = std::sync::Arc::clone(derived(&state)?);
    tauri::async_runtime::spawn_blocking(move || derived.clear_segments()).await?;
    Ok(())
}

/// The heavy parts of the open timeline; later changes come as `renderCacheChanged`. Empty
/// without a preview engine.
#[tauri::command]
#[specta::specta]
pub fn get_render_cache(state: State<'_, AppState>) -> RenderCacheView {
    state
        .derived
        .as_ref()
        .map_or_else(RenderCacheView::default, |derived| derived.render_cache())
}

fn derived<'a>(
    state: &'a State<'_, AppState>,
) -> Result<&'a std::sync::Arc<crate::derived::Derived>, IpcError> {
    state
        .derived
        .as_ref()
        .filter(|_| state.preview.as_ref().is_some_and(|p| p.is_available()))
        .ok_or_else(|| IpcError::Unavailable("no preview engine".into()))
}

/// Removes media items from the project as one undo step (`removeMedia`), together with every
/// clip that uses them (the UI warns first when `MediaView.usedBy` is not 0). Main-track gaps
/// close and the clips over them follow; a canvas background showing a removed image goes back to
/// black. Fails with `invalidEdit` for an empty list, an id that is not in the project, or a clip
/// of the media on a locked track. Cached previews stay on disk, so undo shows them again at once.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn remove_media(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<MediaId>,
) -> Result<(), IpcError> {
    if ids.is_empty() {
        return Err(IpcError::InvalidEdit("no media to remove".into()));
    }
    let mut commands: Vec<Box<dyn Command>> = ids
        .iter()
        .map(|&id| Box::new(RemoveClipsOfMedia::new(id)) as Box<dyn Command>)
        .collect();
    commands.push(Box::new(RemoveMedia::new(ids)));
    let batch = Batch::new(HistoryLabel::RemoveMedia, commands);
    state.edit(&app, |doc| doc.execute(Box::new(batch)).map(Some))?;
    Ok(())
}

/// Points media `id` at the file at `path` (absolute), e.g. after it was moved or renamed, and
/// returns the job id at once (stage `probing`). The file is fingerprinted and probed; the outcome
/// comes as `mediaJobReport` with one entry, then `jobFinished`:
/// - `relinked`: done, one undo step (`relinkMedia`);
/// - `fingerprintMismatch`: the file has other content and `allowMismatch` was `false`; nothing
///   changed. Ask the user and call again with `allowMismatch = true` to use it anyway (also the
///   way to accept a `changed` file as it is now);
/// - `failed` with `kindMismatch` (another kind, e.g. audio for a video) or an import error kind.
///
/// Fails with `invalidEdit` for an id that is not in the project.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn relink_media(
    state: State<'_, AppState>,
    id: MediaId,
    path: String,
    allow_mismatch: bool,
) -> Result<JobId, IpcError> {
    ensure_media(&state, id)?;
    Ok(relink::start_one(
        &state.jobs,
        id,
        PathBuf::from(path),
        allow_mismatch,
    ))
}

/// Searches `folder` (absolute, recursively) for every media item whose file is missing and
/// relinks all it finds as one undo step (`relinkMedia`). Matches by content only (same file
/// name tried first); a file with the right name but other content is never taken. Returns the job
/// id at once (stage `searchingFolder`); `mediaJobReport` lists each missing item in project
/// order as `relinked` (with its new path) or `notFound` (with its old path), then `jobFinished`,
/// which fails with `fileNotFound` or `io` when the folder cannot be read.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn relink_media_folder(state: State<'_, AppState>, folder: String) -> Result<JobId, IpcError> {
    if folder.is_empty() {
        return Err(IpcError::InvalidEdit("no folder to search".into()));
    }
    Ok(relink::start_folder(&state.jobs, PathBuf::from(folder)))
}

fn ensure_media(state: &AppState, id: MediaId) -> Result<(), IpcError> {
    if state.snapshot().media.iter().any(|m| m.id == id) {
        Ok(())
    } else {
        Err(IpcError::InvalidEdit(format!(
            "media {id} is not in the project"
        )))
    }
}

/// Opens the file manager (Explorer) at the media file's folder with the file selected. By id, so
/// the webview never hands a path to the shell. Fails with `invalidEdit` for an unknown id and
/// `fileNotFound` when the file is gone.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn reveal_media(state: State<'_, AppState>, id: MediaId) -> Result<(), IpcError> {
    let project = state.snapshot();
    let asset = project
        .media
        .iter()
        .find(|m| m.id == id)
        .ok_or_else(|| IpcError::InvalidEdit(format!("media {id} is not in the project")))?;
    let path = PathBuf::from(&asset.path.absolute);
    tauri::async_runtime::spawn_blocking(move || {
        if !path.exists() {
            return Err(IpcError::FileNotFound(format!(
                "{} does not exist",
                path.display()
            )));
        }
        tauri_plugin_opener::reveal_item_in_dir(&path).map_err(|err| {
            IpcError::Unavailable(format!("cannot reveal {}: {err}", path.display()))
        })
    })
    .await?
}

/// The project path passed on the command line at startup (a double-clicked project file), once;
/// later calls return `None`. Call after the first project state, before the recovery check.
#[tauri::command]
#[specta::specta]
pub fn take_launch_path(launch: State<'_, crate::launch::LaunchFile>) -> Option<String> {
    launch
        .take()
        .map(|path| path.to_string_lossy().into_owned())
}

/// The preferences in effect (read at startup).
#[tauri::command]
#[specta::specta]
pub fn get_preferences(state: State<'_, AppState>) -> Preferences {
    state.preferences().get()
}

/// The local MCP connector: whether the user enabled it and whether the bridge is listening
/// (design `mcp-server.md` §6.1). Off by default; `mcp.json` keeps the choice.
#[tauri::command]
#[specta::specta]
pub fn get_mcp_status(mcp: State<'_, crate::mcp::McpState>) -> McpStatus {
    mcp.status()
}

/// Turns the local MCP connector on (starts the authenticated local bridge) or off, writes
/// `mcp.json` and emits `mcp-status-changed`. Errors: `io` when the file cannot be written,
/// `unavailable` when the bridge cannot listen (the status then carries the reason).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_mcp_enabled(
    app: AppHandle,
    mcp: State<'_, crate::mcp::McpState>,
    enabled: bool,
) -> Result<McpStatus, IpcError> {
    mcp.set_enabled(&app, enabled)
}

/// Ready-to-paste MCP client configurations for Claude Desktop, Claude Code, Codex and
/// Antigravity, all launching this installation (`cutframe --mcp`).
#[tauri::command]
#[specta::specta]
pub fn get_mcp_client_configs(mcp: State<'_, crate::mcp::McpState>) -> McpClientConfigs {
    mcp.client_configs()
}

/// Downloads the Claude Desktop extension (`.mcpb`) of this version from the GitHub release into
/// the Downloads folder and opens it in Claude Desktop, which asks before installing. Without
/// Claude Desktop the file is shown in the file manager (`opened: false`). Errors: `network` when
/// the download fails or its checksum is wrong, `io` when the file cannot be written.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn install_claude_extension(app: AppHandle) -> Result<ClaudeExtension, IpcError> {
    let downloads = app.path().download_dir()?;
    crate::mcp::extension::install(&downloads).await
}

/// The AI clients that connect with one click, and which of them already start this installation.
/// Errors: `unavailable` when the home folder is unknown.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn get_ai_clients() -> Result<Vec<AiClientState>, IpcError> {
    crate::mcp::ai_clients()
}

/// Adds the `cutframe` MCP server to the client's own per-user configuration file and keeps
/// everything else in it. Errors: `invalidClientConfig` when the file cannot be parsed (it is left
/// alone), `io` when it cannot be read or written.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn connect_ai_client(client: AiClient) -> Result<AiClientState, IpcError> {
    crate::mcp::connect_ai_client(client)
}

/// Validates and replaces all preferences, writes the file, applies them (autosave interval, cache
/// folder, proxies, the limit of the video cache) and returns what is now in effect. Fails with `invalidEdit` (the message names the
/// field) when a value is out of range or `schemaVersion` is not current, and with `io` when the
/// file or the cache folder cannot be written; then nothing changes. Not an undo step.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn set_preferences(
    state: State<'_, AppState>,
    preferences: Preferences,
) -> Result<Preferences, IpcError> {
    if preferences.schema_version != CURRENT_PREFERENCES_VERSION {
        return Err(invalid(PreferencesError::WrongVersion(
            preferences.schema_version,
        )));
    }
    preferences.validate().map_err(invalid)?;

    let store = state.preferences();
    let _writing = store.write_lock().lock().await;
    let root = preferences.cache_root(store.app_cache_dir());
    let (path, backup) = (store.path().to_owned(), store.backup_of_version());
    let (to_write, created) = (preferences.clone(), root.clone());
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::create_dir_all(&created)?;
        preferences::write(&path, &to_write, backup)
    })
    .await?
    .map_err(|err| IpcError::io(&err))?;

    let previous = store.replace(preferences.clone(), root.clone());
    if previous.cache_root(store.app_cache_dir()) != root {
        // Previews move to the new folder at once; the old one is left alone (it regenerates).
        state.previews.set_cache_root(&root);
    }
    if previous.autosave_interval != preferences.autosave_interval {
        state.set_autosave_interval(preferences.autosave_duration());
    }
    if let Some(derived) = &state.derived {
        let (derived, applied) = (std::sync::Arc::clone(derived), preferences.clone());
        tauri::async_runtime::spawn_blocking(move || derived.apply(&applied, &root)).await?;
    }
    Ok(preferences)
}

fn invalid(err: PreferencesError) -> IpcError {
    IpcError::InvalidEdit(err.to_string())
}

/// The effective cache folder and what it holds.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn get_cache_info(state: State<'_, AppState>) -> Result<CacheInfo, IpcError> {
    let root = state.preferences().cache_root();
    let stats = tauri::async_runtime::spawn_blocking({
        let root = root.clone();
        move || preferences::cache_info(&root)
    })
    .await?
    .map_err(|err| IpcError::io(&err))?;
    Ok(CacheInfo::new(&root, stats))
}

/// Deletes everything inside the cache folder (never the folder itself or anything outside it),
/// proxies included: their jobs are cancelled and the preview goes back to the originals first.
/// Automatic proxies are made again after the next import or open.
/// Returns the info after clearing.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn clear_cache(state: State<'_, AppState>) -> Result<CacheInfo, IpcError> {
    let store = state.preferences();
    let _changing = store.write_lock().lock().await;
    let root = store.cache_root();
    let stats = tauri::async_runtime::spawn_blocking({
        let root = root.clone();
        let derived = state.derived.clone();
        // It would go on writing into the folder that is being emptied.
        if let Some(cutouts) = &state.cutouts {
            cutouts.cancel();
        }
        move || {
            let delete = || {
                preferences::clear_cache(&root)?;
                preferences::cache_info(&root)
            };
            match derived {
                Some(derived) => derived.clear(delete),
                None => delete(),
            }
        }
    })
    .await?
    .map_err(|err| IpcError::io(&err))?;
    // Forget remembered failures and session state of the deleted previews.
    state.previews.set_cache_root(&root);
    Ok(CacheInfo::new(&root, stats))
}

/// Recent projects for the home screen, newest first, each with its file's modification time
/// (`modifiedMs: null` = missing). Never removes an entry; a missing or broken list is empty.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn list_recent_projects(
    state: State<'_, AppState>,
) -> Result<Vec<RecentProject>, IpcError> {
    let listed = with_recent(&state, |store, _| Ok(store.list())).await?;
    Ok(listed.into_iter().map(RecentProject::from).collect())
}

/// Removes `path` from the recent list (the file is not touched). An unknown path is fine.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn remove_recent_project(
    state: State<'_, AppState>,
    path: String,
) -> Result<(), IpcError> {
    with_recent(&state, move |store, _| {
        store.remove(&path).map_err(|err| IpcError::io(&err))
    })
    .await
}

/// Renames the recent project's file to `<name>.cutframe` in its folder (characters Windows
/// forbids become `_`) and sets the project name inside it to `name` (trimmed). Fails with
/// `invalidEdit` when the name is empty, a different file with that name exists, or `path` is not
/// a recent project or is the open one; with `fileNotFound` / `malformedProject` /
/// `projectTooNew` / `invalidProject` when the file cannot be opened; with `io` when the rename or
/// write fails (then nothing changed). Not an undo step.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn rename_project_file(
    state: State<'_, AppState>,
    path: String,
    name: String,
) -> Result<(), IpcError> {
    with_recent(&state, move |store, open| store.rename(&path, &name, open)).await
}

/// Copies the recent project to `<name>.cutframe` in its folder (`<name> (2).cutframe`, ... when
/// taken) as a new project called `name`, and puts the copy first in the recent list. The UI
/// passes the translated copy name. Errors as for `renameProjectFile`. Not an undo step.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn duplicate_project_file(
    state: State<'_, AppState>,
    path: String,
    name: String,
) -> Result<(), IpcError> {
    with_recent(&state, move |store, open| {
        store.duplicate(&path, &name, open).map(drop)
    })
    .await
}

/// Moves the recent project's file to the Recycle Bin (its `.v<n>.bak` backups stay) and removes
/// it from the list. Ask for confirmation first. Fails with `invalidEdit` when `path` is not a
/// recent project or is the open one, `fileNotFound` when the file is gone, and `io` when the
/// Recycle Bin refuses it (then the entry stays).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn trash_project_file(state: State<'_, AppState>, path: String) -> Result<(), IpcError> {
    with_recent(&state, move |store, open| {
        store.trash(&path, open, recent::move_to_trash)
    })
    .await
}

/// Opens Explorer at the recent project's folder with its file selected. Fails with
/// `invalidEdit` when `path` is not a recent project or is the open one, `fileNotFound` when the
/// file is gone and `unavailable` when the file manager cannot be started.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn reveal_project_file(state: State<'_, AppState>, path: String) -> Result<(), IpcError> {
    let file = with_recent(&state, move |store, open| store.existing_file(&path, open)).await?;
    tauri::async_runtime::spawn_blocking(move || {
        tauri_plugin_opener::reveal_item_in_dir(&file).map_err(|err| {
            IpcError::Unavailable(format!("cannot reveal {}: {err}", file.display()))
        })
    })
    .await?
}

/// Runs `action` on the recent list off the main thread, holding the recent lock, with the open
/// project's file for the guards.
async fn with_recent<T: Send + 'static>(
    state: &AppState,
    action: impl FnOnce(&RecentStore, Option<&Path>) -> Result<T, IpcError> + Send + 'static,
) -> Result<T, IpcError> {
    let _changing = state.recent_lock().lock().await;
    let store = state.recent().clone();
    let open = state.open_file();
    tauri::async_runtime::spawn_blocking(move || action(&store, open.as_deref())).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_info_serializes_the_about_dialog_fields() {
        let ffmpeg = engine::media::FfmpegInfo::linked();
        let info = about_info(&ffmpeg, Some(Path::new("logs")));
        let json = serde_json::to_value(&info).unwrap();
        let mut keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "buildProfile",
                "commit",
                "ffmpegLicense",
                "ffmpegVersion",
                "logDir",
                "version"
            ]
        );
        assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(
            json["buildProfile"],
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            }
        );
        assert_eq!(json["logDir"], "logs");
        assert_eq!(json["ffmpegVersion"], ffmpeg.version.as_str());
        assert!(!info.ffmpeg_version.is_empty());
        if let Some(commit) = &info.commit {
            assert!(
                commit.len() >= 7 && commit.chars().all(|c| c.is_ascii_hexdigit()),
                "{commit}"
            );
        }
        assert_eq!(about_info(&ffmpeg, None).log_dir, None);
    }

    #[test]
    fn still_durations_snap_to_the_nearest_frame() {
        let rate = FrameRate::FPS_30;
        let frame = rate.frame_duration();
        assert_eq!(
            still_duration(Time::from_seconds(5), rate),
            Time::from_seconds(5)
        );
        assert_eq!(
            still_duration(Time::from_seconds(5), FrameRate::NTSC_30),
            Time::from_frames(150, FrameRate::NTSC_30),
            "5 s is 149.85 frames at 29.97 fps"
        );
        assert_eq!(
            still_duration(frame + Time(frame.flicks() / 2), rate),
            Time(frame.flicks() * 2)
        );
        assert_eq!(still_duration(Time(1), rate), frame, "at least one frame");
    }

    /// A project with a video clip (with sound) on the main track and a colour card after it.
    fn with_video() -> (Document, ClipId) {
        let mut project = Project::new("Edit");
        project.media.push(app_core::media::samples::video(1));
        let add = AddClips::new(
            vec![NewClipSource::Media {
                media: project.media[0].id,
            }],
            Placement::Append,
        );
        let id = add.clip_ids()[0];
        let mut doc = Document::new(project);
        doc.execute(Box::new(add)).unwrap();
        (doc, id)
    }

    fn speed_edit(doc: &mut Document, id: ClipId, percent: u16, phase: EditPhase) -> Option<()> {
        let command = SetClipSpeed::new(vec![id], Speed::new(percent).unwrap());
        let changes = command.changes(&doc.committed()).unwrap();
        edit_if_changed(doc, phase, changes, Box::new(command)).unwrap()
    }

    /// A title added at 0 by `add_clips` with `overlay`, as the `T` key does.
    fn with_title() -> (Document, ClipId) {
        let mut doc = Document::new(Project::new("Text"));
        let add = AddClips::new(
            vec![NewClipSource::Text {
                content: "Your text".into(),
                style: None,
            }],
            Placement::Overlay { at: Time::ZERO },
        );
        let id = add.clip_ids()[0];
        doc.execute(Box::new(add)).unwrap();
        assert_eq!(doc.undo_label(), Some(HistoryLabel::AddText));
        (doc, id)
    }

    fn text_edit(doc: &mut Document, id: ClipId, content: &str, phase: EditPhase) -> Option<()> {
        let command = SetText::new(id, content);
        let changes = command.changes(&doc.committed()).unwrap();
        edit_if_changed(doc, phase, changes, Box::new(command)).unwrap()
    }

    #[test]
    fn a_typing_session_is_one_set_text_entry_and_typing_back_records_nothing() {
        let (mut doc, id) = with_title();
        let entries = doc.history_len();
        for typed in ["H", "He", "Hey"] {
            text_edit(&mut doc, id, typed, EditPhase::Update);
        }
        text_edit(&mut doc, id, "Hey", EditPhase::Commit);
        assert_eq!(doc.history_len(), entries + 1);
        assert_eq!(doc.undo_label(), Some(HistoryLabel::SetText));
        // Typing and deleting back to the committed text: no entry.
        text_edit(&mut doc, id, "Hey!", EditPhase::Update);
        text_edit(&mut doc, id, "Hey", EditPhase::Commit);
        assert_eq!(doc.history_len(), entries + 1);
        // A style value the title already has records nothing either.
        let size = SetTextStyle::new(
            vec![id],
            TextStyleValue::Size(app_core::TextStyle::default().size),
        );
        assert_eq!(size.changes(&doc.committed()), Ok(false));
    }

    #[test]
    fn font_views_serialize_in_camel_case() {
        let family = engine::text::FontFamily {
            family: "Noto Sans".into(),
            origin: engine::text::FontOrigin::Bundled,
            styles: vec![engine::text::FontStyle {
                weight: 700,
                italic: true,
            }],
        };
        assert_eq!(
            serde_json::to_value(FontFamilyInfo::from_engine(&family)).unwrap(),
            serde_json::json!({
                "family": "Noto Sans", "source": "bundled",
                "styles": [{ "weight": 700, "italic": true }]
            })
        );
        let report = engine::text::ImportReport {
            families: vec!["X".into()],
            rejected: vec![(PathBuf::from("a.txt"), engine::text::RejectReason::NotAFont)],
        };
        assert_eq!(
            serde_json::to_value(FontImport::from_engine(report)).unwrap(),
            serde_json::json!({
                "families": ["X"],
                "rejected": [{ "path": "a.txt", "reason": "notAFont" }]
            })
        );
    }

    #[test]
    fn an_unchanged_value_records_nothing_and_a_drag_back_closes_the_gesture() {
        let (mut doc, id) = with_video();
        let entries = doc.history_len();
        // A commit of the value the clip has: no entry, no change.
        assert_eq!(speed_edit(&mut doc, id, 100, EditPhase::Commit), None);
        assert_eq!(doc.history_len(), entries);

        // A drag that ends where it started: the gesture closes without an entry.
        let base = doc.snapshot();
        assert_eq!(speed_edit(&mut doc, id, 200, EditPhase::Update), Some(()));
        assert_ne!(doc.project(), &*base);
        assert_eq!(speed_edit(&mut doc, id, 100, EditPhase::Update), Some(()));
        assert_eq!(doc.project(), &*base, "the update shows the base value");
        assert!(doc.has_gesture());
        assert_eq!(speed_edit(&mut doc, id, 100, EditPhase::Commit), Some(()));
        assert!(!doc.has_gesture());
        assert_eq!(doc.history_len(), entries);
        assert_eq!(doc.project(), &*base);

        // A real change is one entry.
        assert_eq!(speed_edit(&mut doc, id, 200, EditPhase::Update), Some(()));
        assert_eq!(speed_edit(&mut doc, id, 250, EditPhase::Commit), Some(()));
        assert_eq!(doc.history_len(), entries + 1);
        assert_eq!(doc.undo_label(), Some(HistoryLabel::SetClipSpeed));

        // An unchanged property while another kind of gesture is open is a mismatch.
        assert_eq!(speed_edit(&mut doc, id, 300, EditPhase::Update), Some(()));
        let property = SetClipProperty::new(vec![id], PropertyValue::Volume(1.0));
        assert!(!property.changes(&doc.committed()).unwrap());
        assert!(matches!(
            edit_if_changed(&mut doc, EditPhase::Commit, false, Box::new(property)),
            Err(CommandError::GestureMismatch { .. })
        ));
    }

    #[test]
    fn freeze_frame_and_reverse_go_through_the_document() {
        let (mut doc, id) = with_video();
        let frame = doc.project().settings.frame_rate.frame_duration();
        let duration = still_duration(Time::from_seconds(5), doc.project().settings.frame_rate);
        let command = InsertFreezeFrame::new(None, Time(frame.flicks() * 30), duration);
        let freeze = command.clip_id();
        doc.execute(Box::new(command)).unwrap();
        let (_, clip) = doc.project().clip(freeze).unwrap();
        assert_eq!(
            (clip.start, clip.duration),
            (Time(frame.flicks() * 30), Time::from_seconds(5))
        );

        let command = SetClipReverse::new(vec![id], true);
        assert!(command.changes(doc.project()).unwrap());
        doc.execute(Box::new(command)).unwrap();
        assert!(doc.project().clip(id).unwrap().1.reversed());
        assert_eq!(
            IpcError::from(CommandError::PropertyNotApplicable),
            IpcError::InvalidEdit("the edit does not apply to these clips".into())
        );
        assert!(matches!(
            IpcError::from(CommandError::InvalidValue),
            IpcError::InvalidEdit(_)
        ));
    }

    /// Every fallible command logs its error (kind and message) at the IPC boundary, so the log
    /// file has the details behind every error toast (F0.08/F0.09).
    #[test]
    fn every_fallible_command_logs_its_error() {
        let source = include_str!("commands.rs");
        let mut missing = Vec::new();
        for block in source.split("#[tauri::command]\n").skip(1) {
            let signature = &block[..block.find('{').unwrap()];
            let name = signature
                .split("fn ")
                .nth(1)
                .and_then(|rest| rest.split('(').next())
                .unwrap_or("?");
            if signature.contains("-> Result<")
                && !signature.contains("#[tracing::instrument(skip_all, err(Debug, level = ")
            {
                missing.push(name.to_owned());
            }
        }
        assert!(
            missing.is_empty(),
            "add #[tracing::instrument(skip_all, err(Debug, level = \"warn\"))] to: {missing:?}"
        );
    }
}

/// Asks the update server for a newer release (F0.12) and holds it for `installUpdate`. `null`
/// means up to date. While a download runs or waits for `restartApp`, answers with that update
/// without asking the server. Fails with `unavailable` when checks are off (debug build without
/// `CUTFRAME_UPDATER=1`, no updater key configured) or the server cannot be reached; call it on
/// startup and stay quiet on failure.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn check_for_update(app: AppHandle) -> Result<Option<UpdateInfo>, IpcError> {
    updater::check(&app).await
}

/// Starts downloading the update the last `checkForUpdate` found and returns at once; progress
/// and the end come as `updateProgress`. A second call during the download does nothing; after
/// `ready` it sends `ready` again. Fails with `internal` when no update was found.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn install_update(app: AppHandle) -> Result<(), IpcError> {
    updater::install(&app)
}

/// Closes the app without asking and starts it again: with a `ready` update, the update is
/// installed in between (Windows: the installer runs passive, no admin, and starts the new
/// version; macOS: the app bundle is replaced in place, then the app restarts). Call it after the
/// unsaved-changes prompt (Save succeeded, or Don't save), like `confirmClose`. Returns only on
/// failure: the update stays ready (`updateRejected`, `updateNotWritable` on macOS, `io`,
/// `internal`; `unavailable` on other platforms).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn restart_app(app: AppHandle) -> Result<(), IpcError> {
    updater::restart(app).await
}

/// The export encoders of this machine (export.md §4.4). The first call of a session starts a
/// short probe job (stage `probingEncoders`, 1-3 s of test encodes) and returns `probed: false`
/// with no encoders; `exportCapabilitiesChanged` brings the result. Later calls return the
/// cached result. Never blocks: call it when the export dialog opens.
#[tauri::command]
#[specta::specta]
pub fn get_export_capabilities(state: State<'_, AppState>) -> ExportCapabilities {
    state.encoder_probe.capabilities(&state.jobs)
}

/// The plan and every issue of an export with `settings` (export.md §6): size, frame rate,
/// duration, frame count, bitrates, estimated size, free space, the encoder automatic selection
/// tries first, and `issues` (blocking ones make `canStart` false; `fileExists` needs
/// `overwrite`). Checks the file system off the main thread and never changes the project.
/// For a video, starts the session's encoder probe if `getExportCapabilities` did not; until it
/// finished, `encoder` is `None` and `codecUnavailable` is not reported. Audio and stills need
/// no probe; which fields apply per target is in `ExportCheck`'s table. Errors: `invalidEdit`
/// for a frame rate or custom bitrate outside the allowed values, or a still time outside
/// ±2^53 flicks.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn check_export(
    state: State<'_, AppState>,
    settings: ExportSettings,
) -> Result<ExportCheck, IpcError> {
    export::check_session(&state, settings).await
}

/// Starts exporting the current project with `settings` and returns the job id at once
/// (export.md §5, §6). The export renders the snapshot of this moment: later edits do not
/// change it. Progress arrives as `jobProgress` (stages `exportPreparing`, `exportEncoding` with
/// progress = steps done / steps: video frames, audio encoder blocks, or 1 for a still,
/// `exportFinalizing`), then `exportReport` and `jobFinished`; `cancelJob` stops it and deletes
/// the unfinished file. A still is a short job that may run alongside a video or audio export.
/// Errors: `busy` (a video or audio export is running; never for a still), `fileExists` (the
/// target exists and `overwrite` is false), `invalidEdit` (bad settings or a blocking issue of
/// `checkExport`), `unavailable` (no GPU, for video and stills).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_export(
    state: State<'_, AppState>,
    settings: ExportSettings,
    overwrite: bool,
) -> Result<JobId, IpcError> {
    export::start_session(&state, settings, overwrite).await
}

/// Looks for the frames that make the best cover (F4.21, design `auto-enhance-cover.md` §3) in the
/// whole project or in `range` of it (clamped to the timeline): sharp ones, with a face if there
/// is one, well lit and colourful, never a black or blurred one. A search still running is
/// cancelled. Stage `choosingCover`; then `coverSuggestionReport` (success only) and
/// `job-finished`. The project does not change: a suggestion's `time` goes into the export's
/// `cover`.
///
/// Errors (immediate): `unavailable` (no GPU), `invalidEdit` (an empty timeline or range).
/// `job-finished` can carry `unavailable` (media offline in every frame).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn suggest_covers(
    state: State<'_, AppState>,
    range: Option<ExportRange>,
) -> Result<JobId, IpcError> {
    let gpu = state
        .preview
        .as_ref()
        .filter(|preview| preview.is_available())
        .and_then(|preview| preview.gpu())
        .ok_or_else(|| IpcError::Unavailable("no GPU to render covers".into()))?;
    let env = crate::cover_suggestion::Env {
        gpu,
        fonts: state.fonts.handle.clone(),
        catalog: std::sync::Arc::clone(&state.effects),
        luts: state.luts.clone(),
        mattes: state.mattes.clone(),
        load: std::sync::Arc::new(crate::face_blur::load_yunet),
    };
    let (project, _) = state.root_at_revision();
    state
        .cover_suggestions
        .start(&state.jobs, env, project, range)
}

/// Opens Explorer at a file this session exported, with the file selected (the export done
/// toast's *Show in folder*). `path` is `exportReport`'s `done.path`. Errors: `invalidEdit` when
/// no export of this session produced `path` (the webview cannot reveal other files),
/// `fileNotFound` when the file is gone, `unavailable` when the file manager cannot be started.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn reveal_exported_file(
    state: State<'_, AppState>,
    path: String,
) -> Result<(), IpcError> {
    let files = std::sync::Arc::clone(&state.exported_files);
    tauri::async_runtime::spawn_blocking(move || {
        files.open_with(&path, &export::files::reveal_in_folder)
    })
    .await?
}

/// Opens a file this session exported with the default app for its type (the export done
/// toast's *Play*: the video or audio player, the image viewer). Errors as
/// `revealExportedFile`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn open_exported_file(state: State<'_, AppState>, path: String) -> Result<(), IpcError> {
    let files = std::sync::Arc::clone(&state.exported_files);
    tauri::async_runtime::spawn_blocking(move || {
        files.open_with(&path, &export::files::open_with_default_app)
    })
    .await?
}

// ---- Captions (task 0710, design `captions.md` §4) --------------------------------------------

/// The speech-model folder in app data.
fn speech_models(app: &AppHandle) -> Result<ModelStore, IpcError> {
    Ok(ModelStore::new(
        app.path().app_data_dir()?.join(captions::MODELS_DIR),
    ))
}

/// The speech models of auto captions and whether each is downloaded (and how much of an
/// interrupted download is on disk).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn list_speech_models(app: AppHandle) -> Result<Vec<SpeechModelInfo>, IpcError> {
    let store = speech_models(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        [SpeechModel::Accurate, SpeechModel::Fast]
            .into_iter()
            .map(|model| {
                let kind = speech::ModelKind::from(model);
                let on_disk = store.state(kind);
                SpeechModelInfo {
                    model,
                    bytes: kind.file().bytes.to_string(),
                    downloaded: on_disk.downloaded,
                    partial_bytes: on_disk.partial.map(|n| n.to_string()),
                }
            })
            .collect()
    })
    .await
    .map_err(|err| IpcError::Internal(err.to_string()))
}

/// Deletes a downloaded speech model and its partial download.
///
/// Errors: `busy` (a transcription runs), `io`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn delete_speech_model(
    app: AppHandle,
    state: State<'_, AppState>,
    model: SpeechModel,
) -> Result<(), IpcError> {
    if state.transcription.running().is_some() {
        return Err(IpcError::Busy("a transcription is running".into()));
    }
    let store = speech_models(&app)?;
    tauri::async_runtime::spawn_blocking(move || store.delete(model.into()))
        .await
        .map_err(|err| IpcError::Internal(err.to_string()))?
        .map_err(|err| IpcError::io(&err))
}

/// Transcribes the whole timeline's sound (the current snapshot) into a new caption track and
/// returns the job id at once. Progress: `jobProgress` with stages `downloadingModel` (bytes),
/// `extractingAudio` (samples), `transcribing` (whisper's percentage); then `transcriptionReport`
/// (success only) and `jobFinished`. The track is added as one undo step (`addCaptions`) once no
/// gesture is open. Cancel with `cancelJob`; quitting cancels it too.
///
/// Errors (immediate): `busy` (one runs), `invalidEdit` (nothing audible, timeline longer than
/// 60 min, unknown language code, settings out of range), `unavailable` (model missing and
/// `allowDownload` false; CPU without AVX2/FMA). Job results: `cancelled` (also when the project
/// was closed or replaced meanwhile: nothing is added), `network` (download failed; starting again
/// resumes it), `modelRejected` (size or SHA-256 mismatch; the file was deleted), `io`,
/// `internal`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_transcription(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: TranscriptionSettings,
) -> Result<JobId, IpcError> {
    let env = TranscriptionEnv {
        slot: std::sync::Arc::clone(&state.transcription),
        models: speech_models(&app)?,
        load: std::sync::Arc::new(captions::load_whisper),
        url: None,
        cpu_supported: speech::cpu_supported(),
    };
    let request = captions::Request {
        model: settings.model.into(),
        language: settings.language,
        style: settings.style,
        position_y: settings.position_y,
        max_chars: settings.max_chars,
        allow_download: settings.allow_download,
        keep_fillers: settings.keep_fillers,
    };
    captions::start(&state.jobs, env, state.open_timeline(), request)
}

/// The video and audio tracks with sound that can be searched for speech, in track order; one of
/// them is the default. With `forcesMain`, cutting along the track always cuts the main track.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all)]
pub fn get_speech_tracks(state: State<'_, AppState>) -> Vec<SpeechTrack> {
    app_core::silence::speech_tracks(&state.snapshot())
}

/// Cuts the time of `words` (of one caption track) out of `speech_track` and every track linked to
/// it, and with `cut_main` out of the main track too, and removes the words from their captions,
/// as one undoable edit (`cutWords`, or `removeFillerWords` with `fillers`). Neighbouring words
/// are cut together with the pause between them. What follows moves up.
///
/// Errors: `trackLocked`, `invalidEdit` (no words, an unknown word or track, words of several
/// caption tracks, nothing would be left).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn cut_words(
    app: AppHandle,
    state: State<'_, AppState>,
    words: Vec<WordRef>,
    speech_track: TrackId,
    cut_main: bool,
    fillers: bool,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        let project = doc.project();
        let ranges = app_core::transcript::word_ranges(project, &words)?;
        let mut tracks = vec![speech_track];
        if cut_main {
            tracks.push(project.main_track);
        }
        let kind = if fillers {
            CutKind::Fillers
        } else {
            CutKind::Words
        };
        doc.execute(Box::new(RemoveTimeRanges::new(ranges, tracks, words, kind)))
            .map(Some)
    })?;
    Ok(())
}

/// The filler words and phrases in the captions of `track`, in time order: sounds ("yyy", "um")
/// that carry no meaning, and phrases ("znaczy", "you know") that may. Cut them with
/// [`cut_words`].
///
/// Errors: `invalidEdit` (unknown track, not a caption track).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn find_filler_words(
    state: State<'_, AppState>,
    track: TrackId,
    language: FillerLanguage,
) -> Result<Vec<FillerMatch>, IpcError> {
    let project = state.snapshot();
    let track = project
        .track(track)
        .filter(|track| track.kind == TrackKind::Caption)
        .ok_or_else(|| IpcError::InvalidEdit("not a caption track".into()))?;
    Ok(app_core::fillers::find_fillers(track, language))
}

/// Measures the loudness of the speech of `track` (its audible clips and the ones linked to them)
/// in the open timeline, for [`detect_silences`] and [`remove_silences`]; returns the job id at
/// once. Progress: `jobProgress` with stage `analysingSpeech` (samples done / samples); then
/// `silenceAnalysisReport` (success only, with a suggested threshold) and `jobFinished`. The
/// result replaces the previous one. Cancel with `cancelJob`; quitting cancels it too.
///
/// Errors (immediate): `busy` (one runs), `invalidEdit` (nothing to hear on the track, timeline
/// longer than 60 min). Job results: `cancelled`, `internal`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn start_silence_analysis(
    state: State<'_, AppState>,
    track: TrackId,
) -> Result<JobId, IpcError> {
    state
        .silence
        .start(&state.jobs, state.open_timeline(), track)
}

/// The pauses of the analysed track with `settings`, sorted, on whole frames. Fast enough to call
/// on every slider step (once per animation frame).
///
/// Errors: `stale` (no analysis of the open timeline, or its sound was edited since),
/// `invalidEdit` (threshold outside -80..=-10 dB, minimum outside 100 ms..=10 s, padding outside
/// 0..=1 s).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn detect_silences(
    state: State<'_, AppState>,
    settings: SilenceSettings,
) -> Result<Vec<TimeRange>, IpcError> {
    state.silence.detect(&state.open_timeline(), &settings)
}

/// Cuts `ranges` (from [`detect_silences`]) out of the analysed track and every track linked to
/// it, and with `cut_main` out of the main track too, as one undoable edit (`removeSilences`).
/// What follows moves up; captions and other clips keep their place over the kept parts.
///
/// Errors: `stale` (see [`detect_silences`]), `trackLocked`, `invalidEdit` (no range, an empty
/// range, nothing would be left).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn remove_silences(
    app: AppHandle,
    state: State<'_, AppState>,
    ranges: Vec<TimeRange>,
    cut_main: bool,
) -> Result<(), IpcError> {
    // Checked under the document lock, so nothing can be edited in between.
    let removed = state.edit(&app, |doc| {
        let path = doc.open_path().to_vec();
        let command = state
            .silence
            .removal(doc.project(), &path, ranges, cut_main);
        match command {
            Some(command) => doc.execute(Box::new(command)).map(Some),
            None => Ok(None),
        }
    })?;
    removed.ok_or_else(crate::silence::stale)
}

/// Finds the beats of the music of `clip` and writes them as its beat markers, in place of the ones
/// it had, as one undoable edit (`detectBeats`); returns the job id at once. Progress:
/// `jobProgress` with stage `detectingBeats` (samples done / samples); then `beatDetectionReport`
/// (success only; without a steady beat it says 0 and nothing changed) and `jobFinished`. Cancel
/// with `cancelJob`; quitting cancels it too.
///
/// Errors (immediate): `busy` (one runs), `trackLocked`, `invalidEdit` (unknown clip, no sound,
/// longer than 60 min). Job results: `cancelled`, `stale` (the clip was trimmed, retimed or
/// deleted meanwhile), `trackLocked`, `internal`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn start_beat_detection(state: State<'_, AppState>, clip: ClipId) -> Result<JobId, IpcError> {
    crate::beats::start(&state.jobs, &state.beats, state.open_timeline(), clip)
}

/// Moves those of `clips` that can move to where their sound matches one that stays, as one undoable
/// edit (`syncByAudio`); returns the job id at once. Clips on the main track and on locked tracks
/// stay, or without any the longest one; linked clips move along. A clip that would begin before the
/// timeline loses that beginning, and one without room on its track goes to another track.
/// Progress: `jobProgress` with stage `comparingSounds` (samples done / samples); then
/// `audioSyncReport` (success only, also when nothing matched) and `jobFinished`. Cancel with
/// `cancelJob`; quitting cancels it too.
///
/// Errors (immediate): `busy` (one runs), `invalidEdit` (unknown clip; fewer than two clips with
/// sound that are not linked to each other; none that may move; a clip longer than 3 h). Job
/// results: `cancelled`, `stale` (a clip was trimmed, retimed or deleted meanwhile),
/// `trackLocked`, `internal`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn start_audio_sync(state: State<'_, AppState>, clips: Vec<ClipId>) -> Result<JobId, IpcError> {
    crate::audio_sync::start(
        &state.jobs,
        &state.audio_sync,
        state.open_timeline(),
        &clips,
    )
}

/// Removes the beat markers of `clip`, detected or tapped, as one undoable edit (`clearBeats`).
/// Errors: `trackLocked`, `invalidEdit` (unknown clip, no beat markers).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn clear_beats(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(SetBeatMarkers::new(clip, &[])))
            .map(Some)
    })?;
    Ok(())
}

/// Cuts the main track to the beat markers of `choice.track`, as one undoable edit (`cutToBeat`):
/// `shorten` ends every clip on a beat and closes up, `split` splits the clips at the beats. The music stays where it is; other clips
/// follow the main track as after a trim.
///
/// Errors: `trackLocked`, `invalidEdit` (unknown track, `every` outside 1..=64 or `offset` not
/// below it, no beats, every cut on a beat already, `shorten` with music on the main track or
/// linked to it).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn cut_to_beats(
    app: AppHandle,
    state: State<'_, AppState>,
    choice: BeatChoice,
    mode: BeatCutMode,
) -> Result<BeatCutReport, IpcError> {
    let report = state.edit(&app, |doc| {
        let (command, report) = app_core::command::cut_to_beats(doc.project(), &choice, mode)?;
        doc.execute(command)?;
        Ok(Some(report))
    })?;
    Ok(report.unwrap_or_default())
}

/// The installed voices that can read texts aloud; empty when there is none, also on a system
/// without speech synthesis.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn list_voices() -> Result<Vec<VoiceInfo>, IpcError> {
    tauri::async_runtime::spawn_blocking(crate::tts::voices)
        .await
        .map_err(|err| IpcError::Internal(err.to_string()))
}

/// Reads the texts of `clips` (titles and captions; other clips are ignored) aloud with `voice`
/// (an id from `listVoices`) at `rate` times its own speed, and adds the sound as audio clips
/// that start with their texts, on new `Speech N` tracks, as one undoable edit (`textToSpeech`);
/// returns the job id at once. Progress: `jobProgress` with stage `synthesisingSpeech` (distinct
/// texts done / texts); then `textToSpeechReport` (success only) and `jobFinished`. The files go
/// next to the project, or to Music for one never saved. A second run queues. Cancel with
/// `cancelJob`.
///
/// Errors (immediate): `invalidEdit` (no text clip, only blank texts, more than 2 000 clips, rate
/// outside 0.5..=2), `unavailable` (unknown voice, no voices). Job results: `cancelled` (also when
/// the project was replaced or every text deleted meanwhile), `io`, `unavailable`, `internal`;
/// then nothing is added and no file stays.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_text_to_speech(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    voice: String,
    rate: f32,
) -> Result<JobId, IpcError> {
    let voices = list_voices().await?;
    crate::tts::start(
        &state.jobs,
        std::sync::Arc::new(crate::tts::installed),
        state.open_timeline(),
        crate::generated_media::Locations::of(&app)?,
        &voices,
        crate::tts::Request { clips, voice, rate },
    )
}

/// Finds the faces in `request.clip`, tracks them and adds one tracked `privacy-blur` per face
/// (centre, width, height keyframed; intensity held at 0 where the face is gone) as one undoable
/// edit (`blurFaces`); returns the job id at once. Progress: `jobProgress` with stage
/// `detectingFaces` (analysed frames / frames to analyse; cached frames count as done at once).
/// Then `faceBlurReport` (success only, also when no face was found: `effects` empty, nothing
/// added) and `jobFinished`. Cancel with `cancelJob`; quitting cancels it too. Detections are
/// cached per media file, so a re-run is near-instant.
///
/// Errors (immediate): `busy` (a face analysis runs), `invalidEdit` (unknown clip, not a video or
/// image clip, strength outside 0.005..=0.15), `trackLocked`, `unavailable` (media offline,
/// `privacy-blur` not installed or without the expected params, source range over 60 minutes).
/// Job results: `cancelled` (also when the project was closed or replaced meanwhile), `unavailable`
/// / `io` (decoding failed), `invalidEdit` (the clip was deleted or became unsuitable meanwhile),
/// `trackLocked`, `internal` (the face model failed).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_face_blur(
    state: State<'_, AppState>,
    request: FaceBlurRequest,
) -> Result<JobId, IpcError> {
    let env = face_blur_env(&state)?;
    let request = crate::face_blur::Request {
        clip: request.clip,
        action: crate::face_blur::Action::Blur {
            mode: request.mode,
            strength: request.strength,
        },
    };
    crate::face_blur::start(&state.jobs, env, state.open_timeline(), request)
}

/// Finds the faces in `clip` and stores each as a tracked region of kind `face` (one undoable
/// edit, `findFaces`) for the user to choose from; nothing is blurred. Returns the job id at once.
/// A face stored before is kept as it is (its track may grow). Progress as `startFaceBlur`; then
/// `facesFoundReport` (success only, also when no face was found) and `jobFinished`. Shares the
/// detections and the one-at-a-time slot of `startFaceBlur`.
///
/// Errors as `startFaceBlur`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_find_faces(state: State<'_, AppState>, clip: ClipId) -> Result<JobId, IpcError> {
    let request = crate::face_blur::Request {
        clip,
        action: crate::face_blur::Action::Find,
    };
    crate::face_blur::start(
        &state.jobs,
        face_blur_env(&state)?,
        state.open_timeline(),
        request,
    )
}

fn face_blur_env(state: &AppState) -> Result<crate::face_blur::FaceBlurEnv, IpcError> {
    Ok(crate::face_blur::FaceBlurEnv {
        slot: std::sync::Arc::clone(&state.face_blur),
        cache: state.previews.cache(),
        load: std::sync::Arc::new(crate::face_blur::load_yunet),
        effect: crate::face_blur::privacy_blur(&state.effects)?,
    })
}

/// Follows the box drawn on the frame at `request.at` through `request.clip`'s used source range
/// (both directions) and stores the result as one undoable edit (`trackObject`); returns the job
/// id at once. Progress: `jobProgress` with stage `trackingObject`; then `objectTrackingReport`
/// (success only, also when nothing was stored: `failure` set), then `jobFinished`. Cancel with
/// `cancelJob`; quitting cancels it too.
///
/// Errors (immediate): `busy` (a tracking job runs), `invalidEdit` (unknown clip; not a video
/// media clip; `at` outside the clip; box not finite, not inside 0..1 or smaller than 2 % per
/// side), `trackLocked`, `unavailable` (media offline; used range longer than 60 minutes).
/// Job results: `cancelled` (also when the project was closed or replaced meanwhile),
/// `unavailable` / `io` (decoding failed), `invalidEdit` (the clip was deleted or its media
/// changed meanwhile).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_object_tracking(
    state: State<'_, AppState>,
    request: ObjectTrackingRequest,
) -> Result<JobId, IpcError> {
    let request = crate::object_tracking::Request {
        clip: request.clip,
        at: request.at,
        center: request.center,
        size: request.size,
    };
    crate::object_tracking::start(
        &state.jobs,
        std::sync::Arc::clone(&state.object_tracking),
        state.open_timeline(),
        request,
    )
}

/// Takes a tracked object out of what `request.clip` shows and fills its place with the background, as
/// one undoable edit (`removeObject`); returns the job id at once. The new pixels are written to a file
/// next to the project's other generated media. Progress: `jobProgress` with stage `removingObject`;
/// then `objectRemovalReport` (success only), then `jobFinished`. Cancel with `cancelJob`; quitting
/// cancels it too. A second run for the same object replaces the first on the clip.
///
/// Errors (immediate): `busy` (a removal runs), `invalidEdit` (unknown clip; not a video media clip; an
/// object not inside the clip; margin outside 0..=1), `trackLocked`, `unavailable` (media offline; used
/// range longer than 10 minutes; video with transparency). Job results: `cancelled` (also when the
/// project was closed or replaced meanwhile), `stale` (the clip was deleted or shows another file),
/// `unavailable` / `io` (reading the video or writing the file failed), `internal`, `trackLocked`,
/// `invalidEdit` (too many removals).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_object_removal(
    app: AppHandle,
    state: State<'_, AppState>,
    request: ObjectRemovalRequest,
) -> Result<JobId, IpcError> {
    let request = crate::object_removal::Request {
        clip: request.clip,
        region: request.region,
        margin: request.margin,
    };
    crate::object_removal::start(
        &state.jobs,
        std::sync::Arc::clone(&state.object_removal),
        state.open_timeline(),
        crate::generated_media::Locations::of(&app)?,
        request,
    )
}

/// Shows `clip` without the object of a stored removal (`removeObject`), or with it again
/// (`restoreObject`). Errors: `invalidEdit` (unknown clip or removal, one of another media, as it is
/// already, more than 4 on the clip), `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn show_object_removal(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    removal: app_core::ObjectRemovalId,
    shown: bool,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        let command = app_core::command::ShowObjectRemoval::new(clip, removal, shown);
        doc.execute(Box::new(command)).map(Some)
    })?;
    Ok(())
}

/// Makes the video that `clip` shows twice as large, with a second to spare on both sides, and shows that
/// on the clip, as one undoable edit (`upscale`); returns the job id at once. The larger video is written
/// to a file next to the project's other generated media. It can take many times the clip's length, and
/// waits while something plays, is edited or exported. Progress: `jobProgress` with stage `upscaling`; then
/// `jobFinished`. Cancel with `cancelJob`; quitting cancels it too.
///
/// Errors (immediate): `busy` (an upscale runs), `invalidEdit` (unknown clip; not a video media clip),
/// `trackLocked`, `unavailable` (media offline; not eligible, see `MediaView.upscale`; used range longer
/// than 5 minutes), `diskFull`. Job results: `cancelled` (also when the project was closed or replaced
/// meanwhile), `stale` (the clip was deleted or shows another file), `unavailable` (no hardware GPU, no
/// encoder, the video cannot be read), `io`, `diskFull`, `trackLocked`, `internal`, `invalidEdit` (too
/// many enhanced versions).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_upscale(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
) -> Result<JobId, IpcError> {
    crate::upscale::start(
        &state.jobs,
        std::sync::Arc::clone(&state.upscale),
        std::sync::Arc::clone(&state.encoder_probe),
        crate::upscale::Setup::system(),
        state.open_timeline(),
        crate::generated_media::Locations::of(&app)?,
        clip,
    )
}

/// Shows the larger picture `upscale` on `clip` (`upscale`), or the original again (`showOriginal`).
/// Errors: `invalidEdit` (unknown clip or enhanced version, one of another media, as it is already),
/// `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn show_upscale(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    upscale: app_core::UpscaleId,
    shown: bool,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        let command = app_core::command::ShowUpscale::new(clip, upscale, shown);
        doc.execute(Box::new(command)).map(Some)
    })?;
    Ok(())
}

/// Takes all larger pictures of the video `media` out of the project, for all its clips
/// (`removeUpscale`). The files stay on the disk. Errors: `invalidEdit` (there is none), `trackLocked`
/// (a clip on a locked track shows one).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn remove_upscales(
    app: AppHandle,
    state: State<'_, AppState>,
    media: MediaId,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        let command = app_core::command::RemoveUpscales::new(media);
        doc.execute(Box::new(command)).map(Some)
    })?;
    Ok(())
}

// ---- Search by content (task 0960, design `content-search.md` §6) -----------------------------

/// The search models' folder in app data.
fn search_models(app: &AppHandle) -> Result<crate::content_search::ModelStore, IpcError> {
    Ok(crate::content_search::ModelStore::new(
        app.path()
            .app_data_dir()?
            .join(crate::content_search::MODELS_DIR),
    ))
}

/// Whether the search models are on this computer, and how much of the project's media can be
/// searched by what it shows.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn get_content_search_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ContentSearchStatus, IpcError> {
    let models = search_models(&app)?;
    let search = std::sync::Arc::clone(&state.content_search);
    let (project, cache) = (state.root_snapshot(), state.previews.cache());
    Ok(tauri::async_runtime::spawn_blocking(move || {
        search.status(&models, cache.as_deref(), &project)
    })
    .await?)
}

/// Looks through the project's videos and images that cannot be searched by content yet, also those
/// added meanwhile, and returns the job id at once. Progress: `jobProgress` with stages
/// `downloadingModel` (bytes, only while the models are missing) and `indexingContent`;
/// `contentIndexChanged` after each medium, then `jobFinished`. It pauses for playback, edits and
/// exports. Cancel with `cancelJob`: the next run goes on from there. Never changes the project.
///
/// Errors (immediate): `busy` (it runs already), `unavailable` (models missing and `allowDownload`
/// false). Job results: `cancelled`, `network` (starting again resumes the download),
/// `modelRejected` (size or SHA-256 mismatch; the file was deleted), `io`, `internal`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_content_indexing(
    app: AppHandle,
    state: State<'_, AppState>,
    allow_download: bool,
) -> Result<JobId, IpcError> {
    state.content_search.start(
        &state.jobs,
        search_models(&app)?,
        state.previews.cache(),
        allow_download,
    )
}

/// The moments of the project's media that show what `query` asks for, best first. Only what was
/// looked through so far is searched. Works offline.
///
/// Errors: `unavailable` (the models are not downloaded), `invalidEdit` (the picture to compare with
/// was not looked through), `internal`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn search_content(
    app: AppHandle,
    state: State<'_, AppState>,
    query: ContentQuery,
) -> Result<Vec<ContentMatch>, IpcError> {
    let models = search_models(&app)?;
    let search = std::sync::Arc::clone(&state.content_search);
    let (project, cache) = (state.root_snapshot(), state.previews.cache());
    tauri::async_runtime::spawn_blocking(move || {
        search.search(&models, cache.as_deref(), &project, &query)
    })
    .await?
}

/// Deletes the search models and their partial downloads. What was looked through is kept.
///
/// Errors: `busy` (the media is being looked through), `io`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn delete_content_models(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), IpcError> {
    let models = search_models(&app)?;
    let search = std::sync::Arc::clone(&state.content_search);
    tauri::async_runtime::spawn_blocking(move || search.delete_models(&models)).await?
}

/// Splits `clip` wherever its video cuts to another scene, as one undoable edit
/// (`splitAtSceneCuts`); returns the job id at once. Progress: `jobProgress` with stage
/// `detectingScenes`; then `sceneDetectionReport` (success only, also with no cut found: nothing
/// changed), then `jobFinished`. Cancel with `cancelJob`; quitting cancels it too.
///
/// Errors (immediate): `busy` (a scene detection runs), `invalidEdit` (unknown clip; not a video media
/// clip), `trackLocked`, `unavailable` (media offline; used range longer than 60 minutes). Job
/// results: `cancelled` (also when the project was closed or replaced meanwhile), `stale` (the clip
/// was trimmed, retimed or deleted meanwhile), `unavailable` / `io` (decoding failed),
/// `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_scene_detection(
    state: State<'_, AppState>,
    clip: ClipId,
) -> Result<JobId, IpcError> {
    crate::motion_analysis::start_scene_detection(
        &state.jobs,
        &state.motion,
        state.open_timeline(),
        clip,
    )
}

/// Measures the camera's motion in `clip` and steadies the picture (`stabilizeClip`, one undoable
/// edit); returns the job id at once. The motion is stored in the project, so other levels and small
/// trims need no new analysis (`ClipView.motionCovered`, `setStabilization`). Progress:
/// `jobProgress` with stage `analyzingMotion`; then `stabilizationReport` (success only), then
/// `jobFinished`. Cancel with `cancelJob`; quitting cancels it too.
///
/// Errors (immediate): `busy` (a stabilisation runs), `invalidEdit` (unknown clip; not a video media
/// clip), `trackLocked`, `unavailable` (media offline; more than 54 000 frames, 30 minutes at
/// 30 fps). Job results: `cancelled` (also when the project was closed or replaced meanwhile),
/// `stale` (the clip was deleted meanwhile), `unavailable` / `io` (decoding failed), `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_stabilization(
    state: State<'_, AppState>,
    clip: ClipId,
    level: app_core::motion::StabilizeLevel,
) -> Result<JobId, IpcError> {
    crate::motion_analysis::start_stabilization(
        &state.jobs,
        &state.motion,
        state.open_timeline(),
        clip,
        level,
    )
}

/// Changes how strongly `clip` is stabilised (`stabilizeClip`), or turns it off with `null`
/// (`removeStabilization`). Errors: `unavailable` (the motion of what the clip shows is not stored:
/// use `startStabilization`), `invalidEdit` (unknown clip, the same level, off already),
/// `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_stabilization(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    level: Option<app_core::motion::StabilizeLevel>,
) -> Result<(), IpcError> {
    let project = state.snapshot();
    if level.is_some()
        && project
            .clip(clip)
            .is_some_and(|(_, c)| !project.motion_covered(c))
    {
        return Err(IpcError::Unavailable(
            "the clip's motion is not measured".into(),
        ));
    }
    state.edit(&app, |doc| {
        crate::motion_analysis::set_stabilization(doc, clip, level).map(Some)
    })?;
    Ok(())
}

/// Makes `request.clips` fill the canvas and moves them so that their main face, or the tracked object
/// `request.region`, stays in view, as one undoable edit (`autoReframe`); returns the job id at once.
/// Their fit, scale and position keys are replaced. Progress: `jobProgress` with stage
/// `findingSubject`; then `autoReframeReport` (success only), then `jobFinished`. Cancel with
/// `cancelJob`; quitting cancels it too.
///
/// Errors (immediate): `busy` (a reframe runs), `invalidEdit` (no clips; unknown clip; not a video
/// media clip; a region with several clips or not inside the clip), `trackLocked`, `unavailable`
/// (media offline; more than 60 minutes in all). Job results: `cancelled` (also when the project was
/// closed or replaced meanwhile), `stale` (a clip was trimmed, retimed or deleted meanwhile),
/// `invalidEdit` (a rotated picture too small to fill the canvas), `unavailable` / `io` (decoding
/// failed), `internal` (the face model failed), `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_auto_reframe(
    state: State<'_, AppState>,
    request: AutoReframeRequest,
) -> Result<JobId, IpcError> {
    crate::motion_analysis::start_auto_reframe(
        &state.jobs,
        &state.motion,
        face_source(&state),
        state.open_timeline(),
        &request.clips,
        request.region,
    )
}

/// How the app finds faces.
pub(crate) fn face_source(state: &AppState) -> crate::motion_analysis::FaceSource {
    crate::motion_analysis::FaceSource {
        cache: state.previews.cache(),
        load: std::sync::Arc::new(crate::face_blur::load_yunet),
    }
}

/// Listens to `clip` and looks through its video for [`find_highlights`] (design
/// `auto-highlights-edit.md`); returns the job id at once. Nothing in the project changes. Progress:
/// `jobProgress` with stage `ratingMoments`, then `jobFinished`; there is no report. The analysis stays
/// until the next one or until another project is opened. Cancel with `cancelJob`; quitting cancels it
/// too.
///
/// Errors (immediate): `busy` (highlights are being looked for or added), `invalidEdit` (unknown clip;
/// not a video media clip, or a loop), `unavailable` (media offline; more than 60 minutes). Job results:
/// `cancelled`, `unavailable` / `io` (decoding failed), `internal` (the face model failed).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_highlight_analysis(
    state: State<'_, AppState>,
    clip: ClipId,
) -> Result<JobId, IpcError> {
    state.highlights.start(
        &state.jobs,
        &state.moments,
        face_source(&state),
        state.open_timeline(),
        clip,
    )
}

/// The best parts of the analysed clip, best first; fewer than asked for (or none) when there are no
/// more good ones. The same settings give the same list. Fast enough to call when a setting changes.
///
/// Errors: `stale` (no analysis of the clip, or it was trimmed, retimed, deleted or its file changed),
/// `invalidEdit` (a length outside 10..=180 s, a count outside 1..=10).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn find_highlights(
    state: State<'_, AppState>,
    settings: HighlightSettings,
) -> Result<HighlightList, IpcError> {
    state.highlights.find(&state.open_timeline(), &settings)
}

/// Copies parts of the analysed clip, with their linked sound and visible captions, to the end of the main
/// track in time order, as one undoable edit (`addHighlights`); returns the job id at once. With
/// `request.vertical` the project becomes 1080 x 1920 (unless it is 9:16 already) and the copies
/// follow their main face, in the same edit. Progress (only then): `jobProgress` with stage
/// `findingSubject`; then `highlightsAddedReport` (success only) and `jobFinished`. Cancel with
/// `cancelJob`; quitting cancels it too.
///
/// Errors (immediate): `busy` (highlights are being looked for or added), `stale` (as
/// [`find_highlights`]), `invalidEdit` (no range; one shorter than a frame, outside the clip or over
/// another one; a time outside ±2^53 flicks), `trackLocked` (the main track), `unavailable` (vertical:
/// media offline). Job results: `cancelled`, `stale`, `trackLocked`, `invalidEdit` (a rotated picture too small
/// to fill the canvas), `unavailable` / `io`, `internal`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_adding_highlights(
    state: State<'_, AppState>,
    request: AddHighlightsRequest,
) -> Result<JobId, IpcError> {
    for range in &request.ranges {
        ipc_time(range.start)?;
        ipc_time(range.end)?;
    }
    state.highlights.start_adding(
        &state.jobs,
        face_source(&state),
        state.open_timeline(),
        request,
    )
}

/// Finds the beats of `music` and looks through `media` for [`plan_auto_edit`] (design
/// `auto-highlights-edit.md`); returns the job id at once. Nothing in the project changes. Media that is
/// offline or damaged is no error: the plan lists it as unused. Progress: `jobProgress` with stage
/// `ratingMoments`, then `jobFinished`; there is no report. The analysis stays until the next one or
/// until another project is opened. Cancel with `cancelJob`; quitting cancels it too.
///
/// Errors (immediate): `busy` (one runs), `invalidEdit` (no or over 200 media; one that is not a video or
/// photo of the project; music that is no audio media), `unavailable` (the music is offline; more than
/// 60 minutes of video or of music). Job results: `cancelled`, `internal` (the face model failed).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn start_auto_edit_analysis(
    state: State<'_, AppState>,
    media: Vec<MediaId>,
    music: MediaId,
) -> Result<JobId, IpcError> {
    state.auto_edit.start(
        &state.jobs,
        &state.moments,
        std::sync::Arc::new(crate::face_blur::load_yunet),
        state.open_timeline().project,
        &media,
        music,
    )
}

/// The edit [`create_auto_edit`] would make of the analysed media. The same settings give the same
/// plan while the project stays the same. Fast enough to call when a setting changes.
///
/// Errors: `stale` (no analysis, or a medium or the music was removed or its file changed),
/// `invalidEdit` (a length outside 1 s..=60 min).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn plan_auto_edit(
    state: State<'_, AppState>,
    settings: AutoEditSettings,
) -> Result<AutoEditPlan, IpcError> {
    state
        .auto_edit
        .plan(&state.open_timeline().project, &settings)
}

/// Puts the edit of [`plan_auto_edit`] at the end of the main track, with the music on a new audio
/// track under it, as one undoable edit (`autoEdit`). On the empty timeline of a new project it may set the
/// frame rate first, like `addClips`, with the cuts on the new frames.
///
/// Errors: `stale` and `invalidEdit` as [`plan_auto_edit`], `invalidEdit` also for a plan without
/// segments, `trackLocked` (the main track).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn create_auto_edit(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AutoEditSettings,
) -> Result<(), IpcError> {
    add_auto_edit(&app, &state, &settings).map(|_| ())
}

/// The edit of [`create_auto_edit`]; returns the frame rate the project took from the footage.
pub(crate) fn add_auto_edit(
    app: &AppHandle,
    state: &AppState,
    settings: &AutoEditSettings,
) -> Result<Option<app_core::FrameRate>, IpcError> {
    // Planned under the document lock, so nothing can be edited in between, and again when the project
    // takes the rate of the footage, so the cuts are on its frames.
    let ((), matched) = state.edit_adding(app, |project| {
        let command = state
            .auto_edit
            .command(project, settings)
            .ok_or_else(crate::auto_edit::stale)??;
        Ok((Box::new(command), ()))
    })?;
    Ok(matched)
}

/// Renames a tracked region (`renameTrackedObject`); `name` empty or blank restores the default
/// name ("Object {number}", shown by the UI). Errors: `invalidEdit` (unknown region, a name over
/// 100 characters, the same name).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn rename_tracked_region(
    app: AppHandle,
    state: State<'_, AppState>,
    region: TrackedRegionId,
    name: String,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(RenameTrackedRegion::new(region, Some(name))))
            .map(Some)
    })?;
    Ok(())
}

/// Removes a tracked region (`removeTrackedObject`). Keyframes made from it stay. Errors:
/// `invalidEdit` (unknown region).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn remove_tracked_region(
    app: AppHandle,
    state: State<'_, AppState>,
    region: TrackedRegionId,
) -> Result<(), IpcError> {
    state.edit(&app, |doc| {
        doc.execute(Box::new(RemoveTrackedRegion::new(region)))
            .map(Some)
    })?;
    Ok(())
}

/// Adds one `privacy-blur` per region to `request.clip`, each following its region, as one
/// undoable edit (`blurFaces` when all are faces, else `blurTrackedObject`); returns the instance
/// ids. A face is blurred only while it is there; an object's blur is held at the ends of its
/// span. A region that already has its blur on the clip gets that one rewritten, not a second.
/// Regions never visible inside the clip are skipped.
/// Errors: `invalidEdit` (unknown clip or region, a region of another media or not inside the
/// clip, no region or more than 8, none ever visible, strength outside 0.005..=0.15),
/// `trackLocked`, `unavailable` (`privacy-blur` not installed or without the expected params).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn blur_tracked_regions(
    app: AppHandle,
    state: State<'_, AppState>,
    request: RegionBlurRequest,
) -> Result<Vec<app_core::effects::EffectInstanceId>, IpcError> {
    let effect = crate::face_blur::privacy_blur(&state.effects)?;
    let settings = crate::face_blur::blur_settings(request.mode, request.strength)?;
    let ids = state.edit(&app, |doc| {
        let project = doc.project();
        let (_, clip) = project
            .clip(request.clip)
            .ok_or(CommandError::ClipNotFound(request.clip))?;
        let mut regions: Vec<&app_core::tracking::TrackedRegion> = Vec::new();
        for id in &request.regions {
            let region = project
                .regions_of_clip(clip)
                .find(|r| r.id == *id)
                .ok_or(CommandError::InvalidValue)?;
            if regions.iter().all(|r| r.id != region.id) {
                regions.push(region);
            }
        }
        let command = app_core::command::AddFaceBlurs::for_regions(
            request.clip,
            effect.clone(),
            settings.clone(),
            &regions,
            project.settings.frame_rate,
        );
        let ids = command.instance_ids(project);
        doc.execute(Box::new(command))?;
        Ok(Some(ids))
    })?;
    Ok(ids.unwrap_or_default())
}

/// Keys `request.follower`'s position so it moves with the region as `request.source` shows it
/// (`followObject`), keeping the follower's offset from the object at `request.at`; its position
/// keys are replaced. Errors: `invalidEdit` (unknown clips or region, follower = source, a region
/// not inside the source clip, clips that do not overlap in time, a follower without a picture,
/// a source not placed on the canvas), `trackLocked` (the follower's track).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn follow_tracked_region(
    app: AppHandle,
    state: State<'_, AppState>,
    request: FollowRegionRequest,
) -> Result<(), IpcError> {
    let catalog = std::sync::Arc::clone(&state.effects);
    state.edit(&app, |doc| {
        doc.execute(Box::new(app_core::command::FollowTrackedRegion::new(
            request.follower,
            request.source,
            request.region,
            request.at,
            catalog,
        )))
        .map(Some)
    })?;
    Ok(())
}

/// Keys an effect's point (and the size for `privacy-blur` and `mask`) to a region of the same
/// clip (`followObject`), replacing those keys. Errors: `invalidEdit` (unknown clip, instance or
/// region; a region not inside the clip; a package without a point parameter), `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn attach_tracked_region(
    app: AppHandle,
    state: State<'_, AppState>,
    request: AttachRegionRequest,
) -> Result<(), IpcError> {
    // The package decides which parameters follow; the command re-checks it under the lock.
    let params = {
        let project = state.snapshot();
        let manifest = instance_manifest(&project, &state.effects, &request.instance)?;
        app_core::command::AttachParams::for_effect(manifest).ok_or_else(|| {
            IpcError::InvalidEdit(format!("{} has no point parameter", manifest.id.as_str()))
        })?
    };
    state.edit(&app, |doc| {
        doc.execute(Box::new(app_core::command::AttachTrackedRegion::new(
            request.instance,
            request.region,
            params,
        )))
        .map(Some)
    })?;
    Ok(())
}

/// Splits a caption at byte `at` (UTF-8) of its content (`splitCaption`); returns the right half.
/// The split time is the start of the first word at or after `at` (captions with word timings) or
/// proportional to the characters (without).
///
/// Errors: `trackLocked`, `invalidEdit` (not a caption-track clip, `at` not inside the text or not
/// on a character boundary, a blank half, a half shorter than one frame).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn split_caption(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    at: u32,
) -> Result<ClipId, IpcError> {
    let command = SplitCaption::new(clip, at);
    let right = command.right_id();
    state.edit(&app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(right)
}

/// Merges two or more consecutive captions of one caption track (`mergeCaptions`); returns the
/// merged clip (the earliest of them).
///
/// Errors: `trackLocked`, `invalidEdit` (fewer than two, different tracks, not consecutive, not a
/// caption track, the result longer than 10 000 bytes).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn merge_captions(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
) -> Result<ClipId, IpcError> {
    let merged = state.edit(&app, |doc| {
        let first = clips
            .iter()
            .filter_map(|&id| doc.project().clip(id).map(|(_, c)| (c.start, id)))
            .min()
            .map(|(_, id)| id);
        doc.execute(Box::new(MergeCaptions::new(clips)))?;
        Ok(first)
    })?;
    merged.ok_or_else(|| IpcError::Internal("merge returned no clip".into()))
}

/// The native dialog for a subtitle file; `None` when cancelled.
async fn pick_subtitles(app: &AppHandle, filter_label: String) -> Option<PathBuf> {
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    let mut dialog = app
        .dialog()
        .file()
        .add_filter(filter_label, &["srt", "ass", "ssa", "lrc"]);
    if let Some(window) = app.get_webview_window(crate::MAIN_WINDOW) {
        dialog = dialog.set_parent(&window);
    }
    dialog.pick_file(move |file| {
        tx.try_send(file).ok();
    });
    rx.recv().await.flatten()?.into_path().ok()
}

/// The file dialog (`.srt .ass .ssa .lrc`), then the file is read and parsed off the main thread
/// and added as one new caption track (`importSubtitles`). UTF-8, UTF-16 with a BOM and
/// Windows-1250 files are read. An ASS file's main style replaces `style` (keeping its
/// highlight). `null` when cancelled. `filterLabel` is the translated filter name.
///
/// Errors: `io`, `invalidSubtitles` (not a subtitle file or no usable caption), `invalidEdit`
/// (`style` or `positionY` out of range).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn import_subtitles_dialog(
    app: AppHandle,
    state: State<'_, AppState>,
    filter_label: String,
    style: app_core::TextStyle,
    position_y: f32,
) -> Result<Option<SubtitleImport>, IpcError> {
    let path = match crate::e2e::subtitles(std::env::var_os(crate::e2e::SUBTITLES_ENV).as_deref()) {
        Some(path) => Some(path),
        None => pick_subtitles(&app, filter_label).await,
    };
    let Some(path) = path else {
        return Ok(None);
    };
    import_subtitles_file(&app, &state, path, style, position_y)
        .await
        .map(Some)
}

/// Adds the captions of the subtitle file at `path`: [`import_subtitles_dialog`] without the
/// dialog.
pub(crate) async fn import_subtitles_file(
    app: &AppHandle,
    state: &AppState,
    path: PathBuf,
    style: app_core::TextStyle,
    position_y: f32,
) -> Result<SubtitleImport, IpcError> {
    let parsed = tauri::async_runtime::spawn_blocking(move || read_subtitles(&path))
        .await
        .map_err(|err| IpcError::Internal(err.to_string()))??;
    let style = match parsed.style {
        Some(file_style) => app_core::TextStyle {
            highlight: style.highlight,
            ..file_style
        },
        None => style,
    };
    let command = AddCaptions::new(parsed.captions, style, position_y, CaptionOrigin::Import);
    let track = command.track_id();
    let captions = state
        .edit(app, |doc| {
            doc.execute(Box::new(command))?;
            Ok(Some(
                doc.project().track(track).map_or(0, |t| t.clips.len()),
            ))
        })?
        .unwrap_or(0);
    Ok(SubtitleImport {
        track,
        captions: u32::try_from(captions).unwrap_or(u32::MAX),
        skipped: parsed.skipped,
    })
}

/// Reads and parses a subtitle file by its extension.
fn read_subtitles(path: &Path) -> Result<subtitles::ParsedSubtitles, IpcError> {
    let bytes = std::fs::read(path).map_err(|err| IpcError::io(&err))?;
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    subtitles::parse(extension, &subtitles::decode(&bytes))
        .map_err(|err| IpcError::InvalidSubtitles(err.to_string()))
}

/// The save dialog (default name `<project name>.<srt|txt>`), then writes the caption track as
/// SRT (CRLF, UTF-8 without BOM) or plain text off the main thread. Returns the written path;
/// `null` when cancelled. Hidden or locked tracks are written too.
///
/// Errors: `invalidEdit` (not a caption track), `io`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn export_subtitles_dialog(
    app: AppHandle,
    state: State<'_, AppState>,
    track: TrackId,
    format: SubtitleFormat,
    filter_label: String,
) -> Result<Option<String>, IpcError> {
    let project = state.snapshot();
    let text = subtitle_text(&project, track, format)?;
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    let mut dialog = app
        .dialog()
        .file()
        .add_filter(filter_label, &[format.extension()])
        .set_file_name(format!("{}.{}", project.name, format.extension()));
    if let Some(window) = app.get_webview_window(crate::MAIN_WINDOW) {
        dialog = dialog.set_parent(&window);
    }
    dialog.save_file(move |file| {
        tx.try_send(file).ok();
    });
    let Some(path) = rx.recv().await.flatten().and_then(|f| f.into_path().ok()) else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::write(&path, text)
            .map(|()| Some(path.to_string_lossy().into_owned()))
            .map_err(|err| IpcError::io(&err))
    })
    .await
    .map_err(|err| IpcError::Internal(err.to_string()))?
}

/// The contents of a subtitle file with the captions of `track`.
pub(crate) fn subtitle_text(
    project: &Project,
    track: TrackId,
    format: SubtitleFormat,
) -> Result<String, IpcError> {
    let track = project
        .track(track)
        .filter(|t| t.kind == TrackKind::Caption)
        .ok_or_else(|| IpcError::InvalidEdit(format!("{track:?} is not a caption track")))?;
    Ok(match format {
        SubtitleFormat::Srt => subtitles::write_srt(track),
        SubtitleFormat::Txt => subtitles::write_txt(track),
    })
}

/// Every installed effect package, for the library panel (design `effects.md` §6, task 0530)
/// and the inspector. Immutable for the session: call once, filter and search locally. `hidden`
/// packages (mask, chroma key) are listed too, for their inspector sections; the library leaves
/// them out. Packages that failed to load are not listed (a warning with the reason was logged at
/// start-up).
#[tauri::command]
#[specta::specta]
pub fn list_effects(state: State<'_, AppState>) -> Vec<EffectInfo> {
    state
        .effects
        .packages()
        .map(EffectInfo::from_package)
        .collect()
}

/// Sets or clears a clip's `in`, `out` or `combo` animation (`setClipAnimation`, F2.48–F2.50,
/// F2.52; design `effects.md` §4.6): `effect` is the package to apply, or `null` to clear the slot.
/// One undo step for every listed clip.
///
/// The package must exist, be an `animation` and fill `slot` (a package may offer only some slots).
/// `duration` is the slot's length; `null` uses the package's `defaultDurationMs`. Either way it is
/// rounded to the nearest whole project frame, at least one frame — a shorter clip is allowed: the
/// in and out windows scale at evaluation instead of failing the edit. Setting a combo clears the
/// clip's in and out animations, and setting either clears a combo (one undo step).
///
/// Errors: `trackLocked` (a listed clip with `visual` is on a locked track), `invalidEdit` (no
/// clips, unknown package, a package of another kind or one without the slot, a duration outside
/// ±2^53 flicks; no listed clip draws). A failed edit changes nothing.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_clip_animation(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    slot: AnimationSlot,
    effect: Option<EffectId>,
    duration: Option<Time>,
) -> Result<(), IpcError> {
    let command = clip_animation_command(
        &state.effects,
        &state.snapshot(),
        clips,
        slot,
        effect,
        duration,
    )?;
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// The edit of [`set_clip_animation`], checked against the catalogue.
pub(crate) fn clip_animation_command(
    catalog: &app_core::effects::EffectCatalog,
    project: &Project,
    clips: Vec<ClipId>,
    slot: AnimationSlot,
    effect: Option<EffectId>,
    duration: Option<Time>,
) -> Result<SetClipAnimation, IpcError> {
    if clips.is_empty() {
        return Err(IpcError::InvalidEdit("no clips".to_owned()));
    }
    let rate = project.settings.frame_rate;
    let (clips, animation) = match effect {
        None => (clips, None),
        Some(id) => {
            let text_only = catalog.get(&id).is_some_and(|m| m.text_only());
            let animation = resolve_animation(catalog, rate, id, slot, duration)?;
            // A text reveal (F2.20) applies to titles and captions only; other clips in the
            // selection are skipped.
            let clips = if text_only {
                let texts: Vec<ClipId> = clips
                    .into_iter()
                    .filter(|&c| {
                        project.clip(c).is_some_and(|(_, clip)| {
                            matches!(clip.source, app_core::ClipSource::Text { .. })
                        })
                    })
                    .collect();
                if texts.is_empty() {
                    return Err(IpcError::InvalidEdit(
                        "this animation works on titles only".to_owned(),
                    ));
                }
                texts
            } else {
                clips
            };
            (clips, Some(animation))
        }
    };
    Ok(SetClipAnimation::new(clips, slot, animation))
}

/// The slot as the UI and the MCP tools spell it.
fn slot_name(slot: AnimationSlot) -> &'static str {
    match slot {
        AnimationSlot::In => "in",
        AnimationSlot::Out => "out",
        AnimationSlot::Combo => "combo",
    }
}

/// The animation `id` in `slot`: the package must exist, be an `animation` and fill `slot`;
/// `duration` (or the package's default) is snapped to whole frames of `rate`, at least one.
/// Shared by `clip_animation_command` and `text_template_command`.
fn resolve_animation(
    catalog: &app_core::effects::EffectCatalog,
    rate: FrameRate,
    id: EffectId,
    slot: AnimationSlot,
    duration: Option<Time>,
) -> Result<ClipAnimation, IpcError> {
    let manifest = manifest_of(catalog, &id)?;
    if manifest.kind != EffectKind::Animation {
        return Err(IpcError::InvalidEdit(format!(
            "{} is not an animation",
            id.as_str()
        )));
    }
    if !manifest.slots().contains(&slot) {
        return Err(IpcError::InvalidEdit(format!(
            "{} does not go in the {} slot, only in: {}",
            id.as_str(),
            slot_name(slot),
            manifest
                .slots()
                .iter()
                .map(|slot| slot_name(*slot))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    let duration = match duration {
        Some(time) => still_duration(ipc_time(time)?, rate),
        None => {
            let millis = i64::from(manifest.default_duration_ms().unwrap_or(1000));
            still_duration(
                Time::from_flicks(millis * app_core::FLICKS_PER_SECOND / 1000),
                rate,
            )
        }
    };
    Ok(ClipAnimation {
        effect: EffectRef {
            id,
            version: manifest.version,
        },
        duration,
    })
}

/// Changes the length of an already set animation slot (`setClipAnimationDuration`, F2.51), as an
/// ADR-0006 gesture: `update` while dragging the duration, `commit` on release, `cancelGesture` on
/// Escape. The duration is absolute and rounded to the nearest whole project frame (at least one);
/// a shorter clip is allowed and scales the windows at evaluation. Clips without the slot are
/// skipped; one undo step for every listed clip.
///
/// Errors: `trackLocked`, `invalidEdit` (no clips, no listed clip has the slot, a duration outside
/// ±2^53 flicks). A failed `update` keeps the last valid value.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn set_clip_animation_duration(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    slot: AnimationSlot,
    duration: Time,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let duration = ipc_time(duration)?;
    let command = SetClipAnimationDuration::new(clips, slot, duration);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

// ---- Transitions (task 0550; design `effects.md` §4.4, §4.5, §6) ----

/// The installed transition package `id`, or `invalidEdit` (unknown, or another kind).
pub(crate) fn transition_manifest<'a>(
    catalog: &'a app_core::effects::EffectCatalog,
    id: &EffectId,
) -> Result<&'a app_core::effects::EffectManifest, IpcError> {
    let manifest = manifest_of(catalog, id)?;
    if manifest.kind != EffectKind::Transition {
        return Err(IpcError::InvalidEdit(format!(
            "{} is not a transition",
            id.as_str()
        )));
    }
    Ok(manifest)
}

/// Puts a transition on the cut after each listed clip, replaces it, or removes it
/// (`setTransition`, F2.21; F2.25 "apply to all cuts" passes every clip of the track). One undo
/// step for every listed clip.
///
/// `effect` is the package (kind `transition`), or `null` to remove the transitions. `duration`
/// is the whole window centred on the cut; `null` keeps a replaced transition's duration, else
/// uses the package's `defaultDurationMs`. It is rounded to whole project frames (at least two)
/// and clamped to what the two clips leave next to their other transitions; it never changes
/// another transition. `params` (only with `effect`) replaces every set transition's
/// parameters; values equal to the package default are dropped, so `{}` resets them. `null`
/// keeps a replaced transition's parameters when it is the same package and starts from the
/// defaults otherwise. "Apply to all cuts" passes the source's effect, duration and params in one
/// call, so it is one undo step. Clips without a next clip starting exactly at their end on a
/// video track (or too short for two frames) are skipped.
///
/// Errors: `trackLocked`, `invalidEdit` (no clips, an unknown clip, unknown package or one that
/// is not a transition, a duration not positive or outside ±2^53 flicks, `params` without
/// `effect`, an unknown parameter or a value that does not fit it; no listed clip has a cut
/// after it, or, when removing, a transition). A failed edit changes nothing.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_transition(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    effect: Option<EffectId>,
    duration: Option<Time>,
    params: Option<std::collections::BTreeMap<String, app_core::effects::ParamValue>>,
) -> Result<(), IpcError> {
    let command = transition_command(&state.effects, clips, effect, duration, params)?;
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// The edit of [`set_transition`], checked against the catalogue.
pub(crate) fn transition_command(
    catalog: &app_core::effects::EffectCatalog,
    clips: Vec<ClipId>,
    effect: Option<EffectId>,
    duration: Option<Time>,
    params: Option<std::collections::BTreeMap<String, app_core::effects::ParamValue>>,
) -> Result<app_core::command::SetTransition, IpcError> {
    let duration = duration.map(ipc_time).transpose()?;
    let choice = match effect {
        None if params.is_some() => {
            return Err(IpcError::InvalidEdit(
                "params need a transition effect".to_owned(),
            ));
        }
        None => None,
        Some(id) => {
            let manifest = transition_manifest(catalog, &id)?;
            let millis = i64::from(manifest.default_duration_ms().unwrap_or(500));
            let effect = EffectRef {
                id,
                version: manifest.version,
            };
            let params = params
                .map(|mut params| {
                    catalog
                        .check(&effect, &params)
                        .map_err(|err| IpcError::InvalidEdit(err.to_string()))?;
                    params.retain(|name, value| {
                        manifest
                            .param(name)
                            .is_none_or(|spec| spec.default_value() != *value)
                    });
                    Ok::<_, IpcError>(params)
                })
                .transpose()?;
            Some(app_core::command::TransitionChoice {
                effect,
                default_duration: Time::from_flicks(millis * app_core::FLICKS_PER_SECOND / 1000),
                params,
            })
        }
    };
    Ok(app_core::command::SetTransition::new(
        clips, choice, duration,
    ))
}

/// Changes the length of the transition after `clip` (`setTransitionDuration`, F2.24) as an
/// ADR-0006 gesture: `update` while dragging its edges, `commit` on release, `cancelGesture` on
/// Escape. The duration is absolute, rounded to whole project frames (at least two) and clamped
/// so neither clip's other transition has to change; the media beyond the cut that is missing
/// (`ClipView.handles`) is shown as a held frame, never a reason to shorten.
///
/// Errors: `trackLocked`, `invalidEdit` (unknown clip, a clip without a transition, a duration
/// not positive or outside ±2^53 flicks). A failed `update` keeps the last valid value.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn set_transition_duration(
    app: AppHandle,
    state: State<'_, AppState>,
    clip: ClipId,
    duration: Time,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let duration = ipc_time(duration)?;
    let command = app_core::command::SetTransitionDuration::new(clip, duration);
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Sets one parameter of the transitions after the listed clips (`setTransitionParam`, F2.27),
/// an ADR-0006 gesture for sliders: `update` with the absolute value, `commit` on release,
/// `cancelGesture` on Escape. Transition parameters are not animatable. A value equal to the
/// package default removes the stored entry. Clips without a transition are skipped.
///
/// Errors: `trackLocked`, `invalidEdit` (no clips, an unknown clip, no listed clip has a
/// transition, a transition whose package is missing, an unknown parameter, a value of the
/// wrong type or outside the manifest range). A failed `update` keeps the last valid value.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn set_transition_param(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    param: String,
    value: app_core::effects::ParamValue,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let command = transition_param_command(&state.effects, &state.snapshot(), clips, param, value)?;
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// The edit of [`set_transition_param`], checked against the catalogue.
pub(crate) fn transition_param_command(
    catalog: &app_core::effects::EffectCatalog,
    project: &Project,
    clips: Vec<ClipId>,
    param: String,
    value: app_core::effects::ParamValue,
) -> Result<app_core::command::SetTransitionParam, IpcError> {
    let mut defaults = std::collections::BTreeMap::new();
    for &id in &clips {
        let (_, clip) = project
            .clip(id)
            .ok_or_else(|| IpcError::from(CommandError::ClipNotFound(id)))?;
        let Some(transition) = &clip.transition else {
            continue;
        };
        let manifest = transition_manifest(catalog, &transition.effect.id)?;
        catalog
            .check(&transition.effect, &transition.params)
            .map_err(|err| IpcError::InvalidEdit(err.to_string()))?;
        let spec = manifest.param(&param).ok_or_else(|| {
            IpcError::InvalidEdit(format!("{} has no parameter {param}", manifest.id.as_str()))
        })?;
        spec.kind
            .fits(&value)
            .map_err(|err| IpcError::InvalidEdit(format!("{param}: {err}")))?;
        defaults.insert(manifest.id.clone(), spec.default_value());
    }
    Ok(app_core::command::SetTransitionParam::new(clips, param, value).with_defaults(defaults))
}

// ---- Filters, adjustments and LUTs (task 0540; design `effects.md`, addendum A-I) ----

/// Checks the effect targets of `targets` (addendum §H): the instance's package is installed,
/// `mix` only on packages with an intensity, other parameters animatable. Returns each effect
/// parameter's default, which a keyframe on a parameter without a stored value starts from.
fn effect_targets(
    project: &Project,
    catalog: &app_core::effects::EffectCatalog,
    targets: &[AnimRef],
) -> Result<
    Vec<(
        app_core::effects::EffectInstanceId,
        String,
        app_core::effects::ParamValue,
    )>,
    IpcError,
> {
    let mut defaults = Vec::new();
    for target in targets {
        let app_core::command::AnimTarget::Effect { effect, param } = &target.target else {
            continue;
        };
        let r = app_core::command::EffectInstanceRef {
            clip: target.clip,
            effect: *effect,
        };
        let manifest = instance_manifest(project, catalog, &r)?;
        if param == app_core::command::MIX_PARAM {
            if !manifest.mix {
                return Err(IpcError::InvalidEdit(format!(
                    "{} has no intensity",
                    manifest.id.as_str()
                )));
            }
            continue;
        }
        let spec = manifest
            .param(param)
            .filter(|spec| spec.kind.animatable())
            .ok_or_else(|| {
                IpcError::InvalidEdit(format!(
                    "{} has no animatable parameter {param}",
                    manifest.id.as_str()
                ))
            })?;
        defaults.push((*effect, param.clone(), spec.default_value()));
    }
    Ok(defaults)
}

/// The package id of the basic adjustments.
const ADJUST_ID: &str = "adjust";

/// The installed manifest of `id`, or `invalidEdit`.
fn manifest_of<'a>(
    catalog: &'a app_core::effects::EffectCatalog,
    id: &EffectId,
) -> Result<&'a app_core::effects::EffectManifest, IpcError> {
    catalog
        .get(id)
        .ok_or_else(|| IpcError::InvalidEdit(format!("unknown effect {}", id.as_str())))
}

/// The `adjust` package's reference, or `unavailable` when it is not installed.
fn adjust_ref(catalog: &app_core::effects::EffectCatalog) -> Result<EffectRef, IpcError> {
    let id: EffectId = ADJUST_ID.parse().expect("a valid id");
    let manifest = catalog
        .get(&id)
        .ok_or_else(|| IpcError::Unavailable("the adjust package is not installed".into()))?;
    Ok(EffectRef {
        id,
        version: manifest.version,
    })
}

/// A package that goes on clips (`filter`, `adjust`, `effect`), or `invalidEdit`.
pub(crate) fn clip_effect<'a>(
    catalog: &'a app_core::effects::EffectCatalog,
    id: &EffectId,
) -> Result<&'a app_core::effects::EffectManifest, IpcError> {
    let manifest = manifest_of(catalog, id)?;
    if !matches!(
        manifest.kind,
        EffectKind::Filter | EffectKind::Adjust | EffectKind::Effect
    ) {
        return Err(IpcError::InvalidEdit(format!(
            "{} does not go on clips",
            id.as_str()
        )));
    }
    Ok(manifest)
}

/// The packages an instance of `manifest` replaces on a clip: every installed package of the same
/// kind for `filter` and `adjust` (one per clip, addendum §A), none for `effect`.
pub(crate) fn replaced_by(
    catalog: &app_core::effects::EffectCatalog,
    manifest: &app_core::effects::EffectManifest,
) -> Vec<EffectId> {
    if manifest.single {
        return vec![manifest.id.clone()];
    }
    if !matches!(manifest.kind, EffectKind::Filter | EffectKind::Adjust) {
        return Vec::new();
    }
    catalog
        .packages()
        .filter(|p| p.manifest.kind == manifest.kind)
        .map(|p| p.manifest.id.clone())
        .collect()
}

/// `settings` checked against `manifest`: known parameters of the right type inside their range,
/// `mix` in `0..=1` (only on packages with `mix`), a LUT only on packages that take one.
pub(crate) fn check_settings(
    manifest: &app_core::effects::EffectManifest,
    settings: &app_core::effects::EffectSettings,
) -> Result<(), IpcError> {
    for (name, value) in &settings.params {
        check_param(manifest, name, value)?;
    }
    if let Some(mix) = settings.mix
        && (!manifest.mix || !(0.0..=1.0).contains(&mix))
    {
        return Err(IpcError::InvalidEdit(format!(
            "mix {mix} is not allowed here"
        )));
    }
    if settings.lut.is_some() && !manifest.lut {
        return Err(IpcError::InvalidEdit(format!(
            "{} takes no LUT",
            manifest.id.as_str()
        )));
    }
    Ok(())
}

/// `value` for the parameter `name` of `manifest` (or `mix`), or `invalidEdit`.
pub(crate) fn check_param(
    manifest: &app_core::effects::EffectManifest,
    name: &str,
    value: &app_core::effects::ParamValue,
) -> Result<(), IpcError> {
    if name == app_core::command::MIX_PARAM {
        return match value {
            app_core::effects::ParamValue::Number(n)
                if manifest.mix && n.is_finite() && (0.0..=1.0).contains(n) =>
            {
                Ok(())
            }
            _ => Err(IpcError::InvalidEdit(format!(
                "{} has no intensity, or it is outside 0..=1",
                manifest.id.as_str()
            ))),
        };
    }
    let spec = manifest.param(name).ok_or_else(|| {
        IpcError::InvalidEdit(format!("{} has no parameter {name}", manifest.id.as_str()))
    })?;
    spec.kind
        .fits(value)
        .map_err(|err| IpcError::InvalidEdit(format!("{name}: {err}")))
}

/// The installed manifest of the instance `r` names in `project`, or `invalidEdit`.
fn instance_manifest<'a>(
    project: &Project,
    catalog: &'a app_core::effects::EffectCatalog,
    r: &app_core::command::EffectInstanceRef,
) -> Result<&'a app_core::effects::EffectManifest, IpcError> {
    let (_, clip) = project
        .clip(r.clip)
        .ok_or_else(|| IpcError::from(CommandError::ClipNotFound(r.clip)))?;
    let instance = clip
        .effect(r.effect)
        .ok_or_else(|| IpcError::from(CommandError::EffectNotFound(r.effect)))?;
    catalog
        .check_instance(instance)
        .map_err(|err| IpcError::InvalidEdit(err.to_string()))
}

/// Adds a filter, `adjust` or effect to every listed clip that draws (`addEffect`, F2.28-F2.31):
/// one undo step. A filter or `adjust` replaces the clip's instance of the same kind (one per
/// clip); an effect is inserted at `index` (`null`: at the end, or where a package that reads the
/// cutout or the faces belongs). `settings` are static starting
/// values (`null` = the package defaults, intensity 1). Clips that cannot hold effects (audio)
/// are skipped.
///
/// Errors: `trackLocked`, `invalidEdit` (no clips, unknown package or one that does not go on
/// clips, a parameter unknown, mistyped or out of range, a LUT on a package without one, an
/// unknown LUT; no listed clip holds effects).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn add_effect(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    effect: EffectId,
    settings: Option<app_core::effects::EffectSettings>,
    index: Option<u32>,
) -> Result<(), IpcError> {
    let manifest = clip_effect(&state.effects, &effect)?;
    let settings = settings.unwrap_or_default();
    check_settings(manifest, &settings)?;
    let command = app_core::command::AddEffect::new(
        clips,
        EffectRef {
            id: effect,
            version: manifest.version,
        },
        settings,
    )
    .at_index(index.map(|i| i as usize))
    .after_leading(state.effects.leading_before(&manifest.id))
    .replacing(replaced_by(&state.effects, manifest));
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// Removes effect instances (`removeEffects`): one undo step.
///
/// Errors: `trackLocked`, `invalidEdit` (no refs, an unknown clip or instance).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn remove_effects(
    app: AppHandle,
    state: State<'_, AppState>,
    refs: Vec<app_core::command::EffectInstanceRef>,
) -> Result<(), IpcError> {
    let command = app_core::command::RemoveEffects::new(refs);
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// Moves one effect instance to `index` of its clip's stack (`moveEffect`, F2.41): `index` is
/// its position after the move, clamped to the end. One undo step; nothing is recorded when it
/// is already there.
///
/// Errors: `trackLocked`, `invalidEdit` (an unknown clip or instance).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn move_effect(
    app: AppHandle,
    state: State<'_, AppState>,
    effect: app_core::command::EffectInstanceRef,
    index: u32,
) -> Result<(), IpcError> {
    let command = app_core::command::MoveEffect::new(effect, index as usize);
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// Turns instances on or off (`setEffectEnabled`, the eye toggle): a disabled instance renders as
/// if it were absent. One undo step; nothing is recorded when nothing changes.
///
/// Errors: `trackLocked`, `invalidEdit` (no refs, an unknown clip or instance).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_effect_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    refs: Vec<app_core::command::EffectInstanceRef>,
    enabled: bool,
) -> Result<(), IpcError> {
    let command = app_core::command::SetEffectEnabled::new(refs, enabled);
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// Sets one parameter of instances (`setEffectParam`), an ADR-0006 gesture for sliders: `update`
/// per animation frame with the absolute value, `commit` on release, `cancelGesture` on Escape.
/// `param` `"mix"` is the intensity of packages with `mix` (filters). A parameter with keyframes
/// gets a keyframe at the timeline time `at`; a static one gets the value (the default removes
/// the stored entry).
///
/// Errors: `trackLocked`, `invalidEdit` (no refs, unknown clip, instance or parameter, a missing
/// package, a value of the wrong type or outside the manifest range, `at` outside the clip for a
/// keyframed parameter or outside ±2^53 flicks). A failed `update` keeps the last valid value.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "debug"))]
pub fn set_effect_param(
    app: AppHandle,
    state: State<'_, AppState>,
    refs: Vec<app_core::command::EffectInstanceRef>,
    param: String,
    value: app_core::effects::ParamValue,
    at: Time,
    phase: EditPhase,
) -> Result<(), IpcError> {
    let at = ipc_time(at)?;
    let project = state.snapshot();
    let mut default = None;
    for r in &refs {
        let manifest = instance_manifest(&project, &state.effects, r)?;
        check_param(manifest, &param, &value)?;
        default = manifest.param(&param).map(|spec| spec.default_value());
    }
    let mut command = app_core::command::SetEffectParam::new(refs, param, value, at);
    if let Some(default) = default {
        command = command.with_default(default);
    }
    state.edit(&app, |doc| {
        let changes = command.changes(&doc.committed())?;
        edit_if_changed(doc, phase, changes, Box::new(command))
    })?;
    Ok(())
}

/// Puts instances back to their package defaults, intensity 1 and no keyframes (`resetEffect`).
/// The LUT of an `adjust` instance stays. One undo step.
///
/// Errors: `trackLocked`, `invalidEdit` (no refs, an unknown clip or instance).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn reset_effect(
    app: AppHandle,
    state: State<'_, AppState>,
    refs: Vec<app_core::command::EffectInstanceRef>,
) -> Result<(), IpcError> {
    let command = app_core::command::ResetEffect::new(refs);
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// Creates an adjustment clip holding one filter, `adjust` or effect (`addAdjustmentClip`): it
/// grades everything below it on the canvas for its time range. On `track` (an adjustment
/// track) or, with `null`, on a new adjustment track at the top of the overlays. `duration`
/// `null` is 5 s; it is rounded to whole project frames. Returns the new clip's id.
///
/// Errors: `overlap` (the span on `track` is occupied), `trackLocked`, `invalidEdit` (unknown
/// package or one that does not go on clips, invalid settings, `track` not an adjustment track,
/// a time outside ±2^53 flicks or a negative start).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn add_adjustment_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    track: Option<TrackId>,
    start: Time,
    duration: Option<Time>,
    effect: EffectId,
    settings: Option<app_core::effects::EffectSettings>,
) -> Result<ClipId, IpcError> {
    let command = adjustment_command(
        &state.effects,
        state.snapshot().settings.frame_rate,
        track,
        start,
        duration,
        effect,
        settings.unwrap_or_default(),
    )?;
    let id = command.clip_id();
    state.edit(&app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(id)
}

/// The edit of [`add_adjustment_clip`], checked against the catalogue.
pub(crate) fn adjustment_command(
    catalog: &app_core::effects::EffectCatalog,
    rate: FrameRate,
    track: Option<TrackId>,
    start: Time,
    duration: Option<Time>,
    effect: EffectId,
    settings: app_core::effects::EffectSettings,
) -> Result<app_core::command::AddAdjustmentClip, IpcError> {
    let manifest = clip_effect(catalog, &effect)?;
    check_settings(manifest, &settings)?;
    let start = ipc_time(start)?;
    let duration = duration
        .map(ipc_time)
        .transpose()?
        .map(|d| still_duration(d, rate));
    Ok(app_core::command::AddAdjustmentClip::new(
        track,
        start,
        duration,
        EffectRef {
            id: effect,
            version: manifest.version,
        },
        settings,
    ))
}

/// Auto adjust (F2.32, F4.04, design `auto-enhance-cover.md` §2): for each listed media or freeze
/// clip, renders up to five frames spread over the clip (alone, its own looks left out) at
/// 256 px, finds the faces in them, measures them together and sets `temperature`, `tint`,
/// `exposure`, `blacks`, `whites`, `contrast`, `brightness` and `vibrance` of its `adjust`
/// instance (added when the clip has none; keyframed parameters get a keyframe at `at`). The
/// user's other adjust values stay. One undo step for every clip. Colour, text and adjustment
/// clips are skipped.
///
/// Errors: `invalidEdit` (no listed clip shows media), `unavailable` (no GPU, or `adjust` is not
/// installed), `io` (no frame could be rendered, e.g. the media is offline), `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn auto_adjust(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    at: Time,
) -> Result<(), IpcError> {
    let at = ipc_time(at)?;
    let adjust = adjust_ref(&state.effects)?;
    let project = state.snapshot();
    let media: Vec<ClipId> = clips
        .into_iter()
        .filter(|id| {
            project
                .clip(*id)
                .is_some_and(|(_, clip)| clip.source.media().is_some() && clip.visual.is_some())
        })
        .collect();
    if media.is_empty() {
        return Err(IpcError::InvalidEdit("no listed clip shows media".into()));
    }
    let gpu = state
        .preview
        .as_ref()
        .filter(|preview| preview.is_available())
        .and_then(|preview| preview.gpu())
        .ok_or_else(|| IpcError::Unavailable("no GPU for auto adjust".into()))?;
    let sampled = {
        let project = std::sync::Arc::clone(&project);
        let media = media.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let mut detector = crate::face_blur::load_yunet()
                .inspect_err(|err| tracing::warn!(%err, "auto adjust without faces"))
                .ok();
            media
                .into_iter()
                .map(|clip| {
                    let frames: Vec<_> =
                        engine::render::sample_clip(std::sync::Arc::clone(&gpu), &project, clip)
                            .into_iter()
                            .map(|frame| auto_frame(frame, detector.as_deref_mut()))
                            .collect();
                    (!frames.is_empty()).then(|| (clip, app_core::adjust::auto(&frames)))
                })
                .collect::<Option<Vec<_>>>()
        })
        .await?
    }
    .ok_or_else(|| IpcError::Io("no frame of the clip could be rendered".into()))?;
    let mut commands: Vec<Box<dyn Command>> = Vec::new();
    for (clip, values) in sampled {
        let existing = project
            .clip(clip)
            .and_then(|(_, c)| c.effects.iter().find(|e| e.effect.id == adjust.id))
            .map(|e| e.id);
        match existing {
            None => {
                let settings = app_core::effects::EffectSettings {
                    params: values
                        .into_iter()
                        .filter(|(_, v)| *v != 0.0)
                        .map(|(k, v)| (k, app_core::effects::ParamValue::Number(v)))
                        .collect(),
                    mix: None,
                    lut: None,
                };
                commands.push(Box::new(app_core::command::AddEffect::new(
                    vec![clip],
                    adjust.clone(),
                    settings,
                )));
            }
            Some(effect) => {
                for (param, value) in values {
                    commands.push(Box::new(
                        app_core::command::SetEffectParam::new(
                            vec![app_core::command::EffectInstanceRef { clip, effect }],
                            param,
                            app_core::effects::ParamValue::Number(value),
                            at,
                        )
                        .with_default(app_core::effects::ParamValue::Number(0.0)),
                    ));
                }
            }
        }
    }
    let batch = Batch::new(HistoryLabel::AutoAdjust, commands);
    state.edit(&app, |doc| doc.execute(Box::new(batch)).map(Some))?;
    Ok(())
}

/// A sampled frame with its faces, as auto adjust measures it.
fn auto_frame(
    frame: engine::render::SampledFrame,
    detector: Option<&mut (dyn crate::face_blur::Detect + 'static)>,
) -> app_core::adjust::AutoFrame {
    let picture =
        engine::media::picture::RgbImage::from_rgba(frame.width, frame.height, &frame.rgba);
    let faces = detector
        .zip(picture)
        .and_then(|(detector, picture)| {
            detector
                .detect(&picture)
                .inspect_err(|err| tracing::warn!(%err, "auto adjust without faces"))
                .ok()
        })
        .unwrap_or_default();
    app_core::adjust::AutoFrame {
        width: frame.width,
        height: frame.height,
        rgba: frame.rgba,
        faces: faces
            .iter()
            .filter(|face| face.score >= vision::TrackerOptions::default().min_score)
            .map(vision::Face::bounds)
            .collect(),
    }
}

/// Copies the static values of a filter, `adjust` or a face retouching effect
/// (`EffectInfo.faces`) at `at` (no keyframes) to every other clip on the video tracks
/// (`applyEffectToAll`, F2.33, addendum §D): hidden tracks included, locked ones skipped; text,
/// caption, audio and adjustment tracks are not targets. Each target's instance of the same kind
/// is replaced. One undo step.
///
/// Errors: `invalidEdit` (unknown clip or instance, an instance of another kind, no
/// other clip to apply to, `at` outside ±2^53 flicks).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn apply_effect_to_all(
    app: AppHandle,
    state: State<'_, AppState>,
    source: app_core::command::EffectInstanceRef,
    at: Time,
) -> Result<(), IpcError> {
    let at = ipc_time(at)?;
    let project = state.snapshot();
    let manifest = instance_manifest(&project, &state.effects, &source)?;
    if !matches!(manifest.kind, EffectKind::Filter | EffectKind::Adjust) && !manifest.faces {
        return Err(IpcError::InvalidEdit(
            "only filters, adjust and face retouching apply to all clips".into(),
        ));
    }
    let command = app_core::command::ApplyEffectToAll::new(source, at)
        .after_leading(state.effects.leading_before(&manifest.id))
        .replacing(replaced_by(&state.effects, manifest));
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// Imports a `.cube` LUT (F2.36, addendum §B) and puts it on the `adjust` instance of every listed
/// clip (added where a clip has none). The file is read and parsed off the main thread; a LUT
/// already in the project with the same file is reused. One undo step (`importLut`); with no
/// clips only the project's LUT list changes. Returns the LUT's id.
///
/// Errors: `fileNotFound`, `io`, `invalidLut` (the message names the line), `unavailable`
/// (`adjust` is not installed), `trackLocked`, `invalidEdit`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn import_lut(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    path: String,
) -> Result<app_core::LutId, IpcError> {
    let adjust = adjust_ref(&state.effects)?;
    let path = std::path::absolute(PathBuf::from(path)).map_err(|err| IpcError::io(&err))?;
    let (path, lut) = tauri::async_runtime::spawn_blocking(move || {
        let lut = crate::luts::read(&path);
        (path, lut)
    })
    .await?;
    let lut = std::sync::Arc::new(lut?);
    let absolute = path.to_string_lossy().into_owned();
    let key = media_paths::path_key(&path);
    let project = state.snapshot();
    let existing = project
        .luts
        .iter()
        .find(|l| media_paths::path_key(Path::new(&l.path.absolute)) == key)
        .map(|l| l.id);
    let mut commands: Vec<Box<dyn Command>> = Vec::new();
    let id = match existing {
        Some(id) => id,
        None => {
            let add = app_core::command::AddLut::new(
                crate::luts::name_of(&path),
                app_core::media::MediaPath::absolute(absolute),
            );
            let id = add.lut_id();
            commands.push(Box::new(add));
            id
        }
    };
    if !clips.is_empty() {
        commands.push(Box::new(
            app_core::command::SetEffectLut::new(clips, Some(id), adjust)
                .labelled(HistoryLabel::ImportLut),
        ));
    }
    state.insert_lut(id, lut);
    if commands.is_empty() {
        return Ok(id);
    }
    let batch = Batch::new(HistoryLabel::ImportLut, commands);
    state.edit(&app, |doc| doc.execute(Box::new(batch)).map(Some))?;
    Ok(id)
}

/// Sets (`lut`) or clears (`null`) the LUT of each listed clip's `adjust` instance
/// (`setEffectLut`); a clip without one gets an `adjust` instance when a LUT is set. One undo
/// step; nothing is recorded when nothing changes.
///
/// Errors: `trackLocked`, `invalidEdit` (no clips, unknown clip or LUT), `unavailable` (`adjust`
/// is not installed).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn set_effect_lut(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    lut: Option<app_core::LutId>,
) -> Result<(), IpcError> {
    let command = app_core::command::SetEffectLut::new(clips, lut, adjust_ref(&state.effects)?);
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// Points the project's LUT `id` at another file ("Locate…" on a missing LUT, `relinkLut`): the
/// file is parsed first, then the path changes as one undo step and every instance using the LUT
/// renders with the new table.
///
/// Errors: `fileNotFound`, `io`, `invalidLut`, `invalidEdit` (unknown LUT).
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub async fn relink_lut(
    app: AppHandle,
    state: State<'_, AppState>,
    id: app_core::LutId,
    path: String,
) -> Result<(), IpcError> {
    if state.snapshot().lut(id).is_none() {
        return Err(IpcError::InvalidEdit(format!("unknown LUT {}", id.0)));
    }
    let path = std::path::absolute(PathBuf::from(path)).map_err(|err| IpcError::io(&err))?;
    let (path, lut) = tauri::async_runtime::spawn_blocking(move || {
        let lut = crate::luts::read(&path);
        (path, lut)
    })
    .await?;
    let lut = std::sync::Arc::new(lut?);
    state.insert_lut(id, lut);
    let command = app_core::command::SetLutPath::new(
        id,
        app_core::media::MediaPath::absolute(path.to_string_lossy()),
    );
    state.edit(&app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(())
}

/// The user's saved `adjust` presets (F2.35, addendum §F), oldest first. Not part of the
/// project; the list is the same in every project.
#[tauri::command]
#[specta::specta]
pub fn list_presets(state: State<'_, AppState>) -> Vec<crate::presets::UserPreset> {
    state.presets.list()
}

/// Saves the static non-default parameters of an `adjust` instance at `at` as a preset named
/// `name` (trimmed, 1..=64 characters; at most 200 presets). No keyframes, no intensity, no LUT.
/// Not an undo step. Returns the new list.
///
/// Errors: `invalidEdit` (unknown clip or instance, not an `adjust` instance, a bad name, too many
/// presets), `io`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn save_preset(
    state: State<'_, AppState>,
    source: app_core::command::EffectInstanceRef,
    at: Time,
    name: String,
) -> Result<Vec<crate::presets::UserPreset>, IpcError> {
    let at = ipc_time(at)?;
    let project = state.snapshot();
    let manifest = instance_manifest(&project, &state.effects, &source)?;
    if manifest.kind != EffectKind::Adjust {
        return Err(IpcError::InvalidEdit(
            "only adjust instances are presets".into(),
        ));
    }
    let (_, clip) = project
        .clip(source.clip)
        .ok_or_else(|| IpcError::from(CommandError::ClipNotFound(source.clip)))?;
    let instance = clip
        .effect(source.effect)
        .ok_or_else(|| IpcError::from(CommandError::EffectNotFound(source.effect)))?;
    let local = (at - clip.start).clamp(Time::ZERO, clip.duration);
    let params = instance
        .params_at(manifest, local)
        .into_iter()
        .filter(|(name, value)| {
            manifest
                .param(name)
                .is_some_and(|spec| spec.default_value() != *value)
        })
        .collect();
    state.presets.save(crate::presets::UserPreset {
        id: Uuid::now_v7().to_string(),
        name,
        effect: instance.effect.clone(),
        params,
    })
}

/// Deletes the preset `id`. Not an undo step. Returns the new list.
///
/// Errors: `invalidEdit` (unknown preset), `io`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn delete_preset(
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<crate::presets::UserPreset>, IpcError> {
    state.presets.delete(&id)
}

/// The user's saved text styles (F2.17), oldest first. App data, the same in every project.
#[tauri::command]
#[specta::specta]
pub fn list_text_presets(state: State<'_, AppState>) -> Vec<crate::presets::TextPreset> {
    state.presets.list_text()
}

/// Saves the committed style of title `clip` as `name` (trimmed, 1..=64 characters; at most 200
/// text presets). Not an undo step. Returns the new list.
///
/// Errors: `invalidEdit` (unknown clip, not a title, bad name, too many), `io`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn save_text_preset(
    state: State<'_, AppState>,
    clip: ClipId,
    name: String,
) -> Result<Vec<crate::presets::TextPreset>, IpcError> {
    let style = {
        let project = state.committed();
        let (_, found) = project
            .clip(clip)
            .ok_or_else(|| IpcError::InvalidEdit(format!("unknown clip {clip:?}")))?;
        match &found.source {
            app_core::ClipSource::Text { style, .. } => style.clone(),
            _ => {
                return Err(IpcError::InvalidEdit(
                    "only titles have a text style".into(),
                ));
            }
        }
    };
    state.presets.save_text(&name, style)
}

/// Deletes the text preset `id`. Not an undo step. Returns the new list.
///
/// Errors: `invalidEdit` (unknown id), `io`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn delete_text_preset(
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<crate::presets::TextPreset>, IpcError> {
    state.presets.delete_text(&id)
}

/// Applies the preset `id` to every listed clip (`addEffect`: replaces the clip's `adjust`
/// instance, keeping no LUT). An older preset is migrated with the package's steps. One undo
/// step.
///
/// Errors: `invalidEdit` (unknown preset, a preset of a newer package version or of a package
/// that is not installed, no listed clip holds effects), `trackLocked`.
#[tauri::command]
#[specta::specta]
#[tracing::instrument(skip_all, err(Debug, level = "warn"))]
pub fn apply_preset(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<ClipId>,
    id: String,
) -> Result<(), IpcError> {
    let preset = state
        .presets
        .get(&id)
        .ok_or_else(|| IpcError::InvalidEdit(format!("unknown preset {id}")))?;
    let manifest = clip_effect(&state.effects, &preset.effect.id)?;
    if preset.effect.version > manifest.version {
        return Err(IpcError::InvalidEdit(format!(
            "the preset needs {} version {}",
            manifest.id.as_str(),
            preset.effect.version
        )));
    }
    let mut params = preset.params;
    manifest.migrate_params(preset.effect.version, &mut params);
    // Values the package no longer knows or accepts are dropped, not an error.
    params.retain(|name, value| check_param(manifest, name, value).is_ok());
    let settings = app_core::effects::EffectSettings {
        params,
        mix: None,
        lut: None,
    };
    let command = app_core::command::AddEffect::new(
        clips,
        EffectRef {
            id: manifest.id.clone(),
            version: manifest.version,
        },
        settings,
    )
    .replacing(replaced_by(&state.effects, manifest));
    state.edit(&app, |doc| {
        let changes = command.changes(doc.project())?;
        edit_if_changed(doc, EditPhase::Commit, changes, Box::new(command))
    })?;
    Ok(())
}

/// The before/after split of the preview (F2.37, addendum §G): left of the centre divider the
/// frame without filters, `adjust`, effects and adjustment clips, right of it with them.
/// Preview only: never saved, never exported. Reset it to off when the project closes.
/// Fire-and-forget; nothing happens without a preview engine.
#[tauri::command]
#[specta::specta]
pub fn set_preview_compare(state: State<'_, AppState>, enabled: bool) {
    if let Some(preview) = &state.preview {
        preview.set_compare(enabled);
    }
}

#[cfg(test)]
mod effect_tests {
    use app_core::command::{AnimTarget, EffectInstanceRef};
    use app_core::effects::{EffectInstance, EffectInstanceId, EffectSettings, ParamValue};
    use app_core::{Clip, Rgba8};

    use super::*;

    fn catalog() -> app_core::effects::EffectCatalog {
        crate::effects::load(Some(&crate::effects::repository_dir()))
    }

    fn id(text: &str) -> EffectId {
        text.parse().unwrap()
    }

    #[test]
    fn settings_are_checked_against_the_manifest() {
        let catalog = catalog();
        let adjust = catalog.get(&id("adjust")).unwrap();
        let mut settings = EffectSettings::default();
        settings
            .params
            .insert("exposure".into(), ParamValue::Number(0.5));
        assert!(check_settings(adjust, &settings).is_ok());
        settings
            .params
            .insert("exposure".into(), ParamValue::Number(1.5));
        assert!(check_settings(adjust, &settings).is_err(), "out of range");
        let mix = EffectSettings {
            mix: Some(0.5),
            ..Default::default()
        };
        assert!(check_settings(adjust, &mix).is_err(), "adjust has no mix");
        let filter = catalog.get(&id("mono-noir")).unwrap();
        assert!(check_settings(filter, &mix).is_ok());
        let lut = EffectSettings {
            lut: Some(app_core::LutId::new()),
            ..Default::default()
        };
        assert!(check_settings(filter, &lut).is_err(), "filters take no LUT");
        assert!(check_param(filter, "mix", &ParamValue::Number(1.2)).is_err());
    }

    #[test]
    fn filters_replace_filters_and_effects_stack() {
        let catalog = catalog();
        let filters = replaced_by(&catalog, catalog.get(&id("mono-noir")).unwrap());
        assert!(filters.contains(&id("warm-film")) && filters.contains(&id("vivid-pop")));
        assert!(!filters.contains(&id("adjust")));
        assert_eq!(
            replaced_by(&catalog, catalog.get(&id("adjust")).unwrap()),
            vec![id("adjust")]
        );
        assert!(replaced_by(&catalog, catalog.get(&id("gaussian-blur")).unwrap()).is_empty());
        assert!(
            clip_effect(&catalog, &id("fade-in")).is_err(),
            "animations are not clip effects"
        );
    }

    #[test]
    fn keyframe_targets_need_an_animatable_parameter() {
        let catalog = catalog();
        let mut project = Project::new("Effects");
        let mut clip = Clip::color("C", Time::ZERO, Time::from_seconds(2), Rgba8::BLACK);
        let adjust = EffectInstance::new(
            EffectInstanceId::new(),
            EffectRef {
                id: id("adjust"),
                version: 1,
            },
            &EffectSettings::default(),
        );
        let filter = EffectInstance::new(
            EffectInstanceId::new(),
            EffectRef {
                id: id("mono-noir"),
                version: 1,
            },
            &EffectSettings::default(),
        );
        let (adjust_id, filter_id) = (adjust.id, filter.id);
        clip.effects = vec![adjust, filter];
        let clip_id = clip.id;
        project.tracks[0].clips.push(clip);
        let target = |effect, param: &str| AnimRef {
            clip: clip_id,
            target: AnimTarget::Effect {
                effect,
                param: param.into(),
            },
        };
        let defaults =
            effect_targets(&project, &catalog, &[target(adjust_id, "exposure")]).unwrap();
        assert_eq!(
            defaults,
            vec![(adjust_id, "exposure".to_owned(), ParamValue::Number(0.0))]
        );
        assert!(
            effect_targets(&project, &catalog, &[target(filter_id, "mix")])
                .unwrap()
                .is_empty()
        );
        assert!(effect_targets(&project, &catalog, &[target(adjust_id, "mix")]).is_err());
        assert!(effect_targets(&project, &catalog, &[target(adjust_id, "nope")]).is_err());
        let gone = EffectInstanceRef {
            clip: clip_id,
            effect: EffectInstanceId::new(),
        };
        assert!(instance_manifest(&project, &catalog, &gone).is_err());
    }
}
