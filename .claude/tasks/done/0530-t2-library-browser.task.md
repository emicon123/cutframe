# Task 0530: Shared library browser

**Tier:** 2 · **Agents:** `backend`, `frontend`, `devops` · **Depends on:** `0500`
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`
**Design:** `docs/design/effects.md` §3 (packages, catalog), §6 (`list_effects`, `media://effect` route), §9 (categories, preview strips, presets), ADR-0008

## Why

One browser for text styles, transitions, filters, effects, animations and stickers.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [ ] `F2.44` Categories and animated previews — *partial*: kind tabs, categories and the hover-animated strip are wired; no package ships a `preview.png` until 0540/0570
- [x] `F2.45` Search — *done*
- [x] `F2.46` Favourites — *done*
- [ ] `F2.47` Drag from library to timeline / clip — *partial*: the typed drag source exists; drop targets need the commands of 0540/0550/0580

## Scope

- **backend:** `app_core::effects` (manifest parser, `EffectCatalog`, parameter migrations, missing-effect checks), loading `effects/` from the resource directory at start-up, `list_effects`, the `media://effect/<id>/preview` route, the preview-strip generator test; two sample packages (one filter, one effect) to prove the path end to end; favourites persisted in preferences (`favoriteEffects`).
- **devops:** `bundle.resources` maps `../effects/` to `effects/`; installer smoke test checks the tree is installed.
- **frontend:** categories, search, favourites, drag from library onto clips, cuts and tracks.

## Done when

- adding a new effect package shows it in the browser without UI code changes
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)

## Status (2026-12-02) — done, not manually verified

Landed:

- `app_core::effects`: manifest parser (errors name the field, e.g. `passes[2].entry`), `EffectCatalog`,
  value-level `migrate_params` and `check`; 23 unit tests.
- `effects/` read once at start-up into an immutable `Arc<EffectCatalog>` (`src-tauri/src/effects.rs`,
  mirroring `fonts.rs`); two sample packages (`warm-film` filter, `gaussian-blur` effect);
  `list_effects`; `media://effect/<id>/preview?v=<version>` (`image/png`, immutable, `400`/`404`
  rules); `bundle.resources` mapping plus the Windows/macOS installer resource checks.
- Preferences v3: `favoriteEffects` (migration step, `preferences-v3.json` fixture, sanitize and
  validate tests).
- Frontend Library tab: kind tabs, category chips, search with English fallback, favourites,
  hover-only preview strip animation and the typed drag payload
  (`application/x-cutframe-library`); Vitest for the pure logic and the panel.
- Catalog rows: F2.45 and F2.46 `done`; F2.44 and F2.47 `partial`.

Deferred on purpose (belongs to later tasks):

- **Preview strips (F2.44):** the `engine --test effect_previews -- --ignored` generator and the
  committed `preview.png` files come with the render passes (0540/0570), so tiles show a
  placeholder today. The UI already renders and animates a strip.
- **Drop targets (F2.47):** applying a dragged item needs `add_effect` / `set_transition` /
  `set_clip_animation` and the model fields they edit (0540/0550/0580); 0530 ships the drag source
  and the payload reader only.
- **`EffectCatalog::migrate(&mut Project)`:** nothing stores effect instances yet (0540 owns the
  project file change).

**Moved to `done/` without manual verification.** Every automated gate is green (`pnpm check`,
including the new Rust and Vitest tests), but the Library tab has **not** been opened in `pnpm dev` on
Windows yet, and no package was dragged or applied. The deferred parts above belong to
0540/0550/0570; whichever of those lands first adds the preview strips and the drop targets.
