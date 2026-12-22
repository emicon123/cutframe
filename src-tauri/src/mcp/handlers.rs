//! Executes MCP tool calls against the running app's [`AppState`].
//!
//! Every mutating tool goes through `AppState::edit` with an `app_core` command, so the UI updates
//! live (`project-changed`) and `Ctrl+Z` undoes it (design `mcp-server.md` §4.2, ADR-0006).
//! Timestamps arrive as `f64` seconds and are converted to `i64` flicks here, never in the MCP
//! client (design §6.2).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use app_core::command::{
    AddClips, Batch, Command, CommandError, DeleteClips, Edge, HistoryLabel, MoveClips,
    NewClipSource, Placement, PropertyValue, SetClipProperty, SetClipReverse, SetClipSpeed,
    SetProjectSettings, SetSpeedCurve, SetText, SetTextStyle, SplitClips, TextStyleValue,
    TrackTarget, TrimClip,
};
use app_core::effects::{EffectSettings, ParamType, ParamValue};
use app_core::{
    ClipId, Document, FrameRate, MAX_IPC_FLICKS, MediaId, Project, ProjectSettings, Speed,
    SpeedCurveChoice, SpeedCurvePreset, Time, TrackKind,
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
    ClipSourceView, ClipView, ExportQuality, ExportResolution, ExportSettings, ExportTarget, JobId,
    VideoCodec, VideoExportSettings,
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
        "capture_frame_at" => capture_frame_at(app, &arguments).await,
        "get_transcript" => get_transcript(app, &arguments),
        "generate_captions" => generate_captions(app, &arguments).await,
        "add_text" => add_text(app, &arguments),
        "update_text" => update_text(app, &arguments),
        "set_clip_volume" => set_clip_volume(app, &arguments),
        "set_clip_speed" => set_clip_speed_tool(app, &arguments),
        "list_effects" => Ok(list_effects(app)),
        "apply_effect" => apply_effect(app, &arguments),
        "set_project_format" => set_project_format(app, &arguments),
        "export_video" => export_video(app, &arguments).await,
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
    let summary = json!({
        "name": project.name,
        "canvas": {
            "width": width,
            "height": height,
            "aspect": aspect(width, height),
            "frameRate": project.settings.frame_rate.num() as f64
                / project.settings.frame_rate.den() as f64,
            "sampleRate": project.settings.sample_rate,
        },
        "durationSec": seconds(project.duration),
        "playheadSec": seconds(tick.time),
        "magnetic": project.magnetic,
        "filePath": project_state.file_path,
        "dirty": project_state.dirty,
        "trackCount": project.tracks.len(),
        "mediaCount": project.media.len(),
        "tracks": project.tracks.iter().map(|track| track_json(track, project.main_track)).collect::<Vec<_>>(),
        "history": {
            "canUndo": project_state.history.can_undo,
            "canRedo": project_state.history.can_redo,
            "entries": project_state.history.entries.len(),
            "cursor": project_state.history.current,
        },
    });
    ToolOutcome::json(&summary)
}

fn track_json(track: &crate::ipc::types::TrackView, main: app_core::TrackId) -> Value {
    json!({
        "trackId": track.id,
        "kind": track.kind,
        "name": track.name,
        "main": track.id == main,
        "muted": track.muted,
        "hidden": track.hidden,
        "locked": track.locked,
        "clips": track.clips.iter().map(clip_json).collect::<Vec<_>>(),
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
    json!({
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
        "effects": clip.effects.iter().map(|e| e.effect.id.to_string()).collect::<Vec<_>>(),
        "transition": clip.transition.as_ref().map(|t| t.effect.id.to_string()),
        "hasAudio": clip.audio.is_some(),
        "linkId": clip.link,
        "groupId": clip.group,
    })
}

fn list_media(app: &AppHandle) -> ToolOutcome {
    let state = app.state::<AppState>();
    let project = state.project_state().project;
    let media = project
        .media
        .iter()
        .map(|item| {
            json!({
                "mediaId": item.id,
                "name": item.file_name,
                "path": item.path,
                "kind": item.kind,
                "durationSec": item.duration.map(seconds),
                "width": item.display_width,
                "height": item.display_height,
                "frameRate": item.frame_rate.map(|rate| rate.as_f64()),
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
            "the import job failed; no media was added (call get_job_status with jobId {job:?})"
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
    let placement = match opt_str(args, "placement")?.unwrap_or("append") {
        "append" => Placement::Append,
        "insert" => Placement::Insert {
            at: required_time(args, "atSec")?,
        },
        "overlay" => Placement::Overlay {
            at: required_time(args, "atSec")?,
        },
        "drop" => {
            let start = required_time(args, "atSec")?;
            let track = match opt_str(args, "trackId")? {
                Some(id) => TrackTarget::Existing {
                    track: app_core::TrackId(parse_uuid(id, "trackId")?),
                },
                None => TrackTarget::New { index: 0 },
            };
            Placement::Drop { track, start }
        }
        other => {
            return Err(format!(
                "placement must be append, insert, overlay or drop, not '{other}'"
            ));
        }
    };
    let state = app.state::<AppState>();
    let image_duration = still_duration(
        state.preferences().get().default_image_duration,
        state.snapshot().settings.frame_rate,
    );
    let command = AddClips::new(vec![NewClipSource::Media { media }], placement)
        .with_image_duration(image_duration);
    let ids = command.clip_ids().to_vec();
    state_edit(app, |doc| doc.execute(Box::new(command)).map(|_| Some(())))?;
    Ok(ToolOutcome::json(&json!({
        "clipIds": ids,
        "sessionSeconds": seconds(state.snapshot().duration()),
    })))
}

fn split_clip(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let at = required_time(args, "atSec")?;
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
    let time = required_time(args, "toSec")?;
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
    let start = required_time(args, "startSec")?;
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
                .ok_or_else(|| format!("clip {anchor:?} is not in the project"))?;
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
    let state = app.state::<AppState>();
    let status = state
        .jobs
        .status(id)
        .ok_or_else(|| format!("job {id:?} is unknown or already forgotten"))?;
    Ok(ToolOutcome::json(&match status {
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
    }))
}

// ---- Multimodal inspection and captions -------------------------------------------------------

async fn capture_frame_at(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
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
    let gpu = state
        .preview
        .as_ref()
        .and_then(|preview| preview.gpu())
        .ok_or("no GPU preview is available; start Cutframe with a GPU")?;
    let project = state.snapshot();
    let at = match at {
        Some(at) => at,
        None => state.playback_tick().time,
    };
    let frame = at.to_frames(project.settings.frame_rate).min(
        project
            .duration()
            .to_frames(project.settings.frame_rate)
            .max(0),
    );
    let (width, height) = frame_size(&project, max_width);
    let mut renderer = OfflineRenderer::new(
        gpu,
        OfflineOptions {
            max_readers: 2,
            max_hw_readers: 1,
            below_normal_priority: false,
            failed_media: FailedMedia::Placeholder,
        },
    );
    renderer.set_catalog(Arc::clone(&state.effects));
    renderer.set_fonts(state.fonts.handle.clone());
    renderer.set_luts(state.luts.clone());
    let rendered = renderer
        .render_frame(&project, frame, (width, height), OutputFormat::Rgba8)
        .map_err(|err| format!("cannot render the frame: {err}"))?;
    let engine::render::RenderedFrame::Rgba8(pixels) = rendered else {
        return Err("the renderer returned a GPU frame instead of RGBA".into());
    };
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

fn get_transcript(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let start = opt_time(args, "startSec")?;
    let end = opt_time(args, "endSec")?;
    if let (Some(start), Some(end)) = (start, end)
        && end <= start
    {
        return Err("endSec must be after startSec".into());
    }
    let project = app.state::<AppState>().project_state().project;
    let mut segments = Vec::new();
    for track in &project.tracks {
        if !matches!(track.kind, TrackKind::Text | TrackKind::Caption) {
            continue;
        }
        for clip in &track.clips {
            let ClipSourceView::Text { content, words, .. } = &clip.source else {
                continue;
            };
            if start.is_some_and(|start| clip.start + clip.duration <= start)
                || end.is_some_and(|end| clip.start >= end)
            {
                continue;
            }
            let words = words
                .iter()
                .map(|word| {
                    let text = content.get(word.bytes()).unwrap_or_default().to_owned();
                    json!({
                        "startSec": seconds(clip.start + word.start),
                        "endSec": seconds(clip.start + word.end),
                        "text": text,
                    })
                })
                .collect::<Vec<_>>();
            segments.push(json!({
                "clipId": clip.id,
                "trackId": track.id,
                "trackKind": track.kind,
                "startSec": seconds(clip.start),
                "endSec": seconds(clip.start + clip.duration),
                "text": content,
                "words": words,
            }));
        }
    }
    Ok(ToolOutcome::json(&json!({ "segments": segments })))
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
        // The tool speaks 0 = top .. 1 = bottom; the model uses canvas heights from the centre.
        position_y: opt_f64(args, "positionY")?.unwrap_or(0.85).clamp(0.0, 1.0) as f32 - 0.5,
        max_chars: opt_u32(args, "maxChars")?.unwrap_or(32).clamp(10, 80),
        allow_download: opt_bool(args, "allowDownload")?.unwrap_or(true),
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
    };
    let before = state.snapshot();
    let job = crate::captions::start(&state.jobs, env, before.clone(), request)
        .map_err(|err| err.to_string())?;
    let finished = wait_for_job(app, job, Duration::from_secs_f64(wait.clamp(0.0, 300.0))).await;
    let status = job_status(finished.as_ref());
    let after = state.snapshot();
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
    let start = required_time(args, "startSec")?;
    let duration = opt_time(args, "durationSec")?.unwrap_or(Time::from_seconds(3));
    if duration <= Time::ZERO {
        return Err("durationSec must be positive".into());
    }
    let state = app.state::<AppState>();
    let canvas_height = f32::from(u16::try_from(state.snapshot().settings.height).unwrap_or(1080));
    let mut style = app_core::text::TextStyle::default();
    if let Some(size) = opt_f64(args, "fontSize")? {
        style.size = (size as f32 / canvas_height).clamp(0.01, 1.0);
    }
    if let Some(color) = opt_str(args, "color")? {
        style.fill.color = parse_color(color)?;
    }
    let position_y = opt_f64(args, "positionY")?.unwrap_or(0.0).clamp(-0.5, 0.5) as f32;
    let add = AddClips::new(
        vec![NewClipSource::Text {
            content,
            style: Some(style),
        }],
        Placement::Overlay { at: start },
    )
    .with_image_duration(state.preferences().get().default_image_duration);
    let ids = add.clip_ids().to_vec();
    let trim = ids.first().map(|&clip| {
        TrimClip::new(clip, Edge::End, start + duration, true)
            .with_label(HistoryLabel::SetClipDuration)
    });
    let mut commands: Vec<Box<dyn app_core::command::Command>> = vec![Box::new(add)];
    if let Some(trim) = trim.filter(|_| duration != app_core::model::DEFAULT_TEXT_DURATION) {
        commands.push(Box::new(trim));
    }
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
            json!({
                "effectId": manifest.id,
                "kind": manifest.kind,
                "category": manifest.category,
                "name": manifest.name.get("en"),
                "params": manifest.params.iter().map(|param| json!({
                    "id": param.id,
                    "type": param.kind.keyword(),
                    "name": param.name.get("en"),
                })).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    ToolOutcome::json(&json!({ "effects": effects }))
}

fn apply_effect(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    use app_core::command::AddEffect;
    use app_core::effects::{EffectId, EffectRef};

    let clips = required_clip_ids(args, "clipIds")?;
    let effect: EffectId = required_str(args, "effectId")?
        .parse()
        .map_err(|_| "effectId must be a kebab-case effect id from list_effects".to_string())?;
    let state = app.state::<AppState>();
    let manifest = crate::ipc::commands::clip_effect(&state.effects, &effect)
        .map_err(|err| err.to_string())?;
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
    let command = AddEffect::new(
        clips.clone(),
        EffectRef {
            id: effect.clone(),
            version: manifest.version,
        },
        settings,
    )
    .replacing(crate::ipc::commands::replaced_by(&state.effects, manifest));
    state_edit(app, |doc| doc.execute(Box::new(command)).map(|_| Some(())))?;
    Ok(ToolOutcome::json(&json!({
        "clipIds": clips,
        "effectId": effect,
    })))
}

fn set_project_format(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let state = app.state::<AppState>();
    let current = state.snapshot().settings;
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
    let frame_rate = match opt_u32(args, "fps")? {
        Some(24) => FrameRate::FPS_24,
        Some(25) => FrameRate::FPS_25,
        Some(30) => FrameRate::FPS_30,
        Some(60) => FrameRate::FPS_60,
        Some(other) => return Err(format!("fps must be 24, 25, 30 or 60, not {other}")),
        None => current.frame_rate,
    };
    let settings = ProjectSettings {
        width,
        height,
        frame_rate,
        sample_rate: current.sample_rate,
    };
    if settings == current {
        return Ok(ToolOutcome::json(&json!({
            "width": width,
            "height": height,
            "aspect": aspect(width, height),
            "frameRate": frame_rate.num() as f64 / frame_rate.den() as f64,
        })));
    }
    let command = SetProjectSettings::new(settings);
    state_edit(app, |doc| doc.execute(Box::new(command)).map(|_| Some(())))?;
    Ok(ToolOutcome::json(&json!({
        "width": width,
        "height": height,
        "aspect": aspect(width, height),
        "frameRate": frame_rate.num() as f64 / frame_rate.den() as f64,
    })))
}

async fn export_video(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let path = required_str(args, "outputPath")?.to_owned();
    if !Path::new(&path).is_absolute() {
        return Err("outputPath must be an absolute path".into());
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
            range: None,
            cover: None,
        },
    };
    let state = app.state::<AppState>();
    let preview = state
        .preview
        .as_ref()
        .filter(|preview| preview.is_available());
    let env = crate::export::ExportEnv {
        gpu: preview.and_then(|preview| preview.gpu()),
        probe: Arc::clone(&state.encoder_probe),
        slot: Arc::clone(&state.exports),
        transport: preview.map(|preview| Arc::clone(preview.playback().shared())),
        files: Arc::clone(&state.exported_files),
        fonts: state.fonts.handle.clone(),
        catalog: Arc::clone(&state.effects),
        luts: state.luts.clone(),
    };
    let (project, revision) = state.snapshot_at_revision();
    let project_file = state.open_file();
    let report = state.encoder_probe.report_or_start(&state.jobs);
    let prepared = tauri::async_runtime::spawn_blocking(move || {
        crate::export::prepare(
            project,
            project_file,
            &settings,
            overwrite,
            report.as_deref(),
            &crate::export::free_space,
        )
        .map(|prepared| prepared.at_revision(revision))
    })
    .await
    .map_err(|err| format!("the export preparation failed: {err}"))?
    .map_err(|err| err.to_string())?;
    let job = crate::export::start(&state.jobs, env, prepared).map_err(|err| err.to_string())?;
    let finished = wait_for_job(app, job, Duration::from_secs_f64(wait.clamp(0.0, 300.0))).await;
    let status = job_status(finished.as_ref());
    let exists = Path::new(&path).exists();
    Ok(ToolOutcome::json(&json!({
        "jobId": job,
        "status": status,
        "outputPath": path,
        "fileExists": exists,
        "error": finished.and_then(|result| result.err().map(|err| err.to_string())),
    })))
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
        .ok_or_else(|| format!("clip {id:?} is not in the project"))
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
        (ParamType::Point { .. }, Value::Object(point)) => {
            let x = point.get("x").and_then(Value::as_f64).ok_or_else(invalid)?;
            let y = point.get("y").and_then(Value::as_f64).ok_or_else(invalid)?;
            Ok(ParamValue::Point(app_core::Vec2 {
                x: x as f32,
                y: y as f32,
            }))
        }
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
