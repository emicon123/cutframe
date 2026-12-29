# Task 0950: Auto enhance and smart cover suggestion (heuristics, no model)

**Tier:** 4 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0540` (colour adjustments), `0650` (cover), `0765` (faces)
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

One-click "looks better" colour for phone footage and a cover frame picked from the sharpest, best-lit
face frame — both with classical statistics and the existing local face detector, so no ML model, no
LLM and no subscription.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [x] `F4.04` Auto colour correction / auto enhance — *?*
- [x] `F4.21` Smart cover/thumbnail suggestion — *?*

## Scope

- **architect:** confirm heuristics only (no model ADR needed; record the decision in the catalog row
  and a short design section). Auto enhance: sample frames across the clip, compute luma histogram
  percentiles, grey-world colour balance and saturation; map to bounded, non-destructive adjustments
  (black/white points, white balance, contrast, saturation) expressed as the existing colour
  adjustments/an effect, and decide the sampling stride. Smart cover: score candidate frames by
  sharpness (Laplacian variance), face size/centring using the existing YuNet `vision` crate,
  exposure/contrast and colourfulness, penalising blurred transitional frames; define top-3 output.
- **backend:** analysis function/job producing auto-enhance parameters and top cover candidates (JPEG
  previews via the existing `media://` poster path). Applying auto enhance is one undoable command
  per clip; picking a cover reuses the existing cover command (F2.105).
- **frontend:** "Auto enhance" button in the inspector (with reset/undo via the normal history);
  cover picker shows three suggested frames with a thumbnail and "Use" action.

## Done when

- auto enhance on a flat/underexposed phone clip visibly improves it without clipping highlights or
  shifting skin tones, and undo/redo restores the original in one step
- the cover suggestion picks a sharp face frame as the first candidate on a talking-head clip, and
  never suggests a black/blurred frame
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)

## Result (2026-12-29)

Done with heuristics and the existing face detector; design, rules and limits in `docs/design/auto-enhance-cover.md`.
Auto enhance extends the F2.32 button instead of adding a second one. Built in the cloud: not manually tested on phone
footage, on a real GPU or on the owner's PC.
