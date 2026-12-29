# Task 0960: Search media by content (local embeddings)

**Tier:** 4 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0700` (job queue), `0230` (media cache)
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

Find a clip or a moment by describing it ("dog on a beach", "city at night") instead of remembering
the file name. Runs on a local image-text embedding model — no cloud search, no LLM subscription.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [x] `F4.22` Search media by content (natural-language query / visual similarity) — *?*

## Scope

- **architect:** ADR choosing a small local image-text embedding model with permissive weights (e.g.
  a MobileCLIP/CLIP-class ONNX model; verify the licence), embedding dimensions, runtime via
  tract/ONNX (ADR-0013 pattern, CPU first), model size and one-time download with consent
  (ADR-0011 §4). Decide the index storage per project/media (sampled keyframes every N seconds or
  per scene cut, vector file beside the media cache, invalidation on relink/content change), query
  path (embed the text, cosine rank) and the result shape (media + best timestamp). Offline only.
- **backend:** background indexing job with progress/cancel; embeddings cache; a read-only search
  command resolving ranked results to `mediaId` + time range; previews via the existing `media://`
  poster/filmstrip path. No model edits, so no undo entry.
- **frontend:** the media panel search box gets a "Content" mode next to the current name search
  (`F1.20`); query in English (and optionally Polish), results list with an approximate timestamp
  and a click to open/jump; "indexing…" state and a fallback when no model is downloaded.

## Done when

- searching "bicycle" / "rower" finds the right moment among test media in the top 3 results
- the index survives reopening the project and is rebuilt for changed/relinked media
- search is instant after indexing and works fully offline once the model is downloaded
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no network call at edit/search time

## Result (2026-12-29)

Done in the cloud, version 0.11.6: ADR-0017, `docs/design/content-search.md`. Measured numbers and limits are in the
catalog row. **Not manually tested**: the app on the owner's PC, real phone footage, the speed there.
