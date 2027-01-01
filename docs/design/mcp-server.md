# MCP Server & Local AI Connector

- **Status:** Implemented (2026-12-11), tasks `0900` and `0910`; extended to a whole edit (2026-12-27), task `0920`, and to the YouTube texts (2026-12-29), task `0990` (§6.3), and to picking and exporting moments (2026-12-31), task `1000` (§6.4), and to the local AI tools (2027-01-01), task `1005` (§6.7). Fonts, text styles and templates followed with task `1006` (§6.8, 2027-01-01). Deviations from the proposal are marked **Implemented** below.
- **Scope:** Local Model Context Protocol (MCP) server and authenticated app bridge enabling any MCP-compatible host (**Claude Desktop** on Claude Pro, **Claude Code**, **OpenAI Codex**, **Antigravity**, etc.) to inspect and edit the open Cutframe project live with full undo/redo.

---

## 1. Pattern & Principle Selection (`software-design-excellence`)

Evaluated before diagramming, with YAGNI/KISS as the tie-breaker:

| Candidate | Verdict | Why |
|---|---|---|
| **Adapter** (MCP ↔ `app-core` / `AppState`) | **adopted** | Translates LLM-friendly units (seconds, readable summaries, JPEG/PNG frames) to Cutframe's `i64` flicks and `Command` types at a single boundary. |
| **Facade** (`get_project_summary`) | **adopted** | Prevents dumping raw internal `Project` structs and huge flick integers into the LLM context window. |
| **Command** (existing `app_core::Command` + `Batch`) | **reused** | Every mutating MCP tool dispatches through `AppState` commands so UI updates via `project-changed` and `Ctrl+Z` undo works automatically (ADR-0006). |
| **Proxy / Bridge** (`cutframe-mcp` stdio ↔ GUI) | **adopted** | MCP hosts spawn a `stdio` child process; a thin `cutframe-mcp` process forwards JSON-RPC tool calls to the running Cutframe GUI over an authenticated local IPC pipe/socket. |
| **Embedded LLM / OAuth client** | **rejected** | Violates YAGNI and Anthropic ToS for Claude Pro; MCP lets users use their existing Claude Pro, Codex, or Antigravity subscription directly. |
| **Direct file mutation** (`.cutframe` on disk) | **rejected** | Breaks live preview, bypasses `AppState` revisioning, and destroys undo/redo. |

---

## 2. Goal and Non-Goals

### Goal
- Any standard MCP host (**Claude Desktop**, **Claude Code**, **Codex**, **Antigravity**) can connect to a running Cutframe instance via standard **MCP `stdio`** without API keys in Cutframe.
- The LLM can inspect the timeline, read transcripts, capture downscaled preview frames, import media, cut/trim/move/delete clips, add text/captions, adjust speed/volume/effects, set aspect ratio, and trigger export.
- Every edit appears live in Cutframe's timeline and `wgpu` preview, and is undoable with `Ctrl+Z`.

### Non-Goals
- Embedding a chat panel or Anthropic/OpenAI OAuth inside Cutframe's webview.
- Multi-user remote control over LAN/internet (the bridge is strictly local, single-user, same-OS-account).
- Exposing raw `i64` flicks or low-level pointer-drag gestures (`begin_gesture` / `step_gesture`) to the LLM.

---

## 3. User Flow

1. User turns the connector on (off by default): **AI → AI connector (MCP) on**, or **Preferences → AI connector**.
2. Cutframe starts the local authenticated bridge and shows status **Listening**.
3. User connects their client (§10, §11):
   - **Claude Desktop (`.mcpb` extension, task `1020`):** **AI → Connect Claude, ChatGPT, Gemini, Grok… → Install in Claude Desktop** turns the connector on, downloads `cutframe-<version>-<platform>.mcpb` from the GitHub release and opens it in Claude Desktop, where the user confirms.
   - **ChatGPT/Codex, Cursor, Antigravity, Gemini CLI, Grok Build:** the **Connect** button of the program on the same tab turns the connector on and adds Cutframe to the program's own MCP settings (§11). The program is restarted once.
   - **Manual setup (any MCP host):** click **Copy config** for **Claude Desktop**, **Claude Code**, **Codex**, or **Antigravity** and paste it once into that client's MCP configuration.
4. User chats in Claude Desktop (logged into Claude Pro) or Antigravity/Codex:
   *"Import `intro.mp4` from Desktop, cut the silence at the start, add captions, and export 9:16."*
5. The LLM calls MCP tools; Cutframe executes each edit on the main thread, emits `project-changed` so the timeline and native `wgpu` preview update immediately, and records each step in `HistoryState` (`Ctrl+Z` undoes it).

---

## 4. Architecture & Diagrams

### 4.1 System Context & Bridge Topology

*Applied principles: Separation of Concerns, Adapter at the boundary, Least Privilege (loopback/pipe + per-session token).*

```mermaid
flowchart LR
  host["MCP Host (Claude Desktop, Codex, Antigravity)"] -->|"MCP JSON-RPC (stdio)"| mcp["cutframe-mcp (stdio bridge)"]
  mcp -->|"Named Pipe / Unix Socket + Session Token"| gui["src-tauri (MCP Bridge Listener)"]
  gui -->|"Dispatch on Main Thread"| state["AppState + Document (app-core)"]
  state -->|"project-changed event"| ui["React UI (WebView2)"]
  state -->|"ArcSwap&lt;Project&gt;"| engine["engine (wgpu preview, STT, export)"]
```

- **Why a thin stdio process?** MCP hosts spawn a subprocess and speak JSON-RPC over `stdin`/`stdout`. Cutframe itself is a single-instance GUI app (`tauri-plugin-single-instance`). `cutframe --mcp` acts as a stateless `stdio` ↔ local-socket proxy so multiple MCP hosts or restarts never conflict with the GUI process.
  - **Implemented (2026-12-11) as `cutframe --mcp`, not a separate `cutframe-mcp` executable.** `src-tauri/src/main.rs` branches before Tauri starts, so the mode never touches the single-instance plugin, the window or the WebView. The code lives in `crates/mcp` (`protocol`, `tools`, `LocalBridgeClient`), and the crate still builds a `cutframe-mcp` binary for development and tests. One shipped binary means nothing extra to package, sign or keep in sync between NSIS and the macOS `.app`, and the executable path in every client snippet always matches this installation.
- **Local transport:**
  - **Windows:** Named Pipe `\\.\pipe\cutframe-mcp-<pid>` (first instance, remote clients rejected).
  - **macOS:** Unix Domain Socket `<app_data_dir>/mcp-<pid>.sock` (`0600` permissions).
- **Session authentication:** On bridge start, `src-tauri` writes `<app_data_dir>/mcp-session.json` containing `{ "endpoint": "...", "token": "<32-byte-hex>", "pid": <u32> }` with owner-only file permissions, and deletes it on bridge stop / clean shutdown. Every request on the pipe/socket must present `token` in the handshake.

### 4.2 Tool Execution & Live UI Update Sequence

*Applied patterns: Proxy + Adapter (`cutframe-mcp` + `McpBridge`), Command (`app-core`), Observer (`project-changed`).*

```mermaid
sequenceDiagram
  actor User
  participant Host as "MCP Host (Claude / Codex / Antigravity)"
  participant Mcp as "cutframe-mcp (stdio)"
  participant Tauri as "src-tauri (Main Thread)"
  participant Core as "app-core (Document)"
  participant UI as "React UI + wgpu Preview"

  User->>Host: "Split clip at 5.2s and delete the first half"
  Host->>Mcp: "tools/call split_clip(clipId, atSec: 5.2)"
  Mcp->>Tauri: "IPC request (token + split_clip)"
  Tauri->>Core: "Convert 5.2s to Time (flicks) + apply Command"
  Core-->>Tauri: "Updated Project + HistoryState"
  Tauri-->>UI: "Emit project-changed (new revision)"
  Tauri-->>Mcp: "Tool result (new clip IDs, seconds)"
  Mcp-->>Host: "MCP CallToolResult (JSON)"
  Host-->>User: "Done — split at 5.2s (Ctrl+Z to undo)"
```

### 4.3 Bridge Lifecycle

*Applied principle: Explicit state machine, fail-closed default.*

```mermaid
stateDiagram-v2
  [*] --> Disabled: "Default on fresh install"
  Disabled --> Listening: "User enables MCP in Preferences"
  Listening --> Disabled: "User disables MCP or app exits"
  Listening --> Error: "Pipe / socket bind failed"
  Error --> Listening: "User retries toggle"
  Error --> Disabled: "User disables MCP"
```

---

## 5. Model & Preferences Impact

### `app-core`
- Task `0990` added `Project.metadata` (schema v27), see §6.3. Before it:
- **No schema changes** to `.cutframe` project files (`schemaVersion` unchanged).
- **No new model types** required: all MCP edits map to existing `app_core::command::Command` and `Batch` operations.
- **Time conversion helper:** Pure conversion functions at the `src-tauri` MCP boundary (`seconds_to_time(f64) -> Result<Time, McpError>` snapping cleanly to integer flicks within `±MAX_IPC_FLICKS`, and `time_to_seconds(Time) -> f64`).

### MCP state file (`mcp.json` in the app config folder)
- **Implemented (2026-12-11) as `mcp.json`, not `preferences.json` v4.** The enable flag is
  connector state, not an editing preference: it belongs with the session endpoint and token, and
  keeping it out of `preferences.json` avoids a schema bump and a migration for one boolean
  (YAGNI). `src-tauri/src/mcp/mod.rs` writes `{ "enabled": bool }` and ignores a missing or
  malformed file as `false`.
- No change to `app-core`, no change to `.cutframe` project files.

---

## 6. Tauri IPC & MCP Tool Surface

### 6.1 Tauri IPC Commands (for Preferences UI → `ui/src/bindings.ts`)
- `get_mcp_status() -> McpStatus` (`{ enabled: bool, listening: bool, endpoint: Option<String>, error: Option<String> }`)
- `set_mcp_enabled(enabled: bool) -> Result<McpStatus, IpcError>`
- `get_mcp_client_configs() -> McpClientConfigs` (returns ready-to-copy JSON/CLI snippets for Claude Desktop, Claude Code, Codex, and Antigravity, all launching `"<this executable>" --mcp`).
- `get_ai_clients() -> Result<Vec<AiClientState>, IpcError>` and `connect_ai_client(client) -> Result<AiClientState, IpcError>` (§11).
- Event: `mcp-status-changed` (`McpStatus`, kebab-case per ADR-0003).

### 6.2 MCP Tools (exposed over `stdio` by `cutframe-mcp`)

All timestamps and durations in MCP schemas are `f64` **seconds** (`startSec`, `endSec`, `atSec`, `durationSec`).

#### Task `0900` — Core Read & Timeline Tools
| Tool | Purpose | Undoable |
|---|---|---|
| `get_project_summary` | Returns project resolution, fps, duration (s), playhead (s), tracks, clips (id, name, track, start/end in s, source range, speed, text preview, effect names), and `history` summary; `frameRateWarning` (§6.5). | No |
| `list_media` | Lists imported media items (id, filename, duration in s, resolution, audio/video flags, status). | No |
| `get_history` / `undo` / `redo` | Inspects undo stack or steps backward/forward. | Yes (history) |
| `set_playhead` | Moves playhead to `atSec`. | No |
| `import_media` | Imports local file paths (canonicalized, validated extensions, triggers existing import job and waits or returns `JobId`/media IDs). | No |
| `add_clip` | Places a media item on a track at `atSec` (or appends). The first video can set the project's frame rate (§6.5). | Yes |
| `split_clip` | Splits clip(s) at `atSec`. | Yes |
| `trim_clip` | Adjusts `inSec` / `outSec` or timeline start/end. | Yes |
| `move_clip` | Moves clip to `trackId` / `startSec`. | Yes |
| `delete_clip` | Deletes clip (`ripple: bool`). | Yes |

#### Task `0910` — Multimodal Inspection & High-Level Editing
| Tool | Purpose | Undoable |
|---|---|---|
| `capture_frame_at` | Renders the frame at `atSec` (default: current playhead) offscreen via the engine render graph (same path as `/preview/frame`), downscales to max 1280px wide, encodes PNG/JPEG, and returns MCP `ImageContent`. Never crosses Tauri JSON IPC. | No |
| `get_transcript` | Returns existing STT/caption segments (all, or those in a timeline range) with `line` (§6.4), `startSec`, `endSec`, `text` and word times. | No |
| `generate_captions` | Triggers local Whisper STT job (`ADR-0011`) on target audio/timeline and returns when ready (or status). | Yes (when captions added) |
| `add_text` / `update_text` | Creates or updates a text clip (`content`, `startSec`, `durationSec`, style/position; the full style, several clips and parts of a text: §6.8). | Yes |
| `set_clip_volume` / `set_clip_speed` | Adjusts clip audio gain/mute or playback speed. | Yes |
| `apply_effect` | Applies an installed effect from `EffectCatalog` (`ADR-0008`). | Yes |
| `set_project_format` | Sets canvas aspect/resolution preset (e.g. `16:9`, `9:16`, `1:1`) and the frame rate (§6.5). | Yes |
| `export_video` | Starts export with preset (`youtube_1080p`, `shorts_1080x1920`, etc.) and `outputPath` (rejects overwriting existing files unless `overwrite: true`); a part of the timeline with `rangeStartSec` / `rangeEndSec` (§6.4). | No |

#### Task `0920` — A Whole Edit

Every tool below is argument mapping over a command that the UI already uses; none adds model behaviour, an IPC command or a binding. `F…` are rows of `docs/feature-catalog.md`. All of them are one undo step per call, except where "Undoable" says otherwise.

**A. Transform, keyframes, clip animations**

| Tool | Model command / shared IPC helper | Features |
|---|---|---|
| `set_clip_property` | `SetClipProperty` (with `at`: `ToggleKeyframe` where a key is missing, then `SetKeyframeEasing`, in one `Batch`) | F2.53, F2.54, F2.56 |
| `toggle_keyframe` / `remove_keyframes` / `clear_animation` | `ToggleKeyframe` / `RemoveKeyframes` / `ClearAnimation` | F2.57 |
| `set_keyframe_easing` | `SetKeyframeEasing` | F2.59 |
| `list_animations` (read only) | `EffectCatalog` | F2.48–F2.50 |
| `set_clip_animation` / `set_clip_animation_duration` | `clip_animation_command` (`set_clip_animation`) / `SetClipAnimationDuration` | F2.48–F2.52 |

**B. Transitions**

| Tool | Model command / shared IPC helper | Features |
|---|---|---|
| `list_transitions` (read only) | `EffectCatalog` | F2.21–F2.23a |
| `set_transition` | `transition_command` (`set_transition`) | F2.21–F2.24 |
| `set_transition_duration` / `set_transition_param` | `SetTransitionDuration` / `transition_param_command` | F2.24, F2.27 |
| `apply_transition_to_all_cuts` | `transition_command` over every cut of the track | F2.25 |

**C. Tracks, shapes, colour cards, adjustment layers, media bin**

| Tool | Model command / shared IPC helper | Features |
|---|---|---|
| `add_track` / `remove_track` / `move_track` / `set_track_flag` | `AddTrack` / `RemoveTrack` / `MoveTrack` / `SetTrackFlag` | F1.26, F1.27, F1.52, F1.53 |
| `add_shape` / `update_shape_style` | `AddClips` with a shape source / `SetShapeStyle` | F2.75 |
| `add_color_clip` | `AddClips` with a colour source | F1.25 |
| `add_adjustment_layer` | `adjustment_command` (`add_adjustment_clip`) | F2.34, F2.40 |
| `remove_media` | `RemoveMedia` | F1.21 |

**D. Project files and subtitles**

| Tool | Shared IPC helper | Undoable | Features |
|---|---|---|---|
| `save_project` / `save_project_as` | the bodies of the commands with the same names | No | F0.19 |
| `open_project` / `new_project` | `open_project_file` / `start_project` | No (clears the history) | F0.17, F0.20 |
| `import_subtitles` | `import_subtitles_file` (shared with the dialog) | Yes | F3.05 |
| `export_subtitles` | `subtitle_text` (shared with the dialog) | No | F3.06 |

**Rules that hold for all of them**

- **Times.** A time from the client is snapped to a clip edge within 1 ms of it, else to the nearest project frame (`timeline_time`). The answers print seconds, so an edge that is not on a frame (audio, a 29.97 fps source) would otherwise be missed by its own printed value.
- **Units.** Position is a fraction of the canvas from its centre and scale a factor, as in the inspector's model; captions (`generate_captions`, `import_subtitles`) keep their 0 = top .. 1 = bottom from `0910`.
- **Animated properties.** `set_clip_property` without `atSec` on a property that has keyframes is an error asking for `atSec`: overwriting a whole animation has to be asked for with `clear_animation`.
- **Transitions.** Which clips have a cut after them is worked out before the edit. The answer lists `applied` and `skipped`; no cut at all is an answer, not an error. Durations are shortened to what the clips allow.
- **No-op edits** add nothing to the undo history.
- **Unsaved work.** `open_project` and `new_project` refuse while the project is dirty unless the call says `discardUnsaved: true`, checked again right before the project is replaced. `save_project_as` and `export_subtitles` refuse an existing file without `overwrite: true`.
- **The editor follows.** A project that a client opens or edits while the home screen shows brings the editor up (`leaveHome` in `ui/src/ipc/projectSync.ts`).
- **Nothing is write-only.** `get_project_summary` reports transform, crop, opacity, volume, keyframes per property with easing, in/out/combo animations, the transition after a clip with its parameters, shape style, card colour, effects with their settings, cutouts, the sound settings of clips, tracks and the master (§6.9), tracked and removed objects (§6.7; the files made for removed objects are not listed as media), and the running jobs. Fields at their default are left out to keep the summary short.

**Not covered** (add one only when a real client needs it):

- Keyframes on effect, filter and adjustment parameters (F2.55); moving keyframes in time (F2.58): remove and set again.
- Flip, fit mode, blend mode, masks, chroma key, blur regions, and tracking for anything but object removal.
- Cutting out an object and its brush marks (F4.02), face blur, and the retouch effects that need a face analysis
  (F4.07, F4.08): `apply_effect` puts one on, but the user has to start its analysis in the inspector.
- Filter looks and saved adjustment presets (F2.28 tiles, F2.35): pass the explicit parameters.
- Saving, renaming or deleting an own text style (F2.17), importing a font file (F2.05), multi-layer templates (F2.114, task `1240`).
- Clipboard (F1.46), replace media (F1.51), detach audio (F1.50), clip markers (F2.89), groups, compound clips, multicam, audio sync.
- Equaliser and compressor values beyond the presets and on single clips, pitch and voice effects, solo, voiceover, text to speech.
- Stabilisation, auto reframe, frame blending, colour management, LUT import.
- Playback, timeline zoom, selection and pointer gestures: they are the user's view, not the edit.
- Relinking missing media, project versions and collecting files. After a client opens a collected project, the font list of an already open text inspector is refreshed only when it is loaded again.
- Anything remote or over LAN (§2).

A test in `src-tauri/src/mcp/handlers.rs` fails when a tool is in the catalog (`crates/mcp/src/tools.rs`) but not in `dispatch`, or the other way round.

### 6.3 YouTube texts (task `0990`, F4.20)

The AI client writes the title, description, hashtags and chapters; Cutframe stores and shows them. Prompts
to copy are in [`mcp-recipes.md`](mcp-recipes.md).

| Tool | Purpose | Undoable |
|---|---|---|
| `get_project_metadata` | The four texts, `uploadText` (the finished description field) and `issues` in words | No |
| `set_project_metadata` | Sets the fields that are given, keeps the others, answers like `get_project_metadata` | Yes, one step |

`get_project_summary` has the four texts as `metadata` once one of them is set.

**Decisions**

- **In the project file**, not beside it: the texts travel with the project, its versions and copies, and undo
  works as for any edit. `Project.metadata` is optional on read, so older files open unchanged; the version
  goes to 27 so that an older app refuses the file instead of dropping the texts on save (ADR-0002).
- **Partial edits.** The command takes a patch and merges it with the project at the time of the edit, so a
  client that rewrites the title cannot undo what the user typed into the description meanwhile.
- **Chapters are text, not timeline markers.** Markers (F2.88) are the user's editing aid, snap clips and carry
  colours; two lists that have to agree would be worse than one. The cost: chapters do not move when the
  video is cut later. Write them last, or ask the client to write them again.
- **Chapter times are not snapped to frames**, unlike every other time of a client: at 29.97 fps the frame before
  12 s would read `00:11`. A timestamp is the start rounded down to a second, so two chapters in the same second
  are refused.
- **Limits block, rules only warn.** Over YouTube's lengths (title 100, description 5000 characters) or over 60
  hashtags, where YouTube ignores all of them, an edit is refused. What depends on the rest of the video (3
  chapters, the first at 0, 10 s each, none after the end) or on a character to fix (`<`, `>`) is an *issue*: shown
  in the dialog and given to the client, never in the way of an edit or an export.
- **Rust lays out the text** (`ProjectMetadata::upload_text`), so the dialog's *Copy* and the client see the same.

**Export dialog.** *Video details for YouTube* (`VideoDetails.tsx`, video target only) has the four fields, the
issues and two copy buttons (title, description with chapters and hashtags). It is folded until there is a text.
Chapters are edited as lines (`01:30 The trail`), the form YouTube uses, so a list can be pasted in. Leaving a
field, or closing the dialog, saves it as one edit. The texts are not written into the exported file.

Sources for YouTube's rules (read 2026-12-29): [chapters](https://support.google.com/youtube/answer/9884579),
[hashtags](https://support.google.com/youtube/answer/6390658),
[title and description](https://developers.google.com/youtube/data/reference/rest/v3/videos).

### 6.4 Moments: markers, transcript lines and range export (task `1000`, F4.12, F4.13)

The AI client reads the transcript, picks the best moments, marks them and exports each one. Prompts are in
[`mcp-recipes.md`](mcp-recipes.md) (5 and 6). The *Auto* tab (`auto-highlights-edit.md`) does this without a client.

| Tool | Model command / shared IPC helper | Undoable | Features |
|---|---|---|---|
| `list_markers` (read only) | `Project.markers` | No | F2.88 |
| `add_markers` | `Batch` of `AddMarker` | Yes, one step per call | F2.88 |
| `clear_markers` | `Batch` of `RemoveMarker` | Yes, one step per call | F2.88 |
| `get_transcript`: `line`, `startSec`, `endSec` | the project view | No | F4.12 |
| `export_video`: `rangeStartSec`, `rangeEndSec` | `ExportRange` of `start_session` | No | F2.100 |

**Decisions**

- **A moment is two markers**, its start and its end, tied by label and colour. A range in the project model would need a
  schema change and its own UI; the user can drag a marker and ask for the export again.
- **Only markers of the timeline.** Clip markers hold the beats of music. `get_project_summary` has `markerCount`, and
  `list_markers` the rest. `clear_markers` takes the ids to remove, so that the user's own markers can stay; without
  ids it removes all, and an empty list is an error.
- **All or nothing.** One bad marker (named by its index) and none is added. A time past the end of the video is refused.
- **`line` is the number of the clip on its track, from 1**, whatever part is asked for. A translated track pairs with
  its source by it (task `1010`). It is a position, not an identity: it changes when captions are added or removed.
  Edits take the `clipId`.
- **An exported range is whole project frames**, from the first frame at or after `rangeStartSec` to the last one before
  `rangeEndSec`. The engine alone would start with the frame that contains the time, which can still show the clip
  before the cut. Frames come from the same render graph as `capture_frame_at`. A range that leaves the timeline is
  refused, where the engine would shorten it; ranges of different calls may overlap.
- **No `aspectRatio` argument.** The client calls `set_project_format`, looks at the result with `capture_frame_at`,
  exports, and goes back with `undo`. Another format needs another framing of the clips, so an override at the export
  would give a picture that nobody has seen. A running export keeps the project as it was at its start.
- **One range per call, one export at a time.** The client polls `get_job_status`. The cover (`coverAtSec`, §6.7) is one
  more optional argument, next to the range.
- **No project per Short:** `save_project_as` is there for a client that wants one.
- **An open compound clip** makes a range an error: the export is of the main timeline, the times a client reads
  are of the compound clip.

### 6.5 Frame rate of the footage (task `1003`, F0.18a)

The rules (what suits, what is ignored, when the project follows the first video) are in
[`project-lifecycle.md`](project-lifecycle.md) §12. Every field below is left out when there is nothing to say.

| Tool | Field | When |
|---|---|---|
| `add_clip` | `frameRateMatched`: number, e.g. `25` | this call set the project's rate; one `undo` takes back clip and rate |
| `add_clip` | `frameRateWarning`: text A | the added video does not suit the project, **every** time (a client has no memory of an earlier notice) |
| `get_project_summary` | `frameRateWarning`: text B | `ProjectView.frameRateMismatch` is set |
| `export_video` | `frameRateWarning`: text B + " Then export again." | the same, read when the export starts; the export is not stopped |

- **Text A:** `This video is 25 fps but the project is 30 fps, so its motion will look uneven. If it is the main footage, call
  set_project_format with fps 25: no clip moves and it can be undone.`
- **Text B:** `Most of the footage is 25 fps but the project is 30 fps, so motion looks uneven. Call set_project_format with fps 25:
  no clip moves and it can be undone.`
- The user sees the toast or notice of §12.5 for a client's edit too.
- **`fps` of `set_project_format` and `new_project`:** `{ "type": "number", "enum": [23.976, 24, 25, 29.97, 30, 50, 60] }`. It is read with `opt_f64` and
  taken as the `COMMON_RATES` entry within 0.005 of it (23.976, 23.98 → 24000/1001; 29.97 → 30000/1001; 25 → 25/1), so a rate printed by an
  older answer (`29.97002997…`) works. Anything else: `fps must be 23.976, 24, 25, 29.97, 30, 50 or 60, not …`. Clients that send
  the integers 24, 25, 30 and 60 notice nothing.
- **Printed rates** (`canvas.frameRate`, `list_media.frameRate`, `set_project_format`'s answer, the texts) are rounded to 3 decimals, so the
  project's own rate passes the `enum` of a strict client.
- `fps` given, even the current one, counts as the user's choice and turns the automatic match off. `new_project` and
  `set_project_format` without `fps` do not. The description of `new_project.fps` becomes: `Default: 30, or the rate of the first video added.`
- Tool descriptions of `add_clip`, `export_video` and `get_project_summary` name the new fields.
- **Tests:** `fps` mapping (each value, an integer, `29.97002997`, 59.94 refused), texts A and B, the match through `add_clip` as one undo step, an unchanged
  answer for 30 fps footage.

### 6.6 Looking at the footage, scene cuts and Auto edit (task `1004`, F1.17, F3.41, F4.12, F4.13)

The client sees every file before it builds anything, and can use what the app finds by itself. No model change, no IPC
command, no binding.

| Tool | Shared code | Undoable |
|---|---|---|
| `capture_media_frames` (read only) | `engine::media::analysis::frames_at` | No |
| `capture_frame_at`: `startSec`, `endSec`, `count` (read only) | the offline renderer, one for the whole sheet | No |
| `detect_scenes` | `start_scene_listing`; with `split`: `start_scene_detection` | Only with `split`, one step |
| `find_highlights` (read only) | `HighlightState::start`, `find` | No |
| `add_highlights` | `HighlightState::start_adding` | Yes, one step |
| `prepare_auto_edit`, `plan_auto_edit` (read only) | `AutoEditState::start`, `plan` | No |
| `create_auto_edit` | `add_auto_edit` (shared with the IPC command) | Yes, one step |
| `cancel_job` | `JobManager::cancel` | No |

**Pictures**

- **One time gives a picture, more give one contact sheet**: a grid in time order, the time printed above each picture
  and listed in the answer. A client reads pictures, not video, so a dense sheet of a short range is how it sees movement.
- **Limits:** 24 tiles; a sheet fits in 1568 x 1568 pixels, above which clients shrink pictures anyway; JPEG, a few
  hundred kB. A single `capture_frame_at` stays PNG. What is left out (fewer frames than asked for, over 24, a file that
  took longer than 45 s) is in `note`.
- **A range is shown by the middles of its equal parts.** A file often starts and ends with nothing to see. The first
  picture a seek finds in the first half of a part stands for it: a look over a whole file decodes little, and nothing from before the range
  shows up. The printed time is that of the picture shown, not the one asked for. Listed `atSec` times are exact.
- **Upright and tone-mapped** through the filmstrip path, in software, so it never takes a reader or the hardware
  decoder from the preview. It runs on a below-normal thread of its own and is no job: nothing to list for the user.
- **Cancelling:** the two tools stop when the client closes its connection. All other tools run to the end, so an edit
  or a save is never left half done.

**Jobs.** One convention: `waitSec`, then `status` and `jobId`. A finished job that found something keeps it as
`JobOutput` for the last 64 jobs, and `get_job_status` gives it as `result`. §6.7 adds its own kinds there.

**Scene cuts.** `sourceSec` is a time of the file; for a clip `atSec` is the first project frame after the cut, where
`split_clip` makes the split that `split: true` would make.

**Highlights and Auto edit**

- There is one analysis of each kind, shared with the *Auto* tab: a client that looks through another clip makes the
  tab ask for a new analysis, and the other way round.
- `find_highlights` starts the analysis itself when there is none of the clip as it is now. Ranges are timeline
  seconds and are put back on whole frames of the clip in `add_highlights`.
- `plan_auto_edit` and `create_auto_edit` take the same settings; the plan has no randomness, so the client gets what it
  has read. An excluded moment is named by the printed `momentSec` and found within 1 ms.
- No analysis, a changed file, a busy lane and offline media answer in words with the next step.

### 6.7 Local AI tools (task `1005`, F4.01, F4.03, F4.04, F4.09, F4.21, F4.22)

What the app works out on this computer, for a client. Argument mapping over the commands and jobs behind the
editor's own buttons (`src-tauri/src/mcp/handlers/local_ai.rs`): no model change, no IPC command, no binding.

| Tool | Shared code | Answer | Undoable |
|---|---|---|---|
| `search_content` (read only) | `search_content` | `matches` (source seconds), `note` while files are pending | No |
| `index_content` | `start_content_indexing`, `get_content_search_status` | job, `searchable`, `pending`, `skipped` | No |
| `auto_adjust` | `auto_adjust` | the new `adjust` values per clip, `skipped` | Yes, one step for all clips |
| `suggest_covers` (read only) | `suggest_covers` | job, `result.covers`: `atSec`, `hasFace`, best first | No |
| `export_video`: `coverAtSec` | `ExportCover::Frame` | as before | No |
| `remove_background` | `SetCutoutSubject` / `SetEffectEnabled`, `start_cutout` | job | Yes, one step |
| `apply_effect` with a `needsCutout` package | `AddEffect`, `start_cutout` | job | Yes, one step |
| `prepare_cutouts` | `start_cutout` | job | No |
| `track_object` | `start_object_tracking` | job, `result.regionId` or `result.failure` | Yes, one step |
| `remove_object` | `start_object_removal`; `ShowObjectRemoval` when the work is there | job, `result.madeUp` | Yes, one step |
| `restore_object` | `ShowObjectRemoval` | | Yes, one step |

**Decisions**

- **A tool never downloads a model**, and there is no argument to allow it: a client could pass it without asking. The
  error names the button and the size. For a cutout the check comes before the edit, on a copy of the project with the
  edit made, so a refused call changes nothing and a clip whose cutout is made already needs no model.
- **The edit first, then the job**, as in the inspector: the effect is on the clip at once, the whole picture shows until
  the cutout is ready, and `export_video` is refused with the tool to call. Only one cutout job runs at a time; when it
  is busy the edit stays, the answer has `status: "waiting"`, and `prepare_cutouts` goes on later. That tool is also the
  way back after a cancel or a longer trim, where `apply_effect` would add a second effect.
- **`remove_background` is the inspector's switch**: a second call adds nothing, `enabled: false` keeps the settings, and
  an object the user chose as the subject stays.
- **An object is removed when its job is done**, in the same single undo step as in the UI. A cancelled job changes
  nothing. (The task text expected an edit at the start; there is no picture to show before the job ends.)
- **Boxes are in the source picture**, which the client reads from `capture_media_frames`. A point of the canvas would need
  the clip's transform, crop and animation taken back.
- **`result`** of a job (§6.6, *Jobs*) has the covers, the region and the removal, so a client that polls gets the same as
  one that waits.
- **Covers and `coverAtSec` are of the main timeline**, so an open compound clip is an error, as for a range. No image file
  as a cover: nobody asked for one.
- **A printed time means the frame it was printed for.** 1.033 s is a little before frame 31 at 30 fps; `coverAtSec` and
  `capture_frame_at` allow for half a millisecond.
- **`get_project_summary`** has `cutout` (`state`: `ready`, `preparing`, `missing`, `outdated`, `mediaOffline`) and
  `trackedObjects` (with `removal`: `removed`, `partlyRemoved`, `shownAgain`) on a clip, and `runningJobs` (without the thumbnails,
  proxies and other upkeep of the app). They replace `removedObjects`. The cutout states are read at that moment; those sent to the UI follow an edit a little later.

### 6.8 Fonts, text styles and templates (task `1006`, F2.04, F2.06-F2.12, F2.14-F2.17, F2.19, F3.03, F3.04)

**Status: implemented in Rust (2027-01-01).** The code is `src-tauri/src/mcp/handlers/text.rs`. Settled while building it:

- `withoutWordTimes` is also there when a caption *preset* switches the highlight on, not only for a given `highlight`.
- For one clip `textStyle` is always in the answer of `update_text`; `{}` is the default style.
- A part that is off is not in the summary, so its hidden values are not either: a style sent back draws the same picture,
  but switching such a part on later starts from the default values.
- The library structs derive no `specta::Type` (only `TemplateAnimation`, which is also an IPC type): a constant needs none.

A client can make every title and caption look the editor can. No project schema change and no new model command: the tools
map to `AddClips`, `SetText`, `SetTextStyle`, `SetTextSpanStyle` and `SetClipProperty`. The bundled styles move from
TypeScript to one data file that Rust owns (`text-advanced.md` §6.3).

| Tool | Shared code | Undoable |
|---|---|---|
| `list_fonts` (read only) | `FontLibrary::families` | No |
| `list_text_styles` (read only) | `app_core::text::library`, `PresetStore::list_text` | No |
| `add_text` | `AddClips` + `SetClipProperty` | Yes, one step |
| `update_text` | `SetText`, `SetTextStyle`, `SetClipProperty`, `SetTextSpanStyle` in one `Batch` | Yes, one step for all clips |
| `add_text_template` | `text_template_command`, taken out of the IPC command `add_text_template` | Yes, one step |
| `generate_captions`, `import_subtitles` | as before, with a style | Yes, one step |

#### The style arguments

One function in `crates/mcp/src/tools.rs` (`text_style_properties`) writes them into four tools: `add_text`, `update_text`,
`generate_captions`, `import_subtitles`. Every one is optional. Single values are flat, next to the existing `fontSize` and
`color`; what can be switched on and off is an object or `null`.

| Argument | Type, unit, range | `TextStyle` field |
|---|---|---|
| `preset` | string: `preset` of `list_text_styles` | the whole base style |
| `fontFamily` | string, a family of `list_fonts`, any letter case | `font.family` |
| `fontWeight` | integer 100..=900 (400 regular, 700 bold) | `font.weight` |
| `italic`, `underline` | boolean | `font.italic`, `underline` |
| `fontSize` | number, canvas pixels, from 8 (existing) | `size` = pixels / canvas height, clamped to 0.01..=1 as today |
| `color` | `#RRGGBB` or `#RRGGBBAA` (existing) | `fill.color` |
| `gradient` | `null` or `{ to, angle }`: colour; degrees -180..=180, 0 = left to right, 90 = top to bottom | `fill.gradient` |
| `case` | `asTyped`, `upper`, `lower`, `title` | `case` |
| `align` | `left`, `center`, `right` | `align` |
| `letterSpacing` | number, em, -0.2..=1 | `letter_spacing` |
| `lineSpacing` | number, times the font size, 0.5..=3 | `line_spacing` |
| `wrapWidth` | `null` or number, canvas widths, 0.05..=2 | number: `wrap` on and `wrap_width`; `null`: `wrap` off |
| `outline` | `null` or `{ color, width }`: em 0..=0.3 | `stroke` |
| `shadow` | `null` or `{ color, blur, distance, angle }`: em 0..=0.5 (both); degrees -180..=180, 90 = down | `shadow` |
| `background` | `null` or `{ color, padding, cornerRadius }`: em 0..=1 (both) | `background` |
| `glow` | `null` or `{ color, radius }`: em 0.01..=1 | `glow` |
| `highlight` | `null` or `{ color, boxColor }`: the spoken word and the box behind it; `boxColor: null` = no box | `highlight`; not in `add_text`, whose clips have no word times |
| `curve` | number -1..=1, 0 straight, positive arches up | `curve` |

- **An object switches the part on** and changes only the keys it has; the others keep the value the style already holds
  (`outline: {}` is the editor's switch). **`null` switches it off** and keeps the values. A key left out changes nothing.
- **`color` without `gradient` is a solid fill**: it switches a gradient off, as `update_text` does today. With `gradient` it
  is the start of it. `gradient` alone keeps the colour.
- **Opacity is the alpha of a colour**, as in the model. There is no second argument for it; the descriptions say so.
- **Order: current style (a new clip: the default), then `preset`, then the given arguments.** So `preset` with `fontSize`
  is that style in another size, whatever the order in the JSON.
- **`preset` and the karaoke highlight.** On an existing clip a title or own preset leaves `highlight` alone
  (`TextStyleValue::Preset`), a caption preset sets it (`Style`): what a click in the editor does. A new clip gets the whole style.
- **Ranges are errors, not clamps** (`outline.width must be within 0..=0.3, not 1`), read from the constants of
  `app_core::text`. Only `fontSize` and the title's position keep the clamping they have. An unknown key inside an object is an
  error that lists the right ones; the outer level has that check already (`protocol.rs`).
- `fontSize` loses its schema `maximum` of 400, or a client could not send back what the summary prints for a 4K title.

#### Tools

**`list_fonts`** `{ query?, limit? = 60 (1..=500) }` →
`{ fonts: [{ family, source: bundled|imported|system, weights, italicWeights? }], total, note? }`. Bundled first, then imported, then system,
each by name. `query` is the font picker's search: every word somewhere in the name. `note` says how many were left out.

**`list_text_styles`** `{}` → `{ styles, captionStyles, ownStyles, templates }`.

- A style is `{ preset, name, style }`; `style` has the argument names above and only what differs from the default, so it can be
  sent back. `preset` is the id (`neon`), `caption:<id>` for a caption style (both lists have a `boldOutline`), or the UUID of an
  own style. An own style is found by id only.
- A template is `{ template, name, defaultText, style, animations: [{ slot, effectId }], positionX, positionY }`.
- Names and default texts are the English ones, as in `list_effects`.

**`add_text`** keeps `content`, `startSec`, `durationSec`, `positionY` and its answer, and gains the style arguments and `positionX`
(-0.5..=0.5 from the centre, like `positionY`).

**`update_text`**

- **Which clips:** exactly one of `clipId` (existing), `clipIds`, or `trackId` = every text clip of that track. `trackId` is the
  editor's *Apply to all captions on this track*: a client must not have to send hundreds of ids. `required` becomes empty and the handler checks.
- **What:** `content` and `parts` (one clip only), the style arguments, `positionX` / `positionY` (-0.5..=0.5 from the centre, as in
  `add_text`; not the 0..=1 of the caption tools, and the descriptions say so). A position with keyframes is refused like in `set_clip_property`. At least one of them.
- **`parts`**: array of 1..=50 `{ words | chars, color?, fontWeight?, italic?, underline?, sizeScale?, clear? }`.
  - `words: [first, last]` counts runs of non-space characters, `chars: [first, last]` counts Unicode characters with line
    breaks; both from 1, both ends included. Exactly one of the two. They count in `content` when the same call sets it. Out of range is an
    error that gives the count.
  - `sizeScale` 0.25..=4 is a multiple of the clip's size. `null` takes one override away; `clear: true` takes all away before the
    others are set. They map to `SpanStyleValue`; byte offsets are worked out in Rust and never seen by a client.
- **Order inside the step:** text, style, position, parts. The history label is that of the first command (*Edit Text*, *Change Text Style*…).
- **Answer:** `{ clipId?, clips, textStyle?, withoutWordTimes? }`: `clipId` and the style after the edit for a single clip, `clips` = how
  many were named. `withoutWordTimes` counts the clips a given `highlight` cannot show on.

**`add_text_template`** `{ template, content, startSec, durationSec? = 3 }`, all but the last required →
`{ clipId, trackId, startSec, durationSec }`. `content` is required, so no default text in the wrong language ends up in a video. No style arguments:
`update_text` changes the look afterwards. An unknown id is an error that lists the ids.

**`generate_captions`, `import_subtitles`** gain the style arguments (a preset gives the whole style). They are checked before the job
or the file is started. Without any, the style stays the plain default of today. The style of an `.ass` file still wins, except for `highlight`.

#### Rules

- **All or nothing.** Arguments, preset and font are checked first, then the edit is built and tried on a copy (`run_edit`), so an
  error leaves the project and the history alone. A call that changes nothing adds no step.
- **A clip that is not text** is an error that names it, like `update_shape_style` (the IPC command skips it: that is for a mixed
  selection in the editor). **A locked track** fails the whole call with the command's own error.
- **Style per clip:** the new style is worked out from each clip's own one and set with `TextStyleValue::Style`, so restyling all captions
  keeps what differs between them and was not named. Parts already styled stay.
- **An unknown font is an error**, never the silent fallback to Noto Sans:
  `font 'Monserrat' is not installed; similar: Montserrat (bundled). Call list_fonts for all of them`.
  - The same holds for an own preset whose font is gone, unless the call gives a `fontFamily`.
  - **Similar** = Dice coefficient of the letter pairs of both names in lower case without spaces and punctuation
    (2 x shared pairs / all pairs), at least 0.4, best 5, bundled first on a tie. It covers typos, parts of a name and a style
    in the name ("Montserrat Bold"); about 15 lines, no dependency.
  - The name is stored as the library spells it.
- **A weight the family lacks is not an error:** the nearest one is drawn, thickened from 600 up when it is lighter
  (`nearest_weight`, `BOLD_WEIGHT`), as for the editor's own presets. `list_fonts` gives the real weights; the description of `fontWeight` says this.
- **Fonts still loading:** a family that is there already (bundled ones load first) is taken at once. Otherwise, and in
  `list_fonts`, the tool waits for the scan on a blocking thread (`Fonts::full`, shared with the IPC `list_fonts`), never on the main thread.

#### `get_project_summary`

- A text clip has `textStyle`: the arguments that would make its style from the default, left out when it is the default. A
  part that is on is printed whole, one that is off is left out. `textParts`: `[{ chars: [first, last], text, ...overrides }]`.
- **Compact:** when at least two text clips of a track share a style that is not the default, the most common one is the `textStyle` of the
  **track**, and only clips that differ have their own (`{}` = the default). 300 captions then cost one style, not 300.
- The position stays in `transform`.

#### For later tasks

- `1010` (`add_caption_track`) takes the same style arguments through the same two functions (schema and parser).
- `1240` adds its layers to the `templates` entries and to `add_text_template`; ids and the single-layer call stay valid. Its data can sit beside
  the text library.
- `1230` reads the styles from the same constants in the UI. `1220` is about post texts and needs nothing from here.

#### Tests

| Layer | What |
|---|---|
| `app-core` | the data file parses; 15 styles, 5 caption styles, 13 templates; unique ids; every style passes `check()`; an unknown key in the file is an error; names and texts in both languages; positions inside the canvas |
| `src-tauri`, data | every animation exists and fills its slot, one per slot, a combo alone; every family is in the repository's `fonts/`; `TEXT_LIBRARY` and `DEFAULT_TEXT_STYLE` print short decimals (0.08, not 0.0799…) and narrow back to the same `f32` |
| `src-tauri`, handlers (`handlers/text/tests.rs`) | table test: each argument sets its field and nothing else; each range, type and unknown key inside an object; object / `{}` / `null` for each switch; `color` with and without `gradient`; merge order; preset and highlight for title, caption and own presets; every preset and template applied; `clipId` / `clipIds` / `trackId`; one undo step for 300 captions; locked track, non-text clip and bad second clip change nothing; parts by words and characters with Polish letters and emoji, after `content`, out of range, `null`, `clear`; fonts: letter case, near matches, nothing similar, gone own-preset font; style → summary → `add_text` gives the same style (within the printed 4 decimals); the most common style on the track |
| `crates/mcp` | the closed-schema test goes into nested objects and array items; the style arguments are the same in all four tools (but `highlight`) |
| Vitest | `text/presets.test.ts`, `captions/presets.test.ts`, `TextLibrary.test.tsx`, `CaptionInspector.test.tsx`, `TranscriptionDialog.test.tsx` pass with names read from the data |
| e2e `36-mcp-edit` | a title in Anton with outline and shadow and a lower third with a background box, no shape: both visible in `capture_frame_at`, one history step each; one template; an `.ass` file with `\k` times imported, all captions restyled with `trackId` and `highlight` in one step, undo and redo; an own style saved in the editor is listed and applied; export |
| e2e `05`, `14`, `22` | unchanged: the test ids stay |

---

### 6.9 Beats, loudness, clean-up and the mixer (task `1007`, F3.13-F3.16, F3.18-F3.21, F3.24)

A client cannot hear, so every tool here either measures or can be read back. No model change and no IPC command; the code is
`src-tauri/src/mcp/handlers/sound.rs`.

| Tool | Shared code | Answer | Undoable |
|---|---|---|---|
| `detect_beats` | `beats::start` | job; `result`: `beatCount`, `bpm`, `beatsSec`, or a `note` that there is no steady beat | Yes, one step |
| `get_beats` (read only) | the beat markers of the clip | the same, or a range of it | No |
| `clear_beats` | `SetBeatMarkers` | `cleared` | Yes, one step |
| `cut_to_beats` | `command::cut_to_beats` | `cuts`, `tooShort`, `durationSec` | Yes, one step |
| `measure_loudness` (read only) | `AppState::measure_loudness` | job; `result`: `integratedLufs`, `truePeakDb`, `loudnessRangeLu` | No |
| `normalize_loudness` | `SoundJob::NormalizeTimeline` / `NormalizeClips` | job; `result`: the loudness reached, or `changed`, `skipped`, `limited` clips | Yes, one step |
| `reduce_noise` | `SoundJob::ReduceNoise`; strength 0: `PropertyValue::Denoise` | job; `changed`, `skipped` | Yes, one step |
| `enhance_voice` | `PropertyValue::Enhance` | the strength | Yes, one step |
| `set_track_audio` | `SetTrackVolume` and `SetTrackAudio` in one `Batch` | the whole strip | Yes, one step |
| `set_master_audio` | `SetMasterVolume`, `SetMasterLimiter` | both | Yes, one step |

**Decisions**

- **Beats are read from the clip, not from the job.** `result`, `get_beats` and the editor show the same markers, so the times are right after
  the clip was moved, trimmed or split, and beats the user tapped count too. One answer lists 1000 beats at most; `startSec` has the rest.
- **`cut_to_beats` takes a clip, the command a track.** The client has just analysed the clip. All beats of its track count, as in
  the inspector, so a song in several pieces counts through. `firstBeat` starts at 1, as in the inspector; the model counts from 0.
- **Presets, not sliders,** for the equaliser and the compressor: a client that cannot hear has no use for five bands. The presets moved from
  TypeScript to `app_core::audio_fx` (`EQUALIZER_PRESETS`, `COMPRESSOR_PRESETS`, also constants in `bindings.ts`), so that the mixer, the inspector
  and the tools have one list. Values the user set by hand are shown as numbers.
- **Ducking is flat arguments** (`ducking` and four `duck…` values) that keep what is not given. Times are seconds, as everywhere in the tools; the
  model has milliseconds. A `duck…` value for a track that is not ducked is an error that names the missing argument.
- **A given strength wins.** The button keeps the amount a clip has already; `reduce_noise` with a `strength` replaces it
  (`ReduceNoise::replacing`), otherwise a client could not change it. Without one it works like the button.
- **All or nothing at the start:** a clip without sound or on a locked track is an error that names it. `skipped` is what turned out to
  have nothing to measure.
- **A target out of reach is said** (`note`, more than 1 LU off), with what to do. Loudness is always that of the whole main timeline, also
  while a compound clip is open. A new measurement stops one that runs, as in the editor.
- **`get_project_summary`** has `audio` on a track and `masterAudio` with the settings that differ from the default, and `noiseReduction`,
  `voiceEnhancement` and `beatCount` on a clip. `audio` can be sent back to `set_track_audio` when it has presets.

**Tests:** `handlers/sound/tests.rs` (presets in the schema, ranges, clips without sound, no beat, cuts within a frame, one undo step, read back),
the job outputs in `beats`, `sound_jobs` and `loudness`, cancelled jobs, and the sixth test of `e2e/specs/36-mcp-edit.spec.ts`.

## 7. Engine, Threading & Security Rules

- **Main-thread safety (ADR-0004):** The pipe/socket listener runs on a background Tokio/async task and forwards every request to the `AppState` lock (model edits are synchronous and fast, and `project-changed` is emitted from there); slow operations (`import_media`, `generate_captions`, `export_video`, `capture_frame_at`, the tools of §6.6 and §6.7) already own their worker/offscreen threads and are awaited, not run inside the lock.
- **Single render graph:** `capture_frame_at` uses the engine's offscreen frame renderer (the same render graph as preview and export, ADR-0005).
- **Security:**
  - Bridge is **disabled by default** (`mcp.json` has no file until the user turns it on).
  - No TCP port is opened by default; communication uses OS-local named pipe / Unix socket + `0600` session token file.
  - `export_video` validates the output path is not inside app-internal/system directories and never silently overwrites existing files without `overwrite: true`.
- **Licences:** Any new Rust crate (e.g. `rmcp` or minimal `serde_json` stdio JSON-RPC) must pass `cargo deny --all-features check` (`MIT` / `Apache-2.0` / permissive only).

---

## 8. Performance Budget & Test Plan

- **Budget:** Bridge idle overhead = 0% CPU when disabled; < 1 ms dispatch overhead per tool call on main thread; `capture_frame_at` ≤ 150 ms for 1080p frame readback + JPEG/PNG encode.
- **Tests:**
  - `src-tauri` unit tests: seconds↔flicks round-trips (including `MAX_IPC_FLICKS` rejection), bad-token bridge rejection, `mcp.json` round trip and token uniqueness, client snippets.
  - `crates/mcp` tests: the stdio server against a fake bridge, verifying `initialize`, `tools/list`, `tools/call` and error framing.
  - `ui` Vitest: Preferences tabs and EN + PL key parity (`Translations` makes a missing key a type error; the parity test checks the tables line up).
  - `e2e/specs/36-mcp-edit.spec.ts`: a real `cutframe --mcp` process makes a whole video in the running app (import, cut, dissolve, keyframes, animations, mute, shape, title, adjustment layer, subtitles, markers, save, export of the whole and of a range, reopen), with undo and redo checked in the editor after each edit. Uses real footage when `CUTFRAME_TEST_MEDIA` is set.
  - `devops`: `cargo deny --all-features check`; the CLI ships inside the existing `cutframe` binary, so NSIS and the macOS `.app` need no extra asset.

---

## 9. Task Breakdown

1. **[0900-t3-mcp-core-bridge.task.md](file:///d:/cutframe/.claude/tasks/0900-t3-mcp-core-bridge.task.md)** (`backend` → `devops`):
   - `preferences.rs` v4 (`mcp_enabled`), local pipe/socket bridge + session token, `cutframe-mcp` stdio server, core read & timeline tools, packaging.
2. **[0910-t3-mcp-editing-and-ui.task.md](file:///d:/cutframe/.claude/tasks/0910-t3-mcp-editing-and-ui.task.md)** (`backend` → `frontend`):
   - `capture_frame_at`, `get_transcript`, `generate_captions`, text/audio/speed/effect/format/export tools, Tauri IPC status/config commands + `pnpm bindings`, Preferences UI (EN + `ui/src/i18n/pl.ts`), update `docs/architecture/`.
3. **`done/0920-t3-mcp-e2e-completion.task.md`** (`architect` → `backend`): the tools of §6.2 "A Whole Edit", the fuller summary, the catalog/dispatch parity test and the end-to-end scenario.
4. **`done/0990-t3-mcp-ai-authoring.task.md`** (`architect` → `backend` → `frontend`): §6.3 and `mcp-recipes.md`.
5. **`done/1000-t3-mcp-agent-clipping.task.md`** (`architect` → `backend`): §6.4 and the recipes 5 and 6.
6. **`done/1004-t3-mcp-source-preview-auto-edit.task.md`** (`architect` → `backend`): §6.6 and recipe 6.
7. **`done/1005-t3-mcp-local-ai-tools.task.md`** (`architect` → `backend`): §6.7 and the recipes 7 to 11.
8. **`done/1006-t3-mcp-text-styles-templates.task.md`** (`architect` → `backend` → `frontend`): §6.8, `text-advanced.md` §6.3 and a recipe.
9. **`1020-t3-mcpb-desktop-extension.task.md`** (`devops` → `backend`): Claude Desktop `.mcpb` extension bundle (§10).

---

## 10. Packaging & Claude Desktop Extension (`.mcpb`, task `1020`)

Cutframe supports two ways to connect an AI client to the same local bridge (`LocalBridgeClient` ↔ Named Pipe / Unix Socket + `mcp-session.json`):

| Install path | Best for | Binary launched | Where config lives |
|---|---|---|---|
| **Desktop Extension (`.mcpb`)** | Claude Desktop on Windows x64 and macOS arm64 | Bundled `cutframe-mcp.exe` / `cutframe-mcp` inside the `.mcpb` (`server.type: "binary"`) | Managed by Claude Desktop; no JSON editing |
| **Manual copy-config** | Claude Code, Codex, Antigravity, or Claude Desktop without `.mcpb` | Installed GUI binary with `--mcp` (`cutframe.exe --mcp` / `Cutframe --mcp`) | User pastes the snippet from **Preferences → AI connector** |

### Design choices
- **Self-contained binary (`cutframe-mcp`) inside the `.mcpb`.** A `.mcpb` bundle cannot reliably guess where the user installed Cutframe without a `user_config` path prompt, whereas bundling the tiny `crates/mcp` stdio binary inside `server/` makes double-click installation zero-config and version-locks the tool catalog (`tools_generated: true`) to that release.
- **Same local session contract, never hangs.** Whether launched from `.mcpb` (`cutframe-mcp`) or manual config (`cutframe --mcp`), the stdio server reads `mcp-session.json` in Cutframe's `app_data_dir` (`CUTFRAME_MCP_SESSION` / `CUTFRAME_DATA_DIR` overrides for testing). If Cutframe is closed, the connector is disabled, or the session file is stale, `tools/call` immediately returns an MCP tool error (`isError: true`) telling the user to open Cutframe and enable **Preferences → AI connector → Enable the local MCP connector**.
- **One click from the app, not a double-click** (`src-tauri/src/mcp/extension.rs`, `installClaudeExtension`). The Microsoft Store build of Claude Desktop registers no file type for `.mcpb` (checked with 20.10192, 2026-12-31), so a double-click does nothing useful on Windows. It does take the file as an argument, so the app starts its execution alias `claude-desktop.exe <file>` (or the classic installer's `claude.exe`; `open -a Claude` on macOS). Without Claude Desktop the file is shown in its folder, and the tab always gives the manual way: Settings → Extensions → Advanced settings → Install Extension. A build whose version has no GitHub release (development) gets a `network` error.
- **Version sync & release pipeline.** `packaging/mcpb/manifest.json` (`manifest_version: "0.3"`) and `packaging/mcpb/icon.png` (512×512) are validated by `pnpm mcpb:check` (`scripts/mcpb.mjs check` + `mcpb validate`). `scripts/mcpb.mjs pack` checks the target executable's magic header, verifies its `initialize` + `tools/list` MCP handshake and `serverInfo.version == Cargo.toml`, writes `cutframe-<version>-<platform>.mcpb` (`windows-x64`, `macos-arm64`) and `<artifact>.sha256`, and `release.yml` checks `manifest.json` version == `Cargo.toml` == tag and uploads both platform bundles to the GitHub release.

---

## 11. One-click setup of the other clients (2026-12-31)

`connect_ai_client` (`src-tauri/src/mcp/clients.rs`) adds a `cutframe` server, launching
`"<this executable>" --mcp`, to the client's per-user MCP settings. No client is started, no account
is needed and nothing leaves the computer.

| Client | File | Used by | Extra keys we set |
|---|---|---|---|
| ChatGPT / Codex | `~/.codex/config.toml` (`$CODEX_HOME` when set) | ChatGPT desktop app, Codex CLI, Codex IDE extension | `tool_timeout_sec = 330` |
| Cursor | `~/.cursor/mcp.json` | the editor; its documentation (2026-12-31) redirects to Grok Build's, whose Agents Window and terminal UI read the same file | `type: "stdio"` |
| Antigravity | `~/.gemini/config/mcp_config.json` | the app, the IDE and the CLI | `timeoutSeconds: 330` |
| Gemini CLI | `~/.gemini/settings.json` | Gemini CLI (it starts servers only in trusted folders) | — |
| Grok Build | `~/.grok/config.toml` | the `grok` terminal UI | — |

- **Files, not deeplinks.** Only Cursor documents an install link; a file works the same way for all
  five, needs no running client and can be tested without one.
- **The rest of the file stays as it is.** JSON is changed as text around our entry (order, number
  format and line breaks of everything else survive); TOML goes through `toml_edit`, which keeps
  comments. An existing `cutframe` entry keeps its other keys (`env`, chosen tools, a timeout); only
  the command and arguments are refreshed and a "disabled" switch is cleared. The write is atomic.
- **A file we cannot parse is not touched** (also JSON with comments): `invalidClientConfig`, and the
  tab names the file and points to the manual setup.
- **Timeouts.** `generate_captions` and `export_video` may wait up to 300 s; Codex cancels a call
  after 60 s and Antigravity after 180 s by default.
- **"Not found on this computer" is a hint, not a lock:** the button also works before the client is
  installed. "Added" means that the file starts this installation, not that the client has been
  restarted.
- **Not possible:** ChatGPT, Gemini and Grok in a web browser reach only servers on the internet.
  Cutframe opens no network port (§7), so they cannot connect.
- **Tests:** unit tests of the edits in `clients.rs`; `08-preferences-locale.spec.ts` clicks all five
  buttons and starts the server from what was written. The e2e build uses `<data dir>/home` instead
  of the home folder, so no test touches the settings of the programs on the computer.
