# Task 1100: Local voice cloning for text-to-speech

**Tier:** 4 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `0720` (speech tools: OS TTS, Read aloud), `0700` (jobs and budgets), `0930` (model download pattern)
**Spec:** `docs/feature-catalog.md` (`F4.17`), `docs/design/speech-tools.md`, `docs/design/local-cutout.md`, `AGENTS.md`

## Why

Text-to-speech already exists with the operating system's installed voices (F3.09). A local
zero-shot voice-cloning model with a verified permissive licence lets the creator narrate titles,
captions or whole scripts in their own voice (or a consented voice) offline, without paying for
ElevenLabs-style services. This closes the `?` row `F4.17`; consent and legal handling are part of
the task, not an afterthought.

## Features

This row has not been audited yet (`?`). First check the code, set its status in the catalog, and
drop it from the scope if already `done`.

- [ ] `F4.17` Voice cloning for TTS — *?*

## Scope

- **architect:** ADR and consent policy:
  - Model: open-weights local zero-shot TTS/cloning (e.g. F5-TTS, XTTS-class, Piper — verify
    licences for use in a GPL-3.0-or-later app and for generated audio that users may publish or
    monetise on YouTube; reject non-commercial-only weights). Size (hundreds of MB to GB): explicit
    opt-in download, resumable, SHA-256, deletable, offline afterwards. CPU vs GPU runtime and
    measured speed (real-time factor) on the owner's PC.
  - Voice profiles: created from a user-recorded/imported reference clip (e.g. 10–30 s) stored in
    app data; the UI states clearly that cloning another person's voice needs their consent and
    forbids impersonation; each profile requires an explicit "I have the right to use this voice"
    confirmation; delete profile removes all reference/embedding data. Optional spoken/embedded
    marker? Decide honestly whether any watermark is feasible; at minimum keep generation history
    with text/profile/seed.
  - Voices: language selection (Polish/English at least), text length limits, chunking long text
    with pauses, speaking rate 0.5–2x, optional pronunciation tweaks, one WAV per generation next
    to the project or in the generated-media folder (portable/collectable like F3.09), placed as
    clips on a `Speech N` track in one undo step.
  - Languages other than Polish/English only if the model handles them; say so in the UI rather
    than silently mangling text.
- **backend:** model gating, background job with progress/cancel/retry, atomic WAV write, cancel
  deletes partial files, reuse timeline/mix pipeline (read-aloud from titles and captions like
  F3.09, or any typed text); no network at edit time after download; no API keys; tests with a fake
  model + ignored real-model test; app-data voice profile store with tests (delete removes data);
  project file stores only the voice reference name/metadata, no absolute paths outside the media
  rules.
- **frontend:** *Read aloud* dialog gains voice source (OS voices / My cloned voices), *Manage
  voices…* to create/rename/delete profiles with the consent checkbox and recording/import flow;
  download prompt with size; progress/cancel; honest speed note; outputs added like existing
  Read aloud.

## Non-goals

- Online voice services, paid APIs, API keys.
- AI dubbing with lip-sync (`F4.18` is 1110) and avatars (`F4.19` is 1120).
- Emotion/exaggeration controls beyond rate/pauses/language unless the model supports them reliably.
- Voice conversion of existing recordings (decide in design; probably out of scope).

## Done when

- with a cloned voice profile created from a reference clip, a Polish and an English sentence
  synthesize clearly in that voice, are placed on the timeline, save/reopen/export correctly; the
  OS voices from F3.09 keep working unchanged
- consent checkbox is mandatory and recorded; deleting the profile removes its data from disk;
  without the model, the UI shows the download prompt with size and consent and downloads nothing
  implicitly; cancel leaves no partial files
- measured synthesis speed and model/RAM cost on the owner's PC are recorded in the design doc;
  weights and output licences are stated there
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests,
  Vitest for UI logic, job tests)
- the row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows
  say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); model licence
  verified in the ADR, download only after user consent, no paid service or API key
