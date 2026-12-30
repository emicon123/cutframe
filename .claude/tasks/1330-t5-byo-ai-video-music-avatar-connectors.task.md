# Task 1330: Bring-your-own-key AI video, music and avatar connectors

**Tier:** 5 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `1270` (connector platform/vault), `1300` (AI capability layer/consent/cost UX), `0700` (jobs), `0390`/`0230` (media/audio import)
**Coordinate with:** `1040`–`1120` (local AI features: music, voice cloning, lip-sync, avatars, style transfer, upscaling), `1110` (AI dubbing), `1120` (avatars), `1090` (AI music), `1200` (9:16 profiles), `1220` (captions), `1290` (Lottie/animation), `1150`/`1320` (publishing)
**Spec:** `docs/feature-catalog.md` (`F5.17`, related `F4.05`–`F4.19`), `docs/design/connectors.md`, `docs/design/ai-connectors.md`, `AGENTS.md`

## Why

AI video generation, AI music/SFX, voice cloning and talking avatars/lip-sync are among the most
popular short-form tools. Local model tasks keep those features free and offline where possible,
but some users already pay for a cloud AI service with higher quality or capabilities. The AI
connector layer from `1300` can expose these capabilities with the user's own key: generate a
vertical clip, a track, a voiceover or an avatar video inside Cutframe and land it in the timeline
as normal project media — optional, explicit, cost-confirmed, no Cutframe account or keys.

## Features

- [ ] `F5.17` Bring-your-own-key AI video, music and avatar connectors built on `1300`: text/
  image-to-video clips, music/SFX generation, voice cloning (with consent) and lip-sync/avatar
  presenter clips from audited providers; generated media added as normal project media with
  provenance/licence metadata.

## Scope

### Architect first

Extend `docs/design/ai-connectors.md` / `connectors.md`:

- Capability contracts: `generateVideo` (text/image-to-video, aspect 9:16/1:1/16:9, duration,
  resolution, optional reference image, start/end frame if supported), `generateMusic`/`generateSfx`
  (prompt/style, duration, instrumental/vocals if available), `cloneVoice` + `synthesizeSpeech`
  (explicit recorded consent, ownership statement, deletion/revocation where provider allows),
  `lipsync` / `avatar` (image/audio or text to talking video). Request/result shape, async polling
  and result download, usage/cost metadata, moderation/content-policy errors.
- Provider audit: verify which providers offer public APIs to individual accounts and terms that
  permit importing/exporting generated results; implement audited adapters (video, music, voice/
  lip-sync/avatar), report providers that are unavailable/blocked instead of faking; allow an
  OpenAI-compatible/custom endpoint if useful. No signed URLs/secrets in logs/project.
- Safety/consent: voice cloning and avatar/talking-head require explicit consent checkbox/recorded
  sample confirmation and a note about prohibited impersonation/deepfakes and provider terms;
  block cloning of another person without confirmation; surface provider moderation; user owns
  rights to uploaded images/audio. No bypassing watermarks, quotas or moderation.
- Output handling: generated video/audio downloaded into project assets (durable, never regenerated
  on export), imported as normal media/clip with provenance (provider, model, prompt, seed,
  date, terms acknowledgement, provider job id), aspect/resolution mapped to canvas and `1200`,
  cancel/job failure/partial result cleanup, retry policy, cost estimate/confirmation using `1300`
  UX. No schema change unless provenance needs one; no frames over JSON IPC.
- Where each entry point lives (Media/Library *Generate* or inspector), and how local Tier 4
  features and cloud connectors coexist (source selector Local/Cloud, local stays default/offline).

### Backend

- Adapters for video generation, music/SFX, voice cloning/TTS, lip-sync/avatar on `1300` layer:
  multipart uploads (images/audio), async job create/poll/cancel, download result with size/time
  limits, validation of file type/duration, extraction to project media/audio assets, atomic
  writes, progress events, error mapping (auth/quota/moderation/timeout/expired job), provenance
  records; tests with fake servers (create/poll pending→done/failed, cancel, moderation, quota,
  malformed output, large download, resume/retry), no secrets in logs/config/project; `pnpm bindings`.

### Frontend

- Generate dialogs/panels reachable from Media panel *Generate* / Library *AI* (or context actions):
  - **Video**: prompt, optional start/end/reference image (from project media/files), aspect
    (default current canvas, 9:16 option), duration/resolution where supported, provider/model,
    cost/terms confirmation, progress/cancel, result added to media bin/at playhead.
  - **Music/SFX**: prompt/style, duration, instrumental toggle if supported, provider/model,
    confirmation, progress, result added to audio media and optionally an audio track.
  - **Voice/avatar/lip-sync**: text or audio script, choose existing voice or clone with consent
    flow, avatar/presenter image pick with rights/consent notice, aspect/duration, confirmation,
    progress, result added as video/audio media.
  - Show provider/model/uploaded data/cost/terms before generation; connection settings in
    Preferences → Connectors → AI services; clear disconnected/unsupported/error states; PL/EN
    strings; Vitest for each dialog/validation/consent gate; e2e with fake server.
- Local Tier 4 flows remain unchanged; no cloud options shown without a configured connector.

## Non-goals

- No Cutframe keys/accounts/billing/proxy; no training or fine-tuning; no real-time streaming
  generation; no bulk/queued generation farm.
- No deepfake/impersonation without consent; no bypassing provider content policies, watermarks or
  quotas; no scraping web UIs or cookie reuse.
- No new local models in this task (existing Tier 4 tasks own local implementations); no automatic
  publishing of generated results (`1150`/`1320` remain explicit actions).
- No bundled music/voices/avatars/images.

## Done when

- With the owner's own API key (manual check on Windows where available) and fake-server tests,
  the app can generate and import: (1) a 9:16 short AI video clip from text/image, (2) an AI music/
  SFX audio asset and place it on an audio track, and (3) a voice-cloned or lip-sync/avatar clip
  from an audited provider; each shows provider/model/uploaded data/cost hint/terms, requires
  confirmation, supports progress/cancel and records provenance.
- Generated media behaves like ordinary media in the timeline, preview, export, save/reopen and
  collect; failed/cancelled jobs leave no partial assets; disconnecting removes keys and keeps
  generated project media; no secrets appear in logs/config/project; offline/local flows work
  unchanged.
- Tests (fake-server backend, consent/validation, Vitest, e2e), provider audit/design notes and
  setup docs committed; `pnpm check` passes; `pnpm bindings` committed; catalog `F5.17` and related
  rows (`F4.10`–`F4.19` as notes, `F5.16`, `F2.113`/`F2.116` if touched) updated; PL/EN complete;
  architecture rules in `AGENTS.md` hold (integer flicks, no frames over JSON IPC, LGPL-only
  FFmpeg, no reference-product names/assets).
