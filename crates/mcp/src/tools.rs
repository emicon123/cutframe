//! MCP tool definitions exposed by `cutframe-mcp`.

use serde::Serialize;
use serde_json::{Map, Value, json};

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
            description: "Read the open Cutframe project summary: resolution, fps, duration in seconds, playhead position, file path and unsaved changes, tracks (top to bottom, with muted/hidden/locked), clips (IDs, names, start/end in seconds, speed or speed curve points (x 0..=10000 over the clip, speed in percent), text, textStyle and textParts, effects, transition into the next clip, shape style, colour), media and marker counts, runningJobs (jobId, kind, progress; state paused = it waits while the user plays, edits or exports) while there are any, undo/redo availability, and the YouTube metadata (title, description, hashtags, chapters) once it is written. A track has audio (the settings of set_track_audio that differ from the default), the project masterAudio (volume, limiter), and a clip volume, noiseReduction, voiceEnhancement and beatCount where they are set. A clip has cutout (what is cut out, whether the background is removed, and state: ready, preparing, missing, outdated = prepare_cutouts has work, mediaOffline) when an effect of it needs one, and trackedObjects (regionId, name, the source seconds where it is followed, and removal: removed, partlyRemoved after a longer trim, or shownAgain) when something in it was tracked. A text clip's textStyle has the arguments of update_text that differ from the default style and is left out for the default one; textParts are its parts with a look of their own (chars as in update_text). When clips of a track share a style, it is the textStyle of the track, and only clips that differ from it have their own ({} = the default style). frameRateWarning is there only when most of the footage has a frame rate that does not suit the project, and says what to do. A clip's transform, volume, keyframes (atSec on the timeline) and in/out/combo animations are listed only when set: a value that is missing is the default (centred, scale 1, opacity 1, no crop, volume 1).",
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
            description: "Place an imported media item onto the timeline (one undo step) and return the created clipId. In a new project the first video also sets the project's frame rate when nobody chose one: frameRateMatched says which (the same undo step). frameRateWarning says that the video does not suit the project's frame rate, and what to do.",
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
            description: "Check the current stage, progress (0..1), or completion result of a background job. A finished job that found something has it in result.",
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
            name: "cancel_job",
            description: "Stop a running background job by its jobId and return its status. A job that has already finished is not changed.",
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
            description: "Render a frame of the timeline at atSec (default: current playhead) through Cutframe's GPU render graph and return it as an image so you can inspect framing, cuts and text. To check MOVEMENT (a transition, an animation, a speed ramp), give startSec, endSec and count instead: one contact sheet with the timeline time printed above each picture, e.g. 12 pictures over 1 second. To look into a file that is not on the timeline use capture_media_frames.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "atSec": { "type": "number", "minimum": 0.0, "description": "Timeline time in seconds (default: current playhead). Not together with a range." },
                    "startSec": { "type": "number", "minimum": 0.0, "description": "Start of the range for a contact sheet (default: 0)." },
                    "endSec": { "type": "number", "minimum": 0.0, "description": "End of the range (default: the end of the timeline)." },
                    "count": { "type": "integer", "minimum": 1, "maximum": 24, "description": "Pictures spread evenly over the range (default: 12)." },
                    "maxWidth": { "type": "integer", "minimum": 128, "maximum": 1920, "description": "Maximum image width in pixels (default: 960 for one picture, 1568 for a sheet, which is also its limit)." }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "capture_media_frames",
            description: "Look into an imported media file without touching the timeline, the playhead or the undo history. One atSec gives one picture. Several times, or a range, give ONE contact sheet: a grid of pictures in time order with the source time printed above each (also listed in frames). Without times you get 12 pictures spread over the whole file, a good first look. To see MOVEMENT, ask for a dense sheet of a short range, e.g. startSec 4, endSec 6, count 12. Times are seconds of the source file, upright and with HDR converted as in the preview. In sheets of a long range the pictures are near the even distances, at the printed times.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "mediaId": { "type": "string", "description": "UUID from list_media or import_media; a video or photo." },
                    "atSec": {
                        "anyOf": [
                            { "type": "number", "minimum": 0.0 },
                            { "type": "array", "items": { "type": "number", "minimum": 0.0 }, "minItems": 1, "maxItems": 24 }
                        ],
                        "description": "One source time, or a list of up to 24, for the exact frames. Not together with a range."
                    },
                    "startSec": { "type": "number", "minimum": 0.0, "description": "Start of the range in the file (default: 0)." },
                    "endSec": { "type": "number", "minimum": 0.0, "description": "End of the range in the file (default: its end)." },
                    "count": { "type": "integer", "minimum": 1, "maximum": 24, "description": "Pictures spread evenly over the range (default: 12)." },
                    "maxWidth": { "type": "integer", "minimum": 128, "maximum": 1920, "description": "Maximum width of the returned image in pixels (default: 960 for one picture, 1568 for a sheet, which is also its limit)." }
                },
                "required": ["mediaId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "detect_scenes",
            description: "Find the hard cuts in a recording by looking at every frame (a background job; dissolves are not found). Give a mediaId (optionally with a range) or a clipId. Nothing is edited: result.cuts lists where new scenes start, sourceSec in the file and, for a clip, atSec on the timeline, ready for split_clip. With split true the clip is split at all its cuts as one undo step.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "mediaId": { "type": "string", "description": "A video from list_media." },
                    "clipId": { "type": "string", "description": "A video clip on the timeline, instead of mediaId." },
                    "startSec": { "type": "number", "minimum": 0.0, "description": "With mediaId: start of the range in the file (default: 0)." },
                    "endSec": { "type": "number", "minimum": 0.0, "description": "With mediaId: end of the range in the file (default: its end). One call looks at 60 minutes at most." },
                    "split": { "type": "boolean", "description": "With clipId: also split the clip there (default: false)." },
                    "waitSec": wait_schema()
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "find_highlights",
            description: "Find the best parts of a long video clip on the timeline from speech, loudness, sharp pictures, faces and movement, without an AI model. It works without a transcript, but does not understand what is said. The first call looks through the clip (a background job; if it answers running, wait and call again); further calls with other settings are instant. Nothing is edited. Returns highlights, best first: startSec and endSec on the timeline, reasons, first words, and bestSourceSec, the source time of the best picture for capture_media_frames.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipId": { "type": "string" },
                    "maxLengthSec": { "type": "number", "minimum": 10.0, "maximum": 180.0, "description": "Longest highlight (default: 30)." },
                    "count": { "type": "integer", "minimum": 1, "maximum": 10, "description": "How many at most (default: 5)." },
                    "waitSec": wait_schema()
                },
                "required": ["clipId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "add_highlights",
            description: "Copy parts of a clip that find_highlights has looked through to the end of the main track, with their sound and captions, in time order, as one undo step. The ranges may differ from the suggested ones. result.clipIds has the new clips.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipId": { "type": "string", "description": "The clip given to find_highlights." },
                    "ranges": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "startSec": { "type": "number", "minimum": 0.0 },
                                "endSec": { "type": "number", "minimum": 0.0 }
                            },
                            "required": ["startSec", "endSec"],
                            "additionalProperties": false
                        },
                        "description": "Parts of the clip in timeline seconds, without overlaps."
                    },
                    "name": { "type": "string", "description": "Name of the new clips, before their number (default: Highlight)." },
                    "vertical": { "type": "boolean", "description": "Also make the project 1080x1920 and keep the main face in view (default: false)." },
                    "waitSec": wait_schema()
                },
                "required": ["clipId", "ranges"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "prepare_auto_edit",
            description: "Step 1 of an automatic edit to music: find the beats of a song and the good moments of videos and photos (a background job). Nothing is edited. Then call plan_auto_edit.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "mediaIds": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 200, "description": "Videos and photos from list_media, at most 60 minutes of video." },
                    "musicMediaId": { "type": "string", "description": "The song, a sound file from list_media." },
                    "waitSec": wait_schema()
                },
                "required": ["mediaIds", "musicMediaId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "plan_auto_edit",
            description: "Step 2: read the edit that create_auto_edit would make of the prepared media, without making it. segments lists mediaId, source range, place in the edit and momentSec; unused says why a medium is left out; endsEarly means there is not enough good footage. The same settings always give the same plan. Look at the chosen parts with capture_media_frames and exclude the ones you do not like.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "pace": { "type": "string", "enum": ["fast", "medium", "slow"], "description": "A cut about every 1, 2 or 4 seconds, always on a beat (default: medium)." },
                    "lengthSec": { "type": "number", "minimum": 1.0, "maximum": 3600.0, "description": "Longest duration of the edit (default: the whole song)." },
                    "keepSound": { "type": "boolean", "description": "Keep the clips' own sound quietly under the music (default: false, silent)." },
                    "excluded": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "mediaId": { "type": "string" },
                                "momentSec": { "type": "number", "minimum": 0.0 }
                            },
                            "required": ["mediaId", "momentSec"],
                            "additionalProperties": false
                        },
                        "description": "Moments not to use, each with the mediaId and momentSec of a planned segment; another moment takes the place."
                    }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "create_auto_edit",
            description: "Step 3: put the planned edit at the end of the main track with the music under it, as one undo step. Pass the same settings as to plan_auto_edit. Returns the new clipIds.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "pace": { "type": "string", "enum": ["fast", "medium", "slow"], "description": "A cut about every 1, 2 or 4 seconds, always on a beat (default: medium)." },
                    "lengthSec": { "type": "number", "minimum": 1.0, "maximum": 3600.0, "description": "Longest duration of the edit (default: the whole song)." },
                    "keepSound": { "type": "boolean", "description": "Keep the clips' own sound quietly under the music (default: false, silent)." },
                    "excluded": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "mediaId": { "type": "string" },
                                "momentSec": { "type": "number", "minimum": 0.0 }
                            },
                            "required": ["mediaId", "momentSec"],
                            "additionalProperties": false
                        },
                        "description": "Moments not to use, each with the mediaId and momentSec of a planned segment; another moment takes the place."
                    }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "get_transcript",
            description: "Read the caption and text clips on the timeline: text, startSec and endSec, word timings, and line, the number of the clip on its track (from 1). line does not depend on startSec and endSec, so a long video can be read in parts; it changes when captions are added, removed or moved past each other, clipId does not.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "startSec": { "type": "number", "minimum": 0.0, "description": "Only lines that end after this time (default: from the start)." },
                    "endSec": { "type": "number", "minimum": 0.0, "description": "Only lines that start before this time (default: to the end). Read a long video in parts." }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "generate_captions",
            description: "Run local Whisper speech-to-text on the timeline audio to generate a caption track. Give a preset for a finished look, e.g. caption:clean; without any style argument the captions are as large as a title and plain.",
            input_schema: with_text_style(
                json!({
                    "type": "object",
                    "properties": {
                        "model": { "type": "string", "enum": ["fast", "accurate"], "description": "Whisper model (default: fast)." },
                        "language": { "type": "string", "description": "ISO language code like 'en' or 'pl', or 'auto' (default: auto)." },
                        "maxChars": { "type": "integer", "minimum": 10, "maximum": 80, "description": "Max characters per caption line (default: 32)." },
                        "positionY": { "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "Vertical position 0=top..1=bottom (default: 0.85)." },
                        "allowDownload": { "type": "boolean", "description": "Allow downloading the speech model if missing (default: true)." },
                        "waitSec": { "type": "number", "minimum": 0.0, "maximum": 300.0, "description": "Max seconds to wait for completion before returning jobId (default: 60)." }
                    },
                    "additionalProperties": false
                }),
                Highlight::Yes,
            ),
        },
        ToolDefinition {
            name: "list_fonts",
            description: "List the font families a text can use: bundled with Cutframe first (the same on every computer), then imported by the user, then installed on this computer, each with the weights it really has. A computer can have hundreds, so give query to search by name.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Only families whose name contains every one of these words, any letter case." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500, "description": "Most families to list (default: 60)." }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "list_text_styles",
            description: "List the ready-made looks of texts. styles (titles), captionStyles and ownStyles (saved by the user) have a preset for add_text, update_text, generate_captions and import_subtitles; style shows what it sets, in the same argument names, with fontSize for the open project's canvas. templates are whole animated titles for add_text_template, with the default text as an example.",
            input_schema: empty_object_schema(),
        },
        ToolDefinition {
            name: "add_text",
            description: "Add a text overlay title clip onto the timeline at startSec. The style arguments give it any look the editor has (font, outline, shadow, background box, glow, gradient, curve), so a title bar or a lower third needs no shape. Start from a preset of list_text_styles when one fits.",
            input_schema: with_text_style(
                json!({
                    "type": "object",
                    "properties": {
                        "content": { "type": "string", "description": "Text content (newlines allowed)." },
                        "startSec": { "type": "number", "minimum": 0.0 },
                        "durationSec": { "type": "number", "exclusiveMinimum": 0.0, "description": "Optional duration in seconds (default: 3.0)." },
                        "positionX": title_position_schema("horizontal", "left", "right"),
                        "positionY": title_position_schema("vertical", "top", "bottom")
                    },
                    "required": ["content", "startSec"],
                    "additionalProperties": false
                }),
                Highlight::No,
            ),
        },
        ToolDefinition {
            name: "update_text",
            description: "Change the text, style or position of text and caption clips, in one undo step. Name the clips with exactly one of clipId, clipIds and trackId (every text clip of the track: the way to restyle all captions). Style arguments that are left out keep the value each clip has. content and parts need a single clip.",
            input_schema: with_text_style(
                json!({
                    "type": "object",
                    "properties": {
                        "clipId": { "type": "string", "description": "One text or caption clip." },
                        "clipIds": clip_ids_schema(),
                        "trackId": { "type": "string", "description": "All text clips of this track." },
                        "content": { "type": "string", "description": "The new text (newlines allowed). Word times of a caption are fitted to it." },
                        "positionX": title_position_schema("horizontal", "left", "right"),
                        "positionY": title_position_schema("vertical", "top", "bottom"),
                        "parts": {
                            "type": "array",
                            "minItems": 1,
                            "maxItems": 50,
                            "description": "Parts of the text with a look of their own, e.g. one word in another colour. Counted in content when it is given too.",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "words": part_range_schema("First and last word, from 1, both included: [2, 2] is the second word. A word is a run of characters without spaces. Give words or chars."),
                                    "chars": part_range_schema("First and last character, from 1, both included, with spaces and line breaks counted."),
                                    "color": { "type": ["string", "null"], "description": "Hex colour; null goes back to the colour of the clip. The other values work the same way." },
                                    "fontWeight": { "type": ["integer", "null"], "minimum": 100, "maximum": 900 },
                                    "italic": { "type": ["boolean", "null"] },
                                    "underline": { "type": ["boolean", "null"] },
                                    "sizeScale": { "type": ["number", "null"], "minimum": 0.25, "maximum": 4.0, "description": "Multiple of the clip's font size." },
                                    "clear": { "type": "boolean", "description": "true takes the own look of this part away before the other values are set." }
                                },
                                "additionalProperties": false
                            }
                        }
                    },
                    "additionalProperties": false
                }),
                Highlight::Yes,
            ),
        },
        ToolDefinition {
            name: "add_text_template",
            description: "Add an animated title from a template of list_text_styles (e.g. lowerThird, bigTitle, subscribe) with your own text. It brings its style, its in and out animations and its position; change them afterwards with update_text, set_clip_animation and set_clip_property.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "template": { "type": "string", "description": "The template of list_text_styles." },
                    "content": { "type": "string", "description": "The text, in the language of the video (newlines allowed)." },
                    "startSec": { "type": "number", "minimum": 0.0 },
                    "durationSec": { "type": "number", "exclusiveMinimum": 0.0, "description": "Default: 3." }
                },
                "required": ["template", "content", "startSec"],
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
            description: "List all installed filter, adjustment, and effect packages with their effectId, kind, and parameter definitions. needsCutout marks those that follow a person, such as person-outline, person-glow and person-trail.",
            input_schema: empty_object_schema(),
        },
        ToolDefinition {
            name: "apply_effect",
            description: "Apply an installed filter, adjustment, or effect package to one or more visual clips. An effect with needsCutout (list_effects) draws around the people in a video or photo, or around the object the user cut out: the app then works out where they are, a background job of several times the clip's length, so the answer has jobId and status. Needs a model that only the user can download; the error says where.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                    "effectId": { "type": "string", "description": "Kebab-case effect id from list_effects." },
                    "mix": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                    "params": {
                        "type": "object",
                        "description": "Optional map of parameter name -> value: a number, a boolean, a colour, a choice id, a point {x, y}, or for a curve a list of points {x, y} between 0 and 1, sorted by x (an empty list is neutral; hue and luma curves are neutral at y = 0.5)."
                    },
                    "waitSec": { "type": "number", "minimum": 0.0, "maximum": 300.0, "description": "Only with needsCutout: max seconds to wait before returning status running and the jobId (default: 60)." }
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
                    "fps": { "type": "number", "enum": [23.976, 24, 25, 29.97, 30, 50, 60], "description": "Frame rate; choose that of the main footage (list_media). No clip moves." }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "get_project_metadata",
            description: "Read the YouTube texts stored in the project: title, description, hashtags (without #) and chapters (startSec, title), plus uploadText (description, chapters and hashtags as they go into YouTube's description field) and issues (what YouTube would object to).",
            input_schema: empty_object_schema(),
        },
        ToolDefinition {
            name: "set_project_metadata",
            description: "Write the YouTube title, description, hashtags and chapters into the project (one undo step). Fields you leave out keep their value; an empty string or list clears one. The user sees, edits and copies them in the export dialog. Write them from get_transcript (generate_captions first when it is empty). Do not repeat the chapters or hashtags inside the description: they are added below it. YouTube shows chapters only when there are at least 3, the first at 0, each at least 10 seconds long. Returns the same as get_project_metadata.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "maxLength": 100, "description": "Video title, at most 100 characters, without < and >." },
                    "description": { "type": "string", "maxLength": 5000, "description": "Description without chapters and hashtags; all together at most 5000 characters, without < and >." },
                    "hashtags": {
                        "type": "array",
                        "items": { "type": "string" },
                        "maxItems": 60,
                        "description": "Single words, with or without #. YouTube shows up to three by the title."
                    },
                    "chapters": {
                        "type": "array",
                        "maxItems": 100,
                        "items": {
                            "type": "object",
                            "properties": {
                                "startSec": { "type": "number", "minimum": 0.0, "description": "Timeline time in seconds; shown rounded down to a whole second." },
                                "title": { "type": "string", "maxLength": 100 }
                            },
                            "required": ["startSec", "title"],
                            "additionalProperties": false
                        },
                        "description": "The whole chapter list; replaces the one that is there."
                    }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "export_video",
            description: "Export the timeline, or the part between rangeStartSec and rangeEndSec, to an MP4 video file using Cutframe's GPU/hardware export pipeline. The picture has the project's format: for a vertical Short call set_project_format first and check it with capture_frame_at. One export runs at a time; when the answer says running, poll get_job_status before the next one. frameRateWarning in the answer says that most of the footage has a frame rate that does not suit the project, and what to do; the export is made all the same.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "outputPath": { "type": "string", "description": "Absolute path for the exported .mp4 file." },
                    "resolution": { "type": "string", "enum": ["project", "480p", "720p", "1080p", "1440p", "2160p"], "description": "Output resolution (default: project)." },
                    "codec": { "type": "string", "enum": ["h264", "hevc"], "description": "Video codec (default: h264)." },
                    "quality": { "type": "string", "enum": ["low", "recommended", "high"], "description": "Encoding quality preset (default: recommended)." },
                    "rangeStartSec": { "type": "number", "minimum": 0.0, "description": "Timeline time of the first frame to export (default: the start). Rounded to a project frame." },
                    "rangeEndSec": { "type": "number", "exclusiveMinimum": 0.0, "description": "Timeline time where the export stops, at most the project's duration (default: the end). The frame at this time is not exported." },
                    "coverAtSec": { "type": "number", "minimum": 0.0, "description": "Timeline time of the frame to embed as the file's cover picture, also outside the range (default: no cover). suggest_covers finds good ones." },
                    "overwrite": { "type": "boolean", "description": "Overwrite outputPath if it already exists (default: false)." },
                    "waitSec": { "type": "number", "minimum": 0.0, "maximum": 300.0, "description": "Max seconds to wait for export completion before returning jobId (default: 30)." }
                },
                "required": ["outputPath"],
                "additionalProperties": false
            }),
        },
        // ---- What the app works out on this computer ----
        ToolDefinition {
            name: "search_content",
            description: "Find moments in the imported videos and photos by describing what they show, in English or Polish, e.g. \"a dog on the beach\". Works on this computer, on the project's media whether or not they are on the timeline. Returns matches, best first: mediaId, and for a video startSec, endSec and bestSec in seconds of the file. The best of a poor lot are returned too, so look at bestSec with capture_media_frames before you use one. Media must have been looked through with index_content. Needs a model that only the user can download; the error says where.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "What the picture shows, in a few words. Not what is said." },
                    "maxResults": { "type": "integer", "minimum": 1, "maximum": 60, "description": "How many at most (default: 20)." }
                },
                "required": ["query"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "index_content",
            description: "Look through all imported videos and photos that search_content cannot search yet (a background job; what is done is kept, also for other projects). It pauses while the user plays, edits or exports. Returns status and how many files are searchable, pending and skipped (missing or unreadable). Nothing in the project changes.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "waitSec": wait_schema()
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "auto_adjust",
            description: "Auto enhance: measure each clip's own picture and set its white balance, exposure, contrast, levels and vibrance, as one undo step for all clips. It changes the values of the adjust effect that it sets and keeps the others. Videos, photos and freeze frames only; the rest is in skipped. Returns the new values. Check the result with capture_frame_at.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": clip_ids_schema()
                },
                "required": ["clipIds"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "suggest_covers",
            description: "Look for frames of the finished video that would make a good cover (sharp, well lit, a face if there is one), spread over the timeline or a range of it. A background job; nothing is edited. result.covers has up to 3, best first: atSec on the timeline and hasFace. Look at them with capture_frame_at and give the chosen one to export_video as coverAtSec.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "rangeStartSec": { "type": "number", "minimum": 0.0, "description": "Start of the part to look at (default: the start)." },
                    "rangeEndSec": { "type": "number", "exclusiveMinimum": 0.0, "description": "End of the part to look at (default: the end)." },
                    "waitSec": wait_schema()
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "remove_background",
            description: "Cut the people out of video or photo clips and make the rest transparent, so that what lies on the tracks below shows; or switch that off again with enabled false. One undo step. A clip whose subject the user set to an object keeps it. The app then works out the cutout, a background job of 4 to 5 times the clip's length: until it is done the whole picture shows and an export is refused. Calling it again changes nothing and only prepares what is missing. Needs a model that only the user can download; the error says where.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": clip_ids_schema(),
                    "enabled": { "type": "boolean", "description": "false shows the background again (default: true)." },
                    "waitSec": wait_schema()
                },
                "required": ["clipIds"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "prepare_cutouts",
            description: "Work out the cutouts that are missing or outdated (cutout.state in get_project_summary), for example after a clip was trimmed longer, a job was cancelled, or a tool answered waiting. A background job; the project does not change, and what is finished is kept.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": { "type": "array", "items": { "type": "string" }, "description": "Clips with a removed background or an effect with needsCutout (default: all of them)." },
                    "waitSec": wait_schema()
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "track_object",
            description: "Follow an object through a video clip, in both directions from the frame at atSec, as the first step of remove_object. Give a box that fits it closely, as fractions of the upright SOURCE picture, 0..1 from its top left corner. Read it from capture_media_frames at the clip's source time, not from capture_frame_at, where the clip may be scaled, cropped or moved. A background job; then one undo step that does not change the picture. result has the regionId and the timeline seconds where it was found, or failure with what to try.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipId": { "type": "string" },
                    "atSec": { "type": "number", "minimum": 0.0, "description": "Timeline time of a frame inside the clip where the object is sharp and fully visible." },
                    "centerX": { "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "Middle of the box, 0 = left edge, 1 = right edge." },
                    "centerY": { "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "Middle of the box, 0 = top edge, 1 = bottom edge." },
                    "width": { "type": "number", "minimum": 0.02, "maximum": 1.0, "description": "Width of the box as a part of the picture's width." },
                    "height": { "type": "number", "minimum": 0.02, "maximum": 1.0, "description": "Height of the box as a part of the picture's height." },
                    "waitSec": wait_schema()
                },
                "required": ["clipId", "atSec", "centerX", "centerY", "width", "height"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "remove_object",
            description: "Take a tracked object out of a video clip and fill its place with the background, which comes from other frames where it is visible and is made up elsewhere. Best for small things that move against the background. A background job; the video changes when it is done, as one undo step, and a cancelled job changes nothing. result.madeUp is the part (0..1) that no frame shows: look at the result when it is high. An object that restore_object brought back is removed again at once when no margin is given.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipId": { "type": "string" },
                    "regionId": { "type": "string", "description": "From track_object, or trackedObjects of the clip in get_project_summary." },
                    "margin": { "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "How much larger than the box the replaced area is on every side, as a part of the box (default: 0.1). Use more when an edge or a shadow stays." },
                    "waitSec": wait_schema()
                },
                "required": ["clipId", "regionId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "restore_object",
            description: "Show an object again that remove_object took out of a clip (one undo step). The work is kept, so remove_object can take it out again at once.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipId": { "type": "string" },
                    "regionId": { "type": "string" }
                },
                "required": ["clipId", "regionId"],
                "additionalProperties": false
            }),
        },
        // ---- Sound ----
        ToolDefinition {
            name: "detect_beats",
            description: "Find the beats of a music clip on the timeline and mark them on it (a background job, then one undo step that does not change the sound; beats it had are replaced). One steady tempo per clip. result has beatCount, bpm and beatsSec, the beats in timeline seconds; beatCount 0 means there is no steady beat and nothing changed. Fast songs often get every second beat.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipId": { "type": "string", "description": "A clip with sound, at most 60 minutes long." },
                    "waitSec": wait_schema()
                },
                "required": ["clipId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "get_beats",
            description: "Read the beats that are marked on a clip, found by detect_beats or tapped by the user, without a new analysis: beatCount, bpm and beatsSec in timeline seconds, where they are now. Use it to place titles, effects or cuts of your own on a beat.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipId": { "type": "string" },
                    "startSec": { "type": "number", "minimum": 0.0, "description": "List only beats from this timeline time on." },
                    "endSec": { "type": "number", "minimum": 0.0, "description": "List only beats up to this timeline time." }
                },
                "required": ["clipId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "clear_beats",
            description: "Remove the beat marks of a clip (one undo step). The sound and cuts made on them stay.",
            input_schema: json!({
                "type": "object",
                "properties": { "clipId": { "type": "string" } },
                "required": ["clipId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "cut_to_beats",
            description: "Cut the clips of the main track to the beats of the music, as one undo step; every cut is within a frame of its beat. shorten cuts the end of each clip so that the next one starts on a beat, and closes up: the video gets shorter, the music stays. split cuts the clips at the beats and moves nothing, so that you can delete or swap the pieces. Returns cuts (how many are on a beat now), tooShort (clips that reach no beat; they keep their length) and the new durationSec. Call detect_beats first.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "musicClipId": { "type": "string", "description": "The clip with the beats. All beats of its track count, so a song in several pieces works." },
                    "mode": { "type": "string", "enum": ["shorten", "split"], "description": "shorten needs the music on an audio track of its own." },
                    "every": { "type": "integer", "minimum": 1, "maximum": 16, "description": "Beats from one cut to the next (default: 4, one bar of most songs)." },
                    "firstBeat": { "type": "integer", "minimum": 1, "maximum": 16, "description": "The beat to count from, 1 to every (default: 1). Use it when the bars start on another beat." }
                },
                "required": ["musicClipId", "mode"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "measure_loudness",
            description: "Measure how loud the whole finished video is, as the export mixes it (a background job; nothing changes). result has integratedLufs (YouTube plays at -14), truePeakDb (the loudest peak; above -1 it may distort) and loudnessRangeLu. Use it to check a mix, which you cannot hear.",
            input_schema: json!({
                "type": "object",
                "properties": { "waitSec": wait_schema() },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "normalize_loudness",
            description: "Bring the whole video to a loudness with the master volume, or with clipIds each of these clips on its own with its clip volume (for example voices recorded at different levels). A background job, then one undo step. For the whole video result has the integratedLufs that was reached, measured again; for clips it has changed, skipped (silent) and limited (at the highest volume). Level single clips and mix first, the whole video last.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "targetLufs": { "type": "number", "minimum": -40.0, "maximum": -5.0, "description": "-14 for YouTube (default), -16 for podcasts, -23 for broadcast." },
                    "clipIds": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Clips with sound (default: the whole video)." },
                    "waitSec": wait_schema()
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "reduce_noise",
            description: "Turn down steady background noise (hiss, hum, a fan) in clips. It learns the noise from the quietest passages of each clip, a background job, then one undo step. Noise that changes, such as passing cars, stays. result has changed and skipped clips (those without a pause to learn from).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": clip_ids_schema(),
                    "strength": { "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "0 turns it off. Default: what the clip has already, else 0.5. Near 1 a voice can sound hollow." },
                    "waitSec": wait_schema()
                },
                "required": ["clipIds"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "enhance_voice",
            description: "Make speech in clips clearer: less rumble and mud, more presence, an evener level (one undo step). For clips where somebody speaks, not for music.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": clip_ids_schema(),
                    "strength": { "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "0 turns it off (default: 0.5)." }
                },
                "required": ["clipIds"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "set_track_audio",
            description: "Set the mixer strip of a video or audio track: volume, pan, equalizer, compressor and ducking (music that gets quieter by itself while somebody speaks). One undo step; what is not given stays. For music under a voice put the music on a track of its own and give that track ducking duck. Returns all settings of the track; get_project_summary has those that differ from the default as audio. Mute a track with set_track_flag.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "trackId": { "type": "string" },
                    "volume": { "type": "number", "minimum": 0.0, "maximum": 4.0, "description": "Linear gain of the whole track, on top of the clip volumes (1 = unchanged, 0.5 = 6 dB quieter)." },
                    "pan": { "type": "number", "minimum": -1.0, "maximum": 1.0, "description": "-1 = left, 0 = middle, 1 = right." },
                    "equalizer": { "type": "string", "enum": ["flat", "voice", "warm", "bright", "bass", "underVoice"], "description": "flat = off; voice = clearer speech; underVoice = music that leaves room for a voice." },
                    "compressor": { "type": "string", "enum": ["off", "voice", "strong", "music", "limiter"], "description": "Evens out loud and quiet parts." },
                    "ducking": { "type": "string", "enum": ["duck", "trigger", "ignore"], "description": "duck = this track gets quieter while others speak (music); trigger = its sound turns ducked tracks down (the default of every track); ignore = neither (sound effects, room noise)." },
                    "duckAmountDb": { "type": "number", "minimum": 0.0, "maximum": 40.0, "description": "How much quieter a ducked track gets (default: 14)." },
                    "duckThresholdDb": { "type": "number", "minimum": -60.0, "maximum": 0.0, "description": "Level of the other tracks that counts as speech (default: -40). Lower it when quiet speech does not turn the music down." },
                    "duckAttackSec": { "type": "number", "minimum": 0.005, "maximum": 2.0, "description": "Time to get quieter (default: 0.12)." },
                    "duckReleaseSec": { "type": "number", "minimum": 0.05, "maximum": 5.0, "description": "Time to come back after the speech (default: 0.7)." }
                },
                "required": ["trackId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "set_master_audio",
            description: "Set the master volume and limiter of the whole video (one undo step). To reach a loudness use normalize_loudness, which finds the volume by measuring. get_project_summary has them as masterAudio when they differ from volume 1 with the limiter on.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "volume": { "type": "number", "minimum": 0.0, "maximum": 4.0, "description": "Linear gain of the whole mix (1 = unchanged)." },
                    "limiter": { "type": "boolean", "description": "Keeps peaks below -1 dB so that nothing distorts; leave it on." }
                },
                "additionalProperties": false
            }),
        },
        // ---- Timeline markers ----
        ToolDefinition {
            name: "list_markers",
            description: "List the markers on the timeline ruler in time order: markerId, atSec, label and color. Markers inside clips are not listed; get_beats has the beats of a clip.",
            input_schema: empty_object_schema(),
        },
        ToolDefinition {
            name: "add_markers",
            description: "Add markers to the timeline ruler (all of them are one undo step), for example at the start and end of each moment worth a Short. The user sees them on the ruler and in the markers panel; they do not change the video, and do not move when the cut changes. Returns the new markers.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "markers": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "atSec": { "type": "number", "minimum": 0.0, "description": "Timeline time, at most the project's duration; rounded to a project frame." },
                                "label": { "type": "string", "description": "A short name; an empty one shows the time." },
                                "color": { "type": "string", "description": "Hex colour like #22C55E (default: amber)." }
                            },
                            "required": ["atSec", "label"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["markers"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "clear_markers",
            description: "Remove markers from the timeline ruler (one undo step): those in markerIds, or all of them without it. Name the ones you added, so that the user's own markers stay.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "markerIds": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Ids from add_markers or list_markers (default: every timeline marker)." }
                },
                "additionalProperties": false
            }),
        },
        // ---- Transform, keyframes and clip animations ----
        ToolDefinition {
            name: "set_clip_property",
            description: "Set the transform, opacity, crop or volume of one or more clips (one undo step). Without atSec the value holds for the whole clip. With atSec it becomes a keyframe at that timeline time, created when missing, so two calls with different atSec make a move, zoom or fade. Returns the clips' transform and keyframes.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": clip_ids_schema(),
                    "positionX": { "type": "number", "minimum": -100.0, "maximum": 100.0, "description": "Offset of the clip's centre from the canvas centre in canvas widths (0 = centred, 0.5 = centre on the right edge)." },
                    "positionY": { "type": "number", "minimum": -100.0, "maximum": 100.0, "description": "Offset of the clip's centre from the canvas centre in canvas heights (0 = centred, 0.5 = centre on the bottom edge)." },
                    "scale": { "type": "number", "minimum": 0.01, "maximum": 100.0, "description": "Uniform size factor (1 = as fitted to the canvas, 1.2 = 20% larger). Excludes scaleX and scaleY." },
                    "scaleX": { "type": "number", "minimum": 0.01, "maximum": 100.0 },
                    "scaleY": { "type": "number", "minimum": 0.01, "maximum": 100.0 },
                    "rotation": { "type": "number", "minimum": -36000.0, "maximum": 36000.0, "description": "Degrees, clockwise." },
                    "opacity": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                    "cropLeft": { "type": "number", "minimum": 0.0, "maximum": 0.99, "description": "Part of the picture's width cut off on the left (0.1 = 10%). The other crop values work the same way." },
                    "cropTop": { "type": "number", "minimum": 0.0, "maximum": 0.99 },
                    "cropRight": { "type": "number", "minimum": 0.0, "maximum": 0.99 },
                    "cropBottom": { "type": "number", "minimum": 0.0, "maximum": 0.99 },
                    "volume": { "type": "number", "minimum": 0.0, "maximum": 4.0, "description": "Linear gain (1 = unchanged); use it with atSec for volume keyframes." },
                    "atSec": { "type": "number", "minimum": 0.0, "description": "Timeline time of the keyframe, inside every listed clip; rounded to a project frame. Required when the property already has keyframes." },
                    "easing": easing_schema("Curve from this keyframe to the next one. Without it a new keyframe takes the curve of the keyframe before it (linear when there is none). Needs atSec.")
                },
                "required": ["clipIds"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "toggle_keyframe",
            description: "The keyframe diamond: for each clip and property, add a keyframe at atSec holding the value shown there, or remove the one that is there. Use it to pin a value before or after a move.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": clip_ids_schema(),
                    "properties": properties_schema(),
                    "atSec": { "type": "number", "minimum": 0.0, "description": "Timeline time, inside every listed clip." }
                },
                "required": ["clipIds", "properties", "atSec"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "remove_keyframes",
            description: "Delete the keyframes of the given properties at atSec. A property that loses its last keyframe keeps that value for the whole clip.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": clip_ids_schema(),
                    "properties": properties_schema(),
                    "atSec": { "type": "number", "minimum": 0.0, "description": "Timeline time of the keyframes, as listed in get_project_summary." }
                },
                "required": ["clipIds", "properties", "atSec"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "clear_animation",
            description: "Drop every keyframe of the given properties (default: all of them); each keeps the value it has at atSec for the whole clip. Does not touch in/out/combo animations.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": clip_ids_schema(),
                    "properties": properties_schema(),
                    "atSec": { "type": "number", "minimum": 0.0, "description": "Timeline time whose value stays (default: current playhead)." }
                },
                "required": ["clipIds"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "set_keyframe_easing",
            description: "Set the curve from a keyframe to the next one, for the keyframes at atSec or for all keyframes of the given properties.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": clip_ids_schema(),
                    "properties": properties_schema(),
                    "atSec": { "type": "number", "minimum": 0.0, "description": "Timeline time of the keyframes (default: every keyframe)." },
                    "easing": easing_schema("The curve.")
                },
                "required": ["clipIds", "properties", "easing"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "list_animations",
            description: "List the installed clip animations (fade, slide, zoom, text reveals...) with their effectId, the slots they fill (in, out, combo) and default durations.",
            input_schema: empty_object_schema(),
        },
        ToolDefinition {
            name: "set_clip_animation",
            description: "Set or clear the in, out or combo animation of one or more visual clips. A combo replaces in and out, and the other way round.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": clip_ids_schema(),
                    "slot": slot_schema(),
                    "effectId": { "type": ["string", "null"], "description": "Animation id from list_animations that fills this slot; null clears the slot." },
                    "durationSec": { "type": "number", "exclusiveMinimum": 0.0, "description": "Length of the animation (default: the package's default)." }
                },
                "required": ["clipIds", "slot", "effectId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "set_clip_animation_duration",
            description: "Change the length of an in, out or combo animation that is already set.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": clip_ids_schema(),
                    "slot": slot_schema(),
                    "durationSec": { "type": "number", "exclusiveMinimum": 0.0 }
                },
                "required": ["clipIds", "slot", "durationSec"],
                "additionalProperties": false
            }),
        },
        // ---- Transitions ----
        ToolDefinition {
            name: "list_transitions",
            description: "List the installed transitions with their effectId, default duration and parameters (type, default, range or options).",
            input_schema: empty_object_schema(),
        },
        ToolDefinition {
            name: "set_transition",
            description: "Put a transition on the cut after each listed clip, replace it, or remove it. Clips without another clip starting exactly at their end are skipped; the answer lists applied and skipped clips. The duration is shortened when the clips are too short for it.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "The clips before the cuts." },
                    "effectId": { "type": ["string", "null"], "description": "Transition id from list_transitions; null removes the transitions." },
                    "durationSec": { "type": "number", "exclusiveMinimum": 0.0, "description": "Whole length, centred on the cut (default: the replaced transition's, else the package's default)." },
                    "params": { "type": "object", "description": "Optional map of parameter id -> value (see list_transitions); replaces the current parameters." }
                },
                "required": ["clipIds", "effectId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "set_transition_duration",
            description: "Change the length of the transition after a clip (shortened when the clips are too short for it).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipId": { "type": "string", "description": "The clip before the cut." },
                    "durationSec": { "type": "number", "exclusiveMinimum": 0.0 }
                },
                "required": ["clipId", "durationSec"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "set_transition_param",
            description: "Set one parameter of the transition after a clip.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipId": { "type": "string", "description": "The clip before the cut." },
                    "param": { "type": "string", "description": "Parameter id from list_transitions." },
                    "value": {
                        "type": ["number", "boolean", "string", "object"],
                        "description": "A number, a boolean, a colour like #RRGGBB, an option id or a point {x, y}, as the parameter's type says."
                    }
                },
                "required": ["clipId", "param", "value"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "apply_transition_to_all_cuts",
            description: "Put the same transition on every cut of a track in one undo step, or remove all of them.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "trackId": { "type": "string", "description": "A video track (default: the main track)." },
                    "effectId": { "type": ["string", "null"], "description": "Transition id from list_transitions; null removes the transitions." },
                    "durationSec": { "type": "number", "exclusiveMinimum": 0.0, "description": "Whole length, centred on each cut." },
                    "params": { "type": "object", "description": "Optional map of parameter id -> value (see list_transitions)." }
                },
                "required": ["effectId"],
                "additionalProperties": false
            }),
        },
        // ---- Tracks, shapes, colour cards, adjustment layers, media bin ----
        ToolDefinition {
            name: "add_track",
            description: "Add an empty track. Tracks are listed top to bottom: video, text and adjustment tracks go above the main track, audio tracks below it. Caption tracks come from generate_captions and import_subtitles.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["video", "audio", "text", "adjustment"] },
                    "index": { "type": "integer", "minimum": 0, "description": "Position from the top (0), moved into the section that fits the kind (default: the bottom of that section)." }
                },
                "required": ["kind"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "remove_track",
            description: "Remove a track together with every clip on it (undoable). The main track cannot be removed.",
            input_schema: json!({
                "type": "object",
                "properties": { "trackId": { "type": "string" } },
                "required": ["trackId"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "move_track",
            description: "Move a track to another position from the top, inside its section (overlays above the main track, audio below it). Higher tracks draw over lower ones.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "trackId": { "type": "string" },
                    "index": { "type": "integer", "minimum": 0, "description": "The position it has afterwards (top = 0)." }
                },
                "required": ["trackId", "index"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "set_track_flag",
            description: "Mute (no sound), hide (no picture) or lock (no edits) a track, or turn that off again.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "trackId": { "type": "string" },
                    "flag": { "type": "string", "enum": ["muted", "hidden", "locked"] },
                    "value": { "type": "boolean" }
                },
                "required": ["trackId", "flag", "value"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "add_shape",
            description: "Add a vector shape clip (white fill by default) over the video. Without trackId it goes on the topmost overlay track that is free there, or on a new one.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "shape": { "type": "string", "enum": ["rectangle", "ellipse", "arrow", "line"], "description": "An ellipse with equal width and height (the default) is a circle; an arrow points right (rotate it with set_clip_property)." },
                    "startSec": { "type": "number", "minimum": 0.0 },
                    "durationSec": { "type": "number", "exclusiveMinimum": 0.0, "description": "Default: 5." },
                    "trackId": { "type": "string", "description": "A video track to put it on." },
                    "positionX": { "type": "number", "minimum": -100.0, "maximum": 100.0, "description": "Offset from the canvas centre in canvas widths (-0.5 left edge .. 0.5 right edge)." },
                    "positionY": { "type": "number", "minimum": -100.0, "maximum": 100.0, "description": "Offset from the canvas centre in canvas heights (-0.5 top edge .. 0.5 bottom edge)." },
                    "width": { "type": "number", "minimum": 0.001, "maximum": 4.0, "description": "In canvas widths." },
                    "height": { "type": "number", "minimum": 0.001, "maximum": 4.0, "description": "Also in canvas widths, so equal width and height make a square." },
                    "cornerRadius": { "type": "number", "minimum": 0.0, "maximum": 0.5, "description": "Rectangles: fraction of the shorter side." },
                    "fill": { "type": ["string", "null"], "description": "Hex colour like #FFCC00 or #RRGGBBAA; null for no fill (then give strokeColor)." },
                    "strokeColor": { "type": ["string", "null"], "description": "Outline colour; null for no outline (default)." },
                    "strokeWidth": { "type": "number", "minimum": 0.0005, "maximum": 0.25, "description": "Outline width in canvas widths (default: 0.005)." }
                },
                "required": ["shape", "startSec"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "update_shape_style",
            description: "Change the size, corners, fill or outline of shape clips; fields left out stay as they are.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clipIds": clip_ids_schema(),
                    "width": { "type": "number", "minimum": 0.001, "maximum": 4.0, "description": "In canvas widths." },
                    "height": { "type": "number", "minimum": 0.001, "maximum": 4.0, "description": "In canvas widths." },
                    "cornerRadius": { "type": "number", "minimum": 0.0, "maximum": 0.5 },
                    "fill": { "type": ["string", "null"], "description": "Hex colour; null for no fill." },
                    "strokeColor": { "type": ["string", "null"], "description": "Outline colour; null for no outline." },
                    "strokeWidth": { "type": "number", "minimum": 0.0005, "maximum": 0.25, "description": "In canvas widths." }
                },
                "required": ["clipIds"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "add_color_clip",
            description: "Add a colour card: a clip that fills the canvas with one colour, e.g. behind a title or as an intro.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "color": { "type": "string", "description": "Hex colour like #101010." },
                    "durationSec": { "type": "number", "exclusiveMinimum": 0.0, "description": "Default: 5." },
                    "placement": {
                        "type": "string",
                        "enum": ["append", "insert", "overlay", "drop"],
                        "description": "append: end of the main track (default); insert: into the main track at the cut nearest atSec, later clips move; overlay: a free track above the video; drop: on trackId."
                    },
                    "atSec": { "type": "number", "minimum": 0.0, "description": "Timeline start in seconds (required for insert, overlay, drop)." },
                    "trackId": { "type": "string", "description": "Target video track for drop placement." }
                },
                "required": ["color"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "add_adjustment_layer",
            description: "Add an adjustment layer: one filter, adjustment or effect over everything below it for its time range. Add more effects to it with apply_effect.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "effectId": { "type": "string", "description": "Effect id from list_effects." },
                    "startSec": { "type": "number", "minimum": 0.0 },
                    "durationSec": { "type": "number", "exclusiveMinimum": 0.0, "description": "Default: 5." },
                    "trackId": { "type": "string", "description": "An adjustment track (default: a new one on top)." },
                    "mix": { "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "Intensity, for packages that have one." },
                    "params": { "type": "object", "description": "Optional map of parameter id -> value, as in apply_effect." }
                },
                "required": ["effectId", "startSec"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "remove_media",
            description: "Remove media items from the project's media bin, e.g. a wrong import (the files on disk stay). Refused while clips use them.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "mediaIds": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Ids from list_media." }
                },
                "required": ["mediaIds"],
                "additionalProperties": false
            }),
        },
        // ---- Project files and subtitles ----
        ToolDefinition {
            name: "save_project",
            description: "Save the project to its file. Fails when it has none yet: use save_project_as.",
            input_schema: empty_object_schema(),
        },
        ToolDefinition {
            name: "save_project_as",
            description: "Save the project to a new .cutframe file, which becomes the project's file.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Absolute path; .cutframe is added when it has no extension." },
                    "overwrite": { "type": "boolean", "description": "Replace another existing file (default: false)." }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "open_project",
            description: "Open a .cutframe project file in place of the open project; this clears the undo history. Refused while the open project has unsaved changes.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Absolute path of the project file." },
                    "discardUnsaved": { "type": "boolean", "description": "Lose the open project's unsaved changes (default: false). Only when the user agreed." }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "new_project",
            description: "Start an empty project in place of the open one; this clears the undo history. Refused while the open project has unsaved changes.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Project name." },
                    "preset": { "type": "string", "enum": ["16:9", "9:16", "1:1", "4:5"], "description": "Canvas preset (default: 16:9 at 1920x1080)." },
                    "width": { "type": "integer", "minimum": 16, "maximum": 7680 },
                    "height": { "type": "integer", "minimum": 16, "maximum": 4320 },
                    "fps": { "type": "number", "enum": [23.976, 24, 25, 29.97, 30, 50, 60], "description": "Default: 30, or the rate of the first video added." },
                    "discardUnsaved": { "type": "boolean", "description": "Lose the open project's unsaved changes (default: false). Only when the user agreed." }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "import_subtitles",
            description: "Import a subtitle file (.srt, .ass, .ssa or .lrc) as a new caption track. Give a preset for a finished look, e.g. caption:clean. The style in an .ass file wins over the style arguments, except for highlight.",
            input_schema: with_text_style(
                json!({
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Absolute path of the subtitle file." },
                        "positionY": { "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "Vertical position 0=top..1=bottom (default: 0.85)." }
                    },
                    "required": ["path"],
                    "additionalProperties": false
                }),
                Highlight::Yes,
            ),
        },
        ToolDefinition {
            name: "export_subtitles",
            description: "Write a caption track to a .srt file (with times) or a .txt file (text only).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Absolute path of the file to write." },
                    "trackId": { "type": "string", "description": "The caption track (required when there are several)." },
                    "format": { "type": "string", "enum": ["srt", "txt"], "description": "Default: the path's extension." },
                    "overwrite": { "type": "boolean", "description": "Replace an existing file (default: false)." }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
        },
    ]
}

/// `clipIds` of the tools that edit several clips at once.
fn clip_ids_schema() -> Value {
    json!({ "type": "array", "items": { "type": "string" }, "minItems": 1 })
}

/// `waitSec` of the tools that start a job.
fn wait_schema() -> Value {
    json!({ "type": "number", "minimum": 0.0, "maximum": 300.0, "description": "Max seconds to wait before returning status running and the jobId (default: 60)." })
}

/// Whether a tool takes the karaoke highlight: it needs clips with word times.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Highlight {
    Yes,
    No,
}

/// `schema` with the style arguments of texts (design `mcp-server.md` §6.8), the same in every tool.
fn with_text_style(mut schema: Value, highlight: Highlight) -> Value {
    if let Some(properties) = schema["properties"].as_object_mut() {
        let style = text_style_properties()
            .into_iter()
            .filter(|(key, _)| highlight == Highlight::Yes || key != "highlight");
        properties.extend(style);
    }
    schema
}

fn text_style_properties() -> Map<String, Value> {
    let color = |description: &str| json!({ "type": "string", "description": description });
    let em = |maximum: f64, description: &str| json!({ "type": "number", "minimum": 0.0, "maximum": maximum, "description": description });
    let angle = |description: &str| json!({ "type": "number", "minimum": -180.0, "maximum": 180.0, "description": description });
    let switch = |description: &str, properties: Value| {
        json!({
            "type": ["object", "null"],
            "description": format!("{description} An object switches it on and changes only the values it has ({{}} just switches it on); null switches it off."),
            "properties": properties,
            "additionalProperties": false
        })
    };
    let style = json!({
        "preset": { "type": "string", "description": "A preset of list_text_styles (e.g. neon, caption:clean, or the id of an own style) as the base; the other style arguments change it." },
        "fontFamily": { "type": "string", "description": "A family of list_fonts, any letter case. One that is not installed is an error that names similar ones." },
        "fontWeight": { "type": "integer", "minimum": 100, "maximum": 900, "description": "400 regular, 700 bold. A weight the family does not have is drawn with its nearest one, made bolder from 600 up." },
        "italic": { "type": "boolean" },
        "underline": { "type": "boolean" },
        "fontSize": { "type": "number", "minimum": 8.0, "description": "In pixels of the project canvas (a default title is 86 on a canvas 1080 high)." },
        "color": color("Colour of the letters like #FFFFFF, or #RRGGBBAA where AA is the opacity (FF solid, 80 half). Without gradient it is a solid fill and takes a gradient away."),
        "gradient": switch("Fill from color to another colour.", json!({
            "to": color("The colour at the end."),
            "angle": angle("Degrees: 0 left to right, 90 top to bottom (default).")
        })),
        "case": { "type": "string", "enum": ["asTyped", "upper", "lower", "title"], "description": "How the letters are shown; the text itself stays as it is." },
        "align": { "type": "string", "enum": ["left", "center", "right"], "description": "Of the lines inside the text block." },
        "letterSpacing": { "type": "number", "minimum": -0.2, "maximum": 1.0, "description": "Extra space between letters in em, i.e. multiples of the font size (default: 0)." },
        "lineSpacing": { "type": "number", "minimum": 0.5, "maximum": 3.0, "description": "Line height as a multiple of the font size (default: 1.2)." },
        "wrapWidth": { "type": ["number", "null"], "minimum": 0.05, "maximum": 2.0, "description": "Lines longer than this are wrapped, in canvas widths (default: 0.9); null never wraps." },
        "outline": switch("Outline around the letters.", json!({
            "color": color("Default: black. #RRGGBBAA sets the opacity."),
            "width": em(0.3, "In em (default: 0.08).")
        })),
        "shadow": switch("Drop shadow of the letters.", json!({
            "color": color("The opacity is AA of #RRGGBBAA (default: #00000099)."),
            "blur": em(0.5, "In em; 0 is a hard edge (default: 0.06)."),
            "distance": em(0.5, "In em (default: 0.06)."),
            "angle": angle("Direction in degrees: 0 right, 90 down (default: 45).")
        })),
        "background": switch("Box behind the whole text, which follows its size.", json!({
            "color": color("The opacity is AA of #RRGGBBAA (default: #000000B3)."),
            "padding": em(1.0, "Space around the text in em (default: 0.25)."),
            "cornerRadius": em(1.0, "In em (default: 0.2).")
        })),
        "glow": switch("Soft halo around the letters.", json!({
            "color": color("The strength is AA of #RRGGBBAA (default: #FFFFFFCC)."),
            "radius": { "type": "number", "minimum": 0.01, "maximum": 1.0, "description": "In em (default: 0.3)." }
        })),
        "highlight": switch("Karaoke: the word that is being spoken stands out. Works on captions with word times (generate_captions, or an .ass file with them).", json!({
            "color": color("Colour of the spoken word (default: #FFD400)."),
            "boxColor": { "type": ["string", "null"], "description": "A box of this colour behind the spoken word; null for no box (default)." }
        })),
        "curve": { "type": "number", "minimum": -1.0, "maximum": 1.0, "description": "Bends the lines: 0 straight (default), positive arches up, negative down; 1 is half a circle." }
    });
    match style {
        Value::Object(properties) => properties,
        _ => Map::new(),
    }
}

/// `positionX` and `positionY` of a title. The caption tools count from the top instead.
fn title_position_schema(axis: &str, from: &str, to: &str) -> Value {
    json!({
        "type": "number",
        "minimum": -0.5,
        "maximum": 0.5,
        "description": format!("Normalized {axis} offset of the text's centre from the canvas centre (-0.5 {from} edge .. 0 centre .. 0.5 {to} edge).")
    })
}

/// A part of a text as `[first, last]`.
fn part_range_schema(description: &str) -> Value {
    json!({
        "type": "array",
        "items": { "type": "integer", "minimum": 1 },
        "minItems": 2,
        "maxItems": 2,
        "description": description
    })
}

/// The animatable clip properties.
fn properties_schema() -> Value {
    json!({
        "type": "array",
        "items": {
            "type": "string",
            "enum": ["position", "scale", "rotation", "opacity", "crop", "volume"]
        },
        "minItems": 1,
        "description": "Clips without a property (e.g. volume on a silent clip) are skipped for it."
    })
}

fn slot_schema() -> Value {
    json!({
        "type": "string",
        "enum": ["in", "out", "combo"],
        "description": "in: at the clip's start; out: at its end; combo: over the whole clip."
    })
}

fn easing_schema(purpose: &str) -> Value {
    json!({
        "description": format!("{purpose} A name, or a custom curve like CSS cubic-bezier: {{\"bezier\": {{\"x1\", \"y1\", \"x2\", \"y2\"}}}} with x in 0..=1 and y in -1..=2."),
        "anyOf": [
            { "type": "string", "enum": ["linear", "easeIn", "easeOut", "easeInOut", "hold"] },
            {
                "type": "object",
                "properties": {
                    "bezier": {
                        "type": "object",
                        "properties": {
                            "x1": { "type": "number" },
                            "y1": { "type": "number" },
                            "x2": { "type": "number" },
                            "y2": { "type": "number" }
                        },
                        "required": ["x1", "y1", "x2", "y2"],
                        "additionalProperties": false
                    }
                },
                "required": ["bezier"],
                "additionalProperties": false
            }
        ]
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// Every object of `schema`, however deep, is closed and has types and existing required keys.
    /// The values of effect parameters are open.
    fn check_closed(schema: &Value, at: &str) {
        let kind = &schema["type"];
        assert!(
            kind.is_string() || kind.is_array() || schema.get("anyOf").is_some(),
            "{at} has no type"
        );
        for option in schema["anyOf"].as_array().into_iter().flatten() {
            check_closed(option, at);
        }
        if let Some(items) = schema.get("items") {
            check_closed(items, &format!("{at}[]"));
        }
        let object = kind == "object"
            || kind
                .as_array()
                .is_some_and(|k| k.contains(&"object".into()));
        if !object || at.ends_with(".params") || at == "set_transition_param.value" {
            return;
        }
        assert_eq!(schema["additionalProperties"], false, "{at}");
        let properties = schema["properties"].as_object().unwrap();
        for (key, property) in properties {
            check_closed(property, &format!("{at}.{key}"));
        }
        for key in schema["required"].as_array().into_iter().flatten() {
            assert!(
                properties.contains_key(key.as_str().unwrap()),
                "{at}: {key} is required but not described"
            );
        }
    }

    #[test]
    fn every_schema_is_a_closed_object_whose_required_keys_exist() {
        let mut names = HashSet::new();
        for tool in all_tools() {
            assert!(names.insert(tool.name), "{} is listed twice", tool.name);
            assert!(!tool.description.is_empty(), "{}", tool.name);
            assert_eq!(tool.input_schema["type"], "object", "{}", tool.name);
            check_closed(&tool.input_schema, tool.name);
        }
    }

    #[test]
    fn the_style_arguments_are_the_same_in_every_text_tool() {
        let style = text_style_properties();
        assert_eq!(style.len(), 19);
        for name in [
            "add_text",
            "update_text",
            "generate_captions",
            "import_subtitles",
        ] {
            let tool = all_tools().into_iter().find(|t| t.name == name).unwrap();
            for (key, schema) in &style {
                let given = tool.input_schema["properties"].get(key);
                if name == "add_text" && key == "highlight" {
                    assert_eq!(given, None);
                } else {
                    assert_eq!(given, Some(schema), "{name}: {key}");
                }
            }
        }
    }
}
