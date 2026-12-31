# Task 0980: Video upscaling / quality enhancement

**Tier:** 4 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0700` (jobs and budgets), `0320` (hw decode)
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

Make old/phone/low-resolution clips look cleaner in a local, offline pipeline (e.g. 480p/720p source
to 1080p), without a paid cloud upscaler.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [ ] `F4.05` Video upscaling / quality enhancement — *?*

## Scope

- **architect:** ADR choosing a local upscaling model (e.g. a Real-ESRGAN-class ONNX model with
  permissive weights; verify the licence): target scales (2x/4x), tile size and overlap, runtime
  (wgpu compute / D3D or CPU fallback), memory budget, expected speed on the integrated GPU and on a
  discrete GPU, and model size + one-time download with consent (ADR-0011 §4). Decide where the
  upscaled output lives: a derived media/range in the cache (like a proxy, original untouched) that a
  clip can reference, with preview/export parity.
- **backend:** background "Upscale" job with progress/cancel producing the derived media; clip
  variant reference and cache invalidation; export uses the upscaled variant; graceful fallback when
  hardware/budget is insufficient (per 0700 budgets), never blocking the UI.
- **frontend:** "Upscale clip" action with scale choice, progress and a clear note about time/space;
  before/after comparison in the preview; toggle to the original.

## Done when

- a 640x360 or 720p test clip upscaled 2x is visibly cleaner in preview and export than the plain
  bicubic scale, in acceptable time on the owner's PC (record measured time per second of video)
- cancel leaves no partial derived media; deleting the derived media restores the original cleanly
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no network call at edit time

## Result (2026-12-31)

Done, version 1.0.0: ADR-0019, design `docs/design/video-upscaling.md`. 2x only; the model is in the app, so nothing is
downloaded. The result is project media beside the project, not a cache entry, so clearing the cache cannot lose it.
Measured: 7.1 frames/s at 640 x 360 and 1.7 at 1280 x 720 on a cool RTX 3070 Ti Laptop, several times slower when hot.
The milder of two models ships, because the licence of the stronger one's base could not be verified.
**Not manually tested**: macOS, the owner's own old footage, playback of a 1440p result on the Iris Xe.
