# Task 0750: 10-bit pipeline and better HDR tone mapping

**Tier:** 3 · **Agents:** `architect`, `backend` · **Depends on:** `0700`
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

Curves and HSL need a defined pipeline. Basic HDR→SDR tone mapping (F3.31) moved to Tier 1 (tasks 0310/0320, user decision 2026-11-22); this task may refine the operator once there is a 10-bit working pipeline.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [x] `F3.30` 10-bit (and higher) internal pipeline — *?*

## Scope

- **architect:** ADR on working colour space and bit depth of the render graph (export stays SDR Rec.709); revisit the Tier 1 tone-map operator only if it falls short.
- **backend:** implement per the ADR with golden-frame tests for Rec.709 and HLG/PQ sources.

## Done when

- curves and HSL on a 10-bit source show no banding that the 8-bit path shows
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)

## Result (2026-12-24, not released)

Decision and measurements: `docs/adr/0014-colour-pipeline-precision.md`. The graph already worked in
`Rgba16Float` from the 10-bit source to the canvas (task 0320); the missing part was the step to 8
bits, which now has a fixed ordered dither in the preview, stills and export. The Tier 1 tone map
stays: a softer gamut mapping was tried and rejected without real footage to judge it.

Built in the cloud while the PC was off, on a branch with a pull request, without a version bump.
The curves and HSL half of "Done when" is checked with `adjust` here; 0760 adds the effects. Checked
on 2026-12-25 on an RTX 3070 Ti and an Iris Xe: engine tests, hardware golden frames, hardware
encoders and generated HLG and PQ clips. Not manually tested: `pnpm dev`, real HDR phone footage.
