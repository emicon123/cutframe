# Task 1004: MCP — look at source media, scene cuts and Auto edit

**Tier:** 3 · **Agents:** `architect`, `backend` · **Depends on:** `0920`, `0770` (scene cuts), `0970` (auto edit), all done
**Coordinate with:** `1005` (content search over MCP is its phase A; `cancel_job` and the way finished jobs give results are shared: whichever task comes first adds them), `1350` (more Auto edit options), `1030`
**Spec:** `docs/design/mcp-server.md`, `docs/design/auto-highlights-edit.md`, `docs/design/motion-analysis.md`, `docs/feature-catalog.md` (`F1.17`, `F4.13`, `F4.12`), `AGENTS.md`

## Why

The biggest limit an AI client reported (2026-12-31): to see any footage it must first put it on the
timeline and take single frames with `capture_frame_at`. It cannot look into a file, see movement, find
the cuts in a recording or use the app's own analysis, so it picks shots nearly blind. The app has all
of this: decoding for thumbnails (`media/previews.rs`, `sampled_frames`), scene detection
(`start_scene_detection`) and Auto edit (`start_auto_edit_analysis`, `plan_auto_edit`,
`create_auto_edit`).

## Scope

### Architect first

Extend `mcp-server.md` (catalog, coverage, "Not covered") with names, schemas and size limits. No ADR and
no model change expected. Pictures travel as MCP image content, as in `capture_frame_at`, never
through Tauri's JSON IPC.

### A. Frames and contact sheets from a file (most important)

- `capture_media_frames`: `mediaId` and either `atSec` (one or a few source times) or a range
  (`startSec`, `endSec`, `count`, default evenly over the whole file). One time gives one picture; more
  give one **contact sheet** with the source time printed on each tile. Limit tiles and total pixels
  so that an answer stays small for a client; say what was left out.
- Upright (rotation), tone-mapped like the preview, photos included. No timeline change, no undo entry, no
  seek of the user's preview; offline media gives a clear error.
- **Movement:** MCP clients read pictures, not video. A dense sheet of a short range (for example 12
  frames over 2 s) is the answer to "in motion"; the tool description says so. Offer the same sheet for
  a range of the *timeline* (`capture_frame_at` with a range, or a second tool), so that transitions,
  animations and speed ramps can be checked.
- Decode off the main thread, below-normal priority, cancellable; measure on the 4K HEVC test files.

### B. Scene cuts

- `detect_scenes` for a media or a clip: returns the source times of the cuts **without editing**, so a
  client can choose. Today `start_scene_detection` only splits a clip; keep that as an option
  (`split: true`, one undo step).

### C. Auto edit and highlights

- Auto edit: prepare (job), plan (segments with media, source range, reasons for unused media) and create
  (one undo step), with the options of the *Auto* tab (pace, length, quiet clip sound, excluded
  moments). The plan must be readable without creating anything.
- Highlights: the ranges with their reasons and text from `find_highlights`, for a client that works
  without a transcript. Adding them maps to `start_adding_highlights`.
- Stale analysis, busy lanes and offline media answer in words, as in the UI.

### Cross-cutting

- One convention for jobs (`jobId` and `get_job_status`, or `waitSec`), handler and catalog tests, a step in
  `e2e/specs/36-mcp-edit.spec.ts`, and recipe 6 of `mcp-recipes.md` rewritten: look at the files first, then
  build the edit.

## Non-goals

- Content search: `1005` phase A. New Auto edit options: `1350`.
- Sending video files or audio to the client.

## Done when

- with an empty timeline a client describes what happens in each imported file, names good source ranges
  and builds a cut from them (manual check with one real client)
- a contact sheet of a two-second range shows the movement; photos, rotated and HDR files look right
- scene cuts of a long recording come back as times and nothing is edited
- a client prepares, reads and creates an auto edit; one undo removes it
- `mcp-server.md`, `mcp-recipes.md` and the catalog notes are updated; `pnpm check` passes

## Result (1.0.6)

Done as scoped; design in `mcp-server.md` §6.6. Not manually tested with a real AI client.
