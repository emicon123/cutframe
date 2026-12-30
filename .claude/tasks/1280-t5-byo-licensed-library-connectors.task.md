# Task 1280: Bring-your-own-licence media, music and animation library connectors

**Tier:** 5 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `1270` (connector platform), `1170` (provider/stock panel pattern), `0230` (media import), `0600` (stickers), `0510` (fonts), `1160` (effect/asset pack format), `1140`/`1240` (template formats)
**Coordinate with:** `1290` (Lottie animations), `1300`/`1330` (AI services), `1220` (attribution/copy in details), `1200` (social export profiles), `1130` (brand kit fonts/colours)
**Spec:** `docs/feature-catalog.md` (`F5.15`, related `F5.03`, `F5.04`, `F2.72`, `F2.86`, `F2.87`), `docs/design/connectors.md`, `docs/design/media-import.md`, `AGENTS.md`

## Why

Users who subscribe to a stock video/photo library, a music/SFX service, a sticker/icon/animation
library or a font subscription should not have to download files in a browser and drag them in one
by one. Connecting their own paid account (via an API key/OAuth where the provider allows it) or
pointing Cutframe at their synced downloads folder brings trending music, sound effects, stickers,
GIFs, stock footage and licensed fonts straight into the media bin and timeline — with the licence
and attribution recorded. Nothing is bundled, nothing is resold, and a user without subscriptions
sees no change and stays fully offline.

## Features

- [ ] `F5.15` Bring-your-own-licence library connectors: search/browse and import user-licensed
  stock video/photo, music/SFX, stickers/animations (GIF/APNG/WebP/video alpha), licensed fonts and
  user-owned Cutframe-format packs/templates; generic read-only synced-folder source for providers
  without an API; licence/attribution/provenance kept and copied to export credits; no bundled
  content or Cutframe account.
- [ ] Related rows note: `F2.72` (stickers), `F2.86` (SFX), `F2.87` (music) remain `n/a` as
  *built-in* libraries, but users can reach their own licensed libraries through `F5.15`.

## Scope

### Architect first

Add a licensed-libraries section to `docs/design/connectors.md` (with `1270`):

- Provider audit: list providers that offer a usable public API/OAuth/key to individual subscribers
  and are practical to integrate; verify terms allow importing assets into an editor and whether
  attribution/licence identifiers are returned. Implement only verified adapters; do not guess or
  promise integrations for providers without API access. Candidates to check include paid stock
  video/photo, music/SFX, sticker/icon/GIF/animation and font services; free stock stays in `1170`.
- Generic **local/synced folder source** for everything else: the user points at a folder (e.g.
  downloaded assets from a subscription library synced by OneDrive/Dropbox/Google Drive); Cutframe
  indexes media types read-only, extracts metadata/duration/thumbnail lazily, deduplicates by hash,
  watches/refreshes on request and can read an optional `cutframe-license.json` / sidecar credit
  file; importing copies into the project media folder. This makes the feature useful even with
  providers that have no public API, without scraping or bypassing their site.
- Content mapping:
  - video/photo -> normal media import (existing jobs/previews);
  - music/SFX -> audio import, optional preview/audition in the picker (no frame pixels over IPC
    outside existing preview paths);
  - stickers/GIF/APNG/WebP/animated video alpha -> existing sticker/overlay pipeline;
  - licensed fonts -> existing `import_fonts` path with licence/provenance record (`1270`);
  - Cutframe-format effect packs/templates -> existing `1160` / `1140` / `1240` install/apply
    paths when the user has licensed them; proprietary After Effects/Premiere/Canva project files
    are not converted (note in UI).
- Licence/credit flow: reuse `1270` provenance; show provider/author/licence/attribution in the
  picker result and media bin; one-click copy credit text; optionally prefill export details
  (`1220`); subscription/plan hints when the provider returns them; never imply Cutframe owns or
  grants the licence.
- Limits: no scraping, no DRM/subscription circumvention, no storing provider passwords, no
  background sync of entire libraries; cache/download limits, cancellation, rate limits, terms
  links, offline behaviour after import.

### Backend

- Provider adapters on the `1270` capability layer: auth (API key/OAuth), search/catalog paging,
  preview/thumbnail fetch, asset download and metadata/licence extraction; proxy only, never ship
  provider tokens. Local folder indexer with incremental scan, media-type filters, sidecar/licence
  parsing, hash dedupe, path-change handling.
- Download/import jobs on the shared job queue with progress/cancel and atomic writes; media bin
  import reuses existing import/analysis path; provenance records stored; fonts via existing import
  path; provider errors/quota/expired auth mapped to clear errors; tests with fake HTTP provider,
  folder fixtures, licence metadata round-trip, cancel/corrupt download/cleanup, no secrets in
  logs/config/project.

### Frontend

- Extend the Library/media area with **Licensed libraries** (or a Sources tab shared with `1170`):
  connected sources list, search/filter by type, orientation, duration, tags; result cards with
  provider/author/licence badge, preview/audition, Download & add / Insert; folder source setup
  (Choose folder, scan status, refresh); progress/cancel queue; licence/attribution copy action and
  export-details prefill; clear empty/no-key/offline/expired states; setup hints for supported
  providers.
- Preferences → Connectors shows library connectors from `1270` (connect/disconnect/status); fonts
  show licence badge in the font picker where known; stickers show Animated badge; PL/EN strings;
  Vitest for search/import state, licence labels and prefill; e2e with fake provider + folder
  fixture.

## Non-goals

- No bundled/licensed content, Cutframe subscription, resale, key sharing, scraping, DRM bypass or
  provider account creation inside Cutframe.
- No After Effects/Premiere/Final Cut/Canva project conversion; only media, fonts, Cutframe packs/
  templates and Lottie (`1290`) are importable.
- No free stock providers (already `1170`) and no AI generation (`1300`/`1330`).
- No continuous background sync of a user's whole library or automatic upload of user media.

## Done when

- With a mocked/verified provider and a real local licensed folder, the user can connect a library,
  search/browse, preview, download/import at least stock video/photo, music/SFX, a sticker/animated
  image and a licensed font into a project with progress/cancel; provenance and credit text appear
  in the media item and can be copied/prefilled into export details.
- Imported assets survive save/reopen/collect; the picked font works in text; the sticker loops;
  an external licence file is respected; disconnect removes credentials and cache but not project
  media; no secrets appear in config/project/logs; offline/no-connector use is unchanged.
- Folder source indexes a large folder without blocking the UI and updates on refresh; unsupported
  provider templates show a clear message instead of a broken import.
- Tests added (backend fake server/folder, licence round-trip, Vitest, e2e); `pnpm check` passes;
  `pnpm bindings` committed; catalog rows `F5.15` and related `F5.03`/`F5.04`/`F2.72`/`F2.86`/
  `F2.87` notes updated honestly; PL/EN complete; architecture rules in `AGENTS.md` hold (no frames
  over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names/assets).
