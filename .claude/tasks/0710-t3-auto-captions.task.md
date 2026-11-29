# Task 0710: Auto captions and subtitle files

**Tier:** 3 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0510` (job mechanism: the existing `JobManager`, no `0700`; per-word highlight: minimal version here, no `0590`)
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`
**Design:** `docs/design/effects.md` §4.7 (caption tracks, word timings, karaoke), §8, §12 and §12.1 (jobs)

## Why

Auto captions are one of the most used features in short-form editors.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [ ] `F3.01` Auto captions: local speech-to-text with language selection — *?*
- [ ] `F3.02` Caption editor: list of lines, edit text, timing, split/merge lines — *?*
- [ ] `F3.03` Batch styling of all captions; caption style presets — *?*
- [ ] `F3.04` Word-level highlight (karaoke-style) captions — *?*
- [ ] `F3.05` Import subtitles (SRT, ASS, LRC) — *?*
- [ ] `F3.06` Export subtitles (SRT, TXT) and burn-in on export — *?*

## Scope

- **architect:** model ADR — local speech-to-text (e.g. whisper.cpp, MIT), model download vs bundle, size, CPU/GPU cost, languages incl. Polish, word timestamps.
- **backend:**
  - caption model per `effects.md` §4.7: `TrackKind::Caption` (overlay section), text clips with optional `words: Vec<CaptionWord>` (clip-local times, byte ranges), `TextStyle.highlight`; schema bump + fixture; word re-timing on text edit, split and merge in `app-core`.
  - **minimal job subset (instead of 0700):** run transcription with the existing `JobManager::start_dedicated` (below-normal priority), the existing cancel flag and `job-progress` / `job-finished`; add `JobStage` keys `downloadingModel`, `extractingAudio`, `transcribing`; a single-slot guard (one transcription at a time, `busy` otherwise, like `ExportSlot`); apply the result through `JobHost::edit` as one `AddCaptions` command (one undo step). No priorities, per-kind limits or job list.
  - **minimal karaoke (instead of 0590):** the plan picks the word active at the frame and passes its byte range + `highlight`; the 0510 text renderer applies a fill (and optional background rectangle) override to that range only, without reflow. No stored per-character styles.
  - SRT/ASS/LRC import and SRT/TXT export as pure parsers/writers in `app-core` (file I/O in `src-tauri`, `spawn_blocking`); burn-in is the normal render of the caption track (hidden track = not burned in).
- **frontend:** caption editor (list, edit, split/merge, timing), batch styling (one `set_text_style` over all clips of the track), a few caption style presets as `TextStyle` data in the UI (names in `ui/src/i18n`; 0590 moves presets to the library later), karaoke highlight toggle and colour.

## Done when

- a 5-minute Polish clip is captioned offline with editable, correctly timed lines
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)
