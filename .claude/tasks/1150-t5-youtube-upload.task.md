# Task 1150: Direct upload to YouTube

**Tier:** 5 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `0390` (export), `0650` (cover embed), `0990` (project metadata: title/description/hashtags/chapters), `1010` optional
**Spec:** `docs/feature-catalog.md` (`F5.09`), YouTube Data API v3 docs (free quota, OAuth 2.0 installed-app flow, resumable upload, thumbnails.set, captions.insert), `docs/design/export.md`, `docs/design/project-lifecycle.md`, `AGENTS.md`

## Why

The last manual step after exporting is opening YouTube Studio, typing the title/description/hashtags
again and waiting for a 2 GB upload. The app already stores YouTube metadata (F4.20) and a cover
frame/thumbnail (F2.105). Publishing directly through the free YouTube Data API closes `F5.09`
without any paid service and respects the no-account-in-app rule: the user signs in with their own
Google account through OAuth, and the app keeps no Cutframe account or telemetry.

## Features

This row has not been audited yet (`?`). First check the code, set its status in the catalog, and
drop it from the scope if already `done`.

- [ ] `F5.09` Direct publishing to social/video platforms — *?* (YouTube first; design the boundary so more platforms could be added later without promising them now)

## Scope

- **architect:** design and privacy/security decisions:
  - Google Cloud project/OAuth client: a desktop app OAuth client ID embedded in the build is not a
    secret, but its consent screen/branding is ours; decide whether to use one verified client or
    let advanced users paste their own client ID (document both, no secret in the repo; no paid
    API — YouTube Data API has a free daily quota; note upload quota cost and daily limits in the
    UI). OAuth 2.0 for installed apps with PKCE, system browser (never an embedded webview for
    Google sign-in), loopback redirect; scopes minimal (`youtube.upload`; `youtube` only if needed
    for thumbnail/captions/playlists — minimise).
  - Tokens stored encrypted in the OS credential store (Windows Credential Manager / macOS Keychain
    via a maintained crate), refresh handled; Disconnect/sign out deletes tokens; no tokens in
    project files, logs or backups.
  - Upload flow: export file already produced or export-then-upload in one job? Prefer: post-export
    step from the export dialog (*Upload to YouTube* checkbox) plus *Upload last export…*; use
    resumable upload with progress and cancel (abort/delete the unfinished video where possible),
    handle quota exceeded, expired token, network loss/resume, region/age restrictions, unlisted vs
    private vs public, scheduled publish optional, category, made-for-kids flag, playlist optional.
  - Metadata: prefill title, description (with chapters), tags/hashtags from `Project.metadata`
    (F4.20) and show editable fields before upload; validity hints mirrored from export dialog;
    upload the cover as custom thumbnail when allowed (channel verified/phone) and explain when it
    is rejected; optionally upload SRT captions from a caption track (`captions.insert`) — decide if
    in scope; export subtitles still works offline.
  - No paid API, no account, no telemetry; upload is opt-in and never automatic. Network is used
    only for the upload the user starts.
- **backend:** YouTube client in a separate module with retry/backoff per API rules, token store,
  resumable upload job on the existing job queue with progress/cancel (`0700`), clear error kinds
  translated in UI; no blocking of editing; tests with a mocked HTTP server/fake uploader (auth
  refresh, chunk resume, quota error, cancel, thumbnail rejection); no secrets committed.
- **frontend:** *Upload to YouTube* section in the export dialog (sign in/connect status, editable
  title/description/tags, visibility select, playlist select optional, thumbnail/captions toggles,
  upload progress/cancel, link to the published video on success) and a *Disconnect* action in
  Preferences/About or the same section; permission hints; keyboard reachable, Vitest tests, e2e
  with a fake server.

## Non-goals

- Other platforms (TikTok/Instagram/Facebook), paid scheduling tools, analytics dashboards,
  comment management (add later only on request).
- Cutframe accounts, cloud project storage, automatic background upload, telemetry.
- Circumventing YouTube quotas or uploading without the user's explicit action.

## Done when

- on the owner's Windows PC, with their own Google OAuth client configured as designed, a project
  exports and uploads a short video (private/unlisted) with title, description/chapters, tags and
  a custom thumbnail from the project cover; the returned YouTube URL opens the video; progress,
  cancel and resume after a dropped connection work
- sign-in uses the system browser, tokens live only in the OS credential store, sign-out removes
  them, and no secret/token appears in logs or the repo; quota and thumbnail-permission errors show
  clear messages
- without sign-in or network the rest of the app is unchanged and no request is made; offline
  export path unaffected
- every feature above works end-to-end in `pnpm dev` and has tests (mocked HTTP tests for the
  client and job, Vitest for UI logic, e2e with fake server)
- the row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows
  say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets beyond the nominative
  YouTube mention already used); no paid API, no Cutframe account, no telemetry
