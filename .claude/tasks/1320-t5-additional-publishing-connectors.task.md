# Task 1320: Additional publishing connectors (TikTok, Instagram Reels, Facebook) with user-owned platform credentials

**Tier:** 5 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `1150` (YouTube upload, OAuth/token store pattern, post-export UI), `1200` (social export profiles/checks), `1220` (social captions/hashtags), `0650` (cover export)
**Coordinate with:** `1270` (credential vault/consent UI), `1210` (export queue/publish after batch if designed), `1000` (MCP export/publish policy), `1040`–`1120`/`1300`/`1330` (generated media)
**Spec:** `docs/feature-catalog.md` (`F5.09`), `docs/feature-catalog.md` (`F2.113`, `F2.116`), `docs/design/export-extended.md`, platform API docs (audit), `AGENTS.md`

## Why

TikTok, Instagram Reels and Facebook Reels are where short-form videos go. `1150` connects YouTube
with the user's own Google account; the same pattern can support other platforms when the user
supplies their own developer-app credentials and authorises their own account. Cutframe would not
own API apps, review status or secrets — publishing stays optional, explicit and per-post; users
without a configured developer app see no change and still export and upload manually.

## Features

- [ ] `F5.09` extension: direct publishing connectors for TikTok (Content Posting API), Instagram
  Reels/Feed (Meta Graph API) and Facebook Reels using the user's own platform developer app
  credentials and account OAuth; caption/hashtags from `1220`; cover/thumbnail where the platform
  allows; progress/cancel/result link; per-post consent.
- [ ] Setup guidance in UI/docs for creating a hobby/developer app on each platform and the
  platform's review/permission/account-type requirements; clear explanation when a platform blocks
  direct posting for an unapproved app (manual upload remains available).

## Scope

### Architect first

Write `docs/design/publishing-connectors.md` (or extend the export/MCP design):

- Platform capability matrix (verified against current official docs): account type
  (TikTok developer app + Content Posting API direct-post audit; Instagram professional account
  linked to a Facebook Page + Graph API; Facebook Page Reels API), scopes, token lifetimes/refresh,
  upload modes (direct post vs draft/inbox, chunked/resumable), video specs (aspect, duration,
  resolution, fps, codecs/bitrate) mapped to `1200`, cover/thumbnail support, caption/mention/
  hashtag limits, scheduling availability, quota/rate limits, content moderation/processing states,
  deletion/retry. Record what a hobby user can realistically obtain and what is blocked without
  app review; never promise platforms that refuse third-party desktop clients.
- Credentials: user-supplied developer app client id/secret or embedded public app id where policy
  allows, OAuth installed-app flow in system browser, tokens only in OS vault (`1270`/`1150`),
  per-platform disconnect, no Cutframe account/proxy/server, no secrets in repo/logs/projects.
- Publishing UX: export dialog *Publish* section extends `1150`'s YouTube flow with connected
  accounts and per-platform fields; choose target(s) and post metadata; show validation warnings
  from `1200`; confirm what will be uploaded and that it becomes public/unlisted according to
  platform options; upload result/processing state/link; cancel; never auto-post or publish on
  export without explicit opt-in; ensure single-instance/no duplicate post via idempotency.
- Failure behaviour: expired auth/re-auth, quota, app-review restriction, moderation rejection,
  network loss/resume, platform processing failure, deleted local export, cover unsupported; local
  export is never deleted or blocked by publishing failure.
- MCP boundary: publishing stays UI-only or requires an explicit confirmation flag if ever exposed
  to MCP (decision); no tokens to MCP.

### Backend

- Separate provider modules (TikTok, Meta Graph) on shared OAuth/vault/job infrastructure from
  `1150`/`1270`: auth URL/callback/token refresh, account/page discovery where needed, chunked
  upload and status polling, idempotency key, error mapping, cancellation/cleanup where API allows;
  map project export settings + `1220` caption/hashtags + cover; job progress events; tests with
  fake platform servers (auth refresh, chunk upload, processing pending/failed, quota, moderation,
  cancel, duplicate prevention); no secrets; `pnpm bindings`.

### Frontend

- Export dialog Publish section: platform tabs/cards (YouTube from `1150`, TikTok, Instagram,
  Facebook) with connect/reconnect/disconnect, account/page selection, per-platform caption and
  hashtags (reuse `1220` text/limits), cover toggle, visibility/draft option, upload progress/
  processing status, error messages with setup/platform help links and result link; Preferences →
  Connectors accounts list; setup docs/steps in UI; PL/EN strings; Vitest for forms/status/limits;
  e2e with fake platform server.

## Non-goals

- No Cutframe-owned developer apps/publishing service, paid posting services, account sign-up,
  app-review submission on the user's behalf, credential sharing, scraping or private/undocumented
  endpoints.
- No scheduling/calendar, analytics, comments, inbox/DMs, live streaming or bulk publishing across
  dozens of accounts; no auto-posting or background upload without explicit action.
- No bypassing platform limits, moderation or ads rules; no accounts for platforms not covered
  here in this task (extend later only on request).

## Done when

- At least one non-YouTube platform is verified end-to-end with the owner's own developer app
  credentials and account (manual check; a published/draft vertical clip appears with caption and
  hashtags from `1220` and cover where supported); the other platforms are implemented against
  fake servers and/or documented as blocked with the exact platform requirement/reason.
- Both a successful post and failure cases (expired token, quota, app-review restriction,
  moderation, cancel, network loss) behave cleanly; the local export file is never deleted; tokens
  live only in the OS vault; disconnect removes them; no secrets in logs/config/project.
- Validation aligns with `1200` profiles and `1220` limits; UI is keyboard accessible and localised
  EN/PL; tests (fake-server backend, Vitest, e2e) pass; `pnpm check` passes; `pnpm bindings`
  committed; catalog `F5.09` note names `1150` (YouTube) and `1320` (other platforms) with honest
  support status; architecture rules in `AGENTS.md` hold (no frames over JSON IPC, integer flicks,
  LGPL-only FFmpeg, no reference-product names/assets).
