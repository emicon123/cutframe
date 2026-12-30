# Task 1110: AI dubbing and lip-sync

**Tier:** 4 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `1100` (local TTS/voice cloning), `1010` (MCP translated caption tracks), `0765`/`0775` (face detection and tracking), `0700` (jobs and budgets)
**Spec:** `docs/feature-catalog.md` (`F4.18`, text part of `F3.07`), `docs/design/captions.md`, `docs/design/speech-tools.md`, `docs/design/region-tracking.md`, `docs/design/mcp-recipes.md`, `AGENTS.md`

## Why

Creators reach wider audiences by dubbing videos: same voice, another language, mouth moved to
match. The transcript, translated caption tracks and local TTS/voice cloning exist or are planned
(0710, 1010, 1100). A local lip-sync model with permissively licensed weights completes the pipeline
offline, without a paid dubbing service. This closes the `?` row `F4.18`.

## Features

This row has not been audited yet (`?`). First check the code, set its status in the catalog, and
drop it from the scope if already `done`.

- [ ] `F4.18` AI dubbing / translation with lip-sync — *?*

## Scope

- **architect:** pipeline design + model ADR:
  - Translation source: user's own AI client/MCP route from 1010 (or imported/edited target
    captions) — Cutframe ships no translation model or online translation by default; the target
    language track is reviewed by the user before synthesis.
  - Voice: target lines synthesized with the chosen voice (OS voice or cloned voice from 1100,
    preserving speaker per track where practical); timing fitted to the original line windows
    (time-stretch/atempo within limits or allow tiny retiming; state overflow handling).
  - Lip-sync: local model with verified licence (e.g. Wav2Lip / MuseTalk / similar open model;
    verify weights licence for GPL-3.0-or-later app and commercial/YouTube output; reject
    non-commercial-only weights). Applies to face regions found with the existing YuNet tracker
    (0765), handles profile/small faces/occlusion by leaving the mouth unchanged and saying so;
    tiling/crop to the mouth area for speed; how the corrected face regions enter the shared render
    plan (cached derived patch range like object removal/relighting, preview proxy vs full export
    parity), presets/strength, resolution limits, expected time per second of 1080p on the owner's
    PC and GPU. Download consent (size, SHA-256, resumable, deletable, offline afterwards).
  - Output layout: new audio track with the dub (original kept and mutable/removable), optional
    target caption track, lip-synced video layer or non-destructive derived range with an on/off
    toggle so the user can compare with the original; one undo step for the placement; project
    stays portable/collectable.
  - Consent: cloned-voice profiles from 1100 carry their consent flag; dubbing a third party's
    video carries a clear notice.
- **backend:** dubbing job pipeline on the shared job queue with stages, progress, cancel, retry,
  stale cache; model gating; atomic derived outputs deleted on cancel; tests with a fake TTS +
  fake lip-sync model, ignored real-model tests; golden/parity tests for the lip-sync region; no
  network at edit time after downloads; no API keys.
- **frontend:** *Dub video…* wizard: pick target language/existing translated caption track, voice,
  lip-sync on/off + strength, preview of timing conflicts (lines that overflow their slot), model
  download prompts with sizes, progress/cancel; compare original vs dubbed; add as tracks/layer
  with undo; clear notices for low-confidence faces and consent.

## Non-goals

- Built-in machine translation or online translation APIs in the app (`F3.07` stays MCP/import).
- SaaS dubbing services, API keys, paid models.
- Avatars/talking presenters generated from a photo (`F4.19` is 1120).
- Perfect lip-sync on obscured mouths, extreme close-ups or heavy accents — limits documented.

## Done when

- a short talking-head clip with translated captions (via 1010 route) gets a dubbed audio track in
  the target language and visibly lip-synced mouth motion in preview and export; toggling lip-sync
  restores the original frame bit-identically; original audio stays available; undo removes the dub
  in one step
- a clip with no detectable face or a profile shot shows a clear message and leaves the mouth
  untouched; without models the wizard offers downloads with size/consent and downloads nothing
  implicitly; cancel leaves no partial outputs
- measured synthesis/lip-sync time per second of 1080p on the owner's PC is recorded; licences of all
  weights and output-use terms are stated in the ADR
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests
  for commands, Vitest for UI logic, job tests)
- the row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows
  say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); model licences
  verified in the ADR, downloads only after user consent, no paid service or API key
