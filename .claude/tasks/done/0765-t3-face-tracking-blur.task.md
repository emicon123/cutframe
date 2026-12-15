# Task 0765: Automatic face tracking with tracked blur

**Tier:** 3 · **Agents:** `architect`, `backend`, `frontend`
**Spec:** `docs/feature-catalog.md` (`F3.39`, `F3.38`, `F2.42`), `docs/adr/`, `docs/design/`, `AGENTS.md`

## Why

The owner asked (2026-12-15) for automatic face tracking with an effect (blur) that follows the
face. Must have: faces + blur. Optional: other objects and other effects. This pulls the face part
of `F3.39` out of `0770` ahead of the rest of that task.

## Scope

- **Must:** detect every face in a video clip, track each face over the clip, and apply a tracked
  `privacy-blur` (blur or mosaic) per face whose centre and size follow the face. One click from the
  inspector; analysis runs in the background with progress and can be cancelled; the result is an
  ordinary undoable edit (keyframes on the existing `privacy-blur` package), editable by hand.
- **Optional:** track a user-drawn region (any object) with a classical tracker; let other effects
  or a text/sticker follow a track (`F3.38`).
- **Out:** stabilisation, auto reframe, scene detection (stay in `0770`).

## Done when

- on real footage a face moving across a 10-second clip stays blurred without manual fixes,
  in preview and export
- app-core tests for the command(s), engine tests for detection/tracking on a committed tiny
  fixture, Vitest for UI logic, a golden or e2e check for the applied result
- `F3.39` (and `F3.38` if done) updated in `docs/feature-catalog.md`; `F2.42` note updated
- `pnpm check` passes; `pnpm bindings` re-run after IPC changes; every new UI string has Polish
- architecture rules hold (undoable commands, no frames over JSON IPC, i64 flicks, LGPL-only)
