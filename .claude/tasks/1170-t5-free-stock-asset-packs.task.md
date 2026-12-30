# Task 1170: Free stock media and downloadable asset packs

**Tier:** 5 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `0220`/`0230` (media import, previews), `0500`/`0530` (library), `0600` (stickers/shapes), `0930`-style model-free downloads, `0990` (metadata)
**Spec:** `docs/feature-catalog.md` (`F5.03`, `F5.04`), `docs/design/media-import.md`, `docs/design/effects.md`, `AGENTS.md` ("Purpose": private hobby use)

## Why

Built-in music and sticker libraries are out of scope (F2.72/F2.86/F2.87 `n/a`), but finding free
B-roll/photos and adding community-made CC0 asset packs is a normal YouTube need. Free providers
(Pexels, Pixabay, Unsplash — free APIs/keys with their own licences) and self-hosted/GitHub release
packs need no paid licence; the app just has to respect their terms and attribution and keep the
network opt-in. This closes the `?` rows `F5.03` and `F5.04`.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [ ] `F5.03` Downloadable asset packs (effects, fonts, stickers, transitions) — *?*
- [ ] `F5.04` Stock video / photo library — *?*

## Scope

- **architect:** design + licence policy, no paid service and no content bundled into the
  installer:
  - Asset packs (F5.03): pack manifest format and discovery from a curated index (e.g. a JSON index
    hosted on GitHub Pages/a release asset) with pack checksum, size, licence (must be CC0/CC-BY/
    OFL-compatible or self-authored; display attribution and licence before install), contents
    (effect packs reuse 1160 format when available; stickers as images/GIF/APNG/WebP; fonts;
    transitions). Install/uninstall to app data, offline use after install, update check by
    version, size limits. No pack is fetched automatically; user clicks install.
  - Stock media (F5.04): provider adapters for free APIs (Pexels/Pixabay at least; maybe
    Openverse for CC media). API keys: providers require a key — design user-supplied free key in
    Preferences (stored in OS credential store, documented how to get it free) and/or a build-time
    key only if policy allows (no secret in repo); state clearly no key = panel explains and links
    to the provider, app stays offline until then. Search UI integrated in the media panel/Library:
    results with thumbnail, author, licence, source link; preview before download; download to
    project media folder with provenance metadata (provider, author, licence, URL, downloaded
    date) so it can be credited/copied into the YouTube description; respect API rate limits/cache,
    network errors, cancel. No paid tiers, no stock account required beyond the free API key.
  - Legal: show each asset's licence (CC0/CC-BY/Pexels/Pixabay/Unsplash licences differ on
    attribution/commercial use); store credit text in project metadata/export dialog; never imply
    ownership; no AI-generated content from paid services.
  - Privacy: network only in explicit stock/pack browsing and download actions; no telemetry; do
    not send project data; document requests in the design.
- **backend:** provider client (Rust HTTP with timeouts, cancel, rate-limit backoff), key storage,
  search/download jobs on the shared queue with progress/cancel and atomic writes, provenance in
  media/project model (schema migration, survives relink/collect F3.60), pack installer with
  SHA-256 verification, validation and rollback; tests with recorded/fake HTTP responses, pack
  install/uninstall/checksum failure, credential storage; no secrets committed.
- **frontend:** Library *Stock* tab (search, filters orientation/type, results, preview, *Download
  & add to timeline*), *Packs* tab/manager (index list, licence, size, install/update/remove),
  Preferences *Content & stock* (provider keys stored, clear status), attribution copy action in
  export details; clear offline/no-key/empty results states; keyboard accessible; Vitest + e2e with
  mocked server.

## Non-goals

- Paid stock providers, subscriptions, bundled licensed music/sticker libraries or any content
  shipped in the installer beyond self-authored example packs.
- Uploading user media to a stock service or an online stock marketplace.
- Cutframe accounts/marketplace royalties (`F5.06`–`F5.08`, `F5.10`).

## Done when

- with a free provider key, a search for "city night" returns results with author/licence, one
  clip/image downloads with progress/cancel into the project media folder, gets a credit entry
  shown in the export details, saves/reopens/collects, and the app sends no other network request
- at least two self-hosted asset packs (e.g. CC0 stickers and an example effect/transition pack)
  install from the index with checksum check, appear and apply in projects, update and uninstall
  cleanly; a bad checksum or unavailable network shows a clear error and changes nothing
- without keys/network the UI explains how to enable stock with a free key and everything else in
  the app works offline; keys are not in logs/project files
- every feature above works end-to-end in `pnpm dev` and has tests (mocked HTTP/provider and pack
  tests, Vitest for UI logic, e2e with fake server)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial
  rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no paid licence,
  paid API or bundled third-party content
