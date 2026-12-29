# Task 0940: Object removal (inpainting)

**Tier:** 4 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0766` (tracking), `0700` (job queue)
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

Removing a small unwanted object (a plate, a logo, a passer-by) from a clip locally, without a cloud
inpainting API.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [x] `F4.03` Object removal from video (inpainting) — *?*

## Scope

- **architect:** ADR choosing a local inpainting model or classical fill (e.g. a LaMa-class model
  with permissive weights; verify the licence) with size, CPU/GPU cost, tile resolution and temporal
  strategy (inpaint keyframes + propagate, or per-frame with motion compensation). Decide how the
  mask is authored (box/brush from the preview, optionally following the region tracker from 0766)
  and stored, how the result is cached per media and range, and how the fill is applied in the render
  graph so preview and export match. Model download with consent (ADR-0011 §4), entirely offline
  afterwards.
- **backend:** "Remove object" background job with progress/cancel; mask + tracked motion stored per
  media/range; inpainted frames cached and applied as a clip pass/effect; undoable; invalidated when
  the source or mask changes. Clear error when no model is downloaded and nothing heavy runs on the
  audio thread.
- **frontend:** mask drawing on the preview, progress, before/after preview, "Remove object" action
  in the clip menu/inspector.

## Done when

- removing a small object from a 10 s 1080p clip leaves no obvious ghosting or smear in preview and
  export, within an acceptable time on the owner's PC (note the measured CPU/GPU time in the catalog)
- model download prompt and cancel/retry work; the job can be cancelled mid-way without corrupting
  the cache
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no network call at edit time

## Result (2026-12-28)

Done without an AI model (ADR-0016), so there is no model download. The mask is an object tracked with F3.38. Design,
measured times and limits in `docs/design/object-removal.md`. Built and measured in the cloud: not manually tested on
phone footage, on a real GPU or on the owner's PC.
