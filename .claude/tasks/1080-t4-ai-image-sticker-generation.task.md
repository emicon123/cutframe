# Task 1080: Local AI image and sticker generation

**Tier:** 4 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `0930` (model download + cutout), `0600` (stickers/shapes), `0700` (jobs and budgets)
**Spec:** `docs/feature-catalog.md` (`F4.15`), `docs/design/stickers-shapes.md`, `docs/design/local-cutout.md`, `AGENTS.md` ("Purpose" and hard constraints)

## Why

Creators want quick on-theme images, backgrounds and stickers ("a watercolour mountain sunrise",
"a cartoon coffee cup sticker") without a stock library or a paid cloud generator. A local
text-to-image model with verified weights and transparent-background composition (reusing the
existing MODNet cutout for stickers) keeps everything offline and free. This closes the `?` row
`F4.15`.

## Features

This row has not been audited yet (`?`). First check the code, set its status in the catalog, and
drop it from the scope if already `done`.

- [ ] `F4.15` AI image / sticker generation — *?*

## Scope

- **architect:** ADR choosing a local model and verifying its weights licence is acceptable for a
  GPL-3.0-or-later app and for images the user may publish or monetise on YouTube (state clearly
  whether generated output is unrestricted; OpenRAIL-style use restrictions must be surfaced in the
  UI if unavoidable; reject non-commercial-only weights). Compare candidates (e.g. SD 1.5 / SDXL
  Turbo / SDXL-class ONNX/GGUF running through `tract`/wgpu or CPU), model size (multi-GB: explicit
  opt-in, resumable download with SHA-256, deletable, offline afterwards), RAM/VRAM and generation
  time per 1024 px image on the owner's PC vs a discrete GPU. Design the generation job (prompt
  text, negative prompt, seed, steps, size/aspect within budgets, allow/deny prompt safety), a
  small gallery of recent generations in the media bin, inserting the result as a normal image clip
  or as a sticker on an overlay track (transparent background: run existing cutout/matte or model
  alpha), and where generated files live (project media folder vs app-data library) so projects
  stay portable and collectable (`F3.60`).
- **backend:** background job on the shared queue with progress/cancel/retry; model gating (never
  download implicitly, clear actionable error); save PNG/JPEG into media with one `importMedia`-like
  undo step; prompt/seed metadata stored for reproducibility; reuse image pipeline (alpha, HDR-safe
  SDR, previews/filmstrips); tests with a fake generator + ignored real-model test; no network at
  edit time after model download; no API key.
- **frontend:** *Generate image…* dialog (prompt, negative prompt, seed, size, style presets, button
  with estimate of time/space, progress/cancel, "model needed" prompt with download size), result
  preview with *Use as clip*, *Use as sticker* (if alpha/cutout succeeds) or *Discard*; keyboard and
  screen-reader reachable; no UI freeze while generating.

## Non-goals

- Online image generators, accounts, API keys, paid services.
- Video generation or editing existing photos with prompts (img2img, inpainting) — separate future
  work.
- A bundled asset library of generated images.

## Done when

- with the model downloaded, two prompts produce two usable images inserted into a project as a
  clip and as a sticker with background removed; the project saves, reopens and exports correctly;
  seed reproduces the same image on the same build
- without the model, the UI offers the download with size and consent, and nothing downloads
  implicitly; cancel leaves no partial download/output; deleting the model keeps existing projects
  renderable
- generation time and model/RAM cost on the owner's PC are recorded in the design doc; the weights
  licence and output-use terms are stated there
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests
  for commands, Vitest for UI logic, golden frames for rendering)
- the row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows
  say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); model licence
  verified in the ADR, download only after user consent, no paid service or API key
