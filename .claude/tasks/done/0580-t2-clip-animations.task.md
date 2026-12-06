# Task 0580: Clip in/out/combo animations

**Tier:** 2 · **Agents:** `backend`, `frontend` · **Depends on:** `0520`, `0530`
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`
**Design:** `docs/design/effects.md` §4.6 (slots, modifiers on top of keyframed props, proportional scaling for short clips), §3.2 (`animation` manifests)

## Why

One-click motion presets for clips and photos.

## Features

- [ ] `F2.48` Clip in animations (fade, zoom, slide, spin, bounce, blur in) — *partial*: fade, zoom, slide, spin and bounce ship as packages; blur in needs the package shader pass from 0570
- [x] `F2.49` Clip out animations — *done*
- [x] `F2.50` Combo / loop animations — *done*
- [x] `F2.51` Animation duration — *done*
- [x] `F2.52` Ken Burns pan-and-zoom for images — *done*

## Scope

- **backend:** `Clip.animations` (in / out / combo slots, schema bump), animation packages as data (motion curves as modifiers, not generated keyframes), Ken Burns as a combo animation.
- **frontend:** animation tab in the inspector with duration.

## Done when

- in + out animations on one clip do not overlap incorrectly when the clip is short
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)

## Status (2026-12-06) — done, not manually verified

Landed:

- `app_core::effects`: `Clip.animations` (`ClipAnimations` with `in`/`out`/`combo`, `ClipAnimation`,
  `Motion` curves, `MotionValues`); `ClipAnimations::values_at` composes the slots at clip-local time
  and scales in + out by `D / (d_in + d_out)` when they overflow a short clip; a skipped package or
  slot is the identity. Commands `SetClipAnimation`/`SetClipAnimationDuration` (combo replaces
  in/out and vice versa, one undo step, durations snapped to frames), `HistoryLabel` variants,
  `ValidationError::ClipAnimations` (combo excludes in/out); split keeps `in` left, `out` right and
  `combo` on both; schema v9 with its fixture; `ClipView.animations`; `EffectInfo.looping`.
- `effects/`: 13 animation packages (`fade`, `zoom`, `slide` × left/right, `spin`, `bounce` in/out,
  looping `pulse`, `ken-burns`); `bounce-in`/`pulse`/`ken-burns` authored from the design's curve
  shapes.
- `engine`: `build_plan_with` takes the catalog, the plan applies the motion modifiers, and the
  preview/offline/export paths pass the catalog. Plan test
  `clip_animations_modify_the_plan_only_with_the_catalog`; goldens `animation_fade_in_mid` and
  `animation_zoom_in_mid` render the shipped packages.
- `src-tauri`: `set_clip_animation` (catalog check of kind and slot, `defaultDurationMs` fallback)
  and `set_clip_animation_duration` (gesture); the bundled-package test covers every animation.
- `ui`: `features/inspector/AnimationSection.tsx` (three slots, filtered package select, clear,
  duration field, whole-clip note, scaled clip note) and `clipAnimation.ts`; library animation
  tiles apply to the selection on click; en/pl strings and history labels.
- Tests: `cargo test -p app-core`, the engine plan and golden tests, Vitest
  (`clipAnimation.test.ts`, `AnimationSection.test.tsx`, `LibraryPanel.test.tsx`,
  `effects.test.ts`).

Not verified: a manual `pnpm dev` pass (in + out on a short clip, a combo, its duration, Ken Burns
on a photo), and blur in, which needs the package shader pass from 0570 (F2.48 stays partial).
