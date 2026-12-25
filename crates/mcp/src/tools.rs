//! MCP tool definitions exposed by `cutframe-mcp`.

use serde::Serialize;
use serde_json::{Value, json};

/// Metadata returned in `tools/list`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDefinition {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
}

fn empty_object_schema() -> Value {
    json!({
        "type": "object",
        "properties": {},
        "additionalProperties": false
    })
}

/// Complete catalog of Cutframe MCP tools (core timeline + multimodal + high-level editing).
pub fn all_tools() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "get_project_summary",
            description: "Read the open Cutframe project summary: resolution, fps, duration in seconds, playhead position, tracks, clips (IDs, names, start/end in seconds, speed or speed curve points (x 0..=10000 over the clip, speed in percent), text, effects), media count, and undo/redo availability.",
            input_schema: empty_object_schema(),
        },
        ToolDefinition {
            name: "list_media",
            description: "List all media items imported into the open project, including mediaId, name, file path, kind, durationSec, resolution, audio flag, status, and usage count.",
            input_schema: empty_object_schema(),
        },
        ToolDefinition {
            name: "get_history",
            description: "Inspect the undo/redo history stack (entries, current index, canUndo, canRedo).",
            input_schema: empty_object_schema(),
        },
        ToolDefinition {
            name: "undo",
            description: "Undo one or more recent edits in Cutframe (equivalent to Ctrl+Z).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "steps": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 50,
                        "description": "Number of undo steps to revert (default: 1)."
                    }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "redo",
            description: "Redo one or more previously undone edits in Cutframe.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "steps": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 50,
                        "description": "Number of redo steps to re-apply (default: 1)."
                    }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "set_playhead",
            description: "Move the timeline playhead to atSec (clamped to 0..=project duration).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "atSec": { "type": "number", "minimum": 0.0, "description": "Target timeline position in seconds." }
                },
                "required": ["atSec"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "import_media",
            description: "Import local video, audio, or image files (or folders) into the project media bin and wait for probing to finish.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "paths": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1,
                        "description": "Absolute local file or folder paths to import."
                    },
                    "waitSec": {
                        "type": "number",
                        "minimum": 0.0,
                        "maximum": 120.0,
                        "description": "Max seconds to wait for import completion (default: 30)."
                    }
                },
                "required": ["paths"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "add_clip",
            description: "Place an imported media item onto the timeline (one undo step) and return the created clipId.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "mediaId": { "type": "string", "description": "UUID of the imported media item from list_media or import_media." },
                    "placement": {
                        "type": "string",
                        "enum": ["append", "insert", "overlay", "drop"],
                        "description": "Placement mode (default: append)."
                    },
                    "atSec": { "type": "number", "minimum": 0.0, "description": "Timeline start in seconds (required for insert, overlay, drop)." },
                    "trackId": { "type": "string", "description": "Optional target trackId for drop placement." }
                },
                "required": ["mediaId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "split_clip",
            description: "Split one or more clips at atSec (or all unlocked clips under atSec when clipIds is omitted/empty). Returns the new right-half clipIds.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "atSec": { "type": "number", "minimum": 0.0, "description": "Split position in seconds." },
                    "clipIds": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Specific clip IDs to split; omit or pass [] to split all unlocked clips under atSec."
                    }
                },
                "required": ["atSec"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "trim_clip",
            description: "Trim the start or end edge of a clip to toSec (one undo step).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipId": { "type": "string" },
                    "edge": { "type": "string", "enum": ["start", "end"] },
                    "toSec": { "type": "number", "minimum": 0.0, "description": "New timeline position in seconds for that edge." },
                    "ripple": { "type": "boolean", "description": "Ripple later clips on the track (default: false)." }
                },
                "required": ["clipId", "edge", "toSec"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "move_clip",
            description: "Move one or more clips so anchorClipId (or the first clip) starts at startSec, optionally targeting a specific trackId or new track index.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1
                    },
                    "anchorClipId": { "type": "string", "description": "Clip whose start becomes startSec (default: clipIds[0])." },
                    "startSec": { "type": "number", "minimum": 0.0 },
                    "trackId": { "type": "string", "description": "Destination trackId (default: keep anchor's current track)." },
                    "newTrackIndex": { "type": "integer", "minimum": 0, "description": "Create a new track at this index instead of using trackId." }
                },
                "required": ["clipIds", "startSec"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "delete_clip",
            description: "Delete one or more clips (and their linked and grouped clips) from the timeline. Set ripple=true to close gaps.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1
                    },
                    "ripple": { "type": "boolean", "description": "Close gaps on non-main tracks too (default: false)." }
                },
                "required": ["clipIds"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "get_job_status",
            description: "Check the current stage, progress (0..1), or completion result of a background job (import, transcription, export).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "jobId": { "type": "string" }
                },
                "required": ["jobId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "capture_frame_at",
            description: "Render a preview frame at atSec (default: current playhead) through Cutframe's GPU render graph and return it as a PNG image so you can visually inspect framing, cuts, and text.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "atSec": { "type": "number", "minimum": 0.0, "description": "Timeline time in seconds (default: current playhead)." },
                    "maxWidth": { "type": "integer", "minimum": 128, "maximum": 1920, "description": "Maximum image width in pixels (default: 960)." }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "get_transcript",
            description: "Read existing caption/transcript clips on the timeline with timestamps in seconds and optional word timings.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "startSec": { "type": "number", "minimum": 0.0 },
                    "endSec": { "type": "number", "minimum": 0.0 }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "generate_captions",
            description: "Run local Whisper speech-to-text on the timeline audio to generate a caption track.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "model": { "type": "string", "enum": ["fast", "accurate"], "description": "Whisper model (default: fast)." },
                    "language": { "type": "string", "description": "ISO language code like 'en' or 'pl', or 'auto' (default: auto)." },
                    "maxChars": { "type": "integer", "minimum": 10, "maximum": 80, "description": "Max characters per caption line (default: 42)." },
                    "positionY": { "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "Vertical position 0=top..1=bottom (default: 0.85)." },
                    "allowDownload": { "type": "boolean", "description": "Allow downloading the speech model if missing (default: true)." },
                    "waitSec": { "type": "number", "minimum": 0.0, "maximum": 300.0, "description": "Max seconds to wait for completion before returning jobId (default: 60)." }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "add_text",
            description: "Add a text overlay title clip onto the timeline at startSec.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "content": { "type": "string", "description": "Text content (newlines allowed)." },
                    "startSec": { "type": "number", "minimum": 0.0 },
                    "durationSec": { "type": "number", "exclusiveMinimum": 0.0, "description": "Optional duration in seconds (default: 3.0)." },
                    "fontSize": { "type": "number", "minimum": 8.0, "maximum": 400.0 },
                    "color": { "type": "string", "description": "Hex color like #FFFFFF or #RRGGBBAA." },
                    "positionY": { "type": "number", "minimum": -0.5, "maximum": 0.5, "description": "Normalized Y offset from canvas center (-0.5 top .. 0.5 bottom)." }
                },
                "required": ["content", "startSec"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "update_text",
            description: "Update the text content and/or style of an existing text or caption clip.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipId": { "type": "string" },
                    "content": { "type": "string" },
                    "fontSize": { "type": "number", "minimum": 8.0, "maximum": 400.0 },
                    "color": { "type": "string", "description": "Hex color like #FFFFFF or #RRGGBBAA." }
                },
                "required": ["clipId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "set_clip_volume",
            description: "Set linear audio volume (0.0 = mute, 1.0 = 100%, up to 4.0) and optional fade-in/out in seconds on one or more clips.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                    "volume": { "type": "number", "minimum": 0.0, "maximum": 4.0 },
                    "fadeInSec": { "type": "number", "minimum": 0.0 },
                    "fadeOutSec": { "type": "number", "minimum": 0.0 }
                },
                "required": ["clipIds", "volume"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "set_clip_speed",
            description: "Set the playback speed of video/audio clips: a constant speed in percent (10..=10000, 100 = 1x) or a speed curve preset (speed ramps; replaces the constant speed), and/or reverse playback. Clips keep their content, so their duration changes. Give at least one of speedPercent, curvePreset and reverse; speedPercent and curvePreset exclude each other.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                    "speedPercent": { "type": "integer", "minimum": 10, "maximum": 10000 },
                    "curvePreset": {
                        "type": "string",
                        "enum": ["montage", "hero", "bullet", "jumpCut", "flashIn", "flashOut"]
                    },
                    "reverse": { "type": "boolean" }
                },
                "required": ["clipIds"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "list_effects",
            description: "List all installed filter, adjustment, and effect packages with their effectId, kind, and parameter definitions.",
            input_schema: empty_object_schema(),
        },
        ToolDefinition {
            name: "apply_effect",
            description: "Apply an installed filter, adjustment, or effect package to one or more visual clips.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                    "effectId": { "type": "string", "description": "Kebab-case effect id from list_effects." },
                    "mix": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                    "params": {
                        "type": "object",
                        "description": "Optional map of parameter name -> value: a number, a boolean, a colour, a choice id, a point {x, y}, or for a curve a list of points {x, y} between 0 and 1, sorted by x (an empty list is neutral; hue and luma curves are neutral at y = 0.5)."
                    }
                },
                "required": ["clipIds", "effectId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "set_project_format",
            description: "Change the project canvas aspect ratio/resolution and optional frame rate.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "preset": { "type": "string", "enum": ["16:9", "9:16", "1:1", "4:5"], "description": "Common canvas preset (1080p short/landscape)." },
                    "width": { "type": "integer", "minimum": 16, "maximum": 7680 },
                    "height": { "type": "integer", "minimum": 16, "maximum": 4320 },
                    "fps": { "type": "integer", "enum": [24, 25, 30, 60] }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "export_video",
            description: "Export the timeline to an MP4 video file using Cutframe's GPU/hardware export pipeline.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "outputPath": { "type": "string", "description": "Absolute path for the exported .mp4 file." },
                    "resolution": { "type": "string", "enum": ["project", "480p", "720p", "1080p", "1440p", "2160p"], "description": "Output resolution (default: project)." },
                    "codec": { "type": "string", "enum": ["h264", "hevc"], "description": "Video codec (default: h264)." },
                    "quality": { "type": "string", "enum": ["low", "recommended", "high"], "description": "Encoding quality preset (default: recommended)." },
                    "overwrite": { "type": "boolean", "description": "Overwrite outputPath if it already exists (default: false)." },
                    "waitSec": { "type": "number", "minimum": 0.0, "maximum": 300.0, "description": "Max seconds to wait for export completion before returning jobId (default: 30)." }
                },
                "required": ["outputPath"],
                "additionalProperties": false
            }),
        },
    ]
}
