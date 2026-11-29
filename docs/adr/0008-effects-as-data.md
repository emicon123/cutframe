# ADR-0008: Effects as data: packages, references and migrations

- **Status:** Accepted
- **Date:** 2026-11-29
- **Design:** `docs/design/effects.md` (task 0500)

## Context

CLAUDE.md rule 5 says effects and transitions are data (`effect.json` + `shader.wgsl`), and
ADR-0002 §6 says a project references an effect by a stable id plus the effect's version, with
parameters by name and per-effect migrations. Nothing decides yet where packages live, how a
shader plugs into the render graph, what the project stores, what happens when an effect is
missing or changed, or how a package's display names reach the UI when Rust may not send
user-facing text (ADR-0003 §5). Review finding F18 tracks the gap. Filters, adjustments,
transitions, clip animations and adjustment segments (tasks 0520-0580) all depend on the answers,
and every answer becomes a migration once projects reference effects.

## Decision

1. **Package = one folder.** `effects/<id>/` holds `effect.json` (manifest, schema in the design
   §3), an optional `shader.wgsl` (fragment code against the contract of design §4) and an
   optional `preview.png` (library sprite strip, design §9). The folder name equals the id. Ids are
   kebab-case ASCII (`^[a-z0-9]+(-[a-z0-9]+)*$`, at most 64 bytes) and are never renamed or reused.
   Only bundled packages exist; user-installed packages are out of scope (CLAUDE.md "Purpose").
2. **Shipped as Tauri resources.** The `effects/` tree is copied into the installer's resource
   directory through `bundle.resources` (`"../effects/": "effects/"`). `src-tauri` reads it once at
   start-up from the resource directory (the repository's `effects/` in `pnpm dev` and tests) into
   an immutable `Arc<EffectCatalog>` shared by `AppState`, commands and the engine. A package that
   fails to parse is left out of the catalog and logged; the app still starts.
3. **The catalog is pure `app-core` data.** `app_core::effects` parses manifests from strings,
   validates parameter values and runs parameter migrations. It does no file I/O (ADR-0002 §8).
   The engine compiles shaders (`wgpu` / naga) on first use and caches the pipelines per
   `(id, version, pass)`.
4. **Projects store references and sparse values.** An effect instance stores
   `{ id, version }`, the parameters the user changed (by name; absent means the manifest default),
   `mix` and `enabled`. The project never contains shader code or manifest copies.
5. **Versioning and migration.** `version` is a positive integer. It is raised whenever a stored
   value would change meaning: a parameter renamed, removed, retyped, its range narrowed or its
   default changed. Adding a parameter whose default reproduces the old look needs no bump. Shader
   changes that keep the parameters need no bump (golden frames make them visible). Each bump adds a
   declarative step to the manifest (`rename`, `remove`, `setIfAbsent`). The load pipeline runs
   these steps after the schema migrations and before validation, so a loaded project always holds
   current versions; the first save after an effect migration makes the same `<file>.v<N>.bak`
   backup as a schema upgrade (ADR-0002 §4 and amendment §4).
6. **Missing is not an error.** An instance whose id is not in the catalog, whose version is newer
   than the installed package, or whose stored values do not fit the manifest is kept unchanged in
   the model, rendered as a bypass (input passes through), flagged `missing` in the view, and saved
   back as it was. `Project::validate` stays catalog-free: it checks only the structure (ids,
   finite numbers, keyframe order, transition adjacency).
7. **Package text is data, not Rust text.** Display names, descriptions, parameter labels and
   search tags live in the manifest as locale maps (`{ "en": "...", "pl": "..." }`, `en` required).
   Rust passes them through unchanged in the catalog view, and the UI picks the locale with `en` as
   the fallback. This is a clarification of ADR-0003 §5: Rust still authors no user-facing text;
   it relays package content, like a media file name. Categories are fixed keys that `ui/src/i18n`
   translates.
8. **Schema bumps per task.** The design adds several optional model fields (effect stacks,
   transitions, animations, text style, caption words, two track kinds). Each feature task that
   adds a serialized field or enum variant bumps `CURRENT_SCHEMA_VERSION` once, with a migration
   step (usually a no-op, because new fields have defaults and are omitted when empty) and a new
   fixture, exactly as ADR-0002 §2 requires. The bump is what keeps an older app from silently
   dropping data it does not know.

## Rationale

- One folder per effect makes "adding an effect requires no Rust change" (task 0570) literally
  true: a manifest, a shader, a golden reference and a preview strip.
- Sparse values keep projects small and make "add effect" a constant; versioned defaults (point 5)
  remove the risk that sparse storage changes old projects silently.
- Declarative migrations keep migrations as data next to the effect they describe; the effect
  author cannot forget them because a bump without a step fails a catalog test.
- Treating unknown effects as bypass keeps every project openable and loses nothing: the next app
  version that has the effect again renders it.
- Locale maps in packages are the only way a new package can appear in the library without a UI
  change (task 0530) while localisation still happens in the UI.

Rejected:

- **Effects compiled into the binary (Rust per effect, or `include_str!` of shaders):** breaks
  rule 5 and makes every effect a Rust change.
- **Copying manifests or shaders into the project file:** projects would carry stale shaders, and
  ADR-0002 §5 keeps the file to the document.
- **Storing every parameter value:** a migration would be needed for every added parameter, and
  stored defaults hide which values the user actually set.
- **Semver versions:** compatibility is decided by migrations, not by version arithmetic; one
  integer is enough.
- **Failing the load on an unknown effect:** turns a missing package into a project that cannot be
  opened.
- **Display names as `ui/src/i18n` keys per effect:** every new package would need a UI change.
- **One schema bump for all of tier 2 up front:** the fields would land in the model long before
  their features and their validation rules, and tasks would block on each other.

## Consequences and risks

- `devops` adds the resource mapping and checks in the installer smoke test that
  `effects/*/effect.json` exist in the installed app.
- `app-core` tests parse every bundled manifest from the repository and check the migration chain
  of each package (a bump without a step fails). `engine` tests compile every shader on WARP and
  render one golden frame per effect, so a broken package cannot ship.
- Runtime shader compilation costs a few milliseconds the first time an effect is drawn. If that
  shows as a hitch, the engine pre-builds the pipelines of the effects the open project uses when
  the snapshot changes.
- Installer size grows with preview strips (about 50-100 KB each).
