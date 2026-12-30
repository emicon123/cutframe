# Task 1120: Local AI avatars and talking presenters

**Tier:** 4 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `1100` (local TTS/voice cloning), `1110` (lip-sync pipeline), `0600` (stickers/overlays), `0700` (jobs and budgets)
**Spec:** `docs/feature-catalog.md` (`F4.19`), `docs/design/speech-tools.md`, `docs/design/local-cutout.md`, `AGENTS.md`

## Why

Faceless channels and Shorts often need a talking presenter without filming. A local talking-head
model with verified weights can animate a user-provided portrait photo (or a licensed avatar image
they own) from script audio, offline and free, reusing the TTS and lip-sync building blocks of
1100/1110. This closes the `?` row `F4.19`.

## Features

This row has not been audited yet (`?`). First check the code, set its status in the catalog, and
drop it from the scope if already `done`.

- [ ] `F4.19` AI avatars / talking presenters — *?*

## Scope

- **architect:** ADR and design:
  - Input: portrait/photo (user's own or with rights — explicit confirmation) or a short video of
    the presenter; script text (or captions/transcript) synthesized with OS or cloned voice from
    1100, optionally translated (1010). No built-in avatar library / licensed characters (F2.72
    stays `n/a`); no generated faces of real people.
  - Model: local image-to-talking-head / lip-sync model with weights licence verified for a
    GPL-3.0-or-later app and commercial/YouTube output (candidates: SadTalker / MuseTalk / LivePortrait
    class — verify; reject non-commercial weights). Size (GB range: opt-in download, resumable,
    SHA-256, deletable, offline afterwards), CPU vs GPU runtime, measured time per second of
    generated video on the owner's PC, memory budget per 0700.
  - Output: transparent or solid background (reuse cutout matte F4.01 to composite the presenter
    over footage/slides, or keep the original background), placed as a video clip on an overlay
    track with normal transform/effects/keyframes, inserted in one undo step; intermediate frames
    stored as project media (portable/collectable) with cache invalidation; graceful handling of
    head turns/blinks/glasses limits; document what does not work.
  - Provenance/consent: generated clips carry metadata noting local AI generation; UI notice about
    using only one's own likeness/voice or with permission.
- **backend:** generation job on the shared job queue with stages, progress, cancel, retry; cancel
  deletes partial media; model gating; no network after downloads, no API keys; tests with fake
  TTS + fake avatar generator + ignored real-model test; previews/filmstrips for generated clips via
  the normal media pipeline; golden parity if it composes into the render graph.
- **frontend:** *Create presenter…* wizard: choose photo/video, script text or captions, voice,
  background option (cutout on/off), estimate of time/disk and download prompt with size,
  progress/cancel, preview before inserting; result added from the media bin as a normal clip.

## Non-goals

- Deepfake face replacement of existing videos, celebrity likenesses, voice/face cloning without
  consent.
- Online avatar services, paid APIs, API keys.
- Full-body animation, 3D rigs or real-time virtual camera avatars.

## Done when

- a user photo plus script (Polish and English) yields a talking presenter clip with synced audio,
  added on the timeline over a background (cutout on) and exported; project saves/reopens/collects;
  the same voice from 1100 works; OS voice works too
- without the model, the wizard shows the download with size and consent and downloads nothing
  implicitly; cancel leaves no partial output; deleting the model keeps existing projects
  renderable
- measured generation time per second of output and model/RAM cost on the owner's PC are recorded;
  weights and output-use licences are stated in the ADR
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests
  for commands, Vitest for UI logic, job tests)
- the row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows
  say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); model licence
  verified in the ADR, downloads only after user consent, no paid service or API key
