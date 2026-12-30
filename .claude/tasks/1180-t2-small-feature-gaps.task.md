# Task 1180: Small feature gaps and catalog refresh

**Tier:** 2 — **Agents:** `architect` (catalog audit), `backend`, `frontend` — **Depends on:** `0350` (transform), `0360` (preview manipulation), `0560` (masks/compositing), `0510`/`0590` (text), `0570`/`0580` (effects/animations), `0650` (export extended)
**Spec:** `docs/feature-catalog.md`, `docs/design/preview-manipulation.md`, `docs/design/effects.md`, `docs/design/export-extended.md`, `AGENTS.md`
**Coordinate with:** `1230` (text on covers is its own task)

## Why

Auditing the catalog for the YouTube feature review turned up a handful of small, clearly scoped
gaps that are `partial` for a single missing piece, plus a few stale notes contradicting done tasks.
They need no model, licence or paid service and close visible rough edges.

## Features

First verify each item against the code and update the catalog; the list below is the known set.

- [ ] `F1.74` Crop handles in the preview (free and fixed-ratio crop) — crop fields exist in the inspector, handles are missing
- [ ] `F2.42` Drag handles for the privacy-blur / mosaic region on the preview (ellipse/rect, centre/size), keyframable like masks
- [ ] `F2.48` Blur-in clip animation package (the only missing clip in-animation; shader pass on top of the existing animation package)
- [ ] `F2.97` Export dialog range row defaults to the timeline in/out range when it is set (currently always starts as whole timeline)
- [ ] Stale `partial` notes in the catalog that contradict later done tasks (e.g. `F2.44` package previews, `F2.47` library drag/drop, `F2.55` keyframes on filter/effect params) — audit and mark `done` with evidence or list what truly remains

## Scope

- **architect:** verify the four gaps and the stale notes in `docs/feature-catalog.md`; if a gap is
  actually `done` or no longer applicable, update the row and drop it. No ADR expected (all use
  existing patterns); write short notes in the linked design docs only where behaviour is undecided
  (crop handle snapping/aspect lock UX).
- **backend:** blur-in animation package (`effects/blur-in/effect.json` + shader if needed, or
  motion-curve/opacity implementation matching existing in-animations) with golden frame/tests;
  crop-region/param plumbing already exists; any export-dialog default needs no backend change
  unless the range contract changes.
- **frontend:** preview crop overlay with corner/edge handles + presets (free, 16:9, 9:16, 1:1,
  4:3) using one `setClipProperty` gesture and undo; privacy-blur region handles on preview
  (drag centre, resize handles, keyframe at playhead), snapping consistent with masks; Library
  shows blur-in for the In slot and inspector Animation offers it; export dialog initialises range
  from the timeline in/out; Vitest + e2e for each visible flow.

## Non-goals

- New effects/models/libraries or any item outside the rows listed above.
- Replacing the existing inspector fields; handles are additions and stay keyboard-reachable via
  fields.
- Re-auditing Tier 4/5 rows (separate tasks).

## Done when

- each listed gap works end-to-end in `pnpm dev`: crop handles crop and survive undo/redo and
  export; privacy blur can be dragged and keyframed on the preview; blur-in animates a clip in;
  export range prefills from in/out; the catalog rows and notes match the code
- golden frames cover blur-in; preview/export parity where applicable; Vitest for UI logic; e2e
  touching each flow
- each row touched is updated in `docs/feature-catalog.md` (status + short evidence note)
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no paid service or
  model
