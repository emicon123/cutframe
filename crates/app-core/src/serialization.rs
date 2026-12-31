//! Project file (de)serialization with schema versioning.
//!
//! Every format change bumps [`CURRENT_SCHEMA_VERSION`] and adds a step to [`migrate`], with a test
//! that loads a fixture written by the previous version. Reading and writing files is the shell's
//! job: this module converts to and from strings only (ADR-0002 §8).

use serde_json::Value;

use crate::model::Project;
use crate::validate::ValidationError;

pub const CURRENT_SCHEMA_VERSION: u32 = 28;

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("project file is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// `schemaVersion` is missing, not a number, or 0 (versions start at 1).
    #[error("project file has no valid schemaVersion")]
    MissingVersion,
    #[error("project file version {found} is newer than this app supports ({supported})")]
    TooNew { found: u64, supported: u32 },
    /// The file parsed but breaks a model invariant (ADR-0002 §3). It is never repaired silently.
    #[error("invalid project: {0}")]
    Invalid(#[from] ValidationError),
    /// An older file holds something the current format cannot represent (e.g. a v1/v2 clip on
    /// an audio track, which has no media to play).
    #[error("cannot migrate project from version {from}: {reason}")]
    Migration { from: u32, reason: &'static str },
}

/// A project read from a file, with the schema version the file was written in.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    /// Migrated to [`CURRENT_SCHEMA_VERSION`] and validated.
    pub project: Project,
    /// `schemaVersion` of the file. Lower than current means the first save makes a backup.
    pub source_version: u32,
}

/// Serializes `project` in the current schema version.
pub fn to_json(project: &Project) -> String {
    debug_assert_eq!(
        project.schema_version, CURRENT_SCHEMA_VERSION,
        "only current-version projects are saved"
    );
    serde_json::to_string_pretty(project).expect("project model is always serializable")
}

/// The load pipeline (ADR-0002 §3): parse → read `schemaVersion` → reject newer versions →
/// migrate step by step → deserialize → validate.
pub fn load(text: &str) -> Result<Loaded, LoadError> {
    let value: Value = serde_json::from_str(text)?;
    let source_version = schema_version(&value)?;
    let value = migrate(value, source_version)?;
    let project: Project = serde_json::from_value(value)?;
    debug_assert_eq!(
        project.schema_version, CURRENT_SCHEMA_VERSION,
        "every migration step sets schemaVersion to the version it produces"
    );
    project.validate()?;
    Ok(Loaded {
        project,
        source_version,
    })
}

/// [`load`] without the source version.
pub fn from_json(text: &str) -> Result<Project, LoadError> {
    load(text).map(|loaded| loaded.project)
}

/// The file's `schemaVersion`, if this app can read it.
fn schema_version(value: &Value) -> Result<u32, LoadError> {
    let version = value
        .get("schemaVersion")
        .and_then(Value::as_u64)
        .filter(|&v| v >= 1)
        .ok_or(LoadError::MissingVersion)?;
    if version > u64::from(CURRENT_SCHEMA_VERSION) {
        return Err(LoadError::TooNew {
            found: version,
            supported: CURRENT_SCHEMA_VERSION,
        });
    }
    // Lossless: at most CURRENT_SCHEMA_VERSION.
    Ok(version as u32)
}

/// Upgrades a project document of a supported older `version` to the current one. Each step sets
/// `schemaVersion` to the version it produces.
fn migrate(mut value: Value, version: u32) -> Result<Value, LoadError> {
    if version < 2 {
        value = v1_to_v2(value);
    }
    if version < 3 {
        value = v2_to_v3(value).map_err(|reason| LoadError::Migration {
            from: version,
            reason,
        })?;
    }
    if version < 4 {
        value = v3_to_v4(value);
    }
    if version < 5 {
        value = text_style_step(value, 5);
    }
    if version < 6 {
        value = v5_to_v6(value);
    }
    if version < 7 {
        value = caption_step(value, 7);
    }
    if version < 8 {
        value = keyframe_step(value, 8);
    }
    if version < 9 {
        value = animations_step(value, 9);
    }
    if version < 10 {
        value = effects_step(value, 10);
    }
    if version < 11 {
        value = transitions_step(value, 11);
    }
    if version < 12 {
        value = blend_step(value, 12);
    }
    if version < 13 {
        value = stickers_shapes_step(value, 13);
    }
    if version < 14 {
        value = text_advanced_step(value, 14);
    }
    if version < 15 {
        value = tracked_regions_step(value, 15);
    }
    if version < 16 {
        value = audio_basics_step(value, 16);
    }
    if version < 17 {
        value = audio_polish_step(value, 17);
    }
    if version < 18 {
        value = groups_step(value, 18);
    }
    if version < 19 {
        value = speed_curves_step(value, 19);
    }
    if version < 20 {
        value = compounds_step(value, 20);
    }
    if version < 21 {
        value = pro_audio_step(value, 21);
    }
    if version < 22 {
        value = grading_step(value, 22);
    }
    if version < 23 {
        value = motion_step(value, 23);
    }
    if version < 24 {
        value = frame_fx_step(value, 24);
    }
    if version < 25 {
        value = object_removal_step(value, 25);
    }
    if version < 26 {
        value = cutout_step(value, 26);
    }
    if version < 27 {
        value = metadata_step(value, 27);
    }
    if version < 28 {
        value = upscale_step(value, 28);
    }
    Ok(value)
}

/// Curves and HSL (design `curves-hsl.md` §4, task 0760): they are parameters of `adjust` that
/// older files do not have, so this step only sets `schemaVersion` to `to`. The bump makes an older
/// app, which cannot read a curve value, say the file is too new instead of calling it damaged.
fn grading_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Audio effects, fade shapes and mixer strips (design `pro-audio.md` §3.5, task 0730): all of them
/// are optional on read and left out when nothing is set, so this step only sets `schemaVersion`
/// to `to`. The bump exists so an older app refuses a file with them (`TooNew`) instead of
/// dropping them on save.
fn pro_audio_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Speed curves (design `compound-group-speed-curves.md` §6, task 0640): the `curve` of a media
/// source is optional on read (absent = constant speed), so this step only sets `schemaVersion`
/// to `to`. The bump exists so an older app refuses a file with curves (`TooNew`) instead of
/// dropping them on save.
fn speed_curves_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Compound clips (design `compound-group-speed-curves.md` §6, task 0640): older files have no clip
/// with a `compound` source, so this step only sets `schemaVersion` to `to`. The bump makes an
/// older app say the file is too new instead of calling it damaged. Self-contained, so a parallel
/// schema change only renumbers it.
fn compounds_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Clip groups (design `compound-group-speed-curves.md` §6, task 0640): `Clip.group` is optional on
/// read (absent = ungrouped), so this step only sets `schemaVersion` to `to`. The bump exists so an
/// older app refuses a file with groups (`TooNew`) instead of dropping them on save.
/// Self-contained, so a parallel schema change only renumbers it.
fn groups_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Audio polish (design `audio-polish.md` §7, task 0611): `AudioProps.channels` and
/// `Project.masterLimiter` are optional on read (absent = stereo and on). The step writes
/// `"channels": "stereo"` into every clip's `audio` object that lacks it and
/// `"masterLimiter": true` into the project (what this version writes, so a migrated file saves
/// without other changes), and sets `schemaVersion` to `to`. The bump exists so an older app
/// refuses a file with these values (`TooNew`) instead of dropping them on save. Self-contained,
/// so a parallel schema change only renumbers it.
fn audio_polish_step(mut value: Value, to: u32) -> Value {
    let Some(project) = value.as_object_mut() else {
        return value;
    };
    project
        .entry("masterLimiter")
        .or_insert_with(|| Value::Bool(true));
    if let Some(tracks) = project.get_mut("tracks").and_then(Value::as_array_mut) {
        for clips in tracks
            .iter_mut()
            .filter_map(|track| track.get_mut("clips"))
            .filter_map(Value::as_array_mut)
        {
            for audio in clips
                .iter_mut()
                .filter_map(|clip| clip.get_mut("audio"))
                .filter_map(Value::as_object_mut)
            {
                audio
                    .entry("channels")
                    .or_insert_with(|| Value::from("stereo"));
            }
        }
    }
    project.insert("schemaVersion".to_owned(), Value::from(to));
    value
}

/// Audio basics (design `audio-basics.md` §7, task 0610): `Track.volume`, `Project.masterVolume`
/// and `AudioProps.pan` are optional on read (absent = 1, 1 and 0). The step writes
/// `"volume": 1.0` into every track that lacks it, `"masterVolume": 1.0` into the project and
/// `"pan": 0.0` into every clip's `audio` object that lacks it (what this version writes, so a
/// migrated file saves without other changes), and sets `schemaVersion` to `to`. The bump exists
/// so an older app refuses a file with these values (`TooNew`) instead of dropping them on save.
/// Self-contained, so a parallel schema change only renumbers it.
fn audio_basics_step(mut value: Value, to: u32) -> Value {
    let Some(project) = value.as_object_mut() else {
        return value;
    };
    project
        .entry("masterVolume")
        .or_insert_with(|| Value::from(1.0));
    if let Some(tracks) = project.get_mut("tracks").and_then(Value::as_array_mut) {
        for track in tracks.iter_mut().filter_map(Value::as_object_mut) {
            track.entry("volume").or_insert_with(|| Value::from(1.0));
            let Some(clips) = track.get_mut("clips").and_then(Value::as_array_mut) else {
                continue;
            };
            for audio in clips
                .iter_mut()
                .filter_map(|clip| clip.get_mut("audio"))
                .filter_map(Value::as_object_mut)
            {
                audio.entry("pan").or_insert_with(|| Value::from(0.0));
            }
        }
    }
    project.insert("schemaVersion".to_owned(), Value::from(to));
    value
}

/// Tracked regions (design `region-tracking.md` §8, task 0766): `Project.trackedRegions` is
/// optional on read (absent = none), so this step only sets `schemaVersion` to `to`. The bump
/// exists so an older app refuses a file with tracked regions (`TooNew`) instead of dropping them
/// on save. Self-contained, so a parallel schema change only renumbers it.
fn tracked_regions_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Stabilisation (design `motion-analysis.md` §4, task 0770): `Project.motionPaths` and
/// `VisualProps.stabilize` are optional on read, so this step only sets `schemaVersion` to `to`.
/// The bump makes an older app refuse the file instead of dropping them on save.
fn motion_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Frame effects (design `retime-image-processing.md` §3, task 0780): `VisualProps.frameFx` is
/// optional on read, so this step only sets `schemaVersion` to `to`. The bump makes an older app
/// refuse the file instead of dropping them on save.
fn frame_fx_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Objects taken out of videos (design `object-removal.md` §5, task 0940): `Project.objectRemovals`
/// and `VisualProps.removals` are optional on read, so this step only sets `schemaVersion` to `to`.
/// The bump makes an older app refuse the file instead of dropping them on save.
fn object_removal_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Videos made larger (design `video-upscaling.md` §5, task 0980): `Project.upscales` and
/// `VisualProps.upscale` are optional on read, so this step only sets `schemaVersion` to `to`. The bump
/// makes an older app refuse the file instead of dropping them on save.
fn upscale_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Cutout subjects (design `local-cutout.md` §3, task 0930): `VisualProps.cutout` is optional on
/// read, so this step only sets `schemaVersion` to `to`. The bump makes an older app refuse the
/// file instead of dropping them on save. Self-contained, so a parallel schema change only
/// renumbers it.
fn cutout_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// The YouTube texts (design `mcp-server.md` §6.3, task 0990): `Project.metadata` is optional on
/// read, so this step only sets `schemaVersion` to `to`. The bump makes an older app refuse the
/// file instead of dropping them on save. Self-contained, so a parallel schema change only
/// renumbers it.
fn metadata_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Rich text and curved text (design `text-advanced.md` §7, task 0590): `spans` and
/// `TextStyle.curve` are optional on read (absent = none / straight). The step writes
/// `"curve": 0.0` into every text style that lacks it (what this version writes, so a migrated
/// file saves without other changes) and sets `schemaVersion` to `to`. The bump exists so an
/// older app refuses a file with spans or curves (`TooNew`) instead of dropping them on save.
/// Self-contained, so a parallel schema change only renumbers it.
fn text_advanced_step(mut value: Value, to: u32) -> Value {
    let Some(project) = value.as_object_mut() else {
        return value;
    };
    let styles = project
        .get_mut("tracks")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|track| track.get_mut("clips").and_then(Value::as_array_mut))
        .flatten()
        .filter_map(|clip| clip.get_mut("source").and_then(Value::as_object_mut))
        .filter(|source| source.get("kind").and_then(Value::as_str) == Some("text"))
        .filter_map(|source| source.get_mut("style").and_then(Value::as_object_mut));
    for style in styles {
        style.entry("curve").or_insert_with(|| Value::from(0.0));
    }
    project.insert("schemaVersion".to_owned(), Value::from(to));
    value
}

/// Blend modes (design `compositing.md` §1, task 0560): `VisualProps.blend` is optional on read
/// (absent = normal), so this step only sets `schemaVersion` to `to`. Self-contained, so a
/// parallel schema change only renumbers it.
fn blend_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Transitions (design `effects.md` §8, task 0550): `Clip.transition` is optional on read, so this
/// step only sets `schemaVersion` to `to`. Self-contained, so a parallel schema change (another
/// branch also bumps to 11) only renumbers it: whoever lands second moves this step and its
/// fixture to the next version.
fn transitions_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Own stickers and shapes (design `stickers-shapes.md` §7, task 0600): a GIF or APNG asset
/// becomes `animated` and clips of it gain `loopLen` (one loop of the source), so stickers of
/// older projects start looping. Shape clips did not exist before, so `ClipSource::Shape` needs no
/// migration; an animated WebP could not be imported before (`MediaInfo::animated` was false).
/// Self-contained; the transitions step (0550) landed as 11 and the blend step (0560) as 12
/// first, so this runs as 12 → 13.
fn stickers_shapes_step(mut value: Value, to: u32) -> Value {
    let Some(project) = value.as_object_mut() else {
        return value;
    };
    // The duration of every animated GIF/APNG asset, by asset id.
    let mut animated: Vec<(String, i64)> = Vec::new();
    if let Some(media) = project.get_mut("media").and_then(Value::as_array_mut) {
        for asset in media.iter_mut().filter_map(Value::as_object_mut) {
            let kind = asset.get("kind").and_then(Value::as_str).map(str::to_owned);
            let id = asset.get("id").and_then(Value::as_str).map(str::to_owned);
            let Some(info) = asset.get_mut("info").and_then(Value::as_object_mut) else {
                continue;
            };
            let container = info.get("container").and_then(Value::as_str);
            let duration = info.get("duration").and_then(Value::as_i64);
            if kind.as_deref() != Some("video")
                || !matches!(container, Some("gif" | "apng"))
                || duration.is_none_or(|d| d <= 0)
            {
                continue;
            }
            info.insert("animated".to_owned(), Value::Bool(true));
            let Some(id) = id else {
                continue;
            };
            animated.push((id, duration.unwrap_or_default()));
        }
    }
    if animated.is_empty() {
        if let Some(project) = value.as_object_mut() {
            project.insert("schemaVersion".to_owned(), Value::from(to));
        }
        return value;
    }
    let clips = project
        .get_mut("tracks")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|track| track.get_mut("clips").and_then(Value::as_array_mut))
        .flatten()
        .filter_map(|clip| clip.get_mut("source").and_then(Value::as_object_mut))
        .filter(|source| source.get("kind").and_then(Value::as_str) == Some("media"));
    for source in clips {
        let Some(media) = source.get("media").and_then(Value::as_str) else {
            continue;
        };
        let Some((_, duration)) = animated.iter().find(|(id, _)| id == media) else {
            continue;
        };
        let source_in = source.get("sourceIn").and_then(Value::as_i64).unwrap_or(0);
        if source_in < *duration {
            source
                .entry("loopLen")
                .or_insert_with(|| Value::from(*duration));
        }
    }
    project.insert("schemaVersion".to_owned(), Value::from(to));
    value
}

/// Filters, adjustments and LUTs (task 0540): `Clip.effects`, `Project.luts`, the adjustment
/// track kind and clip source are new and optional on read, so this step only sets
/// `schemaVersion` to `to`. Self-contained, so a parallel schema change only renumbers it.
fn effects_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// Clip animations (design `effects.md` §8, task 0580): `Clip.animations` is optional on read, so
/// this step only sets `schemaVersion` to `to`. Self-contained, so a parallel schema change only
/// renumbers it.
fn animations_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// v6 adds timeline and clip markers and the clip colour label (design
/// `timeline-productivity.md` §8). The new fields are optional on read, so this step only bumps the
/// version: older files load with empty marker lists and no colour.
fn v5_to_v6(mut value: Value) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(6));
    }
    value
}

/// Keyframes (design `effects.md` §8, task 0520): `Easing` gains the `bezier` variant. No existing
/// data uses it, so this step only sets `schemaVersion` to `to`. Self-contained, so a parallel
/// schema change only renumbers it.
fn keyframe_step(mut value: Value, to: u32) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("schemaVersion".to_owned(), Value::from(to));
    }
    value
}

/// The default karaoke highlight of schema v7 (design `captions.md` section 7), frozen like
/// [`V5_DEFAULT_TEXT_STYLE`].
const V7_DEFAULT_HIGHLIGHT: &str = r##"{
    "enabled": false, "color": "#ffd400ff", "boxEnabled": false, "boxColor": "#e0245eff"
}"##;

/// Captions (design `captions.md` section 7): every text source gets `words: []` and a frozen
/// default `highlight` in its style when missing, then `schemaVersion` becomes `to`.
/// `TrackKind::Caption` needs no migration. Self-contained (it touches nothing else), so a
/// parallel schema change only renumbers it.
fn caption_step(mut value: Value, to: u32) -> Value {
    let Some(project) = value.as_object_mut() else {
        return value;
    };
    let highlight: Value =
        serde_json::from_str(V7_DEFAULT_HIGHLIGHT).expect("the frozen highlight is valid JSON");
    let sources = project
        .get_mut("tracks")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|track| track.get_mut("clips").and_then(Value::as_array_mut))
        .flatten()
        .filter_map(|clip| clip.get_mut("source").and_then(Value::as_object_mut))
        .filter(|source| source.get("kind").and_then(Value::as_str) == Some("text"));
    for source in sources {
        source
            .entry("words")
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Some(style) = source.get_mut("style").and_then(Value::as_object_mut) {
            style
                .entry("highlight")
                .or_insert_with(|| highlight.clone());
        }
    }
    project.insert("schemaVersion".to_owned(), Value::from(to));
    value
}

/// The default text style of schema v5 (design `text.md` §3, §7), frozen: later changes of
/// [`crate::text::TextStyle::default`] must not change what this migration writes.
const V5_DEFAULT_TEXT_STYLE: &str = r##"{
    "font": { "family": "Noto Sans", "weight": 400, "italic": false },
    "size": 0.08,
    "fill": { "color": "#ffffffff", "gradient": { "enabled": false, "to": "#ffd400ff", "angle": 90.0 } },
    "underline": false,
    "case": "asTyped",
    "align": "center",
    "letterSpacing": 0.0,
    "lineSpacing": 1.2,
    "wrap": true,
    "wrapWidth": 0.9,
    "stroke": { "enabled": false, "color": "#000000ff", "width": 0.08 },
    "shadow": { "enabled": false, "color": "#00000099", "blur": 0.06, "distance": 0.06, "angle": 45.0 },
    "background": { "enabled": false, "color": "#000000b3", "padding": 0.25, "cornerRadius": 0.2 },
    "glow": { "enabled": false, "color": "#ffffffcc", "radius": 0.3 }
}"##;

/// Text styles (design `text.md` §7): every text source without a `style` gets the frozen
/// default style, then `schemaVersion` becomes `to`. Self-contained (it touches nothing else),
/// so a parallel schema change only renumbers it.
fn text_style_step(mut value: Value, to: u32) -> Value {
    let Some(project) = value.as_object_mut() else {
        return value;
    };
    let style: Value =
        serde_json::from_str(V5_DEFAULT_TEXT_STYLE).expect("the frozen style is valid JSON");
    let sources = project
        .get_mut("tracks")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|track| track.get_mut("clips").and_then(Value::as_array_mut))
        .flatten()
        .filter_map(|clip| clip.get_mut("source").and_then(Value::as_object_mut));
    for source in sources {
        if source.get("kind").and_then(Value::as_str) == Some("text")
            && !source.contains_key("style")
        {
            source.insert("style".to_owned(), style.clone());
        }
    }
    project.insert("schemaVersion".to_owned(), Value::from(to));
    value
}

/// v4 adds speed, reverse and pitch (design `clip-speed-audio.md` §7): every media source gains
/// `speed: 100, reverse: false` and every audio prop `preservePitch: true`. Nothing else changes,
/// so no clip can become invalid.
fn v3_to_v4(mut value: Value) -> Value {
    let Some(project) = value.as_object_mut() else {
        return value;
    };
    let clips = project
        .get_mut("tracks")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|track| track.get_mut("clips").and_then(Value::as_array_mut))
        .flatten();
    for clip in clips {
        if let Some(source) = clip.get_mut("source").and_then(Value::as_object_mut)
            && source.get("kind").and_then(Value::as_str) == Some("media")
        {
            source.insert("speed".to_owned(), Value::from(100));
            source.insert("reverse".to_owned(), Value::Bool(false));
        }
        if let Some(audio) = clip.get_mut("audio").and_then(Value::as_object_mut) {
            audio.insert("preservePitch".to_owned(), Value::Bool(true));
        }
    }
    project.insert("schemaVersion".to_owned(), Value::from(4));
    value
}

/// v2 adds the media list (design `media-import.md` §8). A v1 project has no media.
fn v1_to_v2(mut value: Value) -> Value {
    if let Some(project) = value.as_object_mut() {
        project.insert("media".to_owned(), Value::Array(Vec::new()));
        project.insert("schemaVersion".to_owned(), Value::from(2));
    }
    value
}

/// v3 adds the clip and track model of design `timeline-editing.md` §3 (§9): track locks, the main
/// track and the track sections, clip sources and props, links, the canvas background and the
/// magnetic flag. Shapes this step does not recognise are left for deserialization to reject.
fn v2_to_v3(mut value: Value) -> Result<Value, &'static str> {
    use serde_json::json;

    use crate::model::{ClipSource, Rgba8};
    use crate::props::VisualProps;

    let Some(project) = value.as_object_mut() else {
        return Ok(value);
    };
    let Some(Value::Array(tracks)) = project.get_mut("tracks") else {
        return Ok(value);
    };
    let kind = |track: &Value| track.get("kind").and_then(Value::as_str).map(str::to_owned);
    let visual = serde_json::to_value(VisualProps::default()).expect("props serialize");
    for track in tracks.iter_mut() {
        let track_kind = kind(track);
        let Some(track) = track.as_object_mut() else {
            continue;
        };
        track.insert("locked".to_owned(), Value::Bool(false));
        let Some(Value::Array(clips)) = track.get_mut("clips") else {
            continue;
        };
        for clip in clips.iter_mut().filter_map(Value::as_object_mut) {
            // No released build could create clips before v3: they exist only in hand-written
            // files, without media. Video clips become grey cards, text clips titles.
            let source = match track_kind.as_deref() {
                Some("video") => serde_json::to_value(ClipSource::Color {
                    color: Rgba8::MIGRATED_GRAY,
                })
                .expect("source serializes"),
                // The v3 shape, written literally: later versions add fields in their own steps.
                Some("text") => {
                    let content = clip.get("name").and_then(Value::as_str).unwrap_or_default();
                    json!({ "kind": "text", "content": content })
                }
                Some("audio") => return Err("a clip on an audio track has no media"),
                _ => continue,
            };
            clip.insert("source".to_owned(), source);
            clip.insert("link".to_owned(), Value::Null);
            clip.insert("visual".to_owned(), visual.clone());
            clip.insert("audio".to_owned(), Value::Null);
        }
    }

    // The main track is the last video track, or a new empty one.
    let main = match tracks
        .iter()
        .rposition(|t| kind(t).as_deref() == Some("video"))
    {
        Some(index) => index,
        None => {
            let names: Vec<&str> = tracks
                .iter()
                .filter_map(|t| t.get("name").and_then(Value::as_str))
                .collect();
            let name = (1..)
                .map(|n| format!("Video {n}"))
                .find(|n| !names.contains(&n.as_str()))
                .expect("a free name exists");
            tracks.push(json!({
                "id": crate::model::TrackId::new(),
                "kind": "video",
                "name": name,
                "muted": false,
                "hidden": false,
                "locked": false,
                "clips": [],
            }));
            tracks.len() - 1
        }
    };
    let main_track = tracks[main].clone();
    let contiguous = {
        let mut end = Some(0i64);
        for clip in main_track["clips"].as_array().into_iter().flatten() {
            let start = clip.get("start").and_then(Value::as_i64);
            let duration = clip.get("duration").and_then(Value::as_i64);
            end = match (end, start, duration) {
                (Some(end), Some(start), Some(duration)) if start == end => {
                    end.checked_add(duration)
                }
                _ => None,
            };
        }
        end.is_some()
    };
    // Overlay (video, text) tracks keep their order above the main track, audio tracks below it.
    let mut overlays = Vec::new();
    let mut audio = Vec::new();
    for (index, track) in std::mem::take(tracks).into_iter().enumerate() {
        if index == main {
            continue;
        }
        if kind(&track).as_deref() == Some("audio") {
            audio.push(track);
        } else {
            overlays.push(track);
        }
    }
    let main_id = main_track.get("id").cloned().unwrap_or(Value::Null);
    *tracks = overlays
        .into_iter()
        .chain(std::iter::once(main_track))
        .chain(audio)
        .collect();

    project.insert("mainTrack".to_owned(), main_id);
    project.insert("magnetic".to_owned(), Value::Bool(contiguous));
    project.insert(
        "background".to_owned(),
        json!({ "kind": "color", "color": "#000000ff" }),
    );
    project.insert("schemaVersion".to_owned(), Value::from(3));
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_a_project() {
        let project = Project::new("Round trip");
        let loaded = from_json(&to_json(&project)).unwrap();
        assert_eq!(loaded, project);
    }

    #[test]
    fn loads_v1_fixture() {
        let project = from_json(include_str!("../tests/fixtures/project-v1.json")).unwrap();
        assert_eq!(project.name, "Fixture v1");
        assert_eq!(project.tracks.len(), 2);
        assert_eq!(
            project.tracks[0].clips[0].duration.flicks(),
            3 * crate::time::FLICKS_PER_SECOND
        );
    }

    #[test]
    fn v1_fixture_migrates_to_an_empty_media_list() {
        let project = from_json(include_str!("../tests/fixtures/project-v1.json")).unwrap();
        assert_eq!(project.schema_version, CURRENT_SCHEMA_VERSION);
        assert!(project.media.is_empty());
    }

    #[test]
    fn loads_v2_fixture_and_round_trips_it() {
        use crate::media::{HdrTransfer, MediaKind, Rotation, validate_media};

        let project = from_json(include_str!("../tests/fixtures/project-v2.json")).unwrap();
        assert_eq!(project.name, "Fixture v2");
        assert_eq!(validate_media(&project.media), Ok(()));
        let kinds: Vec<_> = project.media.iter().map(|m| m.kind).collect();
        assert_eq!(
            kinds,
            [MediaKind::Video, MediaKind::Audio, MediaKind::Image]
        );

        let video = project.media[0].info.video.as_ref().unwrap();
        assert_eq!(video.rotation, Rotation::Cw90);
        assert_eq!(video.display_size(), (1080, 1920));
        assert_eq!(
            video.frame_rate,
            Some(crate::Rational::new(30000, 1001).unwrap())
        );
        let hdr = video.hdr.unwrap();
        assert_eq!(hdr.transfer, HdrTransfer::Hlg);
        assert_eq!(hdr.dolby_vision.unwrap().compatibility_id, 4);
        assert_eq!(project.media[0].path.relative, None);
        assert_eq!(project.media[0].file_name(), "IMG_0042.MOV");

        assert_eq!(from_json(&to_json(&project)).unwrap(), project);
    }

    /// The serialized form is the file format (ADR-0002 §2): this pins the media part of it, so a
    /// change that would need a migration fails here first.
    #[test]
    fn media_serialized_form_is_stable() {
        let mut project = Project::new("Canonical");
        project.media.push(crate::media::samples::video(1));
        let value: Value = serde_json::from_str(&to_json(&project)).unwrap();
        assert_eq!(value["schemaVersion"], CURRENT_SCHEMA_VERSION);
        let media = &value["media"][0];
        let mut keys: Vec<_> = media.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["fingerprint", "id", "info", "kind", "path"]);
        assert_eq!(media["kind"], "video");
        assert_eq!(media["path"]["relative"], Value::Null);
        assert_eq!(media["fingerprint"]["hash"], "01".repeat(16));
        let video = &media["info"]["video"];
        for key in [
            "streamIndex",
            "codec",
            "width",
            "height",
            "sampleAspect",
            "rotation",
            "frameRate",
            "pixelFormat",
            "bitDepth",
            "color",
            "hdr",
        ] {
            assert!(video.get(key).is_some(), "video.{key}");
        }
        assert_eq!(video["rotation"], "none");
        assert_eq!(
            video["sampleAspect"],
            serde_json::json!({ "num": 1, "den": 1 })
        );
        assert_eq!(media["info"]["audio"][0]["sampleRate"], 48_000);
    }

    #[test]
    fn v1_fixture_migrates_to_the_timeline_model() {
        use crate::model::{CanvasBackground, ClipSource, Rgba8};
        use crate::props::VisualProps;

        let project = from_json(include_str!("../tests/fixtures/project-v1.json")).unwrap();
        let main = project.main().unwrap();
        assert_eq!(main.name, "Video 1");
        assert_eq!(project.main_index(), Some(0));
        assert!(project.magnetic, "one clip at 0 is contiguous");
        assert_eq!(project.background, CanvasBackground::default());
        assert!(project.tracks.iter().all(|t| !t.locked));
        let clip = &main.clips[0];
        assert_eq!(
            clip.source,
            ClipSource::Color {
                color: Rgba8::MIGRATED_GRAY
            }
        );
        assert_eq!(clip.visual, Some(VisualProps::default()));
        assert_eq!((clip.link, &clip.audio), (None, &None));
    }

    #[test]
    fn v2_migration_picks_the_last_video_track_and_reorders_sections() {
        let text = |kind: &str, name: &str, clips: Value| {
            serde_json::json!({
                "id": crate::model::TrackId::new(), "kind": kind, "name": name,
                "muted": false, "hidden": false, "clips": clips,
            })
        };
        let gap = serde_json::json!([{ "id": crate::model::ClipId::new(), "name": "Late", "start": 5, "duration": 5 }]);
        let caption = serde_json::json!([{ "id": crate::model::ClipId::new(), "name": "Hi", "start": 0, "duration": 5 }]);
        let file = serde_json::json!({
            "schemaVersion": 2,
            "id": crate::model::ProjectId::new(),
            "name": "Sections",
            "settings": { "width": 1920, "height": 1080, "frameRate": { "num": 30, "den": 1 }, "sampleRate": 48000 },
            "tracks": [
                text("audio", "A1", Value::Array(vec![])),
                text("video", "V1", Value::Array(vec![])),
                text("text", "T1", caption),
                text("audio", "A2", Value::Array(vec![])),
                text("video", "V2", gap),
            ],
            "media": [],
        });
        let project = from_json(&file.to_string()).unwrap();
        let names: Vec<_> = project.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["V1", "T1", "V2", "A1", "A2"]);
        assert_eq!(project.main().unwrap().name, "V2");
        assert!(!project.magnetic, "a clip at 5 is not contiguous from 0");
        assert_eq!(
            project.tracks[1].clips[0].source,
            crate::model::ClipSource::Text {
                content: "Hi".into(),
                style: crate::text::TextStyle::default(),
                words: Vec::new(),
                spans: Vec::new(),
            }
        );

        // No video track: a new empty main track is added between the sections.
        let mut file = file;
        file["tracks"] = serde_json::json!([
            text("audio", "A1", Value::Array(vec![])),
            text("text", "Video 1", Value::Array(vec![]))
        ]);
        let project = from_json(&file.to_string()).unwrap();
        let names: Vec<_> = project.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Video 1", "Video 2", "A1"]);
        assert_eq!(project.main_index(), Some(1));
        assert!(project.magnetic);
    }

    #[test]
    fn a_v1_clip_on_an_audio_track_cannot_be_migrated() {
        let err = load(include_str!("../tests/fixtures/project-v1-audio-clip.json")).unwrap_err();
        assert!(
            matches!(err, LoadError::Migration { from: 1, .. }),
            "{err:?}"
        );
    }

    /// The audio-basics (v16) and audio-polish (v17) steps: what every pre-v16 file gets.
    fn basics_and_polish(value: Value, to: u32) -> Value {
        audio_polish_step(audio_basics_step(value, to), to)
    }

    /// The frozen v5 default text style, as the migration writes it.
    fn default_style() -> Value {
        serde_json::from_str(V5_DEFAULT_TEXT_STYLE).unwrap()
    }

    /// The v3 fixture migrates with only the speed fields (v4), the text styles (v5) and the empty
    /// marker lists (v6) added:
    /// load → save gives the v3 JSON plus `speed`, `reverse`, `preservePitch` and `style`.
    #[test]
    fn loads_v3_fixture_and_migrates_it_to_v4() {
        use crate::model::{CanvasBackground, ClipSource};

        let text = include_str!("../tests/fixtures/project-v3.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 3);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let mut expected: Value = serde_json::from_str(text).unwrap();
        expected["schemaVersion"] = Value::from(CURRENT_SCHEMA_VERSION);
        for track in expected["tracks"].as_array_mut().unwrap() {
            for clip in track["clips"].as_array_mut().unwrap() {
                if clip["source"]["kind"] == "text" {
                    clip["source"]["style"] = default_style();
                }
                if clip["source"]["kind"] == "media" {
                    clip["source"]["speed"] = Value::from(100);
                    clip["source"]["reverse"] = Value::Bool(false);
                }
                if clip["audio"].is_object() {
                    clip["audio"]["preservePitch"] = Value::Bool(true);
                }
            }
        }
        assert_eq!(
            written,
            basics_and_polish(
                text_advanced_step(
                    caption_step(expected, CURRENT_SCHEMA_VERSION),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );

        let names: Vec<_> = project.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Text 1", "Video 2", "Video 1", "Audio 1", "Music"]);
        assert_eq!(project.main_index(), Some(2));
        assert!(project.magnetic && project.tracks[3].locked);
        let main = &project.tracks[2].clips[0];
        assert!(matches!(
            main.source,
            ClipSource::Media {
                speed: crate::time::Speed::NORMAL,
                reverse: false,
                ..
            }
        ));
        assert_eq!(main.link, project.tracks[3].clips[0].link);
        assert!(main.link.is_some() && main.audio.is_none());
        assert_eq!(
            main.source_time(crate::time::Time::from_seconds(2)),
            Some(crate::time::Time::from_seconds(3))
        );
        assert!(
            project.tracks[4].clips[0]
                .audio
                .as_ref()
                .unwrap()
                .preserve_pitch
        );
        let photo = project.tracks[1].clips[0].visual.as_ref().unwrap();
        assert_eq!(photo.rotation.value, 90.0);
        assert_eq!(photo.fit, crate::props::FitMode::Fill);
        assert!(matches!(project.background, CanvasBackground::Image { .. }));
    }

    /// The v4 fixture migrates with only the text styles added: load → save gives the v4 JSON
    /// plus the frozen default `style` on its text clip, empty marker lists (v6) and no colour.
    #[test]
    fn loads_v4_fixture_and_migrates_it_to_current() {
        use crate::model::ClipSource;
        use crate::time::{Speed, Time};

        let text = include_str!("../tests/fixtures/project-v4.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 4);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let mut expected: Value = serde_json::from_str(text).unwrap();
        expected["schemaVersion"] = Value::from(CURRENT_SCHEMA_VERSION);
        expected["tracks"][0]["clips"][0]["source"]["style"] = default_style();
        assert_eq!(
            written,
            basics_and_polish(
                text_advanced_step(
                    caption_step(expected, CURRENT_SCHEMA_VERSION),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );
        assert_eq!(
            project.tracks[0].clips[0].source,
            ClipSource::Text {
                content: "Hello".into(),
                style: crate::text::TextStyle::default(),
                words: Vec::new(),
                spans: Vec::new(),
            },
            "the frozen style equals today's default"
        );

        let s = Time::from_seconds;
        // A reversed 0.5x clip with its detached, linked sound.
        let main = &project.tracks[2].clips[0];
        let sound = &project.tracks[3].clips[0];
        for clip in [main, sound] {
            assert_eq!(
                (clip.speed(), clip.reversed()),
                (Speed::new(50).unwrap(), true)
            );
            assert_eq!(clip.source_end(), Some(s(4)));
            assert_eq!(clip.source_time(Time::ZERO), Some(s(4) - Time(1)));
        }
        assert_eq!(main.link, sound.link);
        // A 2x song that does not keep its pitch.
        let song = &project.tracks[4].clips[0];
        assert_eq!(song.speed(), Speed::new(200).unwrap());
        assert!(!song.audio.as_ref().unwrap().preserve_pitch);
        assert_eq!(song.source_end(), Some(s(20)));
        // A freeze frame of the main video, two seconds in.
        let freeze = &project.tracks[2].clips[2];
        assert_eq!(
            freeze.source,
            ClipSource::Freeze {
                media: main.source.media().unwrap(),
                source_time: s(2)
            }
        );
        assert_eq!(freeze.source_time(freeze.start), Some(s(2)));
        // A 3 s image (not the 5 s default).
        assert_eq!(project.tracks[1].clips[0].duration, s(3));
    }

    /// The v5 fixture migrates with the version bumped (v6) and only `words: []` and the default
    /// `highlight` added (v7). It
    /// has a title with every style option on and Polish, emoji, CJK, Arabic and Hebrew content,
    /// and a title with the default style.
    #[test]
    fn loads_v5_fixture_and_migrates_it_to_current() {
        use crate::model::ClipSource;
        use crate::text::{TextAlign, TextCase, TextStyle};

        let text = include_str!("../tests/fixtures/project-v5.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 5);
        let project = loaded.project;
        assert!(project.markers.is_empty());
        assert!(
            project
                .tracks
                .iter()
                .flat_map(|t| &t.clips)
                .all(|c| c.color.is_none() && c.markers.is_empty())
        );
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let expected = serde_json::from_str::<Value>(text).unwrap();
        assert_eq!(
            written,
            basics_and_polish(
                text_advanced_step(
                    caption_step(expected, CURRENT_SCHEMA_VERSION),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        let ClipSource::Text { content, style, .. } = &project.tracks[0].clips[0].source else {
            panic!("a text clip");
        };
        assert_eq!(
            content,
            "Zażółć gęślą jaźń 👋
你好 مرحبا שלום"
        );
        assert!(style.stroke.enabled && style.shadow.enabled && style.glow.enabled);
        assert!(style.background.enabled && style.fill.gradient.enabled && style.underline);
        assert_eq!(
            (style.case, style.align),
            (TextCase::Title, TextAlign::Left)
        );
        assert!(!style.wrap);
        assert_eq!(style.font.family, "My Imported Display");
        assert_eq!(
            project.tracks[0].clips[1].source,
            ClipSource::Text {
                content: "Second".into(),
                style: TextStyle::default(),
                words: Vec::new(),
                spans: Vec::new(),
            }
        );
    }

    /// The v6 fixture migrates with only the caption fields (`words: []`, default `highlight`)
    /// added. It has a timeline marker, a coloured clip with clip markers, and a title with the
    /// default style.
    #[test]
    fn loads_v6_fixture_and_migrates_it_to_current() {
        let text = include_str!("../tests/fixtures/project-v6.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 6);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let expected = serde_json::from_str::<Value>(text).unwrap();
        assert_eq!(
            written,
            basics_and_polish(
                text_advanced_step(
                    caption_step(expected, CURRENT_SCHEMA_VERSION),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        assert_eq!(project.markers.len(), 1);
        assert_eq!(project.markers[0].label, "Intro");
        let title = &project.tracks[0].clips[0];
        assert_eq!(title.color, Some(crate::model::Rgba8::rgb(0xff, 0x88, 0)));
        assert_eq!(title.markers[0].label, "Beat");
        assert_eq!(title.markers[0].time, crate::time::Time(705_600_000));
    }

    /// The migration step adds a style only where there is none and touches nothing else.
    #[test]
    fn the_text_style_step_keeps_existing_styles_and_other_sources() {
        let file = serde_json::json!({
            "schemaVersion": 4,
            "tracks": [{ "clips": [
                { "source": { "kind": "text", "content": "a" } },
                { "source": { "kind": "text", "content": "b", "style": { "size": 0.5 } } },
                { "source": { "kind": "color", "color": "#000000ff" } },
            ] }],
        });
        let out = text_style_step(file, 5);
        assert_eq!(out["schemaVersion"], 5);
        let clips = &out["tracks"][0]["clips"];
        assert_eq!(clips[0]["source"]["style"], default_style());
        assert_eq!(
            clips[1]["source"]["style"],
            serde_json::json!({ "size": 0.5 })
        );
        assert_eq!(clips[2]["source"].get("style"), None);
    }

    /// The v7 fixture migrates with only `schemaVersion` changed (the keyframe step). It has a
    /// caption track with a timed Polish line (highlight on), a line without word timings
    /// and a line with the highlight box on, above a plain text track.
    #[test]
    fn loads_v7_fixture_and_migrates_it_to_current() {
        use crate::model::{ClipSource, TrackKind};

        let text = include_str!("../tests/fixtures/project-v7.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 7);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let expected = serde_json::from_str::<Value>(text).unwrap();
        assert_eq!(
            written,
            basics_and_polish(
                text_advanced_step(
                    keyframe_step(expected, CURRENT_SCHEMA_VERSION),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        let captions = &project.tracks[0];
        assert_eq!(captions.kind, TrackKind::Caption);
        assert_eq!(project.tracks[1].kind, TrackKind::Text);
        let ClipSource::Text {
            content,
            style,
            words,
            ..
        } = &captions.clips[0].source
        else {
            panic!("a caption");
        };
        assert!(style.highlight.enabled && !style.highlight.box_enabled);
        let spoken: Vec<&str> = words.iter().map(|w| &content[w.bytes()]).collect();
        assert_eq!(spoken, ["Zażółć", "gęślą", "jaźń"]);
        let ClipSource::Text { words, .. } = &captions.clips[1].source else {
            panic!("a caption");
        };
        assert!(words.is_empty());
        let ClipSource::Text { style, words, .. } = &captions.clips[2].source else {
            panic!("a caption");
        };
        assert!(style.highlight.box_enabled && words.len() == 4);
    }

    /// The v8 fixture migrates with only `schemaVersion` changed (the animations step). It has
    /// keyframed position (linear, custom Bézier, hold) and opacity on a colour card, scale
    /// and rotation (an overshooting Bézier) on a title, and keyframed volume on an audio clip.
    #[test]
    fn loads_v8_fixture_and_migrates_it_to_current() {
        use crate::props::Easing;
        use crate::time::Time;

        let text = include_str!("../tests/fixtures/project-v8.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 8);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let expected = serde_json::from_str::<Value>(text).unwrap();
        assert_eq!(
            written,
            basics_and_polish(
                text_advanced_step(
                    animations_step(expected, CURRENT_SCHEMA_VERSION),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        let card = project.main().unwrap().clips[0].visual.as_ref().unwrap();
        assert_eq!(
            card.position.keyframes[1].easing,
            Easing::Bezier {
                x1: 0.25,
                y1: 0.1,
                x2: 0.25,
                y2: 1.0
            }
        );
        assert_eq!(card.position.keyframes[2].easing, Easing::Hold);
        let half = Time(705_600_000 / 2);
        assert!(
            (card.opacity.at(half) - 0.5).abs() < 1e-6,
            "ease-in-out midpoint"
        );
        let song = project.tracks[2].clips[0].audio.as_ref().unwrap();
        assert!((song.volume.at(half) - 0.5).abs() < 1e-6, "linear midpoint");
        let bezier = &written["tracks"][1]["clips"][0]["visual"]["position"]["keyframes"][1];
        assert_eq!(
            bezier["easing"],
            serde_json::json!({ "bezier": { "x1": 0.25, "y1": 0.1, "x2": 0.25, "y2": 1.0 } })
        );
    }

    /// The v12 fixture migrates with only `schemaVersion` changed (the stickers step: it has no
    /// GIF/APNG assets). It is the v11 fixture with the second card in `screen` blend mode.
    #[test]
    fn loads_v12_fixture_and_migrates_it_to_current() {
        let text = include_str!("../tests/fixtures/project-v12.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 12);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        assert_eq!(
            written,
            basics_and_polish(
                text_advanced_step(
                    stickers_shapes_step(
                        serde_json::from_str::<Value>(text).unwrap(),
                        CURRENT_SCHEMA_VERSION
                    ),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );
        let main = project.main().unwrap();
        let blend = |i: usize| main.clips[i].visual.as_ref().unwrap().blend;
        assert_eq!(blend(0), crate::props::BlendMode::Normal);
        assert_eq!(blend(1), crate::props::BlendMode::Screen);
        assert!(
            written["tracks"][2]["clips"][0]["visual"]
                .get("blend")
                .is_none(),
            "normal is omitted"
        );
    }

    /// The v11 fixture migrates with only `schemaVersion` changed (the blend and
    /// stickers steps). It is the
    /// v10 fixture plus a second card on the main track and a dissolve (with parameters) on the
    /// cut between the two cards.
    #[test]
    fn loads_v11_fixture_and_migrates_it_to_current() {
        use crate::effects::ParamValue;
        use crate::time::Time;

        let text = include_str!("../tests/fixtures/project-v11.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 11);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        assert_eq!(
            written,
            basics_and_polish(
                text_advanced_step(
                    stickers_shapes_step(
                        blend_step(serde_json::from_str::<Value>(text).unwrap(), 12),
                        CURRENT_SCHEMA_VERSION
                    ),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        let main = project.main().unwrap();
        let transition = main.clips[0].transition.as_ref().unwrap();
        assert_eq!(transition.effect.id.as_str(), "cross-dissolve");
        assert_eq!(transition.duration, Time(352_800_000));
        assert_eq!(transition.params["softness"], ParamValue::Number(0.25));
        assert_eq!(
            transition.params["direction"],
            ParamValue::Choice("left".into())
        );
        assert_eq!(main.clips[1].start, main.clips[0].end());
        assert!(main.clips[1].transition.is_none());
        let written_clip = &written["tracks"][2]["clips"][1];
        assert!(
            written_clip.get("transition").is_none(),
            "no transition is omitted"
        );
    }

    /// The v10 fixture migrates through the stickers step (12 → 13) with only `schemaVersion` changed:
    /// it has no GIF/APNG assets. It has an adjustment track with an `adjust` instance (keyframed
    /// exposure, a LUT), a colour card with a keyframed-intensity filter and a disabled blur, and
    /// the project LUT list.
    #[test]
    fn loads_v10_fixture_and_migrates_it_to_current() {
        use crate::command::MIX_PARAM;
        use crate::effects::ParamValue;
        use crate::model::{ClipSource, TrackKind};
        use crate::time::Time;

        let text = include_str!("../tests/fixtures/project-v10.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 10);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let expected = serde_json::from_str::<Value>(text).unwrap();
        assert_eq!(
            written,
            basics_and_polish(
                text_advanced_step(
                    stickers_shapes_step(
                        blend_step(transitions_step(expected, 11), 12),
                        CURRENT_SCHEMA_VERSION
                    ),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        let adjustment = &project.tracks[0];
        assert_eq!(adjustment.kind, TrackKind::Adjustment);
        let clip = &adjustment.clips[0];
        assert_eq!(clip.source, ClipSource::Adjustment {});
        assert!(clip.visual.is_none() && clip.audio.is_none());
        let adjust = &clip.effects[0];
        assert_eq!(adjust.effect.id.as_str(), "adjust");
        assert_eq!(adjust.lut, Some(project.luts[0].id));
        assert_eq!(project.luts[0].name, "Teal Look");
        let half = Time(705_600_000);
        assert_eq!(
            adjust.params["exposure"].at(half),
            ParamValue::Number(0.0),
            "ease-in-out midpoint"
        );
        let card = &project.main().unwrap().clips[0];
        assert_eq!(card.effects.len(), 2);
        assert!((card.effects[0].mix_at(Time(352_800_000)) - 0.4).abs() < 1e-6);
        assert!(!card.effects[1].enabled);
        assert_eq!(MIX_PARAM, "mix");
    }

    /// A v10 GIF asset becomes animated and its clip loops one source length (the stickers step).
    #[test]
    fn v10_gif_fixture_migrates_to_a_looping_sticker() {
        use crate::model::ClipSource;
        use crate::time::Time;

        let text = include_str!("../tests/fixtures/project-v10-gif.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 10);
        let project = loaded.project;
        assert!(project.media[0].info.animated);
        let clip = &project.tracks[0].clips[0];
        let ClipSource::Media { loop_len, .. } = clip.source else {
            panic!("the clip is a media clip");
        };
        assert_eq!(loop_len, Some(Time(1_411_200_000)));
        assert_eq!(clip.source_time(Time::ZERO), Some(Time::ZERO));
        assert_eq!(clip.source_time(Time(88_800_000)), Some(Time(88_800_000)));
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let expected = serde_json::from_str::<Value>(text).unwrap();
        assert_eq!(
            written,
            basics_and_polish(
                text_advanced_step(
                    stickers_shapes_step(
                        blend_step(transitions_step(expected, 11), 12),
                        CURRENT_SCHEMA_VERSION
                    ),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );
    }

    /// The v13 fixture migrates with only `curve: 0.0` added to text styles and `schemaVersion`
    /// changed (it has no text clips, so only the version). It has a GIF and an animated WebP sticker (both looping), a still PNG, a rectangle with fill,
    /// stroke and radius plus an in-animation, an ellipse (fill only), an arrow (fill and stroke)
    /// and a rotated line scaled 2x.
    #[test]
    fn loads_v13_fixture_and_migrates_it_to_current() {
        use crate::shape::{ShapeKind, ShapeStyle};
        use crate::time::Time;

        let text = include_str!("../tests/fixtures/project-v13.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 13);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        assert_eq!(
            written,
            basics_and_polish(
                text_advanced_step(
                    serde_json::from_str::<Value>(text).unwrap(),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        assert!(project.media[0].info.animated);
        assert!(!project.media[0].info.webp_animation());
        assert!(project.media[1].info.webp_animation());
        assert_eq!(project.media[2].kind, crate::media::MediaKind::Image);

        let shapes = &project.tracks[0];
        let kinds: Vec<_> = shapes
            .clips
            .iter()
            .filter_map(|c| match &c.source {
                crate::model::ClipSource::Shape { style } => Some(style.kind),
                _ => None,
            })
            .collect();
        assert_eq!(
            kinds,
            [
                ShapeKind::Rectangle,
                ShapeKind::Ellipse,
                ShapeKind::Arrow,
                ShapeKind::Line
            ]
        );
        let crate::model::ClipSource::Shape { style } = &shapes.clips[0].source else {
            panic!("the first clip is a shape");
        };
        assert_eq!(
            *style,
            ShapeStyle {
                corner_radius: 0.05,
                fill: Some(crate::model::Rgba8::rgb(255, 196, 0)),
                stroke: Some(crate::shape::ShapeStroke {
                    color: crate::model::Rgba8::BLACK,
                    width: 0.002,
                }),
                ..ShapeStyle::new(ShapeKind::Rectangle)
            }
        );
        assert!(shapes.clips[0].animations.r#in.is_some());
        let sticker = &project.tracks[1].clips[0];
        assert_eq!(sticker.start, Time::ZERO);
        assert_eq!(sticker.duration, Time(7_056_000_000));
        assert_eq!(sticker.source_end(), Some(Time(1_411_200_000)));
        assert_eq!(
            sticker.source_time(Time(7_000_000_000)),
            Some(Time(7_000_000_000 % 1_411_200_000))
        );
    }

    /// The v9 fixture migrates with only `schemaVersion` changed (the effects step). It has a
    /// colour card with in and out animations and a title with a combo animation.
    #[test]
    fn loads_v9_fixture_and_migrates_it_to_current() {
        use crate::effects::AnimationSlot;
        use crate::time::Time;

        let text = include_str!("../tests/fixtures/project-v9.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 9);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let expected = serde_json::from_str::<Value>(text).unwrap();
        assert_eq!(
            written,
            basics_and_polish(
                text_advanced_step(
                    effects_step(expected, CURRENT_SCHEMA_VERSION),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        let card = &project.main().unwrap().clips[0];
        let fade_in = card.animations.slot(AnimationSlot::In).unwrap();
        assert_eq!(fade_in.effect.id.as_str(), "fade-in");
        assert_eq!(fade_in.duration, Time(352_800_000));
        assert_eq!(
            card.animations
                .slot(AnimationSlot::Out)
                .unwrap()
                .effect
                .id
                .as_str(),
            "fade-out"
        );
        let title = &project.tracks[0].clips[0];
        assert_eq!(
            title
                .animations
                .slot(AnimationSlot::Combo)
                .unwrap()
                .effect
                .id
                .as_str(),
            "ken-burns"
        );
        assert!(title.animations.r#in.is_none() && title.animations.out.is_none());
    }

    /// The v14 fixture migrates with only `schemaVersion` changed. It
    /// has a curved upper-case title with two rich-text spans (bold + colour on a Polish word,
    /// size 1.5 on a word with "ß") and a `typewriter` in-animation (design `text-advanced.md`
    /// §7).
    #[test]
    fn loads_v14_fixture_and_migrates_it_to_current() {
        use crate::model::{ClipSource, Rgba8};
        use crate::text::{SpanStyle, TextCase, TextSpan};

        let text = include_str!("../tests/fixtures/project-v14.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 14);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        assert_eq!(
            written,
            basics_and_polish(
                tracked_regions_step(
                    serde_json::from_str::<Value>(text).unwrap(),
                    CURRENT_SCHEMA_VERSION
                ),
                CURRENT_SCHEMA_VERSION
            )
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        let title = &project.tracks[0].clips[0];
        let ClipSource::Text {
            content,
            style,
            spans,
            ..
        } = &title.source
        else {
            panic!("a title");
        };
        assert_eq!(content, "Źdźbło Straße!");
        assert_eq!(style.case, TextCase::Upper);
        assert!((style.curve - 0.4).abs() < 1e-6);
        assert_eq!(
            spans,
            &vec![
                TextSpan {
                    start: 0,
                    end: 9,
                    style: SpanStyle {
                        color: Some(Rgba8 {
                            r: 0xff,
                            g: 0x33,
                            b: 0x66,
                            a: 0xff
                        }),
                        weight: Some(700),
                        ..SpanStyle::default()
                    },
                },
                TextSpan {
                    start: 10,
                    end: 17,
                    style: SpanStyle {
                        size: Some(1.5),
                        ..SpanStyle::default()
                    },
                },
            ]
        );
        assert_eq!(
            title.animations.r#in.as_ref().unwrap().effect.id.as_str(),
            "typewriter"
        );
    }

    /// The v15 fixture migrates with only the audio defaults (track `volume`, `masterVolume`,
    /// clip `pan`) added and `schemaVersion` changed (the audio-basics step). It has a video clip, one named tracked object of its media (16 samples) and a title whose
    /// position was baked to follow it (design `region-tracking.md` §8).
    #[test]
    fn loads_v15_fixture_and_migrates_it_to_current() {
        use crate::tracking::TrackedRegionKind;

        let text = include_str!("../tests/fixtures/project-v15.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 15);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        assert_eq!(
            written,
            basics_and_polish(
                serde_json::from_str::<Value>(text).unwrap(),
                CURRENT_SCHEMA_VERSION
            )
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        let region = &project.tracked_regions[0];
        assert_eq!(region.kind, TrackedRegionKind::Object);
        assert_eq!(region.number, 1);
        assert_eq!(region.name.as_deref(), Some("Number plate"));
        assert_eq!(region.media, project.media[0].id);
        assert_eq!(region.track.samples.len(), 16);
        let video = &project.tracks[1].clips[0];
        assert_eq!(
            project
                .regions_of_clip(video)
                .map(|r| r.id)
                .collect::<Vec<_>>(),
            [region.id]
        );
        let title = &project.tracks[0].clips[0];
        assert!(title.visual.as_ref().unwrap().position.keyframes.len() >= 2);
    }

    /// The v16 fixture migrates with only `channels: "stereo"` on its clip and
    /// `masterLimiter: true` added (the audio-polish step). It has an audio track at 50 %, the
    /// master at 80 %, a clip panned half left and a keyframed volume (design `audio-basics.md`
    /// §7).
    #[test]
    fn loads_v16_fixture_and_migrates_it_to_current() {
        use crate::model::TrackKind;

        let text = include_str!("../tests/fixtures/project-v16.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 16);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let mut expected: Value = serde_json::from_str(text).unwrap();
        expected["schemaVersion"] = Value::from(CURRENT_SCHEMA_VERSION);
        expected["masterLimiter"] = Value::Bool(true);
        expected["tracks"][2]["clips"][0]["audio"]["channels"] = Value::from("stereo");
        assert_eq!(written, expected);
        assert!(project.master_limiter);
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        assert_eq!(project.master_volume, 0.8);
        let audio = project
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio)
            .unwrap();
        assert_eq!(audio.volume, 0.5);
        assert_eq!(project.main().unwrap().volume, 1.0);
        let song = audio.clips[0].audio.as_ref().unwrap();
        assert_eq!(song.pan, -0.5);
        assert_eq!(song.volume.keyframes.len(), 3);
    }

    /// The v18 fixture is exactly what this version writes: load → save gives the same JSON. It
    /// has a group over two tracks (a title and two videos); the first video is linked to its
    /// sound, which is not in the group (design `compound-group-speed-curves.md` §6).
    #[test]
    fn loads_v18_fixture_and_migrates_it_to_current() {
        let text = include_str!("../tests/fixtures/project-v18.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 18);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        assert_eq!(
            written,
            speed_curves_step(serde_json::from_str(text).unwrap(), CURRENT_SCHEMA_VERSION)
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        let title = &project.tracks[0].clips[0];
        let [first, second] = &project.tracks[1].clips[..] else {
            panic!("two main clips");
        };
        let sound = &project.tracks[2].clips[0];
        assert!(title.group.is_some());
        assert_eq!((first.group, second.group), (title.group, title.group));
        assert_eq!(sound.group, None);
        assert!(sound.link.is_some() && sound.link == first.link);
    }

    /// A curved clip with its linked sound, then a curved reversed clip and its linked sound, both
    /// split (design `compound-group-speed-curves.md` §6).
    #[test]
    fn loads_v19_fixture_and_migrates_it_to_current() {
        let text = include_str!("../tests/fixtures/project-v19.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 19);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let file: Value = serde_json::from_str(text).unwrap();
        assert_eq!(written, compounds_step(file, CURRENT_SCHEMA_VERSION));
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        for track in &project.tracks[1..] {
            let [hero, left, right] = &track.clips[..] else {
                panic!("three clips");
            };
            assert_eq!(hero.curve().unwrap().points.len(), 6);
            assert!(left.reversed() && right.reversed());
            let (a, b) = (left.curve().unwrap(), right.curve().unwrap());
            assert_eq!(a.points, b.points);
            assert_eq!(b.offset, left.duration);
            assert_eq!(
                left.source_time(left.end() - crate::Time(1)).unwrap() - crate::Time(1),
                right.source_time(right.start).unwrap(),
                "the halves continue (at about 120 %)"
            );
        }
        let slow = text.replacen("\"speed\": 300", "\"speed\": 1001", 1);
        assert!(matches!(
            load(&slow).unwrap_err(),
            LoadError::Invalid(ValidationError::SpeedCurve { .. })
        ));
    }

    /// A compound with a speed curve holding a titled group, linked sound and another compound
    /// (design `compound-group-speed-curves.md` §6).
    #[test]
    fn loads_v20_fixture_and_migrates_it_to_current() {
        let text = include_str!("../tests/fixtures/project-v20.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 20);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let file: Value = serde_json::from_str(text).unwrap();
        assert_eq!(written, pro_audio_step(file, CURRENT_SCHEMA_VERSION));
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        let [outer] = &project.tracks[0].clips[..] else {
            panic!("one clip");
        };
        assert!(outer.curve().is_some());
        let nested = project.nested_timeline(&[outer.id]).unwrap();
        assert_eq!(
            (nested.tracks.len(), nested.main_track),
            (3, nested.tracks[1].id)
        );
        let inner = nested.tracks[1].clips.last().unwrap();
        let deepest = project.nested_timeline(&[outer.id, inner.id]).unwrap();
        assert_eq!(deepest.tracks.len(), 2);
        assert_eq!(project.all_clips().count(), 9);

        // The clips inside are checked like any others.
        let twice = text.replace("0c2d3e4f8a92", "0c2d3e4f8a81");
        assert!(matches!(
            load(&twice).unwrap_err(),
            LoadError::Invalid(ValidationError::DuplicateId(_))
        ));
    }

    /// The v28 fixture is exactly what this version writes: load → save gives the same JSON. Its video
    /// clip shows an enhanced version.
    #[test]
    fn loads_v28_fixture_and_writes_it_back_unchanged() {
        let text = include_str!("../tests/fixtures/project-v28.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 28);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        assert_eq!(written, serde_json::from_str::<Value>(text).unwrap());
        let shown = project.upscale_of(&project.tracks[0].clips[0]).unwrap();
        assert_eq!((shown.picture, shown.output), ((1920, 1080), (3840, 2160)));
        assert!(project.is_patch(shown.enhanced));

        let bad = text.replace("3840", "3842");
        assert_ne!(bad, text);
        assert!(matches!(
            load(&bad).unwrap_err(),
            LoadError::Invalid(ValidationError::Upscale(_))
        ));
    }

    /// The v27 fixture loads and saves as v28: only the version changes. It has the YouTube texts.
    #[test]
    fn loads_v27_fixture_and_only_changes_the_version() {
        let text = include_str!("../tests/fixtures/project-v27.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 27);
        let written: Value = serde_json::from_str(&to_json(&loaded.project)).unwrap();
        let mut expected = serde_json::from_str::<Value>(text).unwrap();
        expected["schemaVersion"] = Value::from(CURRENT_SCHEMA_VERSION);
        assert_eq!(written, expected);
        let metadata = &loaded.project.metadata;
        assert_eq!(metadata.title, "Weekend w Tatrach");
        assert_eq!(metadata.chapters[1].timestamp(), "00:12");

        // Files hold tidy texts only.
        let bad = text.replace("\"tatry\"", "\"#tatry\"");
        assert_ne!(bad, text);
        assert!(matches!(
            load(&bad).unwrap_err(),
            LoadError::Invalid(ValidationError::Metadata)
        ));
    }

    /// The v26 fixture loads and saves as v27: only the version changes. Its
    /// video clip cuts out a tracked object with a keep and a remove mark.
    #[test]
    fn loads_v26_fixture_and_only_changes_the_version() {
        use crate::cutout::{CutoutMark, CutoutSubject};
        use crate::props::Vec2;

        let text = include_str!("../tests/fixtures/project-v26.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 26);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let mut expected = serde_json::from_str::<Value>(text).unwrap();
        expected["schemaVersion"] = Value::from(CURRENT_SCHEMA_VERSION);
        assert_eq!(written, expected);

        let clip = &project.tracks[0].clips[0];
        let region = project.tracked_regions[0].id;
        assert!(project.region_in_use(region));
        let mark = |x, y, keep| CutoutMark {
            at: Vec2 { x, y },
            keep,
        };
        assert_eq!(
            clip.cutout(),
            Some(&CutoutSubject::Object {
                region,
                marks: vec![mark(0.5, 0.25, true), mark(-0.5, 1.5, false)],
            })
        );
        assert_eq!(clip.effects[0].effect.id.as_str(), crate::effects::CUTOUT);

        let is_cutout_error = |text: &str| {
            matches!(
                load(text).unwrap_err(),
                LoadError::Invalid(ValidationError::Cutout(id)) if id == clip.id
            )
        };
        let far = text.replace("\"y\": 1.5", "\"y\": 2.5");
        assert_ne!(far, text);
        assert!(is_cutout_error(&far));
        // The cutout names a region that is not there.
        let id = region.0.to_string();
        let gone = text.replacen(&id, "019a9a40-0000-7000-8000-0000000000ff", 1);
        assert!(text.find("\"cutout\"") < text.find(&id));
        assert!(is_cutout_error(&gone));
        let unknown = text.replacen("\"object\"", "\"cat\"", 1);
        assert_ne!(unknown, text);
        assert!(matches!(load(&unknown).unwrap_err(), LoadError::Json(_)));
    }

    /// The v25 fixture loads and saves as v26: only the version changes. An object
    /// was taken out of its video clip.
    #[test]
    fn loads_v25_fixture_and_only_changes_the_version() {
        let text = include_str!("../tests/fixtures/project-v25.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 25);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let mut expected = serde_json::from_str::<Value>(text).unwrap();
        expected["schemaVersion"] = Value::from(CURRENT_SCHEMA_VERSION);
        assert_eq!(written, expected);
        let clip = &project.tracks[0].clips[0];
        let shown: Vec<_> = project.removals_of(clip).collect();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].path.at(shown[0].end), (176, 64));

        // A tile that leaves the picture.
        let bad = text.replace("\"x\": 176", "\"x\": 1800");
        assert!(matches!(
            load(&bad).unwrap_err(),
            LoadError::Invalid(ValidationError::ObjectRemoval(_))
        ));
    }

    /// The v24 fixture loads and saves as the current version: only the version changes. Its video clip plays at
    /// 0.25x with every frame effect.
    #[test]
    fn loads_v24_fixture_and_only_changes_the_version() {
        use crate::frame_fx::{FrameFx, FrameInterpolation};

        let text = include_str!("../tests/fixtures/project-v24.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 24);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        let mut expected = serde_json::from_str::<Value>(text).unwrap();
        expected["schemaVersion"] = Value::from(CURRENT_SCHEMA_VERSION);
        assert_eq!(written, expected);
        let visual = project.tracks[0].clips[0].visual.as_ref().unwrap();
        assert_eq!(
            visual.frame_fx,
            FrameFx {
                interpolation: FrameInterpolation::Flow,
                motion_blur: 0.25,
                denoise: 0.5,
            }
        );

        let bad = text.replace("\"motionBlur\": 0.25", "\"motionBlur\": 1.5");
        assert!(matches!(
            load(&bad).unwrap_err(),
            LoadError::Invalid(ValidationError::PropertyRange {
                property: "motionBlur",
                ..
            })
        ));
        let unknown = text.replace("\"flow\"", "\"magic\"");
        assert!(matches!(load(&unknown).unwrap_err(), LoadError::Json(_)));
    }

    /// The v23 fixture migrates with only `schemaVersion` changed (the frame effects step). Its
    /// video clip is stabilised, with one stored motion path.
    #[test]
    fn loads_v23_fixture_and_migrates_it_to_current() {
        use crate::motion::{StabilizeLevel, stabilize_map};

        let text = include_str!("../tests/fixtures/project-v23.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 23);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        assert_eq!(
            written,
            frame_fx_step(serde_json::from_str(text).unwrap(), CURRENT_SCHEMA_VERSION)
        );

        let clip = &project.tracks[0].clips[0];
        let stabilize = clip.visual.as_ref().unwrap().stabilize.unwrap();
        assert_eq!(stabilize.level, StabilizeLevel::Medium);
        assert!(project.motion_covered(clip));
        assert_eq!(project.motion_paths[0].samples.as_slice().len(), 60);
        assert!(stabilize_map(&project, clip, clip.source_in()).is_some());

        // A path of a media that is not there, and samples that are not base64.
        let path = project.motion_paths[0].media.to_string();
        let at = text.rfind(&path).unwrap();
        let other = format!(
            "{}019a9a10-5b3c-7e2f-8a41-0c2d3e4f8fff{}",
            &text[..at],
            &text[at + path.len()..]
        );
        assert!(matches!(
            load(&other).unwrap_err(),
            LoadError::Invalid(ValidationError::MotionPath(_))
        ));
        let broken = text.replacen("\"samples\": \"", "\"samples\": \"?", 1);
        assert_ne!(broken, text);
        assert!(matches!(load(&broken).unwrap_err(), LoadError::Json(_)));
    }

    /// The v22 fixture migrates with only `schemaVersion` changed (the motion step). Its clip has
    /// an S-shaped master curve, a one-point hue curve and a keyframed HSL slider.
    #[test]
    fn loads_v22_fixture_and_migrates_it_to_current() {
        use crate::effects::ParamValue;

        let text = include_str!("../tests/fixtures/project-v22.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 22);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        assert_eq!(
            written,
            motion_step(serde_json::from_str(text).unwrap(), CURRENT_SCHEMA_VERSION)
        );

        let params = &project.tracks[0].clips[0].effects[0].params;
        let points = |name: &str| match &params[name].value {
            ParamValue::Curve(points) => points.len(),
            other => panic!("{name}: {other:?}"),
        };
        assert_eq!((points("curveMaster"), points("curveHueSat")), (4, 1));
        assert_eq!(params["hslBlueSat"].keyframes.len(), 2);

        let broken = text.replacen("\"y\": 0.18", "\"y\": 1e99", 1);
        assert_ne!(broken, text);
        assert!(load(&broken).is_err());
    }

    /// The v21 fixture migrates with only `schemaVersion` changed (the grading step). It
    /// has a voice with every clip effect, music with shaped fades on a ducked track with a mixer
    /// strip, and a track that is left out of ducking (design `pro-audio.md` §3.5).
    #[test]
    fn loads_v21_fixture_and_migrates_it_to_current() {
        use crate::audio_fx::{Ducking, FadeCurve, NOISE_BANDS, VoiceEffectKind};

        let text = include_str!("../tests/fixtures/project-v21.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 21);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        assert_eq!(
            written,
            grading_step(serde_json::from_str(text).unwrap(), CURRENT_SCHEMA_VERSION)
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        let voice = project.tracks[3].clips[0].audio.as_ref().unwrap();
        assert!(voice.fx.denoises() && voice.fx.compressor.is_some());
        assert_eq!(voice.fx.noise_profile.len(), NOISE_BANDS);
        assert_eq!(voice.fx.voice.unwrap().kind, VoiceEffectKind::Reverb);
        let music = &project.tracks[2];
        assert_eq!(music.audio.duck().unwrap().amount, 12.0);
        let song = music.clips[0].audio.as_ref().unwrap();
        assert_eq!(song.fade_in_curve, FadeCurve::EqualPower);
        assert_eq!(song.fade_out_curve, FadeCurve::Smooth);
        assert_eq!(project.tracks[1].audio.ducking, Ducking::Ignore);

        let deaf = text.replacen("\"amount\": 12.0", "\"amount\": 99.0", 1);
        assert_ne!(deaf, text);
        assert!(matches!(
            load(&deaf).unwrap_err(),
            LoadError::Invalid(ValidationError::TrackAudio(_))
        ));
    }

    /// The compounds step only bumps the version.
    #[test]
    fn the_compounds_step_only_sets_the_version() {
        let file = serde_json::json!({ "schemaVersion": 19, "tracks": [] });
        assert_eq!(
            compounds_step(file, 20),
            serde_json::json!({ "schemaVersion": 20, "tracks": [] })
        );
    }

    /// The speed-curves step only bumps the version.
    #[test]
    fn the_speed_curves_step_only_sets_the_version() {
        let file = serde_json::json!({ "schemaVersion": 18, "tracks": [] });
        assert_eq!(
            speed_curves_step(file, 19),
            serde_json::json!({ "schemaVersion": 19, "tracks": [] })
        );
    }

    /// A file with a group of one clip does not load.
    #[test]
    fn a_group_of_one_is_rejected() {
        let mut project = from_json(include_str!("../tests/fixtures/project-v18.json")).unwrap();
        project.tracks[2].clips[0].group = Some(crate::model::GroupId::new());
        assert!(matches!(
            load(&to_json(&project)).unwrap_err(),
            LoadError::Invalid(ValidationError::GroupTooSmall(_))
        ));
    }

    /// The groups step only bumps the version.
    #[test]
    fn the_groups_step_only_sets_the_version() {
        let file = serde_json::json!({ "schemaVersion": 17, "tracks": [] });
        assert_eq!(
            groups_step(file, 18),
            serde_json::json!({ "schemaVersion": 18, "tracks": [] })
        );
    }

    /// The v17 fixture migrates with only `schemaVersion` changed (the groups step). It has a clip playing its left channel only, one with swapped channels and the master limiter
    /// off (design `audio-polish.md` §7).
    #[test]
    fn loads_v17_fixture_and_migrates_it_to_current() {
        use crate::model::TrackKind;
        use crate::props::ChannelMode;

        let text = include_str!("../tests/fixtures/project-v17.json");
        let loaded = load(text).unwrap();
        assert_eq!(loaded.source_version, 17);
        let project = loaded.project;
        let written: Value = serde_json::from_str(&to_json(&project)).unwrap();
        assert_eq!(
            written,
            groups_step(serde_json::from_str(text).unwrap(), CURRENT_SCHEMA_VERSION)
        );
        assert_eq!(from_json(&to_json(&project)).unwrap(), project);

        assert!(!project.master_limiter);
        let audio = project
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio)
            .unwrap();
        let channels = |i: usize| audio.clips[i].audio.as_ref().unwrap().channels;
        assert_eq!(channels(0), ChannelMode::Left);
        assert_eq!(channels(1), ChannelMode::Swap);
        assert!(
            load(&text.replacen("\"swap\"", "\"both\"", 1)).is_err(),
            "an unknown channel mode does not load"
        );
    }

    /// The audio-polish step adds the two defaults only where missing.
    #[test]
    fn the_audio_polish_step_adds_the_defaults_where_missing() {
        let file = serde_json::json!({ "schemaVersion": 16, "tracks": [
            { "clips": [
                { "audio": { "pan": 0.0 } },
                { "audio": { "channels": "left" } },
                { "audio": null }
            ] }
        ] });
        assert_eq!(
            audio_polish_step(file, 17),
            serde_json::json!({ "schemaVersion": 17, "masterLimiter": true, "tracks": [
                { "clips": [
                    { "audio": { "pan": 0.0, "channels": "stereo" } },
                    { "audio": { "channels": "left" } },
                    { "audio": null }
                ] }
            ] })
        );
        let kept = serde_json::json!({ "schemaVersion": 16, "masterLimiter": false });
        assert_eq!(audio_polish_step(kept, 17)["masterLimiter"], false);
    }

    /// Track volume, master volume and pan out of range (or not finite) do not load.
    #[test]
    fn out_of_range_audio_values_are_rejected() {
        let text = include_str!("../tests/fixtures/project-v16.json");
        for (from, to) in [
            ("\"masterVolume\": 0.8", "\"masterVolume\": 4.5"),
            ("\"masterVolume\": 0.8", "\"masterVolume\": -0.1"),
            ("\"volume\": 0.5,", "\"volume\": 5.0,"),
            ("\"pan\": -0.5", "\"pan\": -1.5"),
        ] {
            assert!(text.contains(from), "{from}");
            let broken = text.replacen(from, to, 1);
            assert!(
                matches!(load(&broken).unwrap_err(), LoadError::Invalid(_)),
                "{to}"
            );
        }
    }

    /// The audio-basics step adds the three defaults only where missing.
    #[test]
    fn the_audio_basics_step_adds_the_defaults_where_missing() {
        let file = serde_json::json!({ "schemaVersion": 15, "tracks": [
            { "clips": [
                { "audio": { "fadeIn": 0 } },
                { "audio": { "pan": 0.5 } },
                { "audio": null }
            ] },
            { "volume": 2.0, "clips": [] }
        ] });
        assert_eq!(
            audio_basics_step(file, 16),
            serde_json::json!({ "schemaVersion": 16, "masterVolume": 1.0, "tracks": [
                { "volume": 1.0, "clips": [
                    { "audio": { "fadeIn": 0, "pan": 0.0 } },
                    { "audio": { "pan": 0.5 } },
                    { "audio": null }
                ] },
                { "volume": 2.0, "clips": [] }
            ] })
        );
        let kept = serde_json::json!({ "schemaVersion": 15, "masterVolume": 0.5, "tracks": [] });
        assert_eq!(audio_basics_step(kept, 16)["masterVolume"], 0.5);
    }

    /// A v15 file whose tracked region breaks a rule (number 0) does not load.
    #[test]
    fn invalid_tracked_regions_are_rejected() {
        let text = include_str!("../tests/fixtures/project-v15.json");
        let from = "\"number\": 1,";
        assert!(text.contains(from));
        let broken = text.replacen(from, "\"number\": 0,", 1);
        assert!(matches!(
            load(&broken).unwrap_err(),
            LoadError::Invalid(ValidationError::TrackedRegion(_))
        ));
    }

    /// The tracked-regions step only bumps the version.
    #[test]
    fn the_tracked_regions_step_only_sets_the_version() {
        let file = serde_json::json!({ "schemaVersion": 14, "tracks": [] });
        assert_eq!(
            tracked_regions_step(file, 15),
            serde_json::json!({ "schemaVersion": 15, "tracks": [] })
        );
    }

    /// A v14 file with spans that break the rules does not load.
    #[test]
    fn invalid_spans_are_rejected() {
        let text = include_str!("../tests/fixtures/project-v14.json");
        for (from, to) in [
            // Overlap with the first span.
            ("\"start\": 10,", "\"start\": 5,"),
            // Not on a char boundary (byte 4 is inside "ź").
            ("\"end\": 9,", "\"end\": 4,"),
        ] {
            assert!(text.contains(from), "{from}");
            let broken = text.replacen(from, to, 1);
            assert!(
                matches!(
                    load(&broken).unwrap_err(),
                    LoadError::Invalid(ValidationError::TextSpans { .. })
                ),
                "{to}"
            );
        }
    }

    /// The text-advanced step adds `curve: 0.0` to text styles only where missing.
    #[test]
    fn the_text_advanced_step_adds_the_curve_to_text_styles_only() {
        let file = serde_json::json!({ "schemaVersion": 13, "tracks": [{ "clips": [
            { "source": { "kind": "text", "style": { "size": 0.1 } } },
            { "source": { "kind": "text", "style": { "curve": 0.5 } } },
            { "source": { "kind": "color", "color": "#000000ff" } }
        ] }] });
        assert_eq!(
            text_advanced_step(file, 14),
            serde_json::json!({ "schemaVersion": 14, "tracks": [{ "clips": [
                { "source": { "kind": "text", "style": { "size": 0.1, "curve": 0.0 } } },
                { "source": { "kind": "text", "style": { "curve": 0.5 } } },
                { "source": { "kind": "color", "color": "#000000ff" } }
            ] }] })
        );
    }

    /// The blend step only bumps the version.
    #[test]
    fn the_blend_step_only_sets_the_version() {
        let file = serde_json::json!({ "schemaVersion": 11, "tracks": [] });
        assert_eq!(
            blend_step(file, 12),
            serde_json::json!({ "schemaVersion": 12, "tracks": [] })
        );
    }

    /// The transitions step only bumps the version.
    #[test]
    fn the_transitions_step_only_sets_the_version() {
        let file = serde_json::json!({ "schemaVersion": 10, "tracks": [] });
        assert_eq!(
            transitions_step(file, 11),
            serde_json::json!({ "schemaVersion": 11, "tracks": [] })
        );
    }

    /// The effects step only bumps the version.
    #[test]
    fn the_effects_step_only_sets_the_version() {
        let file = serde_json::json!({ "schemaVersion": 9, "tracks": [] });
        assert_eq!(
            effects_step(file, 10),
            serde_json::json!({ "schemaVersion": 10, "tracks": [] })
        );
    }

    /// The animations step only bumps the version.
    #[test]
    fn the_animations_step_only_sets_the_version() {
        let file = serde_json::json!({ "schemaVersion": 8, "tracks": [] });
        assert_eq!(
            animations_step(file, 9),
            serde_json::json!({ "schemaVersion": 9, "tracks": [] })
        );
    }

    /// The keyframe step only bumps the version.
    #[test]
    fn the_keyframe_step_only_sets_the_version() {
        let file = serde_json::json!({ "schemaVersion": 7, "tracks": [] });
        assert_eq!(
            keyframe_step(file, 8),
            serde_json::json!({ "schemaVersion": 8, "tracks": [] })
        );
    }

    /// The caption step adds `words` and `highlight` only where missing, to text sources only.
    #[test]
    fn the_caption_step_keeps_existing_words_and_other_sources() {
        let word = serde_json::json!({ "start": 0, "end": 1, "byteStart": 0, "byteEnd": 1 });
        let file = serde_json::json!({
            "schemaVersion": 6,
            "tracks": [{ "clips": [
                { "source": { "kind": "text", "content": "a", "style": { "size": 0.5 } } },
                { "source": { "kind": "text", "content": "b", "words": [word],
                              "style": { "highlight": { "enabled": true } } } },
                { "source": { "kind": "color", "color": "#000000ff" } },
            ] }],
        });
        let out = caption_step(file, 7);
        assert_eq!(out["schemaVersion"], 7);
        let clips = &out["tracks"][0]["clips"];
        assert_eq!(clips[0]["source"]["words"], serde_json::json!([]));
        assert_eq!(
            clips[0]["source"]["style"]["highlight"],
            serde_json::from_str::<Value>(V7_DEFAULT_HIGHLIGHT).unwrap()
        );
        assert_eq!(clips[1]["source"]["words"], serde_json::json!([word]));
        assert_eq!(
            clips[1]["source"]["style"]["highlight"],
            serde_json::json!({ "enabled": true })
        );
        assert_eq!(clips[2]["source"].get("words"), None);
        assert_eq!(
            serde_json::from_str::<crate::text::TextHighlight>(V7_DEFAULT_HIGHLIGHT).unwrap(),
            crate::text::TextHighlight::default(),
            "the frozen highlight equals today's default"
        );
    }

    /// Pins the clip part of the file format (§9 example).
    #[test]
    fn clip_serialized_form_is_stable() {
        use crate::model::{Clip, ClipFields, ClipSource, LinkId, Rgba8};

        let media = crate::media::samples::video(1);
        let clip = Clip::from(ClipFields {
            source: ClipSource::media_at(media.id, crate::time::Time(705_600_000)),
            link: Some(LinkId(uuid::Uuid::nil())),
            ..Clip::color(
                "IMG",
                crate::time::Time(0),
                crate::time::Time(10),
                Rgba8::BLACK,
            )
            .into()
        });
        let value = serde_json::to_value(&clip).unwrap();
        let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "audio", "duration", "id", "link", "name", "source", "start", "visual"
            ]
        );
        assert_eq!(
            value["source"],
            serde_json::json!({
                "kind": "media", "media": media.id, "sourceIn": 705_600_000,
                "speed": 100, "reverse": false
            })
        );
        let freeze = ClipSource::Freeze {
            media: media.id,
            source_time: crate::time::Time(1_411_200_000),
        };
        assert_eq!(
            serde_json::to_value(freeze).unwrap(),
            serde_json::json!({ "kind": "freeze", "media": media.id, "sourceTime": 1_411_200_000 })
        );
        assert_eq!(
            serde_json::to_value(crate::props::AudioProps::default()).unwrap(),
            serde_json::json!({
                "volume": { "value": 1.0 }, "fadeIn": 0, "fadeOut": 0, "preservePitch": true,
                "pan": 0.0, "channels": "stereo"
            })
        );
        assert_eq!(value["audio"], Value::Null);
        assert_eq!(
            value["visual"],
            serde_json::json!({
                "position": { "value": { "x": 0.0, "y": 0.0 } },
                "scale": { "value": { "x": 1.0, "y": 1.0 } },
                "rotation": { "value": 0.0 },
                "opacity": { "value": 1.0 },
                "crop": { "value": { "left": 0.0, "top": 0.0, "right": 0.0, "bottom": 0.0 } },
                "flip": { "horizontal": false, "vertical": false },
                "fit": "fit"
            })
        );
        let card = Clip::color(
            "C",
            crate::time::Time(0),
            crate::time::Time(1),
            Rgba8 {
                r: 255,
                g: 136,
                b: 0,
                a: 128,
            },
        );
        assert_eq!(
            serde_json::to_value(&card).unwrap()["source"],
            serde_json::json!({ "kind": "color", "color": "#ff880080" })
        );
        let project = Project::new("P");
        let value = serde_json::to_value(&project).unwrap();
        assert_eq!(
            value["background"],
            serde_json::json!({ "kind": "color", "color": "#000000ff" })
        );
        assert_eq!(value["magnetic"], true);
        assert_eq!(value["mainTrack"], serde_json::json!(project.main_track));
        assert_eq!(value["tracks"][0]["locked"], false);
        assert_eq!(value["tracks"][0]["volume"], 1.0);
        assert_eq!(value["masterVolume"], 1.0);
        assert_eq!(value["masterLimiter"], true);
    }

    #[test]
    fn colours_parse_strictly() {
        use crate::model::Rgba8;
        assert_eq!(
            "#FF880080".parse(),
            Ok(Rgba8 {
                r: 255,
                g: 136,
                b: 0,
                a: 128
            })
        );
        for bad in ["ff880080", "#ff8800", "#ff88008g", "#ff8800800", "#ff8800é"] {
            assert!(bad.parse::<Rgba8>().is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_newer_versions() {
        let err = from_json(r#"{"schemaVersion": 999}"#).unwrap_err();
        assert!(matches!(err, LoadError::TooNew { found: 999, .. }));
    }

    #[test]
    fn rejects_files_without_version() {
        assert!(matches!(
            from_json("{}").unwrap_err(),
            LoadError::MissingVersion
        ));
    }

    #[test]
    fn load_reports_the_source_version() {
        let loaded = load(include_str!("../tests/fixtures/project-v1.json")).unwrap();
        assert_eq!(loaded.source_version, 1);
        assert_eq!(loaded.project.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(loaded.project.validate(), Ok(()));
    }

    #[test]
    fn rejects_version_zero_and_non_numbers() {
        for text in [r#"{"schemaVersion": 0}"#, r#"{"schemaVersion": "1"}"#] {
            assert!(matches!(load(text).unwrap_err(), LoadError::MissingVersion));
        }
    }

    #[test]
    fn rejects_wrong_shapes_as_json_errors() {
        assert!(matches!(
            load(r#"{"schemaVersion": 1, "name": 5}"#).unwrap_err(),
            LoadError::Json(_)
        ));
        assert!(matches!(load("not json").unwrap_err(), LoadError::Json(_)));
    }

    #[test]
    fn rejects_invalid_projects() {
        let err = load(include_str!(
            "../tests/fixtures/project-v1-invalid-overlap.json"
        ))
        .unwrap_err();
        assert!(
            matches!(
                err,
                LoadError::Invalid(ValidationError::ClipsOverlap { .. })
            ),
            "{err:?}"
        );
    }

    #[test]
    fn rejects_unaligned_frame_rates() {
        let text =
            include_str!("../tests/fixtures/project-v1.json").replace("\"num\": 30", "\"num\": 11");
        assert!(matches!(from_json(&text).unwrap_err(), LoadError::Json(_)));
    }
}
