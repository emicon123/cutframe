# Task 1000: MCP — agent-driven highlights, markers and range export

**Tier:** 3 · **Agents:** `architect`, `backend` · **Depends on:** `0920`
**Coordinate with:** `0970` (local heuristic variant), `1005` (also extends `export_video`), `1010` (line indices in `get_transcript`)
**Spec:** `docs/design/mcp-server.md`, `docs/design/auto-highlights-edit.md`, `docs/feature-catalog.md` (`F4.12`, `F4.13`; existing `F2.88`, `F2.89`, `F2.100`), `AGENTS.md`

## Why

Let a host LLM on the user's own subscription pick the best moments from a long recording
(`get_transcript`, `capture_frame_at`) and turn them into Shorts: mark candidates on the timeline
and export only those ranges in 9:16. Complements `0970`, which does highlights and auto-edit with
local heuristics and no AI client at all.

## Features

Both rows are already `done` in `docs/feature-catalog.md` through the local heuristics of `0970`
(the *Auto* tab, no AI client). **Do not drop this task for that reason:** this is the MCP/agent
variant of the same rows and remains in scope. On completion, extend each row's evidence note to
name both paths (local heuristics + MCP/agent) instead of reopening the row.

- [ ] `F4.12` Auto highlights: turn a long video into short clips — *done locally via `0970`; MCP/agent variant here*
- [ ] `F4.13` Smart auto-edit: build a cut from selected media and music — *done locally via `0970`; MCP/agent variant here*

## Scope

- **architect:** extend `docs/design/mcp-server.md` (tool catalog + coverage table). Tools to add on
  top of `0920`: project markers (`add_markers` batch — time in seconds, label, optional colour;
  one history step; reuses `AddMarker`; `list_markers`; `clear_markers`), a transcript time filter
  (`get_transcript` with optional `startSec`/`endSec` so long videos fit the context, plus stable
  line indices that `1010` can pair with translations — coordinate so both tasks use the same
  field), and `export_video` gains optional `rangeStartSec`/`rangeEndSec` (validated against the
  timeline, mapped to the existing range export `F2.100`) and optional `aspectRatio` override so one
  host session can export vertical Shorts without permanently changing the project format (or
  decide it just calls `set_project_format` first — pick one). Coordinate the `export_video` schema
  with `1005`, which also adds a cover argument; keep one coherent extension. Decide whether
  creating a new project per Short is needed (YAGNI: probably not; the host opens/saves projects via
  `0920`). Add highlights / auto-edit prompt recipes to `docs/design/mcp-recipes.md`; they complement
  the local *Auto* tab of `0970`, do not replace it.
- **backend:** marker MCP tools mapped to existing undoable commands; `get_transcript` filtering
  and stable line indices (shared with `1010`); `export_video` range (and aspect override if chosen)
  wired to the existing export target; batch export in one call is out of scope (the host calls
  `export_video` per range and polls `get_job_status`). Tests for validation errors (range outside
  the timeline, empty marker list, overlapping ranges).

## Done when

- on a 5–10 min talking-head clip, an MCP host session (manual check with one host) picks three
  ranges from the transcript, marks them, exports three 9:16 files via range export, and the files
  match the previewed ranges frame-for-frame
- marker adds/removes are single undo steps and show on the ruler and in the markers panel
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above in `docs/feature-catalog.md` gets both paths in its evidence note (local heuristics of `0970` + MCP/agent variant); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no API keys or model calls in the app

## Outcome (2026-12-31)

Done; design in `docs/design/mcp-server.md` §6.4, prompts 5 and 6 in `docs/design/mcp-recipes.md`. Checked through the real
`cutframe --mcp` against the running app: markers, transcript lines, and a 9:16 range export whose frames match
`capture_frame_at`. `F4.12` and `F4.13` have both paths in the catalog. Not manually tested: an AI client that picks
three moments of a real 5 to 10 minute talk.
