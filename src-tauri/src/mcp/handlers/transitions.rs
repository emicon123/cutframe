//! Transition tools (design `mcp-server.md` §6.2, task 0920 phase B).

use app_core::Transition;
use app_core::command::SetTransitionDuration;
use app_core::effects::{EffectCatalog, EffectKind};
use app_core::transition::allowed_durations;

use super::*;

pub(super) fn list_transitions(app: &AppHandle) -> ToolOutcome {
    let transitions = app
        .state::<AppState>()
        .effects
        .packages()
        .map(|package| &package.manifest)
        .filter(|manifest| manifest.kind == EffectKind::Transition && !manifest.hidden)
        .map(|manifest| {
            json!({
                "effectId": manifest.id,
                "name": manifest.name.get("en"),
                "category": manifest.category,
                "defaultDurationSec": manifest.default_duration_ms()
                    .map(|ms| f64::from(ms) / 1000.0),
                "params": manifest.params.iter().map(param_spec_json).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    ToolOutcome::json(&json!({ "transitions": transitions }))
}

pub(super) fn set_transition(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    apply_transition(app, args, |_| required_clip_ids(args, "clipIds"))
}

pub(super) fn apply_transition_to_all_cuts(
    app: &AppHandle,
    args: &Value,
) -> Result<ToolOutcome, String> {
    apply_transition(app, args, |project| clips_before_cuts(project, args))
}

pub(super) fn set_transition_duration(
    app: &AppHandle,
    args: &Value,
) -> Result<ToolOutcome, String> {
    let clip = ClipId(required_uuid(args, "clipId")?);
    let duration = opt_duration(args, "durationSec")?.ok_or("durationSec is required")?;
    let project = run_edit(app, |project| {
        transition_of(project, clip)?;
        Ok(Some(Box::new(SetTransitionDuration::new(clip, duration))))
    })?;
    transition_answer(&project, clip)
}

pub(super) fn set_transition_param(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let catalog = Arc::clone(&app.state::<AppState>().effects);
    let clip = ClipId(required_uuid(args, "clipId")?);
    let project = run_edit(app, |project| {
        param_edit(project, &catalog, clip, args).map(Some)
    })?;
    transition_answer(&project, clip)
}

/// Sets or removes the transition after each clip `targets` picks, and says which clips got it.
fn apply_transition(
    app: &AppHandle,
    args: &Value,
    targets: impl FnOnce(&Project) -> Result<Vec<ClipId>, String>,
) -> Result<ToolOutcome, String> {
    let catalog = Arc::clone(&app.state::<AppState>().effects);
    let mut split = Targets::default();
    let project = run_edit(app, |project| {
        let clips = targets(project)?;
        let (command, targets) = transition_edit(project, &catalog, clips, args)?;
        split = targets;
        Ok(command)
    })?;
    let applied = split
        .applied
        .iter()
        .map(|&id| {
            let transition = find_clip(&project, id)?.transition.as_ref();
            Ok(json!({ "clipId": id, "transition": transition.map(transition_json) }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut answer = json!({ "applied": applied, "skipped": split.skipped });
    if !split.skipped.is_empty() {
        answer["skippedReason"] = json!(
            "no clip starts exactly at the end of these clips, or they are too short, or there was \
             no transition to remove"
        );
    }
    Ok(ToolOutcome::json(&answer))
}

/// Which of the listed clips a transition edit changes.
#[derive(Debug, Default, PartialEq)]
struct Targets {
    applied: Vec<ClipId>,
    /// Clips without a cut after them, or without a transition to remove.
    skipped: Vec<ClipId>,
}

/// The edit of `set_transition` on `clips`; `None` when it applies to none of them.
fn transition_edit(
    project: &Project,
    catalog: &EffectCatalog,
    clips: Vec<ClipId>,
    args: &Value,
) -> Result<(Option<Box<dyn Command>>, Targets), String> {
    let effect = nullable_effect(args, "effectId")?;
    let duration = opt_duration(args, "durationSec")?;
    let params = match (&effect, args.get("params").and_then(Value::as_object)) {
        (_, None) => None,
        (None, Some(_)) => return Err("params need a transition in effectId".into()),
        (Some(id), Some(params)) => {
            let manifest = crate::ipc::commands::transition_manifest(catalog, id)
                .map_err(|err| err.to_string())?;
            Some(
                params
                    .iter()
                    .map(|(name, value)| Ok((name.clone(), param_value(manifest, name, value)?)))
                    .collect::<Result<_, String>>()?,
            )
        }
    };
    let removing = effect.is_none();
    let command =
        crate::ipc::commands::transition_command(catalog, clips.clone(), effect, duration, params)
            .map_err(|err| err.to_string())?;
    let mut targets = Targets::default();
    for id in clips {
        let (track, clip) = project
            .clip(id)
            .ok_or_else(|| format!("clip {id:?} is not in the project"))?;
        let track = &project.tracks[track];
        let applies = if removing {
            clip.transition.is_some()
        } else {
            track
                .clips
                .iter()
                .position(|c| c.id == id)
                .and_then(|i| allowed_durations(track, i, project.settings.frame_rate))
                .is_some()
        };
        if applies {
            targets.applied.push(id);
        } else {
            targets.skipped.push(id);
        }
    }
    let command = (!targets.applied.is_empty()).then(|| Box::new(command) as Box<dyn Command>);
    Ok((command, targets))
}

/// Every clip of the track (`trackId`, default the main track) that another clip follows directly.
fn clips_before_cuts(project: &Project, args: &Value) -> Result<Vec<ClipId>, String> {
    let id = opt_track_id(args, "trackId")?.unwrap_or(project.main_track);
    let track = project
        .track(id)
        .ok_or_else(|| format!("track {id:?} is not in the project"))?;
    let clips: Vec<ClipId> = track
        .clips
        .windows(2)
        .filter(|pair| pair[0].end() == pair[1].start)
        .map(|pair| pair[0].id)
        .collect();
    if clips.is_empty() {
        return Err(format!("track {id:?} has no cuts between adjacent clips"));
    }
    Ok(clips)
}

fn param_edit(
    project: &Project,
    catalog: &EffectCatalog,
    clip: ClipId,
    args: &Value,
) -> Result<Box<dyn Command>, String> {
    let param = required_str(args, "param")?;
    let value = args
        .get("value")
        .filter(|value| !value.is_null())
        .ok_or("value is required")?;
    let transition = transition_of(project, clip)?;
    let manifest = crate::ipc::commands::transition_manifest(catalog, &transition.effect.id)
        .map_err(|err| err.to_string())?;
    let value = param_value(manifest, param, value)?;
    crate::ipc::commands::transition_param_command(
        catalog,
        project,
        vec![clip],
        param.to_owned(),
        value,
    )
    .map(|command| Box::new(command) as Box<dyn Command>)
    .map_err(|err| err.to_string())
}

fn transition_of(project: &Project, clip: ClipId) -> Result<&Transition, String> {
    find_clip(project, clip)?
        .transition
        .as_ref()
        .ok_or_else(|| format!("clip {clip:?} has no transition after it; use set_transition"))
}

fn transition_answer(project: &Project, clip: ClipId) -> Result<ToolOutcome, String> {
    let transition = transition_json(transition_of(project, clip)?);
    Ok(ToolOutcome::json(
        &json!({ "clipId": clip, "transition": transition }),
    ))
}

fn transition_json(transition: &Transition) -> Value {
    transition_fields(
        &transition.effect.id,
        transition.duration,
        &transition.params,
    )
}

/// The transition after a clip, for tool answers and the project summary.
pub(super) fn transition_fields(
    effect: &app_core::effects::EffectId,
    duration: Time,
    params: &std::collections::BTreeMap<String, ParamValue>,
) -> Value {
    json!({
        "effectId": effect,
        "durationSec": seconds(duration),
        "params": params.iter().map(|(name, value)| (name.clone(), param_json(value)))
            .collect::<serde_json::Map<_, _>>(),
    })
}

#[cfg(test)]
mod tests;
