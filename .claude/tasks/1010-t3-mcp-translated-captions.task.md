# Task 1010: MCP — translated / bilingual captions

**Tier:** 3 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0920`, `0710` (captions, done)
**Coordinate with:** `1000` (`get_transcript` gains `startSec`/`endSec` filtering and stable line indices)
**Spec:** `docs/design/mcp-server.md`, `docs/design/mcp-recipes.md`, `docs/feature-catalog.md` (`F3.07`, text part of `F4.18`), `docs/design/captions.md`, `AGENTS.md`

## Why

The host LLM translates the transcript into another language and the app puts the translated lines
on their own caption track with the same timings — bilingual captions without a translation model
or an online service in Cutframe (status change for F3.07: the user chose the MCP route on
2026-12-17). Lip-sync dubbing (`F4.18` proper) stays out of scope.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [ ] `F3.07` Bilingual captions / translation — *?* (via MCP; was `n/a`)

## Scope

- **architect:** extend `docs/design/mcp-server.md` (tool catalog + coverage table). Design one tool
  `add_caption_track`: input is an ordered list of lines (`startSec`, `endSec`, `text`, optional
  per-word `words` with relative times), optional style preset name and track name; it builds
  caption clips with the existing caption model/segmentation helpers as one `Batch` (single history
  step). Validation: non-empty, `start < end`, sorted, no overlaps on the same track, clamped to the
  timeline; paragraphs longer than the caption width are split by the existing segmentation.
  Coordinate with `1000`, which also extends `get_transcript`: reuse its stable line indices if it
  lands first, otherwise add them here (same field name in both tasks). Decide how the original
  and translated tracks coexist (two caption tracks, visibility/id per track via `0920` track
  tools); note that keeping the original audio is the default and translation is text-only. Add a
  translate-captions prompt recipe to `docs/design/mcp-recipes.md`.
- **backend:** `add_caption_track` command + MCP tool; `get_transcript` line indices; reuse
  `setText`/`setTextStyle`/export paths untouched (translations are ordinary caption clips, project
  schema unchanged). Errors are clear and leave no partial track.
- **frontend:** nothing mandatory beyond the track showing as a normal caption track; add the
  prompt recipe only. Verify the captions panel handles two caption tracks (listing, editing).

## Done when

- an MCP host translates a Polish transcript to English, calls `add_caption_track`, and a second
  caption track appears in sync (timings identical to the source); both tracks toggle independently,
  and undo removes the translated track in one step
- an old project and exports behave as before; no app-side model or API key is introduced
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no API keys or model calls in the app
