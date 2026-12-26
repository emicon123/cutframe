# Task 0780: Smooth slow motion, motion blur, denoise

**Tier:** 3 · **Agents:** `backend`, `frontend` · **Depends on:** `0770`
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

Image quality and retiming tools.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [x] `F3.35` Smooth slow motion (optical-flow frame interpolation) — *?*
- [x] `F3.36` Frame blending for speed changes — *?*
- [x] `F3.37` Motion blur — *?*
- [x] `F3.42` Video denoise — *?*

## Scope

- **backend:** optical-flow interpolation, frame blending, motion blur, temporal denoise — GPU shaders or analysis jobs as appropriate.

## Done when

- 0.25× optical-flow slow motion renders without obvious artefacts on a test clip
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)

## Result (2026-12-26)

Done; design and limits in `docs/design/retime-image-processing.md`. Not manually tested on phone footage or on
a real GPU (only measured on natural clips with a software renderer).
