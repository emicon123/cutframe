# Task 0360: Direct manipulation in the preview

**Tier:** 1 · **Agents:** `frontend`, `backend` · **Depends on:** `0350`
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

Dragging and scaling in the player is the main way people place overlays.

## Features

- [ ] `F1.64` Direct manipulation in the preview: drag to move, corner handles to scale, handle to rotate — *partial* (built and tested; not manually tested in `pnpm dev`)
- [ ] `F1.65` Selecting an element in the preview selects its clip on the timeline — *partial* (built and tested; not manually tested in `pnpm dev`)
- [ ] `F1.66` Snapping guides in the preview (centre, edges) — *partial* (built and tested; not manually tested in `pnpm dev`)

## Scope

Design: `docs/design/preview-manipulation.md` (architect note, 2026-11-29) and ADR-0005 amendment
2026-11-29 (pointer input goes to the webview through `HTTRANSPARENT`; the engine publishes the
layout and draws handles and guides). Starts after `0350` has landed (`build_plan` fills
`LayerPlan.transform` and `crop`).

- **architect:** done (design note + ADR-0005 amendment).
- **step 0 (manual, `pnpm dev`):** confirm a press, pointer moves, Ctrl+wheel and a CSS cursor over
  the native preview reach the webview. If not, stop: the fallback in the ADR-0005 amendment needs
  its own amendment first.
- **backend** (design §11 steps 1-3): `LayerPlan::visible_quad` / `pivot` and
  `render/overlay.rs` (`layout`, `tessellate`, `OverlayPass`, `overlay.wgsl`) drawn in the preview
  present pass after the shared render graph and only while paused, so export never contains it;
  `SetOverlay` with a present-without-composite path; layout publishing (`ArcSwap` + `on_layout`);
  IPC `set_preview_overlay(PreviewOverlay)`, `get_preview_layout() -> PreviewLayout`, event
  `preview-layout`, constant `CLIP_SCALE_MAX` if 0350 has not exported it; `pnpm bindings`.
  Tests: layout unit tests, proptests of the layout contract (position, scale, rotation, flip),
  WARP overlay pixel test, `OfflineRenderer` has no overlay.
- **frontend** (design §11 steps 4-5): pure `features/preview/manipulate.ts` (hit-test with
  selected-layer priority, move / uniform and Shift-free scale / rotation with Shift 15°,
  snapping to canvas and layer edges and centres within 6 CSS px, Alt disables), the pointer state
  machine `features/preview/pointer.ts` driving `set_clip_property` gestures (`position`,
  `scale`, `rotation`; one undo step per drag, Escape cancels), click selects the clip (selection
  is UI state, `timeline-editing.md` §6.1), `overlaySync.ts`, layout in `previewStore`, cursors,
  and the new pan rules (left-drag pans only off layers when zoomed, middle-drag always). Press
  while playing only pauses.

## Done when

- move/scale/rotate in the preview equals the inspector values; one undo step per drag
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `docs/architecture/05`, `07` and `08` describe the as-built overlay, layout event and preview pointer handling
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)

## Status (2026-11-29, branch `claude/project-thread-z58xeb`)

- [ ] **Move/scale/rotate in the preview equals the inspector values; one undo step per drag:**
  both send the same `setClipProperty` values on the same model (one gesture per drag, Vitest
  and app-core gesture tests). Not manually tested in `pnpm dev`.
- [ ] **Step 0 of the design (pointer input over the native preview reaches the webview):** relies
  on the child window's `HTTRANSPARENT`; not manually tested. Fallback documented in ADR-0005
  (amendment 2026-11-29).
- [ ] **Every feature end-to-end in `pnpm dev` with tests:** engine layout and overlay tests (incl.
  a WARP pixel test and property tests of the transform composition), Vitest for hit-testing,
  drag math, snapping and the state machine. Not manually tested.
- [x] **Catalog rows updated:** F1.64–F1.66 (partial: not manually tested).
- [x] **`pnpm check` passes; `pnpm bindings` committed.**
- [x] **Architecture rules:** drags are undoable gestures; the overlay never enters the render graph
  or export; no frames over IPC.
- Also in this task: multi-clip inspector edits now change only the edited field on each clip
  (field-level `PropertyValue` variants, one history entry).
- Known limits: preview drags act on one clip (multi-layer moves are a non-goal); keyframed
  properties start from their base value (keyframes are task 0520).
