//! Project-file and subtitle tools (design `mcp-server.md` §6.2, task 0920 phase D).

use std::path::PathBuf;

use app_core::TrackId;
use app_core::subtitles::SubtitleFormat;

use super::*;
use crate::ipc::commands;

pub(super) async fn save_project(app: &AppHandle) -> Result<ToolOutcome, String> {
    let saved = commands::save_project(app.clone(), app.state())
        .await
        .map_err(|err| err.to_string())?;
    if !saved {
        return Err(
            "the project has no file yet; call save_project_as with an absolute path".into(),
        );
    }
    Ok(file_answer(app))
}

pub(super) async fn save_project_as(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let path = crate::project_file::with_project_extension(absolute_path(args, "path")?);
    let current = app.state::<AppState>().project_state().file_path;
    if current.is_none_or(|current| Path::new(&current) != path) {
        check_overwrite(&path, args)?;
    }
    commands::save_project_as(
        app.clone(),
        app.state(),
        path.to_string_lossy().into_owned(),
    )
    .await
    .map_err(|err| err.to_string())?;
    Ok(file_answer(app))
}

pub(super) async fn open_project(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let path = absolute_path(args, "path")?;
    let discard = opt_bool(args, "discardUnsaved")?.unwrap_or(false);
    let state = app.state::<AppState>();
    // Before the file is read, for a quick answer, and again right before the project is replaced.
    let may_replace = || may_replace(state.is_dirty(), discard);
    may_replace().map_err(|err| err.to_string())?;
    commands::open_project_file(app, &state, path, may_replace)
        .await
        .map_err(|err| err.to_string())?;
    Ok(file_answer(app))
}

pub(super) fn new_project(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let name = match opt_str(args, "name")?.map(str::trim) {
        None => commands::DEFAULT_PROJECT_NAME,
        Some("") => return Err("name must not be empty".into()),
        Some(name) => name,
    };
    let settings = format_settings(args, ProjectSettings::default())?;
    let discard = opt_bool(args, "discardUnsaved")?.unwrap_or(false);
    let state = app.state::<AppState>();
    may_replace(state.is_dirty(), discard).map_err(|err| err.to_string())?;
    // Without `fps` nobody has chosen the rate, so the first video may set it.
    let rate_open = frame_rate::fps(args)?.is_none();
    commands::start_project(app, &state, name, Some(settings), rate_open)
        .map_err(|err| err.to_string())?;
    Ok(file_answer(app))
}

pub(super) async fn import_subtitles(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let path = absolute_path(args, "path")?;
    let state = app.state::<AppState>();
    let style = text::StyleArguments::read(app, args)
        .await?
        .for_new_clip(state.snapshot().settings.height)?;
    let position_y = caption_position(args)?;
    let imported = commands::import_subtitles_file(app, &state, path, style, position_y)
        .await
        .map_err(|err| err.to_string())?;
    Ok(ToolOutcome::json(&json!({
        "trackId": imported.track,
        "captions": imported.captions,
        "skipped": imported.skipped,
    })))
}

pub(super) async fn export_subtitles(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let path = absolute_path(args, "path")?;
    let format = subtitle_format(args, &path)?;
    check_overwrite(&path, args)?;
    let project = app.state::<AppState>().snapshot();
    let track = caption_track(&project, args)?;
    let text = commands::subtitle_text(&project, track, format).map_err(|err| err.to_string())?;
    let target = path.clone();
    tauri::async_runtime::spawn_blocking(move || std::fs::write(target, text))
        .await
        .map_err(|err| err.to_string())?
        .map_err(|err| format!("cannot write {}: {err}", path.display()))?;
    Ok(ToolOutcome::json(&json!({
        "path": path.to_string_lossy(),
        "trackId": track,
        "captions": project.track(track).map_or(0, |track| track.clips.len()),
    })))
}

fn file_answer(app: &AppHandle) -> ToolOutcome {
    let state = app.state::<AppState>().project_state();
    ToolOutcome::json(&json!({
        "name": state.project.name,
        "filePath": state.file_path,
        "dirty": state.dirty,
        "durationSec": seconds(state.project.duration),
        "trackCount": state.project.tracks.len(),
        "mediaCount": listed_media(&state.project).count(),
    }))
}

/// An AI client must never throw the user's unsaved work away without saying so.
fn may_replace(dirty: bool, discard: bool) -> Result<(), IpcError> {
    if dirty && !discard {
        return Err(IpcError::InvalidEdit(
            "the open project has unsaved changes; save it first (save_project or \
             save_project_as), or pass discardUnsaved: true if the user agreed to lose them"
                .into(),
        ));
    }
    Ok(())
}

fn absolute_path(args: &Value, key: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(required_str(args, key)?);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(format!("{key} must be an absolute path"))
    }
}

fn check_overwrite(path: &Path, args: &Value) -> Result<(), String> {
    if path.exists() && !opt_bool(args, "overwrite")?.unwrap_or(false) {
        return Err(format!(
            "{} exists; pass overwrite: true to replace it",
            path.display()
        ));
    }
    Ok(())
}

/// `format`, or the one the file extension says.
fn subtitle_format(args: &Value, path: &Path) -> Result<SubtitleFormat, String> {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let format = opt_str(args, "format")?.map_or_else(|| extension.to_lowercase(), str::to_owned);
    match format.as_str() {
        "srt" => Ok(SubtitleFormat::Srt),
        "txt" => Ok(SubtitleFormat::Txt),
        _ => Err("format must be srt or txt".into()),
    }
}

/// `trackId`, or the only caption track.
fn caption_track(project: &Project, args: &Value) -> Result<TrackId, String> {
    if let Some(id) = opt_track_id(args, "trackId")? {
        return Ok(id);
    }
    let mut tracks = project
        .tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Caption);
    match (tracks.next(), tracks.next()) {
        (Some(track), None) => Ok(track.id),
        (None, _) => Err("the project has no caption track".into()),
        _ => Err("trackId is required: the project has several caption tracks".into()),
    }
}

#[cfg(test)]
mod tests;
