//! The YouTube texts of the project (design `mcp-server.md` §6.3, task 0990).

use app_core::{Chapter, MetadataPatch};

use super::*;
use crate::ipc::commands;
use crate::ipc::types::MetadataView;

pub(super) fn get_project_metadata(app: &AppHandle) -> ToolOutcome {
    ToolOutcome::json(&metadata_json(
        &app.state::<AppState>().project_state().project.metadata,
    ))
}

pub(super) fn set_project_metadata(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let patch = metadata_patch(args)?;
    let view = commands::edit_metadata(app, &app.state::<AppState>(), patch)
        .map_err(|err| err.to_string())?;
    Ok(ToolOutcome::json(&metadata_json(&view)))
}

fn metadata_patch(args: &Value) -> Result<MetadataPatch, String> {
    let given = |key: &str| args.get(key).is_some_and(|value| !value.is_null());
    let text = |key| Ok::<_, String>(opt_str(args, key)?.map(str::to_owned));
    let patch = MetadataPatch {
        title: text("title")?,
        description: text("description")?,
        hashtags: given("hashtags")
            .then(|| required_strings(args, "hashtags"))
            .transpose()?,
        chapters: given("chapters").then(|| chapters(args)).transpose()?,
    };
    if patch == MetadataPatch::default() {
        return Err("give at least one of title, description, hashtags and chapters".into());
    }
    Ok(patch)
}

/// Chapters keep the exact time: moved to a frame, 12 s could become 11.98 s and read 00:11.
fn chapters(args: &Value) -> Result<Vec<Chapter>, String> {
    let list = args["chapters"]
        .as_array()
        .ok_or("chapters must be an array of { startSec, title }")?;
    list.iter()
        .enumerate()
        .map(|(index, chapter)| {
            let named = |err: String| format!("chapters[{index}]: {err}");
            Ok(Chapter {
                start: required_time(chapter, "startSec").map_err(named)?,
                title: required_str(chapter, "title").map_err(named)?.to_owned(),
            })
        })
        .collect()
}

fn texts_json(view: &MetadataView) -> Value {
    json!({
        "title": view.title,
        "description": view.description,
        "hashtags": view.hashtags,
        "chapters": view.chapters.iter()
            .map(|chapter| json!({ "startSec": seconds(chapter.start), "title": chapter.title }))
            .collect::<Vec<_>>(),
    })
}

fn metadata_json(view: &MetadataView) -> Value {
    let mut json = texts_json(view);
    json["uploadText"] = json!(view.upload_text);
    json["issues"] = view
        .issues
        .iter()
        .map(|issue| issue.explanation())
        .collect();
    json
}

/// The texts for `get_project_summary`; `None` while there are none.
pub(super) fn summary_json(view: &MetadataView) -> Option<Value> {
    let empty = view.title.is_empty()
        && view.description.is_empty()
        && view.hashtags.is_empty()
        && view.chapters.is_empty();
    (!empty).then(|| texts_json(view))
}

#[cfg(test)]
mod tests;
