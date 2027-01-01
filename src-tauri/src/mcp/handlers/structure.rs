//! Track, shape, colour-card, adjustment-layer and media-bin tools (design `mcp-server.md` §6.2,
//! task 0920 phase C).

use app_core::command::{
    AddTrack, MoveTrack, RemoveMedia, RemoveTrack, SetShapeStyle, SetTrackFlag, ShapeStyleValue,
    TrackFlag,
};
use app_core::effects::EffectCatalog;
use app_core::{ClipSource, Rgba8, ShapeKind, ShapeStroke, ShapeStyle, TrackId, Vec2};

use super::*;

// ---- Tracks -----------------------------------------------------------------------------------

pub(super) fn add_track(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let kind = match required_str(args, "kind")? {
        "video" => TrackKind::Video,
        "audio" => TrackKind::Audio,
        "text" => TrackKind::Text,
        "adjustment" => TrackKind::Adjustment,
        other => {
            return Err(format!(
                "kind must be video, audio, text or adjustment, not '{other}'"
            ));
        }
    };
    let index = opt_u32(args, "index")?.map(|index| index as usize);
    let command = AddTrack::new(kind, index);
    let id = command.track_id();
    let project = run_edit(app, |_| Ok(Some(Box::new(command))))?;
    track_answer(&project, id)
}

pub(super) fn remove_track(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let id = required_track_id(args)?;
    let mut removed_clips = 0;
    let project = run_edit(app, |project| {
        removed_clips = find_track(project, id)?.clips.len();
        Ok(Some(Box::new(RemoveTrack::new(id))))
    })?;
    Ok(ToolOutcome::json(&json!({
        "removedTrackId": id,
        "removedClips": removed_clips,
        "trackCount": project.tracks.len(),
    })))
}

pub(super) fn move_track(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let id = required_track_id(args)?;
    let index = opt_u32(args, "index")?.ok_or("index is required")?;
    let project = run_edit(app, |project| {
        find_track(project, id)?;
        Ok(Some(Box::new(MoveTrack::new(id, index as usize))))
    })?;
    track_answer(&project, id)
}

pub(super) fn set_track_flag(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let id = required_track_id(args)?;
    let flag = match required_str(args, "flag")? {
        "muted" => TrackFlag::Muted,
        "hidden" => TrackFlag::Hidden,
        "locked" => TrackFlag::Locked,
        other => {
            return Err(format!(
                "flag must be muted, hidden or locked, not '{other}'"
            ));
        }
    };
    let value = opt_bool(args, "value")?.ok_or("value is required")?;
    let project = run_edit(app, |project| {
        find_track(project, id)?;
        Ok(Some(Box::new(SetTrackFlag::new(id, flag, value))))
    })?;
    track_answer(&project, id)
}

pub(super) fn required_track_id(args: &Value) -> Result<TrackId, String> {
    opt_track_id(args, "trackId")?.ok_or_else(|| "trackId is required".into())
}

pub(super) fn find_track(project: &Project, id: TrackId) -> Result<&app_core::Track, String> {
    project
        .track(id)
        .ok_or_else(|| format!("track {id} is not in the project"))
}

fn track_answer(project: &Project, id: TrackId) -> Result<ToolOutcome, String> {
    let track = find_track(project, id)?;
    Ok(ToolOutcome::json(&json!({
        "trackId": id,
        "index": project.track_index(id),
        "kind": track.kind,
        "name": track.name,
        "muted": track.muted,
        "hidden": track.hidden,
        "locked": track.locked,
    })))
}

// ---- Shapes, colour cards and adjustment layers -----------------------------------------------

pub(super) fn add_shape(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    place(app, |project| add_shape_edit(project, args))
}

pub(super) fn update_shape_style(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let project = run_edit(app, |project| shape_style_edit(project, args).map(Some))?;
    let shapes = required_clip_ids(args, "clipIds")?
        .into_iter()
        .map(|id| Ok(json!({ "clipId": id, "shape": shape_json(&shape_of(&project, id)?) })))
        .collect::<Result<Vec<_>, String>>()?;
    Ok(ToolOutcome::json(&json!({ "clips": shapes })))
}

pub(super) fn add_color_clip(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    place(app, |project| add_color_edit(project, args))
}

pub(super) fn add_adjustment_layer(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let catalog = Arc::clone(&app.state::<AppState>().effects);
    place(app, |project| adjustment_edit(project, &catalog, args))
}

/// Runs an edit that adds one clip and says where the clip ended up.
pub(super) fn place(
    app: &AppHandle,
    build: impl FnOnce(&Project) -> Result<(Box<dyn Command>, ClipId), String>,
) -> Result<ToolOutcome, String> {
    let mut id = None;
    let project = run_edit(app, |project| {
        let (command, clip) = build(project)?;
        id = Some(clip);
        Ok(Some(command))
    })?;
    placed_answer(&project, id.ok_or("the clip was not added")?)
}

/// The new shape on `trackId`, or on the topmost free overlay track.
fn add_shape_edit(project: &Project, args: &Value) -> Result<(Box<dyn Command>, ClipId), String> {
    let kind = match required_str(args, "shape")? {
        "rectangle" => ShapeKind::Rectangle,
        "ellipse" => ShapeKind::Ellipse,
        "arrow" => ShapeKind::Arrow,
        "line" => ShapeKind::Line,
        other => {
            return Err(format!(
                "shape must be rectangle, ellipse, arrow or line, not '{other}'"
            ));
        }
    };
    let start = timeline_time(project, required_time(args, "startSec")?);
    let changes = ShapeChanges::parse(args)?;
    let style = changes.apply(ShapeStyle::new(kind))?;
    let placement = match opt_track_id(args, "trackId")? {
        Some(track) => Placement::Drop {
            track: TrackTarget::Existing { track },
            start,
        },
        None => Placement::Overlay { at: start },
    };
    let mut add = AddClips::new(vec![NewClipSource::Shape { style }], placement);
    if let Some(duration) = opt_duration(args, "durationSec")? {
        add = add.with_still_duration(duration);
    }
    let id = add.clip_ids()[0];
    let mut commands: Vec<Box<dyn Command>> = vec![Box::new(add)];
    for value in [
        ranged(args, "positionX", -100.0..=100.0)?.map(PropertyValue::PositionX),
        ranged(args, "positionY", -100.0..=100.0)?.map(PropertyValue::PositionY),
    ]
    .into_iter()
    .flatten()
    {
        commands.push(Box::new(SetClipProperty::new(vec![id], value)));
    }
    Ok((Box::new(Batch::new(HistoryLabel::AddShape, commands)), id))
}

/// The style fields a shape tool was given.
#[derive(Debug, Default)]
struct ShapeChanges {
    width: Option<f32>,
    height: Option<f32>,
    corner_radius: Option<f32>,
    /// `Some(None)` turns the paint off (`null`).
    fill: Option<Option<Rgba8>>,
    stroke_color: Option<Option<Rgba8>>,
    stroke_width: Option<f32>,
}

impl ShapeChanges {
    fn parse(args: &Value) -> Result<Self, String> {
        Ok(Self {
            width: ranged(args, "width", 0.001..=4.0)?,
            height: ranged(args, "height", 0.001..=4.0)?,
            corner_radius: ranged(args, "cornerRadius", 0.0..=0.5)?,
            fill: nullable_color(args, "fill")?,
            stroke_color: nullable_color(args, "strokeColor")?,
            stroke_width: ranged(args, "strokeWidth", 0.0005..=0.25)?,
        })
    }

    /// `style` with the given fields; fields that were left out stay.
    fn apply(&self, mut style: ShapeStyle) -> Result<ShapeStyle, String> {
        style.size = Vec2 {
            x: self.width.unwrap_or(style.size.x),
            y: self.height.unwrap_or(style.size.y),
        };
        style.corner_radius = self.corner_radius.unwrap_or(style.corner_radius);
        style.fill = self.fill.unwrap_or(style.fill);
        style.stroke = match (self.stroke_color, self.stroke_width) {
            (None, None) => style.stroke,
            (Some(None), None) => None,
            (Some(None), Some(_)) => {
                return Err("strokeWidth needs a strokeColor that is not null".into());
            }
            (color, width) => {
                let old = style.stroke;
                Some(ShapeStroke {
                    color: color
                        .flatten()
                        .or(old.map(|s| s.color))
                        .ok_or("strokeWidth needs strokeColor: the shape has no outline yet")?,
                    width: width.or(old.map(|s| s.width)).unwrap_or(0.005),
                })
            }
        };
        match style.check() {
            Ok(()) => Ok(style),
            Err("fill") => Err("fill and strokeColor cannot both be off".into()),
            Err(field) => Err(format!("{field} is out of range")),
        }
    }
}

/// One undo step for every listed shape, each keeping the fields that were not given.
fn shape_style_edit(project: &Project, args: &Value) -> Result<Box<dyn Command>, String> {
    let changes = ShapeChanges::parse(args)?;
    let mut commands: Vec<Box<dyn Command>> = Vec::new();
    for id in required_clip_ids(args, "clipIds")? {
        let style = changes.apply(shape_of(project, id)?)?;
        let mut values = vec![
            ShapeStyleValue::Size(style.size),
            ShapeStyleValue::CornerRadius(style.corner_radius),
            ShapeStyleValue::Fill(style.fill),
            ShapeStyleValue::Stroke(style.stroke),
        ];
        // A shape always keeps one paint, so the one that is turned off goes last.
        if style.fill.is_none() {
            values.swap(2, 3);
        }
        for value in values {
            commands.push(Box::new(SetShapeStyle::new(vec![id], value)));
        }
    }
    Ok(Box::new(Batch::new(HistoryLabel::SetShapeStyle, commands)))
}

fn shape_of(project: &Project, id: ClipId) -> Result<ShapeStyle, String> {
    match &find_clip(project, id)?.source {
        ClipSource::Shape { style } => Ok(*style),
        _ => Err(format!("clip {id} is not a shape")),
    }
}

/// A shape's look; the names are the arguments of `update_shape_style`.
pub(super) fn shape_json(style: &ShapeStyle) -> Value {
    json!({
        "shape": style.kind,
        "width": number(style.size.x),
        "height": number(style.size.y),
        "cornerRadius": number(style.corner_radius),
        "fill": style.fill.map(|color| color.to_string()),
        "strokeColor": style.stroke.map(|stroke| stroke.color.to_string()),
        "strokeWidth": style.stroke.map(|stroke| number(stroke.width)),
    })
}

pub(super) fn add_color_edit(
    project: &Project,
    args: &Value,
) -> Result<(Box<dyn Command>, ClipId), String> {
    let color = parse_color(required_str(args, "color")?)?;
    let mut add = AddClips::new(
        vec![NewClipSource::Color { color }],
        placement(project, args)?,
    );
    if let Some(duration) = opt_duration(args, "durationSec")? {
        add = add.with_still_duration(duration);
    }
    let id = add.clip_ids()[0];
    Ok((Box::new(add), id))
}

fn adjustment_edit(
    project: &Project,
    catalog: &EffectCatalog,
    args: &Value,
) -> Result<(Box<dyn Command>, ClipId), String> {
    let rate = project.settings.frame_rate;
    let (effect, settings) = effect_settings(catalog, args)?;
    let command = crate::ipc::commands::adjustment_command(
        catalog,
        rate,
        opt_track_id(args, "trackId")?,
        timeline_time(project, required_time(args, "startSec")?),
        opt_duration(args, "durationSec")?,
        effect,
        settings,
    )
    .map_err(|err| err.to_string())?;
    let id = command.clip_id();
    Ok((Box::new(command), id))
}

/// Where a new clip ended up.
fn placed_answer(project: &Project, id: ClipId) -> Result<ToolOutcome, String> {
    let (track, clip) = project
        .clip(id)
        .ok_or_else(|| format!("clip {id} is not in the project"))?;
    Ok(ToolOutcome::json(&json!({
        "clipId": id,
        "trackId": project.tracks[track].id,
        "startSec": seconds(clip.start),
        "durationSec": seconds(clip.duration),
    })))
}

// ---- Media bin --------------------------------------------------------------------------------

pub(super) fn remove_media(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let ids = required_strings(args, "mediaIds")?
        .iter()
        .map(|id| parse_uuid(id, "mediaIds").map(MediaId))
        .collect::<Result<Vec<_>, _>>()?;
    let state = app.state::<AppState>();
    check_unused(&state.root_snapshot(), &ids)?;
    // The command checks again: a clip added in between is refused with `MediaInUse`.
    let command = RemoveMedia::new(ids.clone());
    state_edit(app, |doc| doc.execute(Box::new(command)).map(Some))?;
    Ok(ToolOutcome::json(&json!({
        "removed": ids,
        "mediaCount": listed_media(&state.project_state().project).count(),
    })))
}

/// Refuses media that clips anywhere in the project use, by file name.
fn check_unused(root: &Project, ids: &[MediaId]) -> Result<(), String> {
    if ids.is_empty() {
        return Err("mediaIds must name at least one media item".into());
    }
    for &id in ids {
        let asset = root
            .media_asset(id)
            .ok_or_else(|| format!("mediaIds: {id} is not in the project"))?;
        let users = root.media_users(id);
        if users > 0 {
            return Err(format!(
                "'{}' is used by {users} clip(s) on the timeline; delete them with delete_clip \
                 first",
                asset.file_name()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
