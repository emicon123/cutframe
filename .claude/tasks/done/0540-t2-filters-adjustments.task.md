# Task 0540: Filters, adjustments and LUTs

**Tier:** 2 · **Agents:** `backend`, `frontend` · **Depends on:** `0530`, `0520`
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`
**Design:** `docs/design/effects.md` §4.2 (effect stacks, adjustment clips), §4.4, §5.1-5.3 (plan, passes, WGSL contract), §9.3 (user presets). Whichever of 0540 / 0570 lands first adds `Clip.effects`, `TrackKind::Adjustment` and the compositor effect path (schema bump)

## Status (2026-12-07)

**Done** (app-core `234e5c3`, engine `61945bb`, IPC `7c8b412`, docs `eed9ff3`, UI `88d8361`). Design
addendum: `docs/design/effects.md` "Task 0540 decisions" and "As built (task 0540 backend)".
`pnpm check` and `pnpm e2e` (12 specs incl. `09-filters-adjust`) pass.

- **Not manually tested:** the new panels in `pnpm dev` with real footage (auto adjust, LUT import of a
  real `.cube`, before/after during playback).
- **Left for later:** effect-parameter keyframes are not shown as timeline diamonds or in keyframe
  navigation (inspector diamonds work); no drop preview on the timeline while a look is dragged.

## Why

Colour looks are expected on day one.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [x] `F2.28` Filter library (look presets) with intensity slider — *done*
- [x] `F2.29` Basic adjustments: brightness, contrast, saturation, exposure, temperature, tint — *done*
- [x] `F2.30` More adjustments: highlights, shadows, whites, blacks, vibrance, fade — *done*
- [x] `F2.31` Detail: sharpen, clarity, vignette, grain — *done*
- [x] `F2.32` Auto adjust (one-click auto exposure/colour) — *done*
- [x] `F2.33` Apply filter/adjustment to all clips — *done*
- [x] `F2.34` Filter or adjustment as its own segment on a track (adjustment layer affecting everything below for its duration) — *done*
- [x] `F2.35` Save own adjustment preset — *done*
- [x] `F2.36` Import LUT (`.cube`) — *done*
- [x] `F2.37` Before/after comparison in the preview — *done*

## Scope

- **backend:** adjustment shader(s) as effect packages, filter presets with intensity, `.cube` LUT import, adjustment segments on tracks, apply-to-all, user presets, auto adjust (simple histogram-based).
- **frontend:** adjustment panel, filter browser, before/after split in the preview.

## Done when

- every adjustment has a golden-frame test; adjustment segment affects only tracks below it
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)
