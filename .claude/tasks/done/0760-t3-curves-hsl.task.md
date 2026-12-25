# Task 0760: HSL and curves

**Tier:** 3 · **Agents:** `backend`, `frontend` · **Depends on:** `0750`, `0540`
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

Precise grading beyond basic adjustments.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [x] `F3.25` HSL: per-hue-range hue/saturation/lightness — *?*
- [x] `F3.26` Curves: master, R, G, B, hue-vs-sat, etc. — *?*

## Scope

- **backend:** HSL and curves shaders as effect packages.
- **frontend:** curves editor and HSL controls in the inspector.

## Done when

- curves and HSL edits preview in real time during playback
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)

## Result (2026-12-24, not released)

Design: `docs/design/curves-hsl.md`. HSL and curves are parameters of the `adjust` package, not
packages of their own, so presets, "apply to all", adjustment layers and compare work with them.
Curves cannot be keyframed.

Built in the cloud on a branch with a pull request on top of 0750, without a version bump. Then
measured on the PC (RTX 3070 Ti, Intel Iris Xe): with every curve and HSL slider set
(`CUTFRAME_PLAYBACK_GRADE=1`), 4K30 HDR and 1080p30 playback drops no frames. Not tested: real phone
footage, 60 fps material.

Also fixed on this branch: an export could fail with "mapping a staging buffer failed" when another
thread (the preview, a second export) used the GPU at the same moment (`export/nv12.rs`,
`render/offscreen.rs`).
