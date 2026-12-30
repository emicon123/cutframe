# Task 1160: Local effect/asset pack SDK (third-party content)

**Tier:** 5 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `0540`/`0570`/`0580` (effects, animations, library), `0520` (parameters/keyframes), `0500` (library UX)
**Spec:** `docs/feature-catalog.md` (`F5.12`), `docs/adr/0008-effects-as-data.md`, `docs/design/effects.md`, `AGENTS.md`

## Why

Effects, transitions, filters and animations are already data (`effect.json` + `shader.wgsl` +
`preview.png`). Opening that format to user-installed packs lets creators add their own or
community-shared effects offline, without a marketplace, accounts or paid content, and without
executable plugins. This closes the `?` row `F5.12`.

## Features

This row has not been audited yet (`?`). First check the code, set its status in the catalog, and
drop it from the scope if already `done`.

- [ ] `F5.12` Third-party plugin / effect SDK — *?*

## Scope

- **architect:** design the pack format and trust boundary:
  - Pack = folder or zip containing a manifest (`pack.json`: id, name, version, author, licence,
    minimum Cutframe schema/API version, list of packages) plus `effects/<id>/effect.json`,
    `shader.wgsl`, preview strip and optional localisation strings. No executable code, no DLLs,
    no scripts; shaders validated against the existing WGSL limits (uniform sizes, param count,
    texture bindings) and sandboxed to the effects pipeline. Define stable semantic-versioned API
    for `effect.json` (categories, params, animatable flags, slots/placement types it can apply to)
    and compatibility rules: a pack requiring a newer API is listed as incompatible, never crashes.
  - Install/enable/disable/uninstall/update: import pack from file/folder, installed packs live in
    app data `packs/` and are listed separately from built-in packages; conflicts/duplicate ids
    resolved by namespace (`packId.effectId` or precedence decided); uninstall removes its packages
    and warns when a project uses them (projects referencing a missing pack keep rendering with a
    clear "effect missing" placeholder and save intact — decide how to preserve params for
    reinstall).
  - Documentation for authors: `docs/design/effect-pack-sdk.md` (schema reference, shader ABI,
    examples, validation rules, licence guidance) and a small example pack we author with
    permissive licence (e.g. one effect and one transition) validated in tests.
  - Security: no network, no file system access from shaders, no arbitrary code; size/count limits;
    reject invalid WGSL/params with clear errors; bundled built-ins cannot be overridden.
- **backend:** pack loader/validator, app-data store, enable/disable/import/remove IPC, schema
  versioning and migration for pack manifests, command validation on effect ids with namespace;
  missing-pack handling in plan/effects; tests for loading/validation/conflicts/removal/missing
  pack, golden render of the example pack effect.
- **frontend:** Library shows installed packs (sections/filters by pack, incompatible badge, author
  and licence link), *Pack manager* dialog (Import pack…, enable/disable, remove, show folder,
  details), clear inspector/effect-stack "missing pack" states with a reinstall hint; keyboard
  reachable; Vitest + e2e with the example pack.

## Non-goals

- A hosted marketplace, download server, accounts, royalties or paid effects (`F5.03`/`F5.04` are
  1170; no store).
- Script/JS/WASM plugins with API access to the model or UI (shader/data packs only; revisit only
  with an ADR).
- Changing the behaviour of built-in effects.

## Done when

- the example pack imports from a zip, appears in the Library, applies to a clip, is keyframable
  where its params declare so, renders identically in preview and export (golden), and saves/
  reopens in a project
- disabling/removing the pack leaves existing projects openable with a clear missing-effect state
  and restores fully on reinstall; a malformed pack or wrong API version is rejected with a readable
  error and changes nothing; an incompatible/unsafe shader cannot crash the app
- the SDK doc and example pack are committed; every feature above works end-to-end in `pnpm dev`
  and has tests (`app-core`/loader tests, Vitest, e2e, golden frames)
- the row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows
  say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no paid licence or
  service
