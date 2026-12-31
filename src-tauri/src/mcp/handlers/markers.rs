//! Timeline markers (design `mcp-server.md` §6.4, task 1000): the moments a client picked, on the
//! ruler and in the markers panel.

use app_core::command::{AddMarker, MarkerTarget, RemoveMarker};
use app_core::{Marker, MarkerId, Rgba8};

use super::*;

/// The colour of a marker without one: the default of the editor (`DEFAULT_MARKER_COLOR` in
/// `ui/src/lib/colors.ts`).
const DEFAULT_COLOR: Rgba8 = Rgba8::rgb(0xf5, 0x9e, 0x0b);

pub(super) fn list_markers(app: &AppHandle) -> ToolOutcome {
    ToolOutcome::json(&markers_json(&app.state::<AppState>().snapshot().markers))
}

pub(super) fn add_markers(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let mut added = Vec::new();
    run_edit(app, |project| {
        let (command, markers) = add_edit(project, args)?;
        added = markers;
        Ok(Some(command))
    })?;
    Ok(ToolOutcome::json(&markers_json(&added)))
}

pub(super) fn clear_markers(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let mut removed = 0;
    let project = run_edit(app, |project| {
        let ids = markers_to_clear(project, args)?;
        removed = ids.len();
        Ok(clear_edit(&ids))
    })?;
    Ok(ToolOutcome::json(&json!({
        "removed": removed,
        "markerCount": project.markers.len(),
    })))
}

/// All markers of `args` as one undo step, and the markers in the order given.
fn add_edit(project: &Project, args: &Value) -> Result<(Box<dyn Command>, Vec<Marker>), String> {
    let markers = args
        .get("markers")
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty())
        .ok_or("markers must list at least one { atSec, label, color }")?
        .iter()
        .enumerate()
        .map(|(index, item)| {
            marker(project, item).map_err(|err| format!("markers[{index}]: {err}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let commands = markers
        .iter()
        .map(|marker| {
            Box::new(AddMarker::new(MarkerTarget::Project, marker.clone())) as Box<dyn Command>
        })
        .collect();
    let batch = Batch::new(HistoryLabel::AddMarker, commands);
    Ok((Box::new(batch), markers))
}

fn marker(project: &Project, item: &Value) -> Result<Marker, String> {
    let at = required_time(item, "atSec")?;
    let time = timeline_time(project, at);
    let end = project.duration();
    if time < Time::ZERO || time > end {
        return Err(format!(
            "atSec {} is outside the timeline (0 to {} s)",
            seconds(at),
            seconds(end)
        ));
    }
    let color = opt_str(item, "color")?.map_or(Ok(DEFAULT_COLOR), parse_color)?;
    Ok(Marker::new(
        time,
        required_str(item, "label")?.trim(),
        color,
    ))
}

/// The markers named by `markerIds`, or all of them without it. An empty list is an error, so that a
/// client with nothing to remove does not remove everything.
fn markers_to_clear(project: &Project, args: &Value) -> Result<Vec<MarkerId>, String> {
    if args.get("markerIds").is_none_or(Value::is_null) {
        return Ok(project.markers.iter().map(|marker| marker.id).collect());
    }
    let mut ids = Vec::new();
    for id in required_strings(args, "markerIds")? {
        let id = MarkerId(parse_uuid(&id, "markerIds")?);
        if !project.markers.iter().any(|marker| marker.id == id) {
            return Err(format!("marker {} is not on the timeline", id.0));
        }
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err("markerIds must name at least one marker; leave it out to remove all".into());
    }
    Ok(ids)
}

fn clear_edit(ids: &[MarkerId]) -> Option<Box<dyn Command>> {
    let commands: Vec<Box<dyn Command>> = ids
        .iter()
        .map(|&id| Box::new(RemoveMarker::new(MarkerTarget::Project, id)) as Box<dyn Command>)
        .collect();
    (!commands.is_empty())
        .then(|| Box::new(Batch::new(HistoryLabel::RemoveMarker, commands)) as Box<dyn Command>)
}

fn markers_json(markers: &[Marker]) -> Value {
    let markers = markers
        .iter()
        .map(|marker| {
            json!({
                "markerId": marker.id,
                "atSec": seconds(marker.time),
                "label": marker.label,
                "color": marker.color.to_string(),
            })
        })
        .collect::<Vec<_>>();
    json!({ "markers": markers })
}

#[cfg(test)]
mod tests;
