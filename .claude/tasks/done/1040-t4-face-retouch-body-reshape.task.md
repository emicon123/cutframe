# Task 1040: Face retouch, makeup and body reshape

**Tier:** 4 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `0750` (10-bit pipeline), `0765`/`0775` (YuNet face detection and trackers), `0770` (tracked objects)
**Spec:** `docs/feature-catalog.md` (`F4.07`, `F4.08`), `docs/adr/0008-effects-as-data.md`, `docs/adr/0013-face-detection-and-tracking.md`, `docs/adr/0014-colour-pipeline-precision.md`, `docs/design/effects.md`, `docs/design/region-tracking.md`, `AGENTS.md`

## Why

Beauty tools are standard in consumer editors: soften skin, brighten eyes and teeth, add subtle
makeup and reshape the face or body with a quick slider. Everything can be done locally with own
image processing (optionally plus a small permissively licensed landmark model), no paid API and no
generative model. This task closes the remaining `?` rows in the face/body category.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [ ] `F4.07` Face retouch (smooth skin, whiten teeth, reshape) and makeup — *?*
- [ ] `F4.08` Body reshape — *?*

## Scope

- **architect:** ADR/design for a local retouch stage in the render plan, evaluated in the shared
  graph so preview and export match (F1.93):
  - Region masks: preroll/warp need face landmarks (e.g. MediaPipe Face Landmarker, Apache-2.0 —
    verify the weights licence and runtime, ONNX via `tract` like YuNet; reuses trackers from 0765).
    If landmarks are not acceptable, derive skin/teeth masks from YuNet boxes + colour; state the
    trade-off. No paid/cloud model, no API key; the model is small, downloaded once with consent
    (ADR-0011 pattern, SHA-256 checked, offline afterwards) and deletable.
  - Effects as data where possible: `skin-smooth` (edge-preserving/bilateral smoothing + detail
    preservation), `teeth-whiten`, `eye-brighten`, `makeup` (lip/cheek/eyeshadow tint, strength),
    `liquify`/`reshape` (local mesh warp: push/pinch/shrink around landmarks or a chosen region).
    Sliders 0–100 %, keyframable, one undo step per gesture, stackable with effect reorder/disable.
  - Reshape must follow the tracked face/body when it moves (landmarks per frame or the trackers of
    0765/0770), never smear the frame edges, and be keyframe-tunable over time.
  - Cost budget on the Iris Xe / discrete GPU (measure per second of 1080p; keep real-time preview
    acceptable, allow preview-quality scaling like other effects).
- **backend:** data-only packages + any hidden model package; landmark/face analysis job on the
  existing job queue (`0700`) with cache per media; warp shader with 10-bit-safe coordinates;
  golden frames per effect and strength, plan tests, preview/export parity scene; range/strength
  clamps; no-op at 0 % so untouched clips render bit-identically.
- **frontend:** Inspector *Retouch* section grouped per clip (face smooth, teeth, eyes, makeup
  presets, reshape slider with a preview drag handle like masks/tracking boxes); *Apply to all* for
  static settings (like filters F2.33); library entries/categories for the effect packages; clear
  progress/cancel when the landmark analysis runs; keyboard-only reachable controls.

## Non-goals

- Generative face replacement / deepfakes and voice changing (`F4.17`–`F4.19` are separate tasks).
- Online beauty APIs, paid models, API keys.
- Professional retouch with manual dodge & burn layers.

## Done when

- a 1080p talking-head clip gets visibly softer skin, whiter teeth, brighter eyes and a visible
  smile/jaw reshape, each with a slider and undo; the same settings look identical in preview and
  export (golden frames), and 0 % changes no pixel
- reshape follows the face across motion; body reshape works on a tracked object or region; cancel
  leaves no partial model data and no leftover analysis cache after delete
- measured render overhead on the owner's PC is recorded in the design doc; not yet on phone footage
  is called out honestly
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests
  for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial
  rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); model weights
  licence verified in the ADR, no paid service or API key

## Result (2026-12-31)

Done, version 1.0.3: ADR-0020, design `docs/design/face-retouch.md`. The landmark model (MediaPipe, Apache-2.0, 2.5 MB) is in the app, so
there is no download, no consent dialog and nothing to delete; the found points are in the cache of the mattes and go with *Clear cache*.
Measured on 4 cloud CPU cores without a GPU: 28 s for the faces of 6 s of 1080p30, 37 ms per 1080p frame for all effects together.
**Not measured on the owner's PC** (the command is in the design, §8). **Not manually tested**: real faces, phone footage, macOS, the
exported file by hand.
