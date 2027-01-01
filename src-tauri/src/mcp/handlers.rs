//! Executes MCP tool calls against the running app's [`AppState`].
//!
//! Every mutating tool goes through `AppState::edit` with an `app_core` command, so the UI updates
//! live (`project-changed`) and `Ctrl+Z` undoes it (design `mcp-server.md` §4.2, ADR-0006).
//! Timestamps arrive as `f64` seconds and are converted to `i64` flicks here, never in the MCP
//! client (design §6.2).

mod animate;
mod automatic;
mod frame_rate;
mod local_ai;
mod markers;
mod metadata;
mod pictures;
mod project_files;
mod structure;
#[cfg(test)]
mod testing;
mod transcript;
mod transitions;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use app_core::command::{
    AddClips, Batch, Command, CommandError, DeleteClips, Edge, HistoryLabel, MoveClips,
    NewClipSource, Placement, PropertyValue, SetClipProperty, SetClipReverse, SetClipSpeed,
    SetProjectSettings, SetSpeedCurve, SetText, SetTextStyle, SplitClips, TextStyleValue,
    TrackTarget, TrimClip,
};
use app_core::effects::{
    EffectCatalog, EffectId, EffectSettings, ParamSpec, ParamType, ParamValue,
};
use app_core::{
    ClipId, Document, FrameRate, MAX_IPC_FLICKS, MediaAsset, MediaId, Project, ProjectSettings,
    Speed, SpeedCurveChoice, SpeedCurvePreset, Time, TrackKind,
};
use base64::Engine as _;
use engine::render::{FailedMedia, OfflineOptions, OfflineRenderer, OutputFormat};
use engine::transport::SeekMode;
use mcp::{ToolContent, ToolOutcome};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};
use uuid::Uuid;

use crate::ipc::IpcError;
use crate::ipc::types::{
    ClipSourceView, ClipView, EffectInstanceView, ExportQuality, ExportRange, ExportResolution,
    ExportSettings, ExportTarget, JobId, MediaView, ProjectView, VideoCodec, VideoExportSettings,
};
use crate::jobs::JobSnapshot;
use crate::state::AppState;

/// Longest import the tool waits for before returning the job id (the schema caps `waitSec` here).
const DEFAULT_WAIT_SECONDS: f64 = 30.0;
/// Default width of a `capture_frame_at` image.
const DEFAULT_FRAME_WIDTH: u32 = 960;

/// Runs one tool. Unknown names and bad arguments become `isError` results, never a panic.
pub(super) async fn dispatch(app: &AppHandle, tool: &str, arguments: Value) -> ToolOutcome {
    let result = match tool {
        "get_project_summary" => Ok(project_summary(app)),
        "list_media" => Ok(list_media(app)),
        "get_history" => Ok(get_history(app)),
        "undo" => undo_redo(app, &arguments, true),
        "redo" => undo_redo(app, &arguments, false),
        "set_playhead" => set_playhead(app, &arguments),
        "import_media" => import_media(app, &arguments).await,
        "add_clip" => add_clip(app, &arguments),
        "split_clip" => split_clip(app, &arguments),
        "trim_clip" => trim_clip(app, &arguments),
        "move_clip" => move_clip(app, &arguments),
        "delete_clip" => delete_clip(app, &arguments),
        "get_job_status" => get_job_status(app, &arguments),
        "cancel_job" => automatic::cancel_job(app, &arguments).await,
        "capture_frame_at" => capture_frame_at(app, &arguments).await,
        "capture_media_frames" => pictures::capture_media_frames(app, &arguments).await,
        "detect_scenes" => automatic::detect_scenes(app, &arguments).await,
        "find_highlights" => automatic::find_highlights(app, &arguments).await,
        "add_highlights" => automatic::add_highlights(app, &arguments).await,
        "prepare_auto_edit" => automatic::prepare_auto_edit(app, &arguments).await,
        "plan_auto_edit" => automatic::plan_auto_edit(app, &arguments),
        "create_auto_edit" => automatic::create_auto_edit(app, &arguments),
        "search_content" => local_ai::search_content(app, &arguments).await,
        "index_content" => local_ai::index_content(app, &arguments).await,
        "auto_adjust" => local_ai::auto_adjust(app, &arguments).await,
        "suggest_covers" => local_ai::suggest_covers(app, &arguments).await,
        "remove_background" => local_ai::remove_background(app, &arguments).await,
        "prepare_cutouts" => local_ai::prepare_cutouts(app, &arguments).await,
        "track_object" => local_ai::track_object(app, &arguments).await,
        "remove_object" => local_ai::remove_object(app, &arguments).await,
        "restore_object" => local_ai::restore_object(app, &arguments),
        "get_transcript" => transcript::get_transcript(app, &arguments),
        "generate_captions" => generate_captions(app, &arguments).await,
        "add_text" => add_text(app, &arguments),
        "update_text" => update_text(app, &arguments),
        "set_clip_volume" => set_clip_volume(app, &arguments),
        "set_clip_speed" => set_clip_speed_tool(app, &arguments),
        "list_effects" => Ok(list_effects(app)),
        "apply_effect" => apply_effect(app, &arguments).await,
        "set_project_format" => set_project_format(app, &arguments),
        "get_project_metadata" => Ok(metadata::get_project_metadata(app)),
        "set_project_metadata" => metadata::set_project_metadata(app, &arguments),
        "export_video" => export_video(app, &arguments).await,
        "list_markers" => Ok(markers::list_markers(app)),
        "add_markers" => markers::add_markers(app, &arguments),
        "clear_markers" => markers::clear_markers(app, &arguments),
        "set_clip_property" => animate::set_clip_property(app, &arguments),
        "toggle_keyframe" => animate::toggle_keyframe(app, &arguments),
        "remove_keyframes" => animate::remove_keyframes(app, &arguments),
        "clear_animation" => animate::clear_animation(app, &arguments),
        "set_keyframe_easing" => animate::set_keyframe_easing(app, &arguments),
        "list_animations" => Ok(animate::list_animations(app)),
        "set_clip_animation" => animate::set_clip_animation(app, &arguments),
        "set_clip_animation_duration" => animate::set_clip_animation_duration(app, &arguments),
        "list_transitions" => Ok(transitions::list_transitions(app)),
        "set_transition" => transitions::set_transition(app, &arguments),
        "set_transition_duration" => transitions::set_transition_duration(app, &arguments),
        "set_transition_param" => transitions::set_transition_param(app, &arguments),
        "apply_transition_to_all_cuts" => {
            transitions::apply_transition_to_all_cuts(app, &arguments)
        }
        "add_track" => structure::add_track(app, &arguments),
        "remove_track" => structure::remove_track(app, &arguments),
        "move_track" => structure::move_track(app, &arguments),
        "set_track_flag" => structure::set_track_flag(app, &arguments),
        "add_shape" => structure::add_shape(app, &arguments),
        "update_shape_style" => structure::update_shape_style(app, &arguments),
        "add_color_clip" => structure::add_color_clip(app, &arguments),
        "add_adjustment_layer" => structure::add_adjustment_layer(app, &arguments),
        "remove_media" => structure::remove_media(app, &arguments),
        "save_project" => project_files::save_project(app).await,
        "save_project_as" => project_files::save_project_as(app, &arguments).await,
        "open_project" => project_files::open_project(app, &arguments).await,
        "new_project" => project_files::new_project(app, &arguments),
        "import_subtitles" => project_files::import_subtitles(app, &arguments).await,
        "export_subtitles" => project_files::export_subtitles(app, &arguments).await,
        other => Err(format!(
            "unknown tool '{other}'; call tools/list for the available tools"
        )),
    };
    match result {
        Ok(outcome) => outcome,
        Err(message) => ToolOutcome::error(message),
    }
}

// ---- Inspection -------------------------------------------------------------------------------
//
// The project summary is built from `ProjectState`'s view types (the same the UI gets), with every
// `Time` printed as seconds: no flick integers and no raw `Project` reach the LLM (design §4.1).

fn project_summary(app: &AppHandle) -> ToolOutcome {
    let state = app.state::<AppState>();
    let project_state = state.project_state();
    let project = &project_state.project;
    let (width, height) = (project.settings.width, project.settings.height);
    let tick = state.playback_tick();
    let cutouts = state.cutouts.as_ref();
    let cutouts = cutouts.map_or_else(Vec::new, |cutouts| cutouts.states_now().clips);
    let mut summary = json!({
        "name": project.name,
        "canvas": {
            "width": width,
            "height": height,
            "aspect": aspect(width, height),
            "frameRate": frame_rate::printed(project.settings.frame_rate.as_f64()),
            "sampleRate": project.settings.sample_rate,
        },
        "durationSec": seconds(project.duration),
        "playheadSec": seconds(tick.time),
        "magnetic": project.magnetic,
        "openCompounds": project.open_compounds.iter()
            .map(|crumb| json!({ "clipId": crumb.clip, "name": crumb.name }))
            .collect::<Vec<_>>(),
        "filePath": project_state.file_path,
        "dirty": project_state.dirty,
        "trackCount": project.tracks.len(),
        "mediaCount": listed_media(project).count(),
        "markerCount": project.markers.len(),
        "tracks": project.tracks.iter()
            .map(|track| track_json(track, project, &cutouts)).collect::<Vec<_>>(),
        "history": {
            "canUndo": project_state.history.can_undo,
            "canRedo": project_state.history.can_redo,
            "entries": project_state.history.entries.len(),
            "cursor": project_state.history.current,
        },
    });
    if let Some(metadata) = metadata::summary_json(&project.metadata) {
        summary["metadata"] = metadata;
    }
    if let Some(warning) = frame_rate::project_warning(project) {
        summary["frameRateWarning"] = json!(warning);
    }
    let jobs = local_ai::running_json(&state.jobs.list().jobs);
    if !jobs.is_empty() {
        summary["runningJobs"] = json!(jobs);
    }
    ToolOutcome::json(&summary)
}

fn track_json(
    track: &crate::ipc::types::TrackView,
    project: &ProjectView,
    cutouts: &[crate::ipc::types::ClipCutout],
) -> Value {
    let clip = |clip: &ClipView| {
        let mut json = clip_json(clip);
        local_ai::add_clip_state(&mut json, clip, &project.tracked_regions, cutouts);
        json
    };
    json!({
        "trackId": track.id,
        "kind": track.kind,
        "name": track.name,
        "main": track.id == project.main_track,
        "muted": track.muted,
        "hidden": track.hidden,
        "locked": track.locked,
        "clips": track.clips.iter().map(clip).collect::<Vec<_>>(),
    })
}

fn clip_json(clip: &ClipView) -> Value {
    let (kind, media, source_in, speed, reversed, text, source_time) = match &clip.source {
        ClipSourceView::Media {
            media,
            source_in,
            speed,
            reverse,
            ..
        } => (
            "media",
            Some(*media),
            Some(*source_in),
            Some(speed.percent()),
            *reverse,
            None,
            None,
        ),
        ClipSourceView::Freeze { media, source_time } => (
            "freeze",
            Some(*media),
            None,
            None,
            false,
            None,
            Some(*source_time),
        ),
        ClipSourceView::Color { .. } => ("color", None, None, None, false, None, None),
        ClipSourceView::Text { content, .. } => (
            "text",
            None,
            None,
            None,
            false,
            Some(text_preview(content)),
            None,
        ),
        ClipSourceView::Adjustment {} => ("adjustment", None, None, None, false, None, None),
        ClipSourceView::Shape { .. } => ("shape", None, None, None, false, None, None),
        ClipSourceView::Compound {
            source_in,
            speed,
            reverse,
            ..
        } => (
            "compound",
            None,
            Some(*source_in),
            Some(speed.percent()),
            *reverse,
            None,
            None,
        ),
    };
    let mut json = json!({
        "clipId": clip.id,
        "name": clip.name,
        "kind": kind,
        "startSec": seconds(clip.start),
        "durationSec": seconds(clip.duration),
        "endSec": seconds(clip.start + clip.duration),
        "mediaId": media,
        "sourceInSec": source_in.map(seconds),
        "sourceTimeSec": source_time.map(seconds),
        "speedPercent": speed,
        "speedCurve": clip.speed_curve.as_ref().map(|curve| &curve.points),
        "reversed": reversed,
        "text": text,
        "effects": clip.effects.iter().map(effect_json).collect::<Vec<_>>(),
        "transition": clip.transition.as_ref()
            .map(|t| transitions::transition_fields(&t.effect.id, t.duration, &t.params)),
        "hasAudio": clip.audio.is_some(),
        "linkId": clip.link,
        "groupId": clip.group,
    });
    if let Some(map) = json.as_object_mut() {
        animate::add_look(
            map,
            clip.start,
            clip.visual.as_ref(),
            clip.audio.as_ref(),
            &clip.animations,
        );
        match &clip.source {
            ClipSourceView::Shape { style } => {
                map.insert("shape".into(), structure::shape_json(style));
            }
            ClipSourceView::Color { color } => {
                map.insert("color".into(), json!(color.to_string()));
            }
            _ => {}
        }
    }
    json
}

/// One filter, adjustment or effect of a clip: what differs from the package's defaults.
fn effect_json(effect: &EffectInstanceView) -> Value {
    let mut json = json!({ "effectId": effect.effect.id });
    if !effect.enabled {
        json["enabled"] = json!(false);
    }
    if effect.mix.is_animated() || effect.mix.value != 1.0 {
        json["mix"] = json!(number(effect.mix.value));
    }
    if !effect.params.is_empty() {
        json["params"] = effect
            .params
            .iter()
            .map(|(name, param)| (name.clone(), param_json(&param.value)))
            .collect::<serde_json::Map<_, _>>()
            .into();
    }
    json
}

/// The media the user sees: without the files the app made for removed objects.
fn listed_media(project: &ProjectView) -> impl Iterator<Item = &MediaView> {
    project.media.iter().filter(|item| !item.patch)
}

fn list_media(app: &AppHandle) -> ToolOutcome {
    let state = app.state::<AppState>();
    let project = state.project_state().project;
    let media = listed_media(&project)
        .map(|item| {
            json!({
                "mediaId": item.id,
                "name": item.file_name,
                "path": item.path,
                "kind": item.kind,
                "durationSec": item.duration.map(seconds),
                "width": item.display_width,
                "height": item.display_height,
                "frameRate": item.frame_rate.map(|rate| frame_rate::printed(rate.as_f64())),
                "videoCodec": item.video_codec,
                "status": item.status,
                "usedBy": item.used_by,
            })
        })
        .collect::<Vec<_>>();
    ToolOutcome::json(&json!({ "mediaCount": media.len(), "media": media }))
}

fn get_history(app: &AppHandle) -> ToolOutcome {
    let history = app.state::<AppState>().project_state().history;
    let entries = history
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            json!({
                "index": index,
                "label": entry.label,
                "applied": index < history.current as usize,
            })
        })
        .collect::<Vec<_>>();
    ToolOutcome::json(&json!({
        "entries": entries,
        "cursor": history.current,
        "canUndo": history.can_undo,
        "canRedo": history.can_redo,
        "undoLabel": history.undo_label,
        "redoLabel": history.redo_label,
    }))
}

// ---- History and transport --------------------------------------------------------------------

fn undo_redo(app: &AppHandle, args: &Value, undo: bool) -> Result<ToolOutcome, String> {
    let steps = opt_u32(args, "steps")?.unwrap_or(1).clamp(1, 50) as usize;
    let mut moved = 0usize;
    state_edit(app, |doc| {
        for _ in 0..steps {
            let changed = if undo { doc.undo() } else { doc.redo() };
            if !changed {
                break;
            }
            moved += 1;
        }
        Ok((moved > 0).then_some(moved))
    })?;
    if moved == 0 {
        return Err(if undo {
            "nothing to undo".into()
        } else {
            "nothing to redo".into()
        });
    }
    let history = app.state::<AppState>().project_state().history;
    Ok(ToolOutcome::json(&json!({
        "steps": moved,
        "canUndo": history.can_undo,
        "canRedo": history.can_redo,
    })))
}

fn set_playhead(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let at = required_time(args, "atSec")?;
    let state = app.state::<AppState>();
    // The schema promises clamping to the project; the transport itself accepts any time.
    let end = state.snapshot().duration();
    let at = at.min(end);
    state
        .seek(at, SeekMode::Exact)
        .map_err(|err| err.to_string())?;
    Ok(ToolOutcome::json(&json!({ "playheadSec": seconds(at) })))
}

// ---- Media and timeline editing ---------------------------------------------------------------

async fn import_media(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let paths = required_strings(args, "paths")?;
    if paths.is_empty() {
        return Err("paths must name at least one file or folder".into());
    }
    let wait = opt_f64(args, "waitSec")?.unwrap_or(DEFAULT_WAIT_SECONDS);
    let state = app.state::<AppState>();
    let before: Vec<MediaId> = state.snapshot().media.iter().map(|m| m.id).collect();
    let job = crate::import::start(&state.jobs, paths.into_iter().map(Into::into).collect());
    let finished = wait_for_job(app, job, Duration::from_secs_f64(wait.clamp(0.0, 120.0))).await;
    let project_state = state.project_state();
    let added = project_state
        .project
        .media
        .iter()
        .filter(|item| !before.contains(&item.id))
        .map(|item| {
            json!({
                "mediaId": item.id,
                "name": item.file_name,
                "kind": item.kind,
                "durationSec": item.duration.map(seconds),
                "width": item.display_width,
                "height": item.display_height,
            })
        })
        .collect::<Vec<_>>();
    let status = job_status(finished.as_ref());
    if status == "failed" {
        return Err(format!(
            "the import job failed; no media was added (call get_job_status with jobId {})",
            job.0
        ));
    }
    Ok(ToolOutcome::json(&json!({
        "jobId": job,
        "status": status,
        "added": added,
    })))
}

fn add_clip(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let media = MediaId(required_uuid(args, "mediaId")?);
    let state = app.state::<AppState>();
    let preference = state.preferences().get().default_image_duration;
    let (ids, matched) = state
        .edit_adding(app, |project| {
            add_clip_command(project, args, media, preference).map_err(IpcError::InvalidEdit)
        })
        .map_err(|err| err.to_string())?;
    let answer = frame_rate::add_answer(&state.snapshot(), media, &ids, matched);
    Ok(ToolOutcome::json(&answer))
}

/// The edit `add_clip` asks for in `project`, on its frames, and the ids of the new clips.
fn add_clip_command(
    project: &Project,
    args: &Value,
    media: MediaId,
    image_duration: Time,
) -> Result<(Box<dyn Command>, Vec<ClipId>), String> {
    let placement = placement(project, args)?;
    check_placement(project, media, &placement)?;
    let image_duration = still_duration(image_duration, project.settings.frame_rate);
    let command = AddClips::new(vec![NewClipSource::Media { media }], placement)
        .with_image_duration(image_duration);
    let ids = command.clip_ids().to_vec();
    Ok((Box::new(command), ids))
}

/// `placement` (default `append`) with the `atSec` and `trackId` it needs.
fn placement(project: &Project, args: &Value) -> Result<Placement, String> {
    let at = || Ok::<_, String>(timeline_time(project, required_time(args, "atSec")?));
    Ok(match opt_str(args, "placement")?.unwrap_or("append") {
        "append" => Placement::Append,
        "insert" => Placement::Insert { at: at()? },
        "overlay" => Placement::Overlay { at: at()? },
        "drop" => {
            let start = at()?;
            let track = opt_track_id(args, "trackId")?
                .map_or(TrackTarget::New { index: 0 }, |track| {
                    TrackTarget::Existing { track }
                });
            Placement::Drop { track, start }
        }
        other => {
            return Err(format!(
                "placement must be append, insert, overlay or drop, not '{other}'"
            ));
        }
    })
}

/// Sound has no picture to insert or lay over: says which placements work instead.
fn check_placement(project: &Project, media: MediaId, placement: &Placement) -> Result<(), String> {
    let audio = project
        .media
        .iter()
        .any(|asset| asset.id == media && asset.kind == app_core::MediaKind::Audio);
    if audio
        && matches!(
            placement,
            Placement::Insert { .. } | Placement::Overlay { .. }
        )
    {
        return Err(
            "audio cannot be inserted or overlaid; use placement append, or drop with atSec and \
             the trackId of an audio track"
                .into(),
        );
    }
    Ok(())
}

fn split_clip(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let at = timeline_time(
        &app.state::<AppState>().snapshot(),
        required_time(args, "atSec")?,
    );
    let clips = opt_clip_ids(args, "clipIds")?.unwrap_or_default();
    let command = SplitClips::new(clips, at);
    let added = state_edit(app, |doc| {
        let before = doc.snapshot();
        doc.execute(Box::new(command))?;
        Ok(Some(app_core::timeline::added_clips(
            &before,
            doc.project(),
        )))
    })?
    .unwrap_or_default();
    if added.is_empty() {
        return Err(format!(
            "no clip was split at {} s (nothing there, or the halves would be shorter than a frame)",
            seconds(at)
        ));
    }
    Ok(ToolOutcome::json(
        &json!({ "splitAtSec": seconds(at), "newClipIds": added }),
    ))
}

fn trim_clip(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let clip = ClipId(required_uuid(args, "clipId")?);
    let edge = match required_str(args, "edge")? {
        "start" => Edge::Start,
        "end" => Edge::End,
        other => return Err(format!("edge must be start or end, not '{other}'")),
    };
    let time = timeline_time(
        &app.state::<AppState>().snapshot(),
        required_time(args, "toSec")?,
    );
    let ripple = opt_bool(args, "ripple")?.unwrap_or(false);
    let command = TrimClip::new(clip, edge, time, true).with_ripple(ripple);
    state_edit(app, |doc| doc.execute(Box::new(command)).map(|_| Some(())))?;
    let clip = snapshot_clip(app, clip)?;
    Ok(ToolOutcome::json(&json!({
        "clipId": clip.id,
        "startSec": seconds(clip.start),
        "durationSec": seconds(clip.duration),
    })))
}

fn move_clip(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let clips = opt_clip_ids(args, "clipIds")?.unwrap_or_default();
    if clips.is_empty() {
        return Err("clipIds must name at least one clip".into());
    }
    let anchor = opt_str(args, "anchorClipId")?
        .map(|id| parse_uuid(id, "anchorClipId").map(ClipId))
        .transpose()?
        .unwrap_or(clips[0]);
    let start = timeline_time(
        &app.state::<AppState>().snapshot(),
        required_time(args, "startSec")?,
    );
    let track = match (opt_str(args, "trackId")?, opt_u32(args, "newTrackIndex")?) {
        (Some(id), _) => TrackTarget::Existing {
            track: app_core::TrackId(parse_uuid(id, "trackId")?),
        },
        (None, Some(index)) => TrackTarget::New { index },
        (None, None) => {
            let project = app.state::<AppState>().snapshot();
            let track_id = project
                .tracks
                .iter()
                .find_map(|track| {
                    track
                        .clips
                        .iter()
                        .any(|clip| clip.id == anchor)
                        .then_some(track.id)
                })
                .ok_or_else(|| format!("clip {anchor} is not in the project"))?;
            TrackTarget::Existing { track: track_id }
        }
    };
    let command = MoveClips::new(clips, anchor, start, track, true);
    state_edit(app, |doc| doc.execute(Box::new(command)).map(|_| Some(())))?;
    let clip = snapshot_clip(app, anchor)?;
    Ok(ToolOutcome::json(&json!({
        "anchorClipId": clip.id,
        "startSec": seconds(clip.start),
        "endSec": seconds(clip.start + clip.duration),
    })))
}

fn delete_clip(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let clips = opt_clip_ids(args, "clipIds")?.unwrap_or_default();
    if clips.is_empty() {
        return Err("clipIds must name at least one clip".into());
    }
    let ripple = opt_bool(args, "ripple")?.unwrap_or(false);
    let command = DeleteClips::new(clips.clone(), ripple);
    state_edit(app, |doc| doc.execute(Box::new(command)).map(|_| Some(())))?;
    Ok(ToolOutcome::json(&json!({
        "deleted": clips,
        "ripple": ripple,
        "durationSec": seconds(app.state::<AppState>().snapshot().duration()),
    })))
}

fn get_job_status(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let id = JobId(required_uuid(args, "jobId")?);
    Ok(ToolOutcome::json(&job_answer(app, id)?))
}

/// How job `id` is doing, with what it found once it is done.
fn job_answer(app: &AppHandle, id: JobId) -> Result<Value, String> {
    let state = app.state::<AppState>();
    let status = state
        .jobs
        .status(id)
        .ok_or_else(|| format!("job {} is unknown or already forgotten", id.0))?;
    let mut answer = match status {
        JobSnapshot::Running { stage, progress } => json!({
            "jobId": id,
            "status": "running",
            "stage": stage,
            "progress": progress,
        }),
        JobSnapshot::Finished { result } => json!({
            "jobId": id,
            "status": job_result_status(&result),
            "error": result.err().map(|err| err.to_string()),
        }),
    };
    if answer["status"] == "done"
        && let Some(output) = state.jobs.output(id)
    {
        answer["result"] = automatic::output_json(&state.snapshot(), &output);
    }
    Ok(answer)
}

// ---- Multimodal inspection and captions -------------------------------------------------------

async fn capture_frame_at(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    if let Some(sheet) = pictures::timeline_sheet(app, args).await? {
        return Ok(sheet);
    }
    let at = opt_time(args, "atSec")?;
    let max_width = opt_u32(args, "maxWidth")?
        .unwrap_or(DEFAULT_FRAME_WIDTH)
        .clamp(128, 1920);
    let app = app.clone();
    let rendered = tauri::async_runtime::spawn_blocking(move || render_frame(&app, at, max_width))
        .await
        .map_err(|err| format!("the frame render task failed: {err}"))??;
    let (png, at) = rendered;
    let encoded = base64::engine::general_purpose::STANDARD.encode(png);
    Ok(ToolOutcome {
        content: vec![
            ToolContent::Image {
                data: encoded,
                mime_type: "image/png".into(),
            },
            ToolContent::Text {
                text: format!("Frame at {:.3} s.", seconds(at)),
            },
        ],
        is_error: false,
    })
}

fn render_frame(
    app: &AppHandle,
    at: Option<Time>,
    max_width: u32,
) -> Result<(Vec<u8>, Time), String> {
    let state = app.state::<AppState>();
    let mut renderer = frame_renderer(app, false)?;
    let project = state.snapshot();
    let frame = match at {
        Some(at) => shown_frame(&project, at),
        None => state
            .playback_tick()
            .time
            .to_frames(project.settings.frame_rate),
    };
    let frame = frame.min(
        project
            .duration()
            .to_frames(project.settings.frame_rate)
            .max(0),
    );
    let (width, height) = frame_size(&project, max_width);
    let pixels = frame_pixels(&mut renderer, &project, frame, (width, height))?;
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|err| format!("cannot encode the frame: {err}"))?;
        writer
            .write_image_data(pixels)
            .map_err(|err| format!("cannot encode the frame: {err}"))?;
    }
    Ok((png, Time::from_frames(frame, project.settings.frame_rate)))
}

/// A renderer of timeline frames with what the preview has: effects, fonts, LUTs and mattes.
fn frame_renderer(app: &AppHandle, below_normal_priority: bool) -> Result<OfflineRenderer, String> {
    let state = app.state::<AppState>();
    let gpu = state
        .preview
        .as_ref()
        .and_then(|preview| preview.gpu())
        .ok_or("no GPU preview is available; start Cutframe with a GPU")?;
    let mut renderer = OfflineRenderer::new(
        gpu,
        OfflineOptions {
            max_readers: 2,
            max_hw_readers: 1,
            below_normal_priority,
            failed_media: FailedMedia::Placeholder,
        },
    );
    renderer.set_catalog(Arc::clone(&state.effects));
    renderer.set_fonts(state.fonts.handle.clone());
    renderer.set_luts(state.luts.clone());
    renderer.set_mattes(state.mattes.clone());
    Ok(renderer)
}

/// Project frame `frame` as RGBA.
fn frame_pixels<'a>(
    renderer: &'a mut OfflineRenderer,
    project: &Project,
    frame: i64,
    size: (u32, u32),
) -> Result<&'a [u8], String> {
    let rendered = renderer
        .render_frame(project, frame, size, OutputFormat::Rgba8)
        .map_err(|err| format!("cannot render the frame: {err}"))?;
    match rendered {
        engine::render::RenderedFrame::Rgba8(pixels) => Ok(pixels),
        _ => Err("the renderer returned a GPU frame instead of RGBA".into()),
    }
}

async fn generate_captions(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    use crate::captions::{MODELS_DIR, ModelStore, Request, TranscriptionEnv};
    use crate::ipc::types::{SpeechModel, TranscriptionSettings};

    let model = match opt_str(args, "model")?.unwrap_or("fast") {
        "fast" => SpeechModel::Fast,
        "accurate" => SpeechModel::Accurate,
        other => return Err(format!("model must be fast or accurate, not '{other}'")),
    };
    let language = opt_str(args, "language")?
        .filter(|code| !code.is_empty() && *code != "auto")
        .map(str::to_owned);
    let settings = TranscriptionSettings {
        model,
        language,
        style: app_core::TextStyle::default(),
        position_y: caption_position(args)?,
        max_chars: opt_u32(args, "maxChars")?.unwrap_or(32).clamp(10, 80),
        allow_download: opt_bool(args, "allowDownload")?.unwrap_or(true),
        keep_fillers: false,
    };
    let wait = opt_f64(args, "waitSec")?.unwrap_or(60.0);
    let state = app.state::<AppState>();
    let models = ModelStore::new(
        app.path()
            .app_data_dir()
            .map_err(|err| err.to_string())?
            .join(MODELS_DIR),
    );
    let env = TranscriptionEnv {
        slot: Arc::clone(&state.transcription),
        models,
        load: Arc::new(crate::captions::load_whisper),
        url: None,
        cpu_supported: speech::cpu_supported(),
    };
    let request = Request {
        model: settings.model.into(),
        language: settings.language,
        style: settings.style,
        position_y: settings.position_y,
        max_chars: settings.max_chars,
        allow_download: settings.allow_download,
        keep_fillers: settings.keep_fillers,
    };
    let open = state.open_timeline();
    let (before, path) = (Arc::clone(&open.project), open.path.clone());
    let job =
        crate::captions::start(&state.jobs, env, open, request).map_err(|err| err.to_string())?;
    let finished = wait_for_job(app, job, Duration::from_secs_f64(wait.clamp(0.0, 300.0))).await;
    let status = job_status(finished.as_ref());
    // The captions are in the timeline the job started on, wherever the user went since.
    let root = state.root_snapshot();
    let after = root.opened_at(&path).map_or(root, Arc::new);
    // Captions land on a caption track, new or existing: report the first one that gained clips.
    let before_clips: Vec<_> = before
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter().map(|clip| clip.id))
        .collect();
    let added = after
        .tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Caption)
        .filter_map(|track| {
            let count = track
                .clips
                .iter()
                .filter(|clip| !before_clips.contains(&clip.id))
                .count();
            (count > 0).then_some((track.id, count))
        })
        .collect::<Vec<_>>();
    let captions = added.iter().map(|(_, count)| count).sum::<usize>();
    Ok(ToolOutcome::json(&json!({
        "jobId": job,
        "status": status,
        "error": finished.and_then(|result| result.err().map(|err| err.to_string())),
        "trackId": added.first().map(|(id, _)| *id),
        "captions": captions,
    })))
}

// ---- High-level editing -----------------------------------------------------------------------

fn add_text(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let content = required_str(args, "content")?.to_owned();
    let duration =
        opt_duration(args, "durationSec")?.unwrap_or(app_core::model::DEFAULT_TEXT_DURATION);
    let project = app.state::<AppState>().snapshot();
    let start = timeline_time(&project, required_time(args, "startSec")?);
    let style = text_style(args, project.settings.height)?;
    let position_y = opt_f64(args, "positionY")?.unwrap_or(0.0).clamp(-0.5, 0.5) as f32;
    let add = AddClips::new(
        vec![NewClipSource::Text {
            content,
            style: Some(style),
        }],
        Placement::Overlay { at: start },
    )
    .with_still_duration(duration);
    let ids = add.clip_ids().to_vec();
    let mut commands: Vec<Box<dyn app_core::command::Command>> = vec![Box::new(add)];
    if position_y != 0.0 {
        commands.push(Box::new(SetClipProperty::new(
            ids.clone(),
            PropertyValue::PositionY(position_y),
        )));
    }
    let batch = Batch::new(HistoryLabel::AddText, commands);
    state_edit(app, |doc| doc.execute(Box::new(batch)).map(|_| Some(())))?;
    Ok(ToolOutcome::json(&json!({
        "clipIds": ids,
        "startSec": seconds(start),
        "durationSec": seconds(duration),
    })))
}

fn update_text(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let clip = ClipId(required_uuid(args, "clipId")?);
    let state = app.state::<AppState>();
    let canvas_height = f32::from(u16::try_from(state.snapshot().settings.height).unwrap_or(1080));
    let mut commands: Vec<Box<dyn app_core::command::Command>> = Vec::new();
    if let Some(content) = opt_str(args, "content")? {
        commands.push(Box::new(SetText::new(clip, content.to_owned())));
    }
    if let Some(size) = opt_f64(args, "fontSize")? {
        commands.push(Box::new(SetTextStyle::new(
            vec![clip],
            TextStyleValue::Size((size as f32 / canvas_height).clamp(0.01, 1.0)),
        )));
    }
    if let Some(color) = opt_str(args, "color")? {
        let mut style = app_core::text::TextStyle::default();
        style.fill.color = parse_color(color)?;
        commands.push(Box::new(SetTextStyle::new(
            vec![clip],
            TextStyleValue::Fill(style.fill),
        )));
    }
    if commands.is_empty() {
        return Err("give content, fontSize or color to change".into());
    }
    let batch = Batch::new(HistoryLabel::SetText, commands);
    state_edit(app, |doc| doc.execute(Box::new(batch)).map(|_| Some(())))?;
    Ok(ToolOutcome::json(&json!({ "clipId": clip })))
}

fn set_clip_volume(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let clips = required_clip_ids(args, "clipIds")?;
    let volume = required_f64(args, "volume")?;
    if !(0.0..=4.0).contains(&volume) {
        return Err("volume must be within 0.0..=4.0".into());
    }
    let mut commands: Vec<Box<dyn app_core::command::Command>> = vec![Box::new(
        SetClipProperty::new(clips.clone(), PropertyValue::Volume(volume as f32)),
    )];
    if let Some(fade_in) = opt_time(args, "fadeInSec")? {
        commands.push(Box::new(SetClipProperty::new(
            clips.clone(),
            PropertyValue::FadeIn(fade_in),
        )));
    }
    if let Some(fade_out) = opt_time(args, "fadeOutSec")? {
        commands.push(Box::new(SetClipProperty::new(
            clips.clone(),
            PropertyValue::FadeOut(fade_out),
        )));
    }
    let batch = Batch::new(HistoryLabel::SetClipProperty, commands);
    state_edit(app, |doc| doc.execute(Box::new(batch)).map(|_| Some(())))?;
    Ok(ToolOutcome::json(
        &json!({ "clipIds": clips, "volume": volume }),
    ))
}

fn set_clip_speed_tool(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let (command, result) = speed_edit(args)?;
    state_edit(app, |doc| doc.execute(command).map(|_| Some(())))?;
    Ok(ToolOutcome::json(&result))
}

/// The edit `set_clip_speed` asks for (one undo step) and what the tool answers: a constant speed
/// or a curve preset, reverse, or one of the first two with reverse.
fn speed_edit(args: &Value) -> Result<(Box<dyn Command>, Value), String> {
    let clips = required_clip_ids(args, "clipIds")?;
    let mut result = json!({ "clipIds": clips });
    let mut commands: Vec<Box<dyn Command>> = Vec::new();
    let (percent, preset) = (
        opt_u32(args, "speedPercent")?,
        opt_str(args, "curvePreset")?,
    );
    if percent.is_some() && preset.is_some() {
        return Err("give speedPercent or curvePreset, not both".into());
    }
    if let Some(percent) = percent {
        let speed = u16::try_from(percent)
            .ok()
            .and_then(Speed::new)
            .ok_or_else(|| format!("speedPercent {percent} is outside 10..=10000"))?;
        result["speedPercent"] = json!(speed.percent());
        commands.push(Box::new(SetClipSpeed::new(clips.clone(), speed)));
    }
    if let Some(name) = preset {
        let preset: SpeedCurvePreset = serde_json::from_value(json!(name))
            .map_err(|_| format!("unknown curvePreset '{name}'"))?;
        let command = SetSpeedCurve::new(clips.clone(), &SpeedCurveChoice::Preset { preset })
            .map_err(|err| err.to_string())?;
        result["curvePreset"] = json!(preset);
        commands.push(Box::new(command));
    }
    if let Some(reverse) = opt_bool(args, "reverse")? {
        result["reverse"] = json!(reverse);
        commands.push(Box::new(SetClipReverse::new(clips, reverse)));
    }
    let command = match commands.len() {
        0 => return Err("give speedPercent, curvePreset or reverse".into()),
        1 => commands.remove(0),
        _ => Box::new(Batch::new(commands[0].label(), commands)),
    };
    Ok((command, result))
}

fn list_effects(app: &AppHandle) -> ToolOutcome {
    let state = app.state::<AppState>();
    let effects = state
        .effects
        .packages()
        .filter(|package| !package.manifest.hidden)
        .filter(|package| {
            matches!(
                package.manifest.kind,
                app_core::effects::EffectKind::Filter
                    | app_core::effects::EffectKind::Adjust
                    | app_core::effects::EffectKind::Effect
            )
        })
        .map(|package| {
            let manifest = &package.manifest;
            let mut json = json!({
                "effectId": manifest.id,
                "kind": manifest.kind,
                "category": manifest.category,
                "name": manifest.name.get("en"),
                "params": manifest.params.iter().map(param_spec_json).collect::<Vec<_>>(),
            });
            if manifest.matte.is_some() {
                json["needsCutout"] = json!(true);
            }
            json
        })
        .collect::<Vec<_>>();
    ToolOutcome::json(&json!({ "effects": effects }))
}

async fn apply_effect(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    use app_core::command::AddEffect;
    use app_core::effects::EffectRef;

    let clips = required_clip_ids(args, "clipIds")?;
    let state = app.state::<AppState>();
    let (effect, settings) = effect_settings(&state.effects, args)?;
    let manifest = crate::ipc::commands::clip_effect(&state.effects, &effect)
        .map_err(|err| err.to_string())?;
    let command = || {
        AddEffect::new(
            clips.clone(),
            EffectRef {
                id: effect.clone(),
                version: manifest.version,
            },
            settings.clone(),
        )
        .after_leading(state.effects.leading_before(&manifest.id))
        .replacing(crate::ipc::commands::replaced_by(&state.effects, manifest))
    };
    if manifest.matte.is_some() {
        return local_ai::apply_cutout_effect(app, args, clips.clone(), effect.clone(), command)
            .await;
    }
    state_edit(app, |doc| {
        doc.execute(Box::new(command())).map(|_| Some(()))
    })?;
    Ok(ToolOutcome::json(&json!({
        "clipIds": clips,
        "effectId": effect,
    })))
}

/// `effectId` with its `params` and `mix`, checked against the installed package.
fn effect_settings(
    catalog: &EffectCatalog,
    args: &Value,
) -> Result<(EffectId, EffectSettings), String> {
    let effect = parse_effect(required_str(args, "effectId")?, "effectId")?;
    let manifest =
        crate::ipc::commands::clip_effect(catalog, &effect).map_err(|err| err.to_string())?;
    let mut settings = EffectSettings::default();
    if let Some(params) = args.get("params").and_then(Value::as_object) {
        for (name, value) in params {
            let param = param_value(manifest, name, value)?;
            crate::ipc::commands::check_param(manifest, name, &param)
                .map_err(|err| err.to_string())?;
            settings.params.insert(name.clone(), param);
        }
    }
    if let Some(mix) = opt_f64(args, "mix")? {
        settings.mix = Some((mix as f32).clamp(0.0, 1.0));
    }
    crate::ipc::commands::check_settings(manifest, &settings).map_err(|err| err.to_string())?;
    Ok((effect, settings))
}

fn set_project_format(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let state = app.state::<AppState>();
    let current = state.snapshot().settings;
    let settings = format_settings(args, current)?;
    if settings != current {
        let command = SetProjectSettings::new(settings);
        state_edit(app, |doc| doc.execute(Box::new(command)).map(|_| Some(())))?;
    }
    if frame_rate::fps(args)?.is_some() {
        state.keep_frame_rate();
    }
    let (width, height, rate) = (settings.width, settings.height, settings.frame_rate);
    Ok(ToolOutcome::json(&json!({
        "width": width,
        "height": height,
        "aspect": aspect(width, height),
        "frameRate": frame_rate::printed(rate.as_f64()),
    })))
}

/// `current` with the given `preset`, `width`, `height` and `fps`.
fn format_settings(args: &Value, current: ProjectSettings) -> Result<ProjectSettings, String> {
    let (mut width, mut height) = match opt_str(args, "preset")? {
        Some("16:9") => (1920, 1080),
        Some("9:16") => (1080, 1920),
        Some("1:1") => (1080, 1080),
        Some("4:5") => (1080, 1350),
        Some(other) => {
            return Err(format!(
                "preset must be 16:9, 9:16, 1:1 or 4:5, not '{other}'"
            ));
        }
        None => (current.width, current.height),
    };
    if let Some(value) = opt_u32(args, "width")? {
        width = value;
    }
    if let Some(value) = opt_u32(args, "height")? {
        height = value;
    }
    Ok(ProjectSettings {
        width,
        height,
        frame_rate: frame_rate::fps(args)?.unwrap_or(current.frame_rate),
        sample_rate: current.sample_rate,
    })
}

fn is_mp4(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mp4"))
}

async fn export_video(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let path = required_str(args, "outputPath")?.to_owned();
    if !Path::new(&path).is_absolute() {
        return Err("outputPath must be an absolute path".into());
    }
    if !is_mp4(&path) {
        return Err("outputPath must end in .mp4".into());
    }
    let overwrite = opt_bool(args, "overwrite")?.unwrap_or(false);
    if !overwrite && Path::new(&path).exists() {
        return Err(format!(
            "{} exists; pass overwrite: true to replace it",
            path
        ));
    }
    let codec = match opt_str(args, "codec")?.unwrap_or("h264") {
        "h264" => VideoCodec::H264,
        "hevc" => VideoCodec::Hevc,
        other => return Err(format!("codec must be h264 or hevc, not '{other}'")),
    };
    let resolution = match opt_str(args, "resolution")?.unwrap_or("project") {
        "project" => ExportResolution::Project,
        "480p" => ExportResolution::P480,
        "720p" => ExportResolution::P720,
        "1080p" => ExportResolution::P1080,
        "1440p" => ExportResolution::P1440,
        "2160p" => ExportResolution::P2160,
        other => return Err(format!("unknown resolution '{other}'")),
    };
    let quality = match opt_str(args, "quality")?.unwrap_or("recommended") {
        "low" => ExportQuality::Low,
        "recommended" => ExportQuality::Recommended,
        "high" => ExportQuality::High,
        other => {
            return Err(format!(
                "quality must be low, recommended or high, not '{other}'"
            ));
        }
    };
    let wait = opt_f64(args, "waitSec")?.unwrap_or(30.0);
    let state = app.state::<AppState>();
    let range = export_range(&state.root_snapshot(), args)?;
    let cover = local_ai::export_cover(&state.root_snapshot(), args)?;
    if range.is_some() || cover.is_some() {
        main_timeline_only(&state)?;
    }
    let warning = frame_rate::project_warning(&state.project_state().project);
    let settings = ExportSettings {
        path: path.clone(),
        target: ExportTarget::Video {
            settings: VideoExportSettings {
                codec,
                resolution,
                frame_rate: None,
                quality,
                encoder: None,
            },
            range,
            cover,
        },
    };
    let job = crate::export::start_session(&state, settings, overwrite)
        .await
        .map_err(|err| match err.to_string() {
            text if text.contains("CutoutNotReady") => {
                format!("{text}; call prepare_cutouts and export when it is done")
            }
            text => text,
        })?;
    let finished = wait_for_job(app, job, Duration::from_secs_f64(wait.clamp(0.0, 300.0))).await;
    let status = job_status(finished.as_ref());
    let exists = Path::new(&path).exists();
    let mut answer = json!({
        "jobId": job,
        "status": status,
        "outputPath": path,
        "fileExists": exists,
        "error": finished.and_then(|result| result.err().map(|err| err.to_string())),
    });
    if let Some(range) = range {
        answer["rangeStartSec"] = json!(seconds(range.start));
        answer["rangeEndSec"] = json!(seconds(range.end));
    }
    if let Some(warning) = warning {
        answer["frameRateWarning"] = json!(format!("{warning} Then export again."));
    }
    Ok(ToolOutcome::json(&answer))
}

/// Exports and covers take the main timeline, but while a compound clip is open every time the client
/// reads is the compound's.
fn main_timeline_only(state: &AppState) -> Result<(), String> {
    if state.project_state().project.open_compounds.is_empty() {
        return Ok(());
    }
    Err(
        "a compound clip is open, and these times are of the main timeline; ask the user to close the \
         compound clip first"
            .into(),
    )
}

/// The project frame that `time` shows. The tools print whole milliseconds, which can be just before the
/// frame they mean.
fn shown_frame(project: &Project, time: Time) -> i64 {
    let half = Time::from_flicks(app_core::FLICKS_PER_SECOND / 2000);
    (time + half).to_frames(project.settings.frame_rate)
}

/// The part of the timeline between `rangeStartSec` (default 0) and `rangeEndSec` (default the end);
/// `None` without either. Both ends are on project frames: the first frame at or after the time,
/// so a cut that lies between two frames never shows the clip before it, and ranges that meet share no
/// frame.
fn export_range(project: &Project, args: &Value) -> Result<Option<ExportRange>, String> {
    let (start, end) = (
        opt_time(args, "rangeStartSec")?,
        opt_time(args, "rangeEndSec")?,
    );
    if start.is_none() && end.is_none() {
        return Ok(None);
    }
    let rate = project.settings.frame_rate;
    let frame = rate.frame_duration().flicks();
    let to_frame = |time: Time| {
        let frames = (time.flicks() + frame - 1).div_euclid(frame);
        Time::from_frames(frames, rate)
    };
    let length = project.duration();
    let on_timeline = |time| to_frame(timeline_time(project, time));
    let range = ExportRange {
        start: start.map_or(Time::ZERO, on_timeline),
        end: end.map_or(to_frame(length), on_timeline),
    };
    if range.start < Time::ZERO || range.start >= length || range.end > to_frame(length) {
        return Err(format!(
            "rangeStartSec and rangeEndSec must lie on the timeline (0 to {} s)",
            seconds(length)
        ));
    }
    if range.end <= range.start {
        return Err("rangeEndSec must be at least one frame after rangeStartSec".into());
    }
    Ok(Some(range))
}

// ---- Shared helpers ---------------------------------------------------------------------------

fn state_edit<T>(
    app: &AppHandle,
    edit: impl FnOnce(&mut Document) -> Result<Option<T>, CommandError>,
) -> Result<Option<T>, String> {
    app.state::<AppState>()
        .edit(app, edit)
        .map_err(|err: IpcError| err.to_string())
}

/// Builds one edit from the project as it is now, runs it as one undo step and returns the project
/// after it. An edit that would change nothing (or `None`) records nothing.
fn run_edit(
    app: &AppHandle,
    build: impl FnOnce(&Project) -> Result<Option<Box<dyn Command>>, String>,
) -> Result<Arc<Project>, String> {
    let mut outcome = Err("the edit did not run".to_owned());
    state_edit(app, |doc| {
        let result = edit_document(doc, build);
        let changed = matches!(result, Ok(true));
        outcome = result.map(|_| doc.snapshot());
        Ok(changed.then_some(()))
    })?;
    outcome
}

/// [`run_edit`] on a document. Returns whether it changed.
fn edit_document(
    doc: &mut Document,
    build: impl FnOnce(&Project) -> Result<Option<Box<dyn Command>>, String>,
) -> Result<bool, String> {
    let before = doc.snapshot();
    let Some(mut command) = build(&before)? else {
        return Ok(false);
    };
    let mut trial = (*before).clone();
    command.apply(&mut trial).map_err(|err| err.to_string())?;
    let changed = trial != *before;
    command.revert(&mut trial);
    if changed {
        doc.execute(command).map_err(|err| err.to_string())?;
    }
    Ok(changed)
}

fn find_clip(project: &Project, id: ClipId) -> Result<&app_core::Clip, String> {
    project
        .clip(id)
        .map(|(_, clip)| clip)
        .ok_or_else(|| format!("clip {id} is not in the project"))
}

fn name_of(asset: &MediaAsset) -> String {
    crate::jobs::file_label(Path::new(&asset.path.absolute)).unwrap_or_default()
}

/// Media `id` of `project`, if its file is there.
fn online_media(project: &Project, id: MediaId) -> Result<&MediaAsset, String> {
    let asset = project
        .media_asset(id)
        .ok_or_else(|| format!("media {id} is not in the project; list_media has the ids"))?;
    if Path::new(&asset.path.absolute).is_file() {
        return Ok(asset);
    }
    Err(format!(
        "{} is offline: there is no file {}; ask the user to put it back or relink it in the media \
         panel",
        name_of(asset),
        asset.path.absolute
    ))
}

async fn wait_for_job(
    app: &AppHandle,
    id: JobId,
    timeout: Duration,
) -> Option<Result<(), IpcError>> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().jobs.wait(id, timeout))
        .await
        .ok()
        .flatten()
}

/// `done`, `failed`, `cancelled` or `running` for a job timeout.
fn job_status(finished: Option<&Result<(), IpcError>>) -> &'static str {
    match finished {
        Some(Ok(())) => "done",
        Some(Err(IpcError::Cancelled(_))) => "cancelled",
        Some(Err(_)) => "failed",
        None => "running",
    }
}

fn job_result_status(result: &Result<(), IpcError>) -> &'static str {
    match result {
        Ok(()) => "done",
        Err(IpcError::Cancelled(_)) => "cancelled",
        Err(_) => "failed",
    }
}

fn snapshot_clip(app: &AppHandle, id: ClipId) -> Result<ClipView, String> {
    let state = app.state::<AppState>();
    state
        .project_state()
        .project
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .find(|clip| clip.id == id)
        .cloned()
        .ok_or_else(|| format!("clip {id} is not in the project"))
}

fn still_duration(preference: Time, rate: FrameRate) -> Time {
    let frame = rate.frame_duration().flicks();
    let frames = (preference.flicks() + frame / 2).div_euclid(frame).max(1);
    Time::from_frames(frames, rate)
}

fn frame_size(project: &Project, max_width: u32) -> (u32, u32) {
    let canvas = (
        project.settings.width.max(1),
        project.settings.height.max(1),
    );
    let width = max_width.min(canvas.0).max(2);
    let height = ((u64::from(width) * u64::from(canvas.1)) / u64::from(canvas.0)) as u32;
    (width & !1, height.max(2) & !1)
}

fn aspect(width: u32, height: u32) -> String {
    let gcd = gcd(width.max(1), height.max(1));
    format!("{}:{}", width.max(1) / gcd, height.max(1) / gcd)
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The exact timeline time a client means by `time`: a clip edge at most a millisecond away, else
/// the nearest project frame. The tools print times in whole milliseconds, so an `endSec` that
/// comes back as a start would otherwise overlap the clip before it or leave a gap too small to see
/// (and then the two clips have no cut for a transition).
fn timeline_time(project: &Project, time: Time) -> Time {
    let distance = |edge: &Time| (*edge - time).flicks().unsigned_abs();
    let edge = project
        .clips()
        .flat_map(|clip| [clip.start, clip.end()])
        .min_by_key(distance)
        .filter(|edge| distance(edge) <= app_core::FLICKS_PER_SECOND.unsigned_abs() / 1000);
    edge.unwrap_or_else(|| {
        let rate = project.settings.frame_rate;
        let frame = rate.frame_duration().flicks();
        Time::from_frames((time.flicks() + frame / 2).div_euclid(frame), rate)
    })
}

/// A model value without the noise of `f32` to `f64` (0.1, not 0.10000000149).
fn number(value: f32) -> f64 {
    (f64::from(value) * 10_000.0).round() / 10_000.0
}

/// Seconds with millisecond precision: enough for an LLM, short in the context window.
fn seconds(time: Time) -> f64 {
    (time.as_seconds_f64() * 1000.0).round() / 1000.0
}

fn text_preview(content: &str) -> String {
    const LIMIT: usize = 120;
    if content.chars().count() <= LIMIT {
        return content.to_owned();
    }
    let mut preview: String = content.chars().take(LIMIT).collect();
    preview.push('…');
    preview
}

fn parse_color(value: &str) -> Result<app_core::Rgba8, String> {
    let value = value.trim();
    let normalized = if value.len() == 7 && value.starts_with('#') {
        format!("{value}ff")
    } else {
        value.to_owned()
    };
    normalized
        .parse()
        .map_err(|_| format!("'{value}' is not a colour like #RRGGBB or #RRGGBBAA"))
}

/// The default title style with the given `fontSize` (pixels of the canvas) and `color`.
fn text_style(args: &Value, canvas_height: u32) -> Result<app_core::TextStyle, String> {
    let mut style = app_core::TextStyle::default();
    if let Some(size) = opt_f64(args, "fontSize")? {
        style.size = (size / f64::from(canvas_height.max(1))).clamp(0.01, 1.0) as f32;
    }
    if let Some(color) = opt_str(args, "color")? {
        style.fill.color = parse_color(color)?;
    }
    Ok(style)
}

/// `positionY` of captions: the tools speak 0 = top .. 1 = bottom, the model uses canvas heights
/// from the centre.
fn caption_position(args: &Value) -> Result<f32, String> {
    Ok(opt_f64(args, "positionY")?.unwrap_or(0.85).clamp(0.0, 1.0) as f32 - 0.5)
}

// ---- Argument parsing -------------------------------------------------------------------------

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    opt_str(args, key)?.ok_or_else(|| format!("{key} is required"))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn required_strings(args: &Value, key: &str) -> Result<Vec<String>, String> {
    let Some(value) = args.get(key) else {
        return Err(format!("{key} is required"));
    };
    let Some(items) = value.as_array() else {
        return Err(format!("{key} must be an array of strings"));
    };
    items
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{key} must be an array of strings"))
        })
        .collect()
}

fn required_f64(args: &Value, key: &str) -> Result<f64, String> {
    opt_f64(args, key)?.ok_or_else(|| format!("{key} is required"))
}

fn opt_f64(args: &Value, key: &str) -> Result<Option<f64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(value)) => value
            .as_f64()
            .map(Some)
            .ok_or_else(|| format!("{key} must be a number")),
        Some(_) => Err(format!("{key} must be a number")),
    }
}

/// A number within `range`, or an error that names the key and the range.
fn ranged(
    args: &Value,
    key: &str,
    range: std::ops::RangeInclusive<f64>,
) -> Result<Option<f32>, String> {
    match opt_f64(args, key)? {
        Some(value) if !range.contains(&value) => Err(format!(
            "{key} must be within {}..={}, not {value}",
            range.start(),
            range.end()
        )),
        value => Ok(value.map(|value| value as f32)),
    }
}

fn opt_u32(args: &Value, key: &str) -> Result<Option<u32>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(value)) => value
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .map(Some)
            .ok_or_else(|| format!("{key} must be a non-negative whole number")),
        Some(_) => Err(format!("{key} must be a number")),
    }
}

fn opt_bool(args: &Value, key: &str) -> Result<Option<bool>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(format!("{key} must be true or false")),
    }
}

fn required_time(args: &Value, key: &str) -> Result<Time, String> {
    let value = required_f64(args, key)?;
    time_from_seconds(value)
}

fn opt_time(args: &Value, key: &str) -> Result<Option<Time>, String> {
    opt_f64(args, key)?.map(time_from_seconds).transpose()
}

fn opt_duration(args: &Value, key: &str) -> Result<Option<Time>, String> {
    match opt_time(args, key)? {
        Some(time) if time <= Time::ZERO => Err(format!("{key} must be positive")),
        time => Ok(time),
    }
}

/// `f64` seconds to flicks, rounded to the nearest flick, within what IPC carries exactly.
fn time_from_seconds(value: f64) -> Result<Time, String> {
    if !value.is_finite() {
        return Err("time must be a finite number of seconds".into());
    }
    let flicks = (value * app_core::time::FLICKS_PER_SECOND as f64).round();
    if flicks.abs() > MAX_IPC_FLICKS as f64 {
        return Err(format!("{value} s is outside the supported timeline range"));
    }
    Ok(Time::from_flicks(flicks as i64))
}

fn parse_uuid(value: &str, key: &str) -> Result<Uuid, String> {
    Uuid::parse_str(value).map_err(|_| format!("{key} '{value}' is not a UUID"))
}

fn opt_track_id(args: &Value, key: &str) -> Result<Option<app_core::TrackId>, String> {
    opt_str(args, key)?
        .map(|id| parse_uuid(id, key).map(app_core::TrackId))
        .transpose()
}

fn parse_effect(value: &str, key: &str) -> Result<EffectId, String> {
    value
        .parse()
        .map_err(|_| format!("{key} '{value}' is not a kebab-case package id"))
}

/// A package id, or `null` for none. Leaving the key out is an error, so nothing is removed by
/// accident.
fn nullable_effect(args: &Value, key: &str) -> Result<Option<EffectId>, String> {
    if args.get(key).is_none() {
        return Err(format!("{key} is required (null removes)"));
    }
    opt_str(args, key)?
        .map(|id| parse_effect(id, key))
        .transpose()
}

/// `None` when the key is left out, `Some(None)` for `null` (no paint).
fn nullable_color(args: &Value, key: &str) -> Result<Option<Option<app_core::Rgba8>>, String> {
    if args.get(key).is_none() {
        return Ok(None);
    }
    opt_str(args, key)?
        .map(|color| parse_color(color).map_err(|err| format!("{key}: {err}")))
        .transpose()
        .map(Some)
}

fn required_uuid(args: &Value, key: &str) -> Result<Uuid, String> {
    parse_uuid(required_str(args, key)?, key)
}

fn required_clip_ids(args: &Value, key: &str) -> Result<Vec<ClipId>, String> {
    opt_clip_ids(args, key)?
        .filter(|ids| !ids.is_empty())
        .ok_or_else(|| format!("{key} must name at least one clip"))
}

fn opt_clip_ids(args: &Value, key: &str) -> Result<Option<Vec<ClipId>>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let Some(items) = value.as_array() else {
        return Err(format!("{key} must be an array of clip ids"));
    };
    Ok(Some(
        items
            .iter()
            .map(|item| {
                item.as_str()
                    .ok_or_else(|| format!("{key} must be an array of clip ids"))
                    .and_then(|id| parse_uuid(id, key).map(ClipId))
            })
            .collect::<Result<Vec<_>, _>>()?,
    ))
}

/// One effect parameter from its JSON form, typed by the manifest (design `mcp-server.md` §6.2).
fn param_value(
    manifest: &app_core::effects::EffectManifest,
    name: &str,
    value: &Value,
) -> Result<ParamValue, String> {
    let spec = manifest
        .param(name)
        .ok_or_else(|| format!("{} has no parameter {name}", manifest.id.as_str()))?;
    let invalid = || format!("{name} does not match the parameter type");
    match (&spec.kind, value) {
        (ParamType::Bool { .. }, Value::Bool(value)) => Ok(ParamValue::Bool(*value)),
        (ParamType::Int { .. } | ParamType::Float { .. }, Value::Number(value)) => value
            .as_f64()
            .map(|value| ParamValue::Number(value as f32))
            .ok_or_else(invalid),
        (ParamType::Choice { .. }, Value::String(value)) => Ok(ParamValue::Choice(value.clone())),
        (ParamType::Color { .. }, Value::String(value)) => {
            parse_color(value).map(ParamValue::Color)
        }
        (ParamType::Point { .. }, point) => point_value(point)
            .map(ParamValue::Point)
            .ok_or_else(invalid),
        (ParamType::Curve { .. }, Value::Array(points)) => points
            .iter()
            .map(point_value)
            .collect::<Option<Vec<_>>>()
            .map(ParamValue::Curve)
            .ok_or_else(invalid),
        _ => Err(invalid()),
    }
}

/// A parameter value in the form [`param_value`] reads.
fn param_json(value: &ParamValue) -> Value {
    let point = |p: &app_core::Vec2| json!({ "x": number(p.x), "y": number(p.y) });
    match value {
        ParamValue::Number(value) => json!(number(*value)),
        ParamValue::Bool(value) => json!(value),
        ParamValue::Choice(value) => json!(value),
        ParamValue::Color(color) => json!(color.to_string()),
        ParamValue::Point(value) => point(value),
        ParamValue::Curve(points) => points.iter().map(point).collect(),
    }
}

/// What a package says about one of its parameters.
fn param_spec_json(param: &ParamSpec) -> Value {
    let mut json = json!({
        "id": param.id,
        "type": param.kind.keyword(),
        "name": param.name.get("en"),
        "default": param_json(&param.kind.default_value()),
    });
    match &param.kind {
        ParamType::Float { min, max, .. } => {
            json["min"] = json!(number(*min));
            json["max"] = json!(number(*max));
        }
        ParamType::Int { min, max, .. } => {
            json["min"] = json!(min);
            json["max"] = json!(max);
        }
        ParamType::Choice { options, .. } => {
            json["options"] = options.iter().map(|option| json!(option.id)).collect();
        }
        _ => {}
    }
    json
}

/// A `{ "x", "y" }` object.
fn point_value(value: &Value) -> Option<app_core::Vec2> {
    let axis = |key| value.get(key).and_then(Value::as_f64).map(|v| v as f32);
    Some(app_core::Vec2 {
        x: axis("x")?,
        y: axis("y")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The catalog and `dispatch` are two lists of the same names, in two crates.
    #[test]
    fn the_catalog_and_the_dispatch_match() {
        let source = include_str!("handlers.rs");
        let arms = source
            .split_once("match tool {")
            .and_then(|(_, rest)| rest.split_once("other => Err("))
            .map(|(arms, _)| arms)
            .expect("the dispatch match");
        let mut handled: Vec<&str> = arms
            .lines()
            .filter_map(|line| line.trim().strip_prefix('"')?.split_once("\" =>"))
            .map(|(name, _)| name)
            .collect();
        let mut listed: Vec<&str> = mcp::tools::all_tools().iter().map(|t| t.name).collect();
        handled.sort_unstable();
        listed.sort_unstable();
        assert_eq!(handled, listed);
    }

    #[test]
    fn printed_times_come_back_as_the_times_they_were() {
        let (doc, _, second) = testing::document();
        let mut project = doc.project().clone();
        let rate = project.settings.frame_rate;
        let near = |seconds: f64| time_from_seconds(seconds).unwrap();
        assert_eq!(
            timeline_time(&project, near(1.033)),
            Time::from_frames(31, rate)
        );
        // A clip whose end is off the frame grid, like most recordings.
        let main = project.main_index().unwrap();
        let end = Time::from_seconds(10) + Time::from_flicks(7_654_321);
        let clip = project.tracks[main]
            .clips
            .iter_mut()
            .find(|c| c.id == second)
            .unwrap();
        clip.duration = end - clip.start;
        assert_eq!(timeline_time(&project, near(seconds(end))), end);
    }

    #[test]
    fn the_summary_reports_what_the_tools_set() {
        let (mut doc, a, _) = testing::document();
        let catalog = testing::catalog();
        let effect = app_core::command::AddEffect::new(
            vec![a],
            app_core::effects::EffectRef {
                id: "adjust".parse().unwrap(),
                version: catalog.get(&"adjust".parse().unwrap()).unwrap().version,
            },
            effect_settings(
                &catalog,
                &json!({ "effectId": "adjust", "params": { "exposure": 0.5 } }),
            )
            .unwrap()
            .1,
        );
        doc.execute(Box::new(effect)).unwrap();
        doc.execute(Box::new(SetClipProperty::new(
            vec![a],
            PropertyValue::Opacity(0.5),
        )))
        .unwrap();
        let project = doc.project();
        let (track, clip) = project.clip(a).unwrap();
        let view = ClipView::new(clip, project.tracks[track].kind, project, &catalog);
        let json = clip_json(&view);
        assert_eq!(json["transform"], json!({ "opacity": 0.5 }));
        assert_eq!(json["color"], "#c81e1eff");
        assert_eq!(
            json["effects"],
            json!([{ "effectId": "adjust", "params": { "exposure": 0.5 } }])
        );
        assert!(json.get("keyframes").is_none());
        assert!(json["transition"].is_null());
    }

    #[test]
    fn errors_say_what_to_do_instead() {
        use app_core::media::samples;
        let (mut doc, a, _) = testing::document();
        let (video, audio) = (samples::video(1), samples::audio(2));
        let (picture, sound) = (video.id, audio.id);
        doc.execute(Box::new(app_core::command::AddMedia::new(vec![
            video, audio,
        ])))
        .unwrap();
        let place = |media, placement: &str| {
            let args = json!({ "placement": placement, "atSec": 1 });
            let project = doc.project();
            check_placement(project, media, &super::placement(project, &args).unwrap())
        };
        for placement in ["insert", "overlay"] {
            testing::assert_names(place(sound, placement), "drop");
            place(picture, placement).unwrap();
        }
        place(sound, "drop").unwrap();
        place(sound, "append").unwrap();

        assert!(is_mp4("C:/film.MP4"));
        assert!(!is_mp4("C:/film.avi"));

        // Ids are printed as the client got them, so it can find them again.
        assert_eq!(
            CommandError::ClipNotFound(a).to_string(),
            format!("clip {} does not exist", a.0)
        );
    }

    /// The file made for an object taken out of a video (F4.03) is no media of the user's.
    #[test]
    fn files_made_for_removed_objects_are_hidden() {
        use app_core::media::samples;
        let mut doc = Document::new(Project::new("MCP"));
        let (video, patch) = (samples::video(1), samples::video(2));
        let (media, source_hash) = (video.id, video.fingerprint.hash.clone());
        doc.execute(Box::new(app_core::command::AddMedia::new(vec![video])))
            .unwrap();
        let add = AddClips::new(vec![NewClipSource::Media { media }], Placement::Append);
        let clip = add.clip_ids()[0];
        doc.execute(Box::new(add)).unwrap();
        let removal = app_core::ObjectRemoval {
            id: app_core::ObjectRemovalId::new(),
            media,
            source_hash,
            region: app_core::tracking::TrackedRegionId::new(),
            name: None,
            number: 1,
            patch: patch.id,
            start: Time::ZERO,
            end: Time::from_seconds(5),
            picture: (1920, 1080),
            tile: (200, 100),
            path: Arc::new(app_core::TilePath(vec![app_core::TileStep {
                time: Time::ZERO,
                x: 0,
                y: 0,
            }])),
        };
        doc.execute(Box::new(app_core::command::RemoveObject::new(
            clip, removal, patch,
        )))
        .unwrap();

        let catalog = testing::catalog();
        let state = crate::ipc::types::ProjectState::new(
            &doc,
            1,
            None,
            false,
            &Default::default(),
            &catalog,
            &Default::default(),
        );
        let listed: Vec<_> = listed_media(&state.project).map(|item| item.id).collect();
        assert_eq!(listed, [media]);
    }

    #[test]
    fn an_export_range_is_whole_frames_of_the_timeline() {
        let (doc, _, second) = testing::document();
        let mut project = doc.project().clone();
        let rate = project.settings.frame_rate;
        let frames = |project: &Project, args: Value| {
            export_range(project, &args).map(|range| {
                let range = range.expect("a range");
                assert_eq!(
                    range.start,
                    Time::from_frames(range.start.to_frames(rate), rate)
                );
                assert_eq!(
                    range.end,
                    Time::from_frames(range.end.to_frames(rate), rate)
                );
                (range.start.to_frames(rate), range.end.to_frames(rate))
            })
        };
        assert_eq!(export_range(&project, &json!({})), Ok(None));
        let range = |start: f64, end: f64| json!({ "rangeStartSec": start, "rangeEndSec": end });
        assert_eq!(frames(&project, range(1.033, 4.0)), Ok((31, 120)));
        assert_eq!(
            frames(&project, json!({ "rangeStartSec": 9 })),
            Ok((270, 300))
        );
        assert_eq!(frames(&project, json!({ "rangeEndSec": 2 })), Ok((0, 60)));

        for (start, end, key) in [
            (4.0, 4.0, "rangeEndSec"),
            (4.0, 3.0, "rangeEndSec"),
            (-1.0, 3.0, "0 to 10 s"),
            (10.0, 11.0, "0 to 10 s"),
            (9.0, 10.5, "0 to 10 s"),
        ] {
            testing::assert_names(export_range(&project, &range(start, end)), key);
        }

        // A cut and an end between two frames: 5.01 s is after frame 150, 10.01 s after frame 300.
        let main = project.main_index().unwrap();
        let shift = Time::from_flicks(app_core::FLICKS_PER_SECOND / 100);
        for clip in &mut project.tracks[main].clips {
            if clip.id == second {
                clip.start = clip.start + shift;
            } else {
                clip.duration = clip.duration + shift;
            }
        }
        assert_eq!(frames(&project, range(0.0, 5.01)), Ok((0, 151)));
        assert_eq!(frames(&project, range(5.01, 10.01)), Ok((151, 301)));
        assert_eq!(
            frames(&project, json!({ "rangeStartSec": 5.01 })),
            Ok((151, 301))
        );
    }

    #[test]
    fn package_parameters_list_their_range() {
        let catalog = testing::catalog();
        let manifest = catalog.get(&"glitch".parse().unwrap()).unwrap();
        let spec = param_spec_json(manifest.param("strength").unwrap());
        for key in ["default", "min", "max"] {
            assert!(spec[key].is_number(), "{key} in {spec}");
        }
        let manifest = catalog.get(&"slide".parse().unwrap()).unwrap();
        let spec = param_spec_json(manifest.param("direction").unwrap());
        assert!(
            spec["options"]
                .as_array()
                .unwrap()
                .contains(&spec["default"])
        );
    }

    #[test]
    fn seconds_and_flicks_round_trip() {
        for value in [0.0, 0.001, 1.5, 59.94, 3600.0, 123.456] {
            let time = time_from_seconds(value).unwrap();
            let back = seconds(time);
            assert!((back - value).abs() < 1e-3, "{value} -> {back}");
            // Whole milliseconds survive a flick round trip exactly enough for an LLM.
            let flicks = (value * app_core::FLICKS_PER_SECOND as f64).round() as i64;
            assert_eq!(time.flicks(), flicks);
        }
    }

    #[test]
    fn the_speed_tool_makes_one_edit_of_what_it_is_given() {
        let edit = |mut args: Value| {
            args["clipIds"] = json!([ClipId::new()]);
            speed_edit(&args).map(|(command, result)| (command.label(), result))
        };
        for (args, label) in [
            (json!({ "speedPercent": 200 }), HistoryLabel::SetClipSpeed),
            (json!({ "reverse": true }), HistoryLabel::SetClipReverse),
            (
                json!({ "speedPercent": 50, "reverse": false }),
                HistoryLabel::SetClipSpeed,
            ),
            (
                json!({ "curvePreset": "flashIn", "reverse": true }),
                HistoryLabel::SetSpeedCurve,
            ),
        ] {
            let (got, result) = edit(args.clone()).unwrap();
            assert_eq!(got, label);
            for (key, value) in args.as_object().unwrap() {
                assert_eq!(&result[key], value);
            }
        }
        for args in [
            json!({}),
            json!({ "speedPercent": 9 }),
            json!({ "curvePreset": "wobble" }),
            json!({ "curvePreset": "hero", "speedPercent": 200 }),
        ] {
            assert!(edit(args.clone()).is_err(), "{args}");
        }
        // The presets the tool's schema offers are the ones there are.
        let tools = mcp::tools::all_tools();
        let tool = tools.iter().find(|t| t.name == "set_clip_speed").unwrap();
        assert_eq!(
            tool.input_schema["properties"]["curvePreset"]["enum"],
            json!(SpeedCurvePreset::ALL)
        );
    }

    #[test]
    fn times_outside_the_ipc_range_are_rejected() {
        let too_far = (app_core::MAX_IPC_FLICKS / app_core::FLICKS_PER_SECOND) as f64 + 1.0;
        assert!(time_from_seconds(too_far).is_err());
        assert!(time_from_seconds(f64::NAN).is_err());
        assert!(time_from_seconds(-too_far).is_err());
    }

    #[test]
    fn argument_parsing_reports_the_offending_key() {
        let args = json!({ "atSec": 1.5, "clipIds": ["not-a-uuid"], "volume": true });
        assert_eq!(
            required_time(&args, "atSec").unwrap(),
            time_from_seconds(1.5).unwrap()
        );
        let error = opt_clip_ids(&args, "clipIds").unwrap_err();
        assert!(error.contains("clipIds"), "{error}");
        assert_eq!(opt_bool(&args, "volume").unwrap(), Some(true));
        assert!(opt_f64(&args, "atSec").is_ok());
        assert!(opt_u32(&args, "atSec").is_err());
        assert_eq!(opt_f64(&json!({}), "atSec").unwrap(), None);
    }

    #[test]
    fn colours_accept_short_and_full_hex() {
        assert_eq!(
            parse_color("#ff0000").unwrap(),
            app_core::Rgba8::rgb(255, 0, 0)
        );
        assert_eq!(
            parse_color("#00ff0080").unwrap(),
            app_core::Rgba8 {
                r: 0,
                g: 255,
                b: 0,
                a: 0x80
            }
        );
        assert!(parse_color("red").is_err());
    }

    #[test]
    fn points_need_both_axes() {
        let point = |value| point_value(&value).map(|p| (p.x, p.y));
        assert_eq!(point(json!({ "x": 0.25, "y": 1 })), Some((0.25, 1.0)));
        assert_eq!(point(json!({ "x": 0.25 })), None);
        assert_eq!(point(json!([0.25, 1])), None);
    }

    #[test]
    fn frame_size_keeps_the_aspect_and_even_dimensions() {
        let project = Project::new("test");
        assert_eq!(frame_size(&project, 960), (960, 540));
        // Never upscale past the canvas and always even.
        assert_eq!(frame_size(&project, 4000), (1920, 1080));
        assert_eq!(aspect(1920, 1080), "16:9");
        assert_eq!(aspect(1080, 1920), "9:16");
    }

    #[test]
    fn text_preview_is_bounded() {
        let long = "a".repeat(200);
        let preview = text_preview(&long);
        assert_eq!(preview.chars().count(), 121);
        assert!(preview.ends_with('…'));
        assert_eq!(text_preview("short"), "short");
    }
}
