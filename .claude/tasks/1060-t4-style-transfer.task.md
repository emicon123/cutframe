# Task 1060: Local style transfer / cartoon / anime effects

**Tier:** 4 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `0700` (jobs and budgets), `0570` (effect stack), `0930` (model download pattern)
**Spec:** `docs/feature-catalog.md` (`F4.10`), `docs/adr/0008-effects-as-data.md`, `docs/design/effects.md`, `docs/design/local-cutout.md`, `AGENTS.md`

## Why

Cartoon/anime/painterly looks are a popular instant "style" in consumer editors, and trend cycles
keep bringing new ones. A local style-transfer model with open, verified-compatible weights (e.g.
AnimeGAN-class or a fast neural style model; verify the weights licence) gives these effects offline
with no paid cloud API. This closes the `?` row `F4.10`.

## Features

This row has not been audited yet (`?`). First check the code, set its status in the catalog, and
drop it from the scope if already `done`.

- [ ] `F4.10` Style transfer / cartoon / anime effects — *?*

## Scope

- **architect:** ADR choosing approach and models: preset styles (anime, cartoon, comic, sketch,
  watercolour, oil; at least 3–4 shipped) as local models or shader approximations where quality
  allows; each weight licence verified to allow use in a GPL-3.0-or-later app and commercial/YouTube
  output, with size/speed/memory measured on the owner's PC; one-time download with consent
  (SHA-256, resumable, deletable) for model-based styles, shader/own-code styles without download.
  Design temporal stability (frame-to-frame flicker: flow warp or temporal smoothing), tiling for
  1080p/4K, how the effect lives in the effect stack (data package for shader looks; a model-backed
  effect kind for neural styles, with enable/disable/reorder, strength/mix, keyframes if feasible),
  preview proxy behaviour and preview/export parity.
- **backend:** model-backed effect stage in the shared render plan; background pre-pass/analysis
  when a model style needs per-frame inference (job queue with progress/cancel, cached derived
  frames keyed by content so scrubbing is fast); no-op at mix 0; graceful missing-model state;
  golden frames per style, plan tests, parity scene (preview = export), temporal-stability check
  measured on a panning clip; tests with a fake model plus ignored real-model tests.
- **frontend:** library *Styles* / *Cartoon & anime* category with hover previews, click applies to
  selection (same as filters/effects), inspector strength/mix slider, style rows in the effect stack,
  download prompt with model size and progress/cancel, honest time/space note; before/after compare.

## Non-goals

- Text-to-image generation or img2img from a prompt (`F4.15`), object/scene inpainting (`F4.03`).
- Paid/online style APIs, API keys, mobile/web companions.
- Replacing the existing data-only video effects and filters.

## Done when

- at least 3 styles apply to a 1080p phone clip and look good in preview and export, with visible
  mix control; mix 0 renders bit-identically; no heavy flicker on a panning shot (measured/recorded)
- cancel leaves no partial derived frames or downloads; missing model is clear and re-download works;
  measured time per second of video on the owner's PC is recorded
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests
  for commands, Vitest for UI logic, golden frames for rendering)
- the row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows
  say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); every model licence
  verified in the ADR, download only after user consent, no paid service or API key
