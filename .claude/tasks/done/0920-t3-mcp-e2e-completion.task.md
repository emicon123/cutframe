# Task 0920: MCP — Close the Gaps for a Realistic End-to-End Edit

**Tier:** 3 · **Agents:** `architect`, `backend` · **Depends on:** `0900`, `0910`
**Spec:** `docs/design/mcp-server.md`, `docs/feature-catalog.md`, `AGENTS.md`

## Why

`0900`/`0910` gave the connector import, cutting, text, captions, speed/volume/effects, format
and export: an LLM can already make a talking-head short. What it still cannot do is what a
person does in the UI in a few minutes — transitions, transform/opacity/crop with keyframes,
clip in/out animations, track management, shapes/colour cards/adjustment layers, SRT import and
saving/opening project files. Every one of those is an existing, tested, undoable command; the
work here is MCP argument mapping, JSON shaping and tests, not new model behaviour.

## Scope

`architect` first extends `docs/design/mcp-server.md`: the tool catalog for the phases below plus
a coverage table (tool → IPC command → feature ID) and an explicit "not covered" list. No new
ADR: the architecture rules (Rust is the source of truth, edits are commands with undo/redo,
`i64` flicks internally and seconds only at the MCP boundary, no frames over Tauri JSON IPC) are
unchanged.

`backend`, in four phases, each separately shippable and testable:

### A. Transform, keyframes and clip animations (F2.53–F2.59, F2.48–F2.52)

- `set_clip_property` — `positionX`/`positionY`, `scale`, `rotation`, `opacity`, `crop*`; optional
  `atSec` (sets/creates a keyframe, `SetClipProperty` with `at`) and `easing`; a display unit for
  position that matches the inspector (normalised canvas fraction).
- `toggle_keyframe`, `remove_keyframes`, `clear_animation`, `set_keyframe_easing`
  (`ToggleKeyframe`, `RemoveKeyframes`, `ClearAnimation`, `SetKeyframeEasing`).
- `set_clip_animation` (`in`/`out`/`combo` + package id or `null` to clear, optional
  `durationSec`) and `set_clip_animation_duration`.
- `list_animations` — `kind: animation` packages with their slots and default durations.

### B. Transitions (F2.21–F2.27)

- `list_transitions` — `kind: transition` packages with default duration and parameter schemas.
- `set_transition` — `clipIds`, `effectId` (or `null` to remove), optional `durationSec` and
  `params`; the command already applies the transition to the cut *after* each listed clip and
  skips clips without one, so report `applied`/`skipped` instead of failing the whole call.
- `set_transition_duration`, `set_transition_param`, and `apply_transition_to_all_cuts` (one call
  covering every cut of a track, one undo step — the inspector's "Apply to all cuts").

### C. Structure: tracks, shapes, colour cards, adjustment layers (F1.52, F2.34, F2.75)

- `add_track` (kind, index), `remove_track`, `move_track`, `set_track_flag` (muted / hidden /
  locked), so the LLM can lay out audio and overlay lanes itself.
- `add_shape` (rectangle/circle/arrow/line, fill/stroke, start/duration/track) and
  `update_shape_style`; shapes use `AddClips` with `NewClipSource::Shape`.
- `add_color_clip` (colour card) and `add_adjustment_layer` (the existing
  `add_adjustment_clip`: one effect stack over everything below for its range).
- `remove_media` (F1.21) with the `MediaInUse` refusal surfaced as a readable error, so a failed
  import can be cleaned up.

### D. Project files and subtitles (F0.19, F0.20, F3.05, F3.06)

- `save_project` (current file; a clear error when it has none), `save_project_as` (absolute
  path), `open_project` (absolute path), `new_project` (name + optional format). Reuse the
  existing path-taking commands. `open_project`/`new_project` must **refuse when the open project
  is dirty** unless the call passes `discardUnsaved: true`, and say so in the error — an LLM must
  never silently throw away the user's work.
- `import_subtitles` (path, style, positionY): move the body of `import_subtitles_dialog` into a
  `pub(crate)` helper that both the dialog and the MCP call; no dialog in the MCP path.
- `export_subtitles` (caption track, `srt`/`txt`, absolute path): write via
  `app_core::subtitles::write_srt`/`write_txt` without a save dialog.

### Cross-cutting

- Extend `get_project_summary`/`clip_json` so the LLM can verify what it just did: transform and
  crop values, opacity, keyframe times per property, clip animations, the transition after a clip,
  shape style and adjustment-layer clips. Without this every new tool is write-only.
- Keep `crates/mcp/src/tools.rs` and the `dispatch` match in `handlers.rs` in sync: add a test that
  every catalog name has a dispatch arm and every arm is in the catalog.

## Non-goals

- Playback/transport, timeline zoom, selection and pointer gestures (`begin_gesture` etc.).
- Presets/looks (F2.16, F2.17, F2.28, F2.35): an LLM can pass the explicit style and parameters;
  add presets only if a real client needs them.
- Clipboard, compound clips/groups, multicam, motion tracking, remote/LAN.
- No frames over Tauri JSON IPC — `capture_frame_at` stays the only visual channel.

## Done when

- A scripted scenario on the real test media (`%CUTFRAME_TEST_MEDIA%`) runs through MCP end to end:
  import two clips → cut → cross-dissolve → keyframed zoom/position → in/out animation → mute a
  track → shape + adjustment layer → title + SRT import → save project → export MP4, with the UI
  updating live and Ctrl+Z undoing each step.
- Every new tool has handler unit tests (arg parsing, ranges, seconds↔flicks, error messages that
  name the offending key) and the catalog/dispatch parity test passes.
- A fresh Claude Desktop/Code client sees the expanded `tools/list` with valid schemas, and
  `get_project_summary` reports the state each tool wrote.
- `docs/design/mcp-server.md` (catalog + coverage table) and `docs/architecture/` describe the new
  tools; `ui/src/bindings.ts` changes only if a new IPC command is genuinely added (prefer none —
  reuse `pub(crate)` helpers).
- `pnpm check` and `cargo deny --all-features check` pass; `pnpm e2e` still passes (no UI change
  is expected, but the Preferences tab and its tests must keep working).

## Outcome (2026-12-29)

Done with 28 tools; the catalog, the coverage table and what is not covered are in
`docs/design/mcp-server.md` §6.2. No new IPC command and no change in `ui/src/bindings.ts`.

The scenario is `e2e/specs/36-mcp-edit.spec.ts`. It passes on Windows with the real phone footage and
with the fixtures; its frames and the export were looked at.

Not manually tested: a real AI client (Claude Desktop, Claude Code) calling the new tools, and macOS.
