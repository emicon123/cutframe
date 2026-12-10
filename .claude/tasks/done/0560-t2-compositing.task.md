# Task 0560: PiP, blend modes, masks, chroma key, canvas presets

**Tier:** 2 · **Agents:** `backend`, `frontend` · **Depends on:** `0520`
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

Layering tools that make overlays and green-screen edits possible.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [x] `F2.62` Picture-in-picture overlays on overlay tracks — *done*
- [x] `F2.63` Blend modes: normal, darken, multiply, colour burn, lighten, screen, colour dodge, add, overlay, soft light, hard light, difference, exclusion — *done*
- [x] `F2.64` Masks: linear, mirror (band), circle, rectangle with rounded corners, heart, star — *done*
- [x] `F2.65` Mask position, size, rotation, feather, invert — *done*
- [x] `F2.66` Chroma key (colour picker, intensity, edge/shadow, spill) — *done*
- [x] `F2.67` Images with transparency (PNG, WebP) composite correctly — *done*
- [x] `F2.68` Video with alpha channel (ProRes 4444, VP9 alpha WebM) — *partial (no VP9 alpha on macOS)*
- [x] `F2.69` Split-screen layout presets — *done*
- [x] `F2.70` Canvas aspect ratio presets: 16:9, 9:16, 1:1, 4:3, 3:4, 4:5, 21:9, 2.35:1, custom — *done*
- [x] `F2.71` Preview guides: safe areas, rule-of-thirds grid, centre lines, social-app UI overlay — *done*

## Scope

- **backend:** blend modes, shape masks with feather/invert, chroma key with spill suppression, alpha from PNG/WebP/ProRes 4444/VP9 alpha, split-screen presets, aspect ratio presets in project settings.
- **frontend:** mask handles in the preview, chroma colour picker, preview guides (safe areas, thirds, centre, social UI overlay).

## Done when

- golden-frame tests for each blend mode and mask shape
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)

## Outcome (2026-12-10)

Design: `docs/design/compositing.md`. All rows done except F2.68 (partial: VP9 alpha needs libvpx,
which the macOS FFmpeg build lacks; ProRes 4444 alpha works everywhere). Goldens in
`crates/engine/tests/golden/compositing/` (13 blend modes, 6 mask shapes, feather, invert, moved
rectangle, chroma key, ProRes 4444 and VP9 alpha). Not manually tested in `pnpm dev`: the
inspector sections, mask handle drags, the eyedropper, the guides menu and split screen are
covered by Vitest and e2e only.
