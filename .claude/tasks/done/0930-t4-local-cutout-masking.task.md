# Task 0930: Local cutout — background removal, custom cutout, person-following effects

**Tier:** 4 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0765` (done), `0700` (job queue)
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

Green-screen-free background removal and cutouts that follow a person or object. A local
segmentation model run on the CPU (like face detection in ADR-0013), with no cloud service and no
subscription.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [x] `F4.01` Background removal for people (auto cutout) — *?*
- [x] `F4.02` Custom cutout: click/brush to select an object, track it through the clip — *?*
- [x] `F4.09` Body effects that follow a person (outline, glow, trail) — *?*

## Scope

- **architect:** ADR choosing an offline segmentation model and runtime. Candidates with permissive
  weights must be checked first (e.g. MODNet, U2-Net, MediaPipe Selfie Segmentation): weight licence,
  size, input resolution, alpha quality on hair/edges, inference cost on CPU (tract/ONNX, reusing
  the ADR-0013 pattern; optional GPU later). One-time model download with consent (ADR-0011 §4).
  Decide how per-frame mattes are cached (keyframe + interpolation or sparse) and how a raster matte
  enters the render graph as a texture without crossing JSON IPC. Decide whether a background-removal
  matte is a clip property/effect and how custom cutout reuses the region box/tracker from 0766.
- **backend:** background inference job with progress/cancel, matte cache per media (invalidated on
  relink), render-graph pass applying the matte to the clip (preview and export share it). Undoable
  commands for "Remove background" toggle and for the cutout prompt/track. Custom cutout: brush/box
  selection stored in the project and tracked over the clip; exported frames match preview.
  Person-following effects: outline, glow and trail driven by the matte edge (dilated matte), with
  colour/thickness/feather properties.
- **frontend:** inspector "Remove background" toggle with model download prompt/status; brush/box
  cutout drawing on the preview (reusing the overlay from 0766); effect picker for outline/glow/trail.

## Done when

- a talking-head clip with a busy background has the background removed in preview and export, with
  a stable edge for at least 10 s of real test footage (no flicker)
- a custom cutout of an arbitrary object follows it through a clip without manual keyframes
- an outline/glow effect follows the person across cuts inside a clip
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no network call at edit time — everything runs offline after the model download

## Result (2026-12-29)

Done with MODNet (people) and SlimSAM-77 (tracked objects) on the CPU, ADR-0018, design
`docs/design/local-cutout.md`. Built, measured and run end to end on the owner's PC, also with the real people model on
10 s of real footage from the switch in the inspector to the exported file. Known limits: object cutouts are slow
(about 10 times the clip's length) and let pieces of a similar background through; the brushes were tested with the
made-up model only; not manually tested on phone footage.
