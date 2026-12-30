# Task 1310: User-owned cloud storage connectors (media import and project backup)

**Tier:** 5 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `1270` (connector platform), `0230` (media import/relink), `0290`/`0800` (project save/archive), `0700` (jobs)
**Coordinate with:** `1280` (folder source), `1150` (OAuth/token vault), `1140` (project templates), `1210` (export queue), `1000`/`1005` (MCP if project/media paths are exposed)
**Spec:** `docs/feature-catalog.md` (`F5.07`, `F5.06` stays out of scope), `docs/design/connectors.md`, `docs/design/project-lifecycle.md`, `docs/design/versions-archive.md`, `AGENTS.md`

## Why

Phone footage often lands in Google Drive/Dropbox/OneDrive/iCloud, and backups should leave the PC.
Cutframe will not run a cloud service or Cutframe accounts, but it can connect to the user's own
cloud storage: browse remote folders, download selected media into the project, save/back up
projects to a user-chosen cloud folder, and open them again — optional, isolated and disabled until
the user connects it. A synced local folder (OneDrive/Dropbox/Drive on Windows) works as a
no-OAuth source for users who prefer that.

## Features

- [ ] `F5.07` User-owned cloud storage connectors: connect the user's own drive account (OAuth) or
  a synced local folder; browse remote media, download/import selected files with progress/cancel;
  save/backup/open projects in a chosen cloud folder with conflict detection; no Cutframe account,
  server or background sync.
- [ ] Related row note: Cutframe-hosted sync/realtime collaboration stays out of scope (`F5.06`,
  `F5.08`), so `F5.07` closes as user-owned storage only.

## Scope

### Architect first

Add a cloud-drives section to `docs/design/connectors.md`:

- Providers: Google Drive, Dropbox, Microsoft OneDrive (audit API access and scopes for individual
  accounts); OAuth 2.0 installed-app flow as in `1150` — decide whether to use one public desktop
  client ID per provider or document user-supplied app credentials; PKCE/loopback, system browser;
  minimal scopes (Drive/Dropbox app folder or read-only selection); tokens in the `1270` vault;
  disconnect deletes tokens; no Cutframe server/proxy; terms/privacy links and data disclosure.
- Baseline synced-folder source: choose a local folder already synced by the provider (works
  without OAuth); index/refresh/import like `1280`'s folder source; detect provider placeholder/
  offline files and show clear errors.
- Operations:
  - media import: remote browser with pagination/search, thumbnails fetched on demand, select
    one/many files or a folder, download job with progress/cancel/resume where supported, atomic
    write into project media storage, import via existing media path, provenance/source metadata;
  - project save/open/backup: save project to an app folder in the connected drive or user-chosen
    folder with atomic temp-write/rename; explicit *Save a backup copy…* to cloud; opening a cloud
    project downloads to local cache or works on a local copy with lock/conflict detection
    (remote changed since open, concurrent device edits, offline) — never silent overwrite;
  - no automatic continuous sync, no background upload/download when idle.
- Failure/offline rules: expired auth, rate limits, quota full, file missing/renamed, large files,
  network loss; cache cleanup controls; what happens to projects referencing cloud-downloaded media
  (downloaded media is local project media, same as any import).
- MCP/interchange: keep paths local after import; no cloud tokens exposed to MCP.

### Backend

- Provider OAuth clients + token refresh, remote list/metadata/search, download/upload jobs with
  progress/cancel/atomic writes, conflict metadata (etag/rev/modified time/hash), cloud project
  backup/open helpers on existing save/open/archive paths; folder-source scanning; provenance
  record (`1270`); tests with fake HTTP server (auth refresh, paging, download cancel/retry,
  upload conflict, quota error, offline), vault mocks, no secrets; `pnpm bindings`.

### Frontend

- Preferences → Connectors → **Cloud storage**: provider cards, Connect/Sign in, status, folder
  selection, Disconnect/Remove; synced-folder option with folder chooser.
- Media panel: **Cloud** source browser (breadcrumbs/folders, search, loading/paging, select and
  *Download & add*, progress/cancel, errors); optional media-bin context menu *Back up project
  here…*/Home screen *Open from cloud…* as designed; project backup/save dialog with conflict
  prompts (Keep local / Save copy / Reload remote — exact options from design); PL/EN strings;
  Vitest for browser state, conflict prompts and validation; e2e with fake server + folder fixture.

## Non-goals

- No Cutframe cloud, accounts, sign-in, subscription, sync daemon, real-time collaboration or
  file-sharing links (`F5.06`, `F5.08`); no telemetry.
- No two-way automatic merge of simultaneous edits; no background sync of entire drives; no
  uploading user media to AI/content providers (separate connectors).
- No paid cloud plans or storage resale; user uses their own existing storage plan/quota.

## Done when

- With a mocked provider (tests) and a real user account (manual check where available), connect a
  cloud drive, browse folders, download a video into a project with progress/cancel, save a
  project/backup to the cloud folder and open it back; expired token, quota-full, offline and
  remote-change conflicts show clear messages and never silently overwrite or lose local work.
- The synced-folder fallback can be chosen on Windows without OAuth and imports files; disconnecting
  removes tokens and cache but leaves local project media/projects intact; no secret appears in
  logs/project/config; app works offline with no connector.
- Tests (fake server, folder indexer, conflict cases, Vitest, e2e), `pnpm check` passes, `pnpm
  bindings` committed; catalog `F5.07` updated honestly (user-owned storage done; hosted sync out
  of scope), notes on `F5.06`/`F5.08` unchanged; PL/EN complete; architecture rules in `AGENTS.md`
  hold (integer flicks, no frames over JSON IPC, LGPL-only FFmpeg).
