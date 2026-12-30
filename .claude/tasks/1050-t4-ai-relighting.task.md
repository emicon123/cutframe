# Task 1050: AI relighting

**Tier:** 4 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `0700` (jobs and budgets), `0930` (model download pattern), `0750` (10-bit pipeline)
**Spec:** `docs/feature-catalog.md` (`F4.06`), `docs/design/local-cutout.md`, `docs/design/auto-enhance-cover.md`, `docs/adr/0018-local-segmentation-and-mattes.md`, `AGENTS.md`

## Why

Phone and indoor footage is often lit badly. Consumer editors now offer "relight" presets (golden
hour, studio, soft window, warm light, rim light). A local image-to-image relighting model with
permissively licensed weights gives this offline, without a paid cloud service. This closes the `?`
row `F4.06`.

## Features

This row has not been audited yet (`?`). First check the code, set its status in the catalog, and
drop it from the scope if already `done`.

- [ ] `F4.06` AI relighting — *?*

## Scope

- **architect:** ADR choosing a local relighting approach and verifying the model licence (open
  weights whose licence allows use in a GPL-3.0-or-later app and commercial/YouTube output;
  candidate class: IC-Light-style diffusion relighting, or a lighter physics/curve-based relight if
  the model cost is too high — compare quality, speed and memory, verify before implementation; if
  no acceptable model exists, stop and report instead of wiring a paid API). Design: presets
  (direction/colour/strength), optional mask or tracked subject (reuse `F4.01`/`F3.38` so only the
  subject or only the background is relit), one-time download with consent (size, SHA-256,
  resumable, deletable), tiling/overlap for 1080p/4K, CPU vs GPU runtime, expected time per second
  of video on the owner's PC vs discrete GPU, memory budget per `0700`, how the result is stored
  (derived media/variant beside the project or effect-stage at render time — pick one consistent
  with cutout mattes and proxy/cache), and preview/export parity.
- **backend:** background job on the shared job queue with progress, cancel, retry and stale
  caching; output as a derived frame range keyed by content; apply as effect-like clip entry with
  enable/disable, strength and preset, one undo step; preview uses the derived result (or a fast
  low-res pass) and export the full-quality one; graceful fallback when model/GPU/budget is missing;
  no network at edit time after download; tests with a fake model plus ignored real-model test;
  golden frame per preset.
- **frontend:** *Relight* section in the Inspector (preset tiles, strength, option to limit to
  subject/background, progress/cancel, "model needed" download prompt with size), library entry,
  clear note about time/disk; before/after via existing compare (`F2.37`); no crash when the model
  is absent.

## Non-goals

- Full AI retexturing, background replacement or generative fill (`F4.15` covers image generation;
  background removal is `F4.01`).
- Online APIs, paid services, API keys.
- HDR export; the pipeline stays SDR.

## Done when

- an under-lit indoor clip relit with a preset looks clearly better in preview and export than
  before; strength 0 is bit-identical to the original; subject-only and background-only work
- cancel leaves no partial download/output; deleting the model keeps existing projects renderable
  (clear missing-model state) and re-running restores them; measured time per second of video is
  recorded on the owner's PC (and, if tried, a discrete GPU)
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests
  for commands, Vitest for UI logic, golden frames for rendering)
- the row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows
  say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); weights licence
  verified in the ADR, model downloaded only after user consent, no paid service or API key
