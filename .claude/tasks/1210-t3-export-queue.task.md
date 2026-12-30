# Task 1210: Export queue / batch export for highlights and multiple outputs

**Tier:** 3 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0390` (export video), `0650` (range, cover, saved presets), `0970` (auto highlights / auto edit)
**Coordinate with:** `1200` (export profiles), `1220` (export dialog), `1000` (MCP `export_video` ranges)
**Spec:** `docs/feature-catalog.md` (`F3.70`, extends `F4.12`), `docs/design/export.md`, `docs/design/export-extended.md`, `docs/design/auto-highlights-edit.md`, `AGENTS.md`

## Why

After Auto highlights adds up to ten candidates to the recording, each row has its own *Export…*
which sets the in/out range and opens the dialog again. Making five Reels, or exporting the same cut
for TikTok, Instagram and YouTube, means repeating the dialog and waiting for each job in turn.
A queue runs several exports in the background, one after another, with predictable file names and
per-item progress — still local, no cloud, account or new encoder.

## Features

- [ ] `F3.70` Export queue / batch export (reopened by the owner for short-form work): queue
  several video, audio or still exports with their own range, target and settings, run them
  sequentially in the background, with progress, cancel and remove; add from the export dialog and
  *Export all highlights…* in the Auto tab.
- extends `F4.12`: export all added highlight ranges in one action instead of one dialog per
  highlight.

## Scope

### Architect first

Write `docs/design/export-queue.md` (or a section in `export-extended.md`):

- Queue ownership and lifetime: Rust session queue vs UI list; events for per-item progress and
  finished/failed/cancelled; session-only (cleared on exit) or persisted? Keep the existing export
  worker and progress card working.
- Snapshot semantics: what the project state is for each item (snapshot at enqueue vs when the item
  starts); editing must stay responsive and must not change an already-queued item; highlight ranges
  are timeline times and may refer to clips that move later.
- Output naming: pattern placeholders (`{project}`, `{preset}`, `{index}`, range hint) and a
  collision policy that never silently overwrites (auto-suffix or ask); output folder; sanitising
  file names on Windows; extension by target.
- Queue rules: sequential only, limit on queue length/disk check, failure of one item continues to
  the next with a clear message, cancel current vs remove pending, quit guard while items remain;
  interaction with a direct single export that is already running.
- Keep export settings data as today (no project model fields, no schema change): queue entries are
  export requests, not undoable edits.

### Backend

- Queue manager over the existing export job machinery: enqueue items with their `ExportTarget`
  (video/audio/still, range, cover, settings), start the next item when the previous finishes,
  cancel current, remove pending, per-item status and progress events, output path allocation with
  collision handling, open/reveal per finished item; quit guard covers pending/running items.
- *Export all highlights* path maps the ranges of added highlight clips (or the highlight entries
  stored by 0970) to queue items with the chosen folder, settings and naming pattern; one function
  used by the UI rather than logic in TypeScript.
- Tests: plan/queue unit tests, WARP small exports for multiple ranges, cancellation and failure
  continuation, existing single-export tests unchanged; IPC changes regenerated with `pnpm bindings`.

### Frontend

- Export dialog: primary *Export* remains; *Add to queue* adds the current target/range/settings and
  keeps the dialog open or closes with a toast; queue panel/card outside the preview with item rows
  (range/target summary, status, progress, cancel, remove, move up/down) and a *Start queue* / auto
  start decision from the design; output naming and folder controls.
- Auto tab: *Export all highlights…* action for the added highlight rows, choosing folder and
  preset/naming; each existing row *Export…* can also enqueue its own range. Progress card and done
  notifications stay consistent with 0390/0400/0650.
- PL/EN strings, Vitest for queue state/UI and naming preview, e2e extension of
  `38-auto-highlights-edit` or a new export-queue spec.

## Non-goals

- No parallel encoding, cloud rendering, background work after the app quits, or a CLI/server export
  API.
- No per-item canvas aspect different from the project canvas (each item uses the project's current
  format unless the architect explicitly designs per-item aspect; a mixed 9:16/16:9 batch is out of
  scope here).
- No new feature row for highlights (`F4.12` evidence is extended), no model download, no licensed
  assets, no batch upload to platforms.
- Not an MCP batch tool (only `export_video` parity if the architect decides it is cheap; otherwise a
  follow-up).

## Done when

- A queue of several ranges (e.g. 5 highlights, or the same cut with 2 presets) exports sequentially
  to distinct correctly named files with the right durations and aspect; editing during the run does
  not affect queued items and stays responsive.
- Cancel current, remove pending, reorder (if in design), a failed item followed by successful ones
  and the overwrite/collision rule all work; quit while queued asks first; open/reveal works per item.
- Manual check on Windows with real media, including a Polish file/project name; tests added; e2e
  covers the highlight batch flow or an equivalent queue spec.
- `pnpm check` passes; after IPC changes `pnpm bindings` is re-run and `ui/src/bindings.ts`
  committed; F3.70 is `done` with evidence and the F4.12 note mentions batch export; PL/EN complete.
- Architecture rules in `AGENTS.md` hold (undoable edits stay in the model; export queue does not
  touch project undo history; no frames over JSON IPC).
