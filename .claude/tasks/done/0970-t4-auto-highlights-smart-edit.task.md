# Task 0970: Auto highlights and smart auto-edit (heuristics, no LLM)

**Tier:** 4 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0720` (transcript), `0740` (beats), `0770` (scene detection)
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

Turn a long recording into reviewable short candidates and build a first cut from selected clips and
a music track, using the signals the app already computes (transcript, audio energy, faces, scene
cuts, beats). Heuristics only — no LLM, no model download, no subscription.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [x] `F4.12` Auto highlights: turn a long video into short clips — *done*
- [x] `F4.13` Smart auto-edit: build a cut from selected media and music — *done*

## Scope

- **architect:** confirm heuristics only (no model ADR; short design section). Highlights: score
  candidate windows on a long clip from speech density and speech segments (transcript, 0710),
  audio loudness/energy envelope, face presence (vision crate), motion/activity and scene cuts
  (0770); select non-overlapping windows for a requested duration (e.g. 15/30/60 s); deterministic
  and adjustable. Smart auto-edit: distribute selected media across beat markers (0740), cut inside
  each clip at scene cuts (0770) or on beats, trim to its best segments by the same score, output a
  review list before applying. Decide the review data structures and the single `Batch` command that
  applies the result to the timeline (undoable in one step).
- **backend:** highlight candidate computation and the "apply highlights" command (copy ranges as
  clips, optional auto-reframe to 9:16 from 0770); auto-edit "build cut" command from selected media
  + chosen audio, landing cuts within one frame of beats; both undoable as one history entry.
- **frontend:** "Auto highlights" dialog (duration, count, review list with preview, apply);
  "Smart auto-edit" dialog (pick clips + music, preview sequence, apply); progress for long analysis.

## Done when

- a 10-minute talking-head clip yields at least 3 reviewable highlight candidates, none of them
  silent or blurred, and applying them is one undo step
- auto-edit of selected clips to a 120 BPM track lands cuts within one frame of the beats and trims
  clips at scene cuts where available
- both flows work end-to-end in `pnpm dev` and have tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)

## Result (2026-12-30)

Done, version 0.11.11: `docs/design/auto-highlights-edit.md` (measured times in §3.4). The two dialogs of the scope became
one non-modal *Auto* tab, so the preview stays usable. No new golden frames: nothing is drawn in a new way.
**Not manually tested**: the owner's own long recordings, real phone clips cut to a real song, an hour of 4K.
