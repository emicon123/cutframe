# Task 1300: Bring-your-own-key AI service connectors (speech, translation, TTS, images)

**Tier:** 5 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `1270` (connector platform/credential vault), `0700` (jobs), `0710` (captions pipeline), `1010` (translated captions design), `0390` (media/audio import), `0510`/`0600` (assets/overlays), `0990` (metadata)
**Coordinate with:** `1040`–`1120` (local AI tasks), `1330` (AI video/music/avatar connectors), `1000`/`1005` (MCP tool parity), `1220` (captions/hashtags), `1150` (connected-account UI)
**Spec:** `docs/feature-catalog.md` (`F5.16`, related `F3.01` captions, `F4.15` image generation, `F4.16` music, `F4.17`–`F4.19`), `docs/design/connectors.md`, `docs/design/captions.md`, `docs/design/mcp-server.md`, `AGENTS.md`

## Why

The Tier 4 tasks bring local, offline AI (captions, cutout, upscaling, style transfer, relighting,
music, voice, avatars). They are free and private, but some users would rather use a paid cloud AI
service they already subscribe to — for quality, speed or features a local model does not reach.
With the connector platform (`1270`) Cutframe can let them add their own API key/account and use
that provider, while users with no key keep the local/offline experience unchanged. Cutframe never
ships a key, never pays the bill and never makes a request without showing what is sent.

## Features

- [ ] `F5.16` Bring-your-own-key AI service connectors: user-configured cloud AI providers behind
  one capability layer, as optional alternatives to local models. First wave end-to-end:
  speech-to-text (auto captions), translation (translated captions), text-to-speech/voiceover and
  image generation; extension points for later capabilities (`1330`).
- [ ] Provider/model/voice selection, up-front cost/credit estimate where the provider exposes it,
  consent showing uploaded data and provider terms, progress/cancel, local usage ledger, no
  Cutframe account or proxy.
- [ ] Generated results are ordinary project media/clips with provenance (provider, model,
  prompt, date, terms acknowledgement) via `1270`.

## Scope

### Architect first

Add an AI-services section to `docs/design/connectors.md` (or `docs/design/ai-connectors.md`):

- Capability interface: `transcribe`, `translate`, `synthesizeSpeech`, `generateImage` with a
  common request/result shape (audio bytes/text/duration/word timings, image bytes, model metadata,
  usage; streaming/async if a provider requires it) and provider adapters built in Rust. Support
  providers with public APIs for individual accounts — verify API access, terms permitting editor
  integration and output use; implement only audited providers. Consider an OpenAI-compatible
  custom base-URL connector so users can point at other compatible services/local gateways.
- Credentials/network: reuse `1270` vault/consent; per-request confirmation for uploading media
  (audio, seed image) with provider + model + approximate size/cost; never upload the whole project,
  never run in background; key test connection; disable/disconnect removes keys; no secrets in
  logs/errors/project files.
- Safety/privacy: provider content policies and moderation errors explained; retention note (the
  provider processes the request under its terms); user confirms they have rights to upload voices/
  people/media; no voice cloning in this task (only provider preset voices; cloning in `1330`);
  rate limits/cancel/timeout mapped to translatable errors; local-only history of requests/costs in
  app data (no telemetry/cloud sync).
- Integration contracts:
  - transcription produces caption clips with word timings when available, through the same
    `addCaptions`/job pattern as `0710`, with source selector Local/Cloud; one undo step;
  - translation feeds the `1010`/translated-captions model/UI (coordinate so the data model and
    command are shared, not duplicated);
  - TTS creates a generated audio asset (saved in project assets) and places it on an audio track
    with undo; voice/model/language/speed options per provider; text length/format limits;
  - image generation creates a generated image asset in the media bin (and can be used for stickers/
    backgrounds/covers through existing flows) with aspect/size options including 9:16; size/cost
    limits; seed image upload only with explicit confirmation.
- Cost/usage UX: show provider-configured price hint/usage when returned; never guarantee price;
  clear statement that billing is between the user and the provider.

### Backend

- Provider adapters on the `1270` capability layer: HTTP multipart/JSON, auth, retries/rate-limit
  backoff, cancellation, error mapping (auth/quota/moderation/network/invalid input), timeouts;
  audio format conversion with existing FFmpeg paths (only where needed); image/audio decoding and
  validation; job stages with progress/cancel; cache/dedupe generated assets by request hash if
  appropriate; provenance/licence records; commands/IPC for capabilities and model/voice listing
  (cached, refreshable); tests with a fake HTTP server (success, auth failure, quota, moderation,
  cancel, timeout, malformed response), no secrets in logs/config/project; `pnpm bindings`.

### Frontend

- Preferences → Connectors → **AI services**: provider cards/keys, test connection, default
  model/voice, disconnect, terms link; clear “no key = local models only” copy.
- UI touch points:
  - Transcription dialog (`TranscriptionDialog`): source Local (existing models) or Cloud
    provider/model, cost/upload notice, progress/cancel; fall back clearly if disconnected.
  - Translated captions dialog: cloud translation provider/language, mapping to shared model.
  - Text-to-speech / voiceover: entry from audio/media panel (text, voice, speed, language,
    preview, generate & add) with confirmation and progress.
  - Generate image: entry in media bin/Add menu (prompt, aspect/size, model, optional seed image,
    cost/terms confirmation, progress, result added to media bin).
  - Shared request confirmation modal (provider, model, data sent, estimated cost, terms link,
    “remember for this session” only for non-upload actions if the architect agrees); errors and
    offline state; PL/EN strings; Vitest for dialogs/state/validation; e2e with fake server.
- Keep all existing local flows and offline operation untouched; hide cloud options when no
  connector is configured (or show an explanatory empty state).

## Non-goals

- No Cutframe-provided API keys, free trials, proxy server, billing/subscription management or
  payment handling; no Cutframe account/telemetry.
- No video generation, music generation, voice cloning, lip-sync or avatars (`1330`), no change to
  existing local model tasks `1040`–`1120` beyond the shared optional interface.
- No automatic background generation, no uploading media without explicit confirmation, no
  scraping provider web apps or reusing account cookies outside documented APIs.
- No MCP tools for cloud generation in this task unless the architect adds a small follow-up; keep
  the existing MCP contract stable.

## Done when

- With the user's own key (and with a fake server in tests), all four first-wave capabilities work
  end-to-end: cloud transcription adds editable captions with word timing when returned; cloud
  translation creates translated captions using the shared `1010` model; TTS adds a generated audio
  clip on an audio track; image generation adds a generated image to the media bin. Each shows the
  provider/model, what is uploaded, terms/cost hint and requires confirmation; progress/cancel and
  auth/quota/moderation/network errors work; keys live only in the OS vault.
- Generated assets survive save/reopen/collect with provenance and behave like normal media in
  preview/export; disconnecting leaves imported/generated project media intact and removes keys;
  local models and offline flows are unchanged.
- Tests (fake-server backend, Vitest, e2e), docs (`connectors.md`, `mcp-server.md` if parity is
  touched), `pl.ts` strings; `pnpm check` passes; `pnpm bindings` committed; catalog `F5.16` and
  cross-references updated; architecture rules in `AGENTS.md` hold (no frames over JSON IPC,
  integer flicks, LGPL-only FFmpeg, no secrets in repo/logs).
