# Task 0350: Clip inspector: transform, crop, opacity, canvas

**Tier:** 1 · **Agents:** `backend`, `frontend` · **Depends on:** `0320`, `0250`, `0260`
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

Basic look of each clip; the inspector shows only project info today.

## Features

- [ ] `F1.70` Transform: position, scale, rotation — *partial* (built and tested; not manually tested in `pnpm dev`)
- [ ] `F1.71` Non-uniform scale (lock/unlock aspect) — *partial* (built and tested; not manually tested in `pnpm dev`)
- [ ] `F1.72` Opacity — *partial* (built and tested; not manually tested in `pnpm dev`)
- [ ] `F1.73` Flip horizontal / vertical; rotate 90° — *partial* (built and tested; not manually tested in `pnpm dev`)
- [ ] `F1.74` Crop (free and fixed ratios) with crop handles in the preview — *partial* (built and tested; not manually tested in `pnpm dev`)
- [ ] `F1.75` Fit / fill / stretch to canvas — *partial* (built and tested; not manually tested in `pnpm dev`)
- [ ] `F1.76` Canvas background: colour, blur of the clip itself, image — *partial* (built and tested; not manually tested in `pnpm dev`)
- [ ] `F1.84` Reset a property / reset all — *partial* (built and tested; not manually tested in `pnpm dev`)
- [ ] `F1.85` Numeric entry for every slider (type exact values) — *partial* (built and tested; not manually tested in `pnpm dev`)

## Scope

Design: `docs/design/timeline-editing.md` (§3.6, §4.10–4.11, §7), `docs/design/clip-speed-audio.md` (§6 inspector shell) and `docs/design/render-graph.md` (§4.1 `LayerPlan`, §4.2 background pass, §12 golden frames).

- **backend:** the keyframe-ready properties (`VisualProps`: position, scale, rotation, opacity, flip, crop, fit mode) and `Project.background` (colour, blur, image) are already in the model since 0260; `set_clip_property(clips, value, phase)` with every `PropertyValue` kind (visual ones included) is built by task 0370 (`docs/design/clip-speed-audio.md` §3.4); this task adds `reset_clip_properties` (including the `preservePitch` key) and renders them and the canvas background in the render graph through the shared `app-core` evaluation (`Animated::at`): `build_plan` fills `LayerPlan.transform` (fit, scale, rotation, position, flip), `crop` and `opacity`; the layer pass applies them with premultiplied-over blending; the background pass adds `Blur` (separable Gaussian of the main-track source texture at a quarter of the render size, with fill) and `Image` (an image layer with fill). Nothing new in the convert pass or the readers.
- **frontend:** a **Transform** section (position, scale with aspect lock, rotation, opacity, flip, rotate 90°, crop, fit) in the selection-driven inspector shell that 0370 builds, using its shared slider + numeric-entry component (gesture phases); reset per property and reset all.

## Done when

- each property renders identically in preview and in a golden-frame test (`OfflineRenderer` on WARP, render-graph §12), including `Blur` and `Image` backgrounds
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)

## Status (2026-11-29, branch `claude/project-thread-z58xeb`)

- [x] **Each property renders identically in preview and in a golden-frame test, incl. Blur and
  Image backgrounds:** 13 golden frames on WARP; a WARP test renders one scene through the preview
  compositor and through `OfflineRenderer` and gets byte-identical pixels.
- [ ] **Every feature end-to-end in `pnpm dev` with tests:** app-core command tests, plan unit tests
  (incl. a 108-case reference grid of the composition), golden frames, Vitest for the Transform and
  Canvas sections. Not manually tested in `pnpm dev` (incl. the native colour picker in WebView2).
- [x] **Catalog rows updated:** F1.70–F1.76, F1.84, F1.85 (partial: not manually tested; F1.74
  also misses crop handles in the preview).
- [x] **`pnpm check` passes; `pnpm bindings` committed.**
- [x] **Architecture rules:** every change is an undoable command; same render graph for preview
  and export; no frames over IPC.
- Known limits: a field edit on a multi-clip selection sends the first clip's full value (e.g.
  both position axes) to every clip; per-axis or relative property values would fix it later.
