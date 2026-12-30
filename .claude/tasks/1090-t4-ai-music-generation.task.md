# Task 1090: Local AI music generation

**Tier:** 4 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `0610`/`0730` (audio pipeline), `0611` (LUFS/limiter), `0700` (jobs and budgets)
**Spec:** `docs/feature-catalog.md` (`F4.16`, audio side of `F5.04`-style content), `docs/design/audio-basics.md`, `docs/design/audio-polish.md`, `docs/design/voiceover`-flow in `audio-basics.md`, `AGENTS.md`

## Why

Background music is a top need for YouTube and Shorts, and built-in licensed music libraries are
out of scope (F2.87 `n/a`). A local text-to-music model with weights licensed for generated-output
use gives copyright-clear background beds offline without a paid service. This closes the `?` row
`F4.16`.

## Features

This row has not been audited yet (`?`). First check the code, set its status in the catalog, and
drop it from the scope if already `done`.

- [ ] `F4.16` AI music generation — *?*

## Scope

- **architect:** ADR choosing a local model and verifying (a) the weights licence is acceptable for a
  GPL-3.0-or-later app and (b) the licence lets the user publish/monetise the generated audio on
  YouTube (reject non-commercial weights for output, or do not ship them). Candidates: MusicGen
  (small/medium), Stable Audio Open, MAGNeT-class — compare quality, generation speed on CPU vs GPU,
  RAM/VRAM, model size (GB range: explicit opt-in download, resumable, SHA-256, deletable, offline
  afterwards). Design parameters: prompt, optional negative prompt (if supported), duration
  (e.g. 10–120 s), seed, BPM/key hint if the model supports it, instrumental only vs with vocals
  (only if a permissively licensed model does it well; otherwise instrumental only), stereo 44.1 or
  48 kHz output resampled to project rate, loudness note. Output flow: generated WAV saved into the
  project's media folder (portable/collectable, like extracted audio F2.77), imported as audio
  media, one undo step to add the track/clip at the playhead; history/gallery of generations in the
  dialog with prompt+seed metadata; regenerate with a new seed.
- **backend:** generation job on the shared job queue with progress (tokens/steps), cancel, retry;
  model gating, never implicit download; energy/arrangement limits; no network at edit time after
  download; no key; WAV written atomically, deleted on cancel; tests with a fake generator +
  ignored real-model test; export/preview unchanged (ordinary audio clip).
- **frontend:** *Generate music…* action in the media bin / audio library area: prompt fields,
  duration, seed, generate button with estimated time/disk and download state, progress/cancel,
  in-dialog player preview, *Add to timeline* vs *Save to media*; clear licence note ("generated
  locally, free to use" only if verified).

## Non-goals

- AI songwriting with lyrics/vocals, stem separation (`F3.23` n/a) and voice cloning (`F4.17` is 1100).
- Online music generators, paid APIs, API keys.
- A bundled music library (`F2.87` stays `n/a`).

## Done when

- with the model downloaded, two prompts generate two audible music beds (no clicks, no clipping,
  usable level) that can be added to the timeline, mixed with voice, saved, reopened and exported;
  the same seed reproduces the same audio on the same build
- without the model, the UI offers the download with size and consent; nothing downloads
  implicitly; cancel leaves no partial model/audio; deleting the model keeps projects renderable
- generation time, RAM/VRAM use and disk needs on the owner's PC are recorded in the design doc;
  the weights licence and generated-output terms (including commercial/YouTube use) are stated there
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests
  for commands, Vitest for UI logic)
- the row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows
  say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); model licence
  verified in the ADR, download only after user consent, no paid service or API key
