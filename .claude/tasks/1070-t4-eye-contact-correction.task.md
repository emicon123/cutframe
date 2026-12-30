# Task 1070: Eye-contact correction

**Tier:** 4 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `0765` (face detection/tracking), `0700` (jobs and budgets), `0930` (model download pattern)
**Spec:** `docs/feature-catalog.md` (`F4.11`), `docs/adr/0013-face-detection-and-tracking.md`, `docs/design/local-cutout.md`, `docs/design/region-tracking.md`, `AGENTS.md`

## Why

Talking-head creators with a teleprompter or a camera off to the side get footage where the speaker
does not look into the lens. A local gaze-correction model with permissively licensed weights fixes
this offline, without a paid cloud service. This closes the `?` row `F4.11`.

## Features

This row has not been audited yet (`?`). First check the code, set its status in the catalog, and
drop it from the scope if already `done`.

- [ ] `F4.11` Eye-contact correction — *?*

## Scope

- **architect:** ADR verifying a local model (open weights, licence permits use in a GPL-3.0-or-later
  app and commercial/YouTube output; e.g. a face/gaze-redirection model; if none is acceptable, stop
  and report rather than wiring a paid API). Design: applies to a clip's face region(s) found with
  the existing YuNet detector/tracker (0765), per-face strength 0–100 %; fallback/limitation when
  the face turns away, is partly covered or eyes are closed; how the corrected pixels enter the
  render graph (model pre-pass producing per-frame face patches or a cached derived variant, so
  preview and export match); one-time download with consent (size, SHA-256, resumable, deletable,
  offline afterwards); CPU vs GPU runtime and measured time per second of 1080p on the owner's PC.
- **backend:** background job on the job queue (`0700`) with progress, cancel, retry, cache keyed by
  source content + detection; effect-like clip entry one undo step, enable/disable, strength; no-op
  at 0 %; preview proxy/low-res vs full export quality with identical result at the same resolution;
  missing-model and no-face states are clear, never crash; tests with a fake model + ignored
  real-model test; golden frames and preview/export parity.
- **frontend:** Inspector *Framing → Eye contact* (toggle, strength, progress/cancel, download
  prompt with size and honest time/space note); library card; clear "no face found" note and
  "model needed" state; before/after compare (`F2.37`).

## Non-goals

- AI avatars / generated presenters (`F4.19`), face swap/deepfakes, beauty retouch (`F4.07` is 1040).
- Online APIs, paid services, API keys.
- Working on profiles or footage without visible eyes; no promise of perfection.

## Done when

- a talking-head clip where the speaker looks slightly off-camera visibly gains eye contact in
  preview and export; strength 0 is bit-identical; two faces on screen work; a no-face clip shows a
  clear message
- cancel leaves no partial download/output; deleting the model keeps projects renderable with a
  missing-model state; measured time per second of video is recorded on the owner's PC
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests
  for commands, Vitest for UI logic, golden frames for rendering)
- the row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows
  say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); model licence
  verified in the ADR, download only after user consent, no paid service or API key
