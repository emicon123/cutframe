# Task 1005: MCP — local AI tools (content search, enhance, cover, cutout, object removal)

**Tier:** 3 · **Agents:** `architect`, `backend` · **Depends on:** `0920`, `0930`, `0940`, `0950`, `0960`
**Coordinate with:** `1000` and `1010` (both extend `export_video` / `get_transcript`), `1020`, `1030`; `1004`, `1007`, `1008` (share the job convention and `cancel_job`: whichever task lands first adds them)
**Spec:** `docs/design/mcp-server.md`, `docs/design/content-search.md`, `docs/design/auto-enhance-cover.md`, `docs/design/local-cutout.md`, `docs/design/object-removal.md`, `docs/feature-catalog.md`, `AGENTS.md`

## Why

`0920` and `0990` gave the MCP host a whole edit, but the local AI features added afterwards
(`0930`–`0970`) live only in the UI. A host cannot find a moment in imported media by describing it,
clean up a clip's colour with one undoable command, suggest and embed a cover, remove a background,
or take a small object out of a clip. Every one of these already has a tested, undoable command or
job in `app-core` / `src-tauri`; the work here is MCP argument mapping, job handling, clear model
gating and tests — not new model behaviour. Everything stays local and offline once the small
models are downloaded; Cutframe still holds no API key or LLM.

## Features

These rows are already `done` in `docs/feature-catalog.md` for the app features (`0930`–`0960`). Do
not reopen them or add duplicate rows: this task adds their MCP surface. On completion append a short
"MCP: …" note to each row's evidence.

- `F4.22` Media content search — `search_content`, indexing job
- `F4.04` Auto enhance — `auto_adjust`
- `F4.21` Smart cover suggestion — `suggest_covers` + cover in `export_video`
- `F4.01` Background removal — `remove_background`
- `F4.09` Person-following effects — through existing `list_effects` / `apply_effect`, needing the cutout analysis
- `F4.03` Object removal — `track_object`, `remove_object`, `restore_object`

## Scope

### Architect first

Extend `docs/design/mcp-server.md` (tool catalog + coverage table, update "Not covered"), and add
prompt recipes to `docs/design/mcp-recipes.md`. No new ADR: all tools map to existing commands, IPC
helpers and the existing job queue (`get_job_status`), with times in seconds at the MCP boundary and
`i64` flicks internally. Decide the exact tool names, schemas and return shapes for the phases
below; keep them closed objects like the existing catalog.

**Model gating (all phases).** The content-search model (SigLIP 2, about 760 MB) and the cutout
model (MODNet, 26 MB) are user-consented downloads. An MCP tool must **never start a model download
implicitly**: when the model is missing, fail with an actionable error naming where in the UI the
user can download it (media panel *Content* search; Inspector *Cutout*). If the design allows an
explicit `allowDownload: true` opt-in, the tool description must say it needs the user's confirmation
first; default is `false`. `0940` object removal and `0950` auto enhance / cover need no download.

### A. Media content search (F4.22) — read-only + indexing job

- `search_content`: query in Polish or English, optional `maxResults` (capped like the UI's 60),
  returns best matches first with `mediaId`, filename, `startSec`, `endSec`, `bestSec` — no pictures
  over JSON IPC. Reject an empty query. No model / no index gives a clear, actionable answer
  (including where to download the model in the UI). Tests with a fake encoder, and an ignored test
  with the real model if practical.
- Indexing: expose the existing content-index job (`start_content_indexing`,
  `get_content_search_status`); decide whether it is one tool plus status in the answer or a
  separate read tool. Returns `jobId`; progress/cancel through the shared job tools. Model gating as
  above. No undo entry (read-only indexing).
- Update the feature row's evidence note once the host can use it.

### B. Auto enhance (F4.04)

- `auto_adjust`: `clipIds`, mapped to the existing `auto_adjust` / `AutoAdjust` command (the same
  path as the inspector's *Auto adjust*). One undo step per clip; media and freeze clips only, with
  existing validation errors surfaced in words. Report what changed (or rely on the summary
  showing the adjustment values); undo restores the original in one step.

### C. Smart cover and cover in export (F4.21) — coordinate with `1000`

- `suggest_covers`: optional `rangeStartSec` / `rangeEndSec`, mapped to existing `suggest_covers`
  (GPU render + `vision::cover`). Return the top 3 candidate timeline times (with their scores /
  reasons) so the host can look at them with `capture_frame_at` and choose. Existing
  `get_job_status` hides a finished job's result payload; either teach it to return the job result
  for these jobs or wait like `export_video` with `waitSec` — architect decides. No GPU preview =
  clear error. No undo entry.
- `export_video` gains an optional cover (e.g. `coverAtSec` mapped to `ExportCover::Frame`; decide
  whether an image path is needed too). `export_video` currently passes `cover: None`.
  **Coordinate with `1000`**, which also extends `export_video` (`rangeStartSec`/`rangeEndSec`,
  `aspectRatio`): keep one coherent schema and avoid two conflicting edits.

### D. Background removal and person-following effects (F4.01, F4.09)

- `remove_background` (or `set_cutout`): toggle background removal on video/photo clips via the
  existing `SetCutout` command (one undo step, includes the removal effect as the inspector does),
  then start the cutout analysis job (`start_cutout`) and return `jobId`; progress and cancel via
  the shared job tools. Model gating as above. A second call must behave like the UI toggle, not
  stack duplicate effects. Validate non-media clips and unknown clip ids clearly.
- Person-following effects: verify `list_effects` + `apply_effect` can apply `person-outline`,
  `person-glow` and `person-trail` (F4.09) and that adding one starts/follows the same cutout
  analysis as the inspector; report missing matte/model clearly. Add a recipe and tests.
- Extend `get_project_summary` so the host can verify cutout state (which clips have background
  removal / a cutout subject and whether the matte is ready or still computing) instead of
  write-only edits.

### E. Object tracking, removal and restore (F4.03) — last phase

- `track_object`: `clipId`, `atSec`, `centerX`/`centerY`, `width`/`height` (normalised 0..1 in the
  clip's upright source picture, as the existing `ObjectTrackingRequest`), mapped to
  `start_object_tracking`; returns `jobId` and, once finished, the new tracked region id. Report
  invalid boxes/clip ranges clearly.
- `remove_object`: `clipId`, `regionId`, optional `margin` (0..=1, default as the inspector), mapped
  to the undoable `RemoveObject` command plus `start_object_removal`; returns `jobId`; a visible
  undoable state change even if the job is cancelled later, matching the UI. `restore_object` maps
  to `RestoreObject` (show the object again without a new run), one undo step.
- Extend `get_project_summary` with tracked regions (id, kind, name, media span) and the removal
  state (removed / shown again / job running) so the host can reference `regionId` and verify the
  result. `0940` uses no model download.
- Out of scope here: custom brush cutout (`F4.02`), face blur, and tracking tools for anything other
  than object removal.

### Cross-cutting

- **Jobs:** all new long-running tools use the existing job queue and follow one convention
  (return `jobId` + poll `get_job_status`, or wait with `waitSec` like `export_video`). Add a
  `cancel_job` tool mapped to the existing `cancelJob` if the design keeps polling; make sure
  `get_job_status` gives finished job results where a tool needs them (cover candidates, region
  id). Never block the main thread; never hang the host.
- **Summary:** `get_project_summary` reports cutout state, tracked regions and object removal so no
  new tool is write-only (follows the rule in `mcp-server.md` §6.2).
- **Catalog/dispatch parity:** the existing test must cover every new tool; add handler tests for
  argument validation, seconds↔flicks, range checks, missing-model errors and job waits in
  `src-tauri/src/mcp/handlers/` and `crates/mcp`.
- **IPC:** prefer `pub(crate)` helpers and existing commands; if a new IPC command is genuinely
  needed (e.g. reading a job result), run `pnpm bindings` and commit `ui/src/bindings.ts`.
- **Recipes:** add prompts to `mcp-recipes.md`: (1) find B-roll/action by description and cut it in,
  (2) clean up phone footage with auto enhance, (3) pick a cover from suggestions and export with
  it, (4) remove a small unwanted object and undo/restore it, (5) a talking head with background
  removal and a person outline.
- **No new catalog rows**; append MCP evidence notes to the rows listed under Features.

## Non-goals

- Custom brush cutout (`F4.02`), brush masks and face tools; objects can only be removed through a
  tracked region here.
- Auto highlights / smart auto-edit (`0970`): task `1000` is the agent variant, and `1004` exposes the
  local heuristic commands; nothing here calls them.
- Scene cuts and looking at source files (`1004`), beats and audio (`1007`), stabilisation and reframe
  (`1008`): separate tasks. Video upscaling (`0980`) and audio sync have no MCP task.
- Downloading or bundling new models, cloud calls, API keys, or changing how models are stored.
- Sending frames over Tauri JSON IPC (`capture_frame_at` stays the visual channel).

## Done when

- On real test media in `pnpm dev`, an MCP host session (manual check with at least one host):
  - `search_content` finds the right moments for a Polish and an English description, after
    indexing; missing model returns the actionable UI message and starts no download;
  - `auto_adjust` visibly improves an under-exposed phone clip and one undo restores it;
  - `suggest_covers` returns three usable times, and `export_video` with the chosen cover embeds
    it; `capture_frame_at` confirms the candidates;
  - `remove_background` cuts the speaker out in preview and export (after the model is present),
    and a person effect follows the person; `get_project_summary` shows the cutout state;
  - `track_object` → `remove_object` takes a small object out, `restore_object` brings it back,
    each as one undo step; cancel and progress work for every new job.
- Every new tool has handler/catalog tests, including missing-model errors, bad ranges and job
  waiting; no new feature regresses the existing `36-mcp-edit` scenario.
- `docs/design/mcp-server.md` (catalog, coverage, not-covered list) and `docs/design/mcp-recipes.md`
  describe the tools and prompts; `docs/feature-catalog.md` rows carry the MCP note.
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts`
  committed; `cargo deny --all-features check` passes if dependencies changed (none expected).
- Architecture rules in `AGENTS.md` hold: model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets; no API keys or model
  calls in the app; no model download without user consent.
