//! Transform, keyframe and clip-animation tools (design `mcp-server.md` §6.2, task 0920 phase A).

use app_core::command::{
    AnimRef, AnimTarget, ClearAnimation, KeyframeRef, PropertyKey, RemoveKeyframes,
    SetClipAnimationDuration, SetKeyframeEasing, ToggleKeyframe, keyframe_time,
};
use app_core::effects::{AnimationSlot, ClipAnimations, EffectCatalog, EffectKind};
use app_core::{Animated, AudioProps, Clip, Easing, VisualProps};
use serde_json::Map;

use super::*;

/// The animatable properties and their names in tool arguments.
const PROPERTIES: [(&str, PropertyKey); 6] = [
    ("position", PropertyKey::Position),
    ("scale", PropertyKey::Scale),
    ("rotation", PropertyKey::Rotation),
    ("opacity", PropertyKey::Opacity),
    ("crop", PropertyKey::Crop),
    ("volume", PropertyKey::Volume),
];

// ---- Tools ------------------------------------------------------------------------------------

pub(super) fn set_clip_property(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let project = run_edit(app, |project| set_property_edit(project, args).map(Some))?;
    clips_answer(&project, args)
}

pub(super) fn toggle_keyframe(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let project = run_edit(app, |project| toggle_keyframe_edit(project, args).map(Some))?;
    clips_answer(&project, args)
}

pub(super) fn remove_keyframes(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let project = run_edit(app, |project| {
        remove_keyframes_edit(project, args).map(Some)
    })?;
    clips_answer(&project, args)
}

pub(super) fn clear_animation(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let playhead = app.state::<AppState>().playback_tick().time;
    let project = run_edit(app, |project| {
        clear_animation_edit(project, args, playhead).map(Some)
    })?;
    clips_answer(&project, args)
}

pub(super) fn set_keyframe_easing(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let project = run_edit(app, |project| easing_edit(project, args).map(Some))?;
    clips_answer(&project, args)
}

pub(super) fn list_animations(app: &AppHandle) -> ToolOutcome {
    let animations = app
        .state::<AppState>()
        .effects
        .packages()
        .map(|package| &package.manifest)
        .filter(|manifest| manifest.kind == EffectKind::Animation && !manifest.hidden)
        .map(|manifest| {
            json!({
                "effectId": manifest.id,
                "name": manifest.name.get("en"),
                "category": manifest.category,
                "slots": manifest.slots(),
                "defaultDurationSec": manifest.default_duration_ms()
                    .map(|ms| f64::from(ms) / 1000.0),
                "textOnly": manifest.text_only(),
                "looping": manifest.looping(),
            })
        })
        .collect::<Vec<_>>();
    ToolOutcome::json(&json!({ "animations": animations }))
}

pub(super) fn set_clip_animation(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let catalog = Arc::clone(&app.state::<AppState>().effects);
    let project = run_edit(app, |project| {
        clip_animation_edit(project, &catalog, args).map(Some)
    })?;
    clips_answer(&project, args)
}

pub(super) fn set_clip_animation_duration(
    app: &AppHandle,
    args: &Value,
) -> Result<ToolOutcome, String> {
    let project = run_edit(app, |_| animation_duration_edit(args).map(Some))?;
    clips_answer(&project, args)
}

// ---- Edits ------------------------------------------------------------------------------------

/// The values `set_clip_property` was given, checked one by one so that an error names its key.
fn property_values(args: &Value) -> Result<Vec<PropertyValue>, String> {
    let scale = |key| ranged(args, key, 0.01..=100.0);
    let crop = |key| ranged(args, key, 0.0..=0.99);
    let uniform = scale("scale")?;
    let (scale_x, scale_y) = (scale("scaleX")?, scale("scaleY")?);
    if uniform.is_some() && (scale_x.is_some() || scale_y.is_some()) {
        return Err("give scale, or scaleX and scaleY, not both".into());
    }
    let values: Vec<PropertyValue> = [
        ranged(args, "positionX", -100.0..=100.0)?.map(PropertyValue::PositionX),
        ranged(args, "positionY", -100.0..=100.0)?.map(PropertyValue::PositionY),
        uniform.map(|s| PropertyValue::Scale(app_core::Vec2 { x: s, y: s })),
        scale_x.map(PropertyValue::ScaleX),
        scale_y.map(PropertyValue::ScaleY),
        ranged(args, "rotation", -36000.0..=36000.0)?.map(PropertyValue::Rotation),
        ranged(args, "opacity", 0.0..=1.0)?.map(PropertyValue::Opacity),
        crop("cropLeft")?.map(PropertyValue::CropLeft),
        crop("cropTop")?.map(PropertyValue::CropTop),
        crop("cropRight")?.map(PropertyValue::CropRight),
        crop("cropBottom")?.map(PropertyValue::CropBottom),
        ranged(args, "volume", 0.0..=4.0)?.map(PropertyValue::Volume),
    ]
    .into_iter()
    .flatten()
    .collect();
    if values.is_empty() {
        return Err(
            "give at least one of positionX, positionY, scale, scaleX, scaleY, rotation, opacity, \
             cropLeft, cropTop, cropRight, cropBottom and volume"
                .into(),
        );
    }
    Ok(values)
}

/// Static values without `atSec`; with it a keyframe there on every given property, created when
/// missing (a static property turns animated), and `easing` on those keyframes. One undo step.
fn set_property_edit(project: &Project, args: &Value) -> Result<Box<dyn Command>, String> {
    let ids = required_clip_ids(args, "clipIds")?;
    let values = property_values(args)?;
    let easing = opt_easing(args)?;
    let rate = project.settings.frame_rate;
    let at = opt_time(args, "atSec")?.map(|at| timeline_time(project, at));
    let mut keys: Vec<PropertyKey> = values.iter().map(PropertyValue::key).collect();
    keys.dedup();

    let mut missing = Vec::new();
    let mut keyframes = Vec::new();
    for &id in &ids {
        let clip = find_clip(project, id)?;
        for &property in &keys {
            let Some(times) = keyframe_times(clip, property) else {
                continue;
            };
            let target = AnimTarget::Clip { property };
            let Some(at) = at else {
                if !times.is_empty() {
                    return Err(format!(
                        "{} of clip {id} has keyframes, so a value needs atSec (or call \
                         clear_animation first)",
                        name_of(property)
                    ));
                }
                continue;
            };
            let time = keyframe_time(clip, at, rate).ok_or_else(|| {
                format!(
                    "atSec {} is outside clip {id} ({}..{} s)",
                    seconds(at),
                    seconds(clip.start),
                    seconds(clip.end())
                )
            })?;
            if !times.contains(&time) {
                missing.push(AnimRef {
                    clip: id,
                    target: target.clone(),
                });
            }
            keyframes.push(KeyframeRef {
                clip: id,
                target,
                time,
            });
        }
    }

    let mut commands: Vec<Box<dyn Command>> = Vec::new();
    if let Some(at) = at
        && !missing.is_empty()
    {
        commands.push(Box::new(ToggleKeyframe::new(missing, at)));
    }
    for value in values {
        commands.push(Box::new(SetClipProperty::new(ids.clone(), value).at(at)));
    }
    if let Some(easing) = easing {
        if at.is_none() {
            return Err("easing needs atSec: it shapes the way from that keyframe on".into());
        }
        if !keyframes.is_empty() {
            commands.push(Box::new(SetKeyframeEasing::new(keyframes, easing)));
        }
    }
    Ok(Box::new(Batch::new(
        HistoryLabel::SetClipProperty,
        commands,
    )))
}

fn toggle_keyframe_edit(project: &Project, args: &Value) -> Result<Box<dyn Command>, String> {
    let properties = required_properties(args)?;
    let at = timeline_time(project, required_time(args, "atSec")?);
    let mut targets = Vec::new();
    for id in required_clip_ids(args, "clipIds")? {
        let clip = find_clip(project, id)?;
        targets.extend(
            properties
                .iter()
                .filter(|&&property| keyframe_times(clip, property).is_some())
                .map(|&property| AnimRef {
                    clip: id,
                    target: AnimTarget::Clip { property },
                }),
        );
    }
    if targets.is_empty() {
        return Err("none of the clips has any of these properties".into());
    }
    Ok(Box::new(ToggleKeyframe::new(targets, at)))
}

fn remove_keyframes_edit(project: &Project, args: &Value) -> Result<Box<dyn Command>, String> {
    let at = required_time(args, "atSec")?;
    let keys = keyframes_at(project, args, Some(at))?;
    Ok(Box::new(RemoveKeyframes::new(keys)))
}

fn easing_edit(project: &Project, args: &Value) -> Result<Box<dyn Command>, String> {
    let easing = opt_easing(args)?.ok_or("easing is required")?;
    let keys = keyframes_at(project, args, opt_time(args, "atSec")?)?;
    Ok(Box::new(SetKeyframeEasing::new(keys, easing)))
}

fn clear_animation_edit(
    project: &Project,
    args: &Value,
    playhead: Time,
) -> Result<Box<dyn Command>, String> {
    let properties = opt_properties(args)?.unwrap_or_else(|| PROPERTIES.map(|(_, k)| k).to_vec());
    let at = opt_time(args, "atSec")?.unwrap_or(playhead);
    let mut targets = Vec::new();
    for id in required_clip_ids(args, "clipIds")? {
        let clip = find_clip(project, id)?;
        targets.extend(
            properties
                .iter()
                .filter(|&&property| keyframe_times(clip, property).is_some_and(|t| !t.is_empty()))
                .map(|&property| AnimRef {
                    clip: id,
                    target: AnimTarget::Clip { property },
                }),
        );
    }
    if targets.is_empty() {
        return Err("there are no keyframes to clear on these clips".into());
    }
    Ok(Box::new(ClearAnimation::new(targets, at)))
}

fn clip_animation_edit(
    project: &Project,
    catalog: &EffectCatalog,
    args: &Value,
) -> Result<Box<dyn Command>, String> {
    let clips = required_clip_ids(args, "clipIds")?;
    let slot = required_slot(args)?;
    let effect = nullable_effect(args, "effectId")?;
    let duration = opt_duration(args, "durationSec")?;
    crate::ipc::commands::clip_animation_command(catalog, project, clips, slot, effect, duration)
        .map(|command| Box::new(command) as Box<dyn Command>)
        .map_err(|err| err.to_string())
}

fn animation_duration_edit(args: &Value) -> Result<Box<dyn Command>, String> {
    let clips = required_clip_ids(args, "clipIds")?;
    let slot = required_slot(args)?;
    let duration = opt_duration(args, "durationSec")?.ok_or("durationSec is required")?;
    Ok(Box::new(SetClipAnimationDuration::new(
        clips, slot, duration,
    )))
}

// ---- Arguments --------------------------------------------------------------------------------

fn required_slot(args: &Value) -> Result<AnimationSlot, String> {
    match required_str(args, "slot")? {
        "in" => Ok(AnimationSlot::In),
        "out" => Ok(AnimationSlot::Out),
        "combo" => Ok(AnimationSlot::Combo),
        other => Err(format!("slot must be in, out or combo, not '{other}'")),
    }
}

fn required_properties(args: &Value) -> Result<Vec<PropertyKey>, String> {
    opt_properties(args)?.ok_or_else(|| "properties is required".into())
}

fn opt_properties(args: &Value) -> Result<Option<Vec<PropertyKey>>, String> {
    if args.get("properties").is_none_or(Value::is_null) {
        return Ok(None);
    }
    let names = required_strings(args, "properties")?;
    if names.is_empty() {
        return Err("properties must name at least one property".into());
    }
    names
        .iter()
        .map(|name| {
            PROPERTIES
                .iter()
                .find(|(known, _)| known == name)
                .map(|&(_, key)| key)
                .ok_or_else(|| {
                    let known = PROPERTIES.map(|(known, _)| known).join(", ");
                    format!("properties: '{name}' is not one of {known}")
                })
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

fn opt_easing(args: &Value) -> Result<Option<Easing>, String> {
    let Some(value) = args.get("easing").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    serde_json::from_value::<Easing>(value.clone())
        .ok()
        .filter(|easing| easing.is_valid())
        .map(Some)
        .ok_or_else(|| {
            "easing must be linear, easeIn, easeOut, easeInOut, hold or \
             { \"bezier\": { \"x1\", \"y1\", \"x2\", \"y2\" } } with x in 0..=1 and y in -1..=2"
                .into()
        })
}

/// The keyframes of the given `properties` of `clipIds`: all of them, or those at the timeline time
/// `at` (within half a frame, since the tools print times rounded to milliseconds).
fn keyframes_at(
    project: &Project,
    args: &Value,
    at: Option<Time>,
) -> Result<Vec<KeyframeRef>, String> {
    let properties = required_properties(args)?;
    let half_frame = project.settings.frame_rate.frame_duration().flicks() / 2;
    let mut keys = Vec::new();
    for id in required_clip_ids(args, "clipIds")? {
        let clip = find_clip(project, id)?;
        for &property in &properties {
            keys.extend(
                keyframe_times(clip, property)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|&time| {
                        at.is_none_or(|at| {
                            (clip.start + time - at).flicks().unsigned_abs()
                                <= half_frame.unsigned_abs()
                        })
                    })
                    .map(|time| KeyframeRef {
                        clip: id,
                        target: AnimTarget::Clip { property },
                        time,
                    }),
            );
        }
    }
    if keys.is_empty() {
        return Err(match at {
            Some(at) => format!(
                "none of these properties has a keyframe at atSec {}; get_project_summary lists \
                 the keyframes",
                seconds(at)
            ),
            None => "none of these properties has keyframes".into(),
        });
    }
    Ok(keys)
}

// ---- Reading clips ----------------------------------------------------------------------------

fn name_of(property: PropertyKey) -> &'static str {
    PROPERTIES
        .iter()
        .find(|(_, key)| *key == property)
        .map_or("the property", |(name, _)| name)
}

/// The clip-local keyframe times of `property`; `None` when the clip does not have it.
pub(super) fn keyframe_times(clip: &Clip, property: PropertyKey) -> Option<Vec<Time>> {
    fn times<T>(animated: &Animated<T>) -> Vec<Time> {
        animated.keyframes.iter().map(|k| k.time).collect()
    }
    let (visual, audio) = (clip.visual.as_ref(), clip.audio.as_ref());
    match property {
        PropertyKey::Position => visual.map(|v| times(&v.position)),
        PropertyKey::Scale => visual.map(|v| times(&v.scale)),
        PropertyKey::Rotation => visual.map(|v| times(&v.rotation)),
        PropertyKey::Opacity => visual.map(|v| times(&v.opacity)),
        PropertyKey::Crop => visual.map(|v| times(&v.crop)),
        PropertyKey::Volume => audio.map(|a| times(&a.volume)),
        _ => None,
    }
}

/// What the animation tools answer: the listed clips with everything these tools set.
fn clips_answer(project: &Project, args: &Value) -> Result<ToolOutcome, String> {
    let clips = required_clip_ids(args, "clipIds")?
        .into_iter()
        .map(|id| {
            let clip = find_clip(project, id)?;
            let mut map = Map::new();
            map.insert("clipId".into(), json!(id));
            add_look(
                &mut map,
                clip.start,
                clip.visual.as_ref(),
                clip.audio.as_ref(),
                &clip.animations,
            );
            Ok(Value::Object(map))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(ToolOutcome::json(&json!({ "clips": clips })))
}

/// Adds `transform`, `volume`, `keyframes` and `animations` of a clip to its JSON, each only when
/// it is not the default. The value names are the arguments of `set_clip_property`; an animated
/// property is listed under `keyframes` (timeline seconds) and not under `transform`.
pub(super) fn add_look(
    map: &mut Map<String, Value>,
    start: Time,
    visual: Option<&VisualProps>,
    audio: Option<&AudioProps>,
    animations: &ClipAnimations,
) {
    let mut transform = Map::new();
    let mut keyframes = Map::new();
    if let Some(v) = visual {
        let position = |p: &app_core::Vec2| {
            vec![
                ("positionX", number(p.x), 0.0),
                ("positionY", number(p.y), 0.0),
            ]
        };
        let scale = |s: &app_core::Vec2| {
            if s.x == s.y {
                vec![("scale", number(s.x), 1.0)]
            } else {
                vec![("scaleX", number(s.x), 1.0), ("scaleY", number(s.y), 1.0)]
            }
        };
        let crop = |c: &app_core::CropInsets| {
            vec![
                ("cropLeft", number(c.left), 0.0),
                ("cropTop", number(c.top), 0.0),
                ("cropRight", number(c.right), 0.0),
                ("cropBottom", number(c.bottom), 0.0),
            ]
        };
        let maps = (&mut transform, &mut keyframes);
        let maps = add_animated(maps, "position", start, &v.position, position);
        let maps = add_animated(maps, "scale", start, &v.scale, scale);
        let maps = add_animated(maps, "rotation", start, &v.rotation, |r| {
            vec![("rotation", number(*r), 0.0)]
        });
        let maps = add_animated(maps, "opacity", start, &v.opacity, |o| {
            vec![("opacity", number(*o), 1.0)]
        });
        add_animated(maps, "crop", start, &v.crop, crop);
    }
    if let Some(a) = audio {
        add_animated(
            (&mut *map, &mut keyframes),
            "volume",
            start,
            &a.volume,
            |v| vec![("volume", number(*v), 1.0)],
        );
    }
    if !transform.is_empty() {
        map.insert("transform".into(), Value::Object(transform));
    }
    if !keyframes.is_empty() {
        map.insert("keyframes".into(), Value::Object(keyframes));
    }
    if !animations.is_empty() {
        let slot = |slot| {
            animations.slot(slot).map(|animation| {
                json!({
                    "effectId": animation.effect.id,
                    "durationSec": seconds(animation.duration),
                })
            })
        };
        let slots = [
            ("in", slot(AnimationSlot::In)),
            ("out", slot(AnimationSlot::Out)),
            ("combo", slot(AnimationSlot::Combo)),
        ];
        let slots: Map<String, Value> = slots
            .into_iter()
            .filter_map(|(name, value)| Some((name.to_owned(), value?)))
            .collect();
        map.insert("animations".into(), Value::Object(slots));
    }
}

/// The static values of a clip and its keyframes, as JSON being built.
type Maps<'a> = (&'a mut Map<String, Value>, &'a mut Map<String, Value>);

/// Adds one property: its `(name, value, default)` fields to the first map where they differ from
/// the default, or its keyframes to the second one.
fn add_animated<'a, T>(
    (values, keyframes): Maps<'a>,
    name: &str,
    start: Time,
    animated: &Animated<T>,
    fields: impl Fn(&T) -> Vec<(&'static str, f64, f64)>,
) -> Maps<'a> {
    if animated.keyframes.is_empty() {
        for (field, value, default) in fields(&animated.value) {
            if value != default {
                values.insert(field.into(), json!(value));
            }
        }
    } else {
        let list = animated
            .keyframes
            .iter()
            .map(|key| {
                let mut entry = Map::new();
                entry.insert("atSec".into(), json!(seconds(start + key.time)));
                for (field, value, _) in fields(&key.value) {
                    entry.insert(field.into(), json!(value));
                }
                entry.insert("easing".into(), json!(key.easing));
                Value::Object(entry)
            })
            .collect();
        keyframes.insert(name.into(), Value::Array(list));
    }
    (values, keyframes)
}

#[cfg(test)]
mod tests;
