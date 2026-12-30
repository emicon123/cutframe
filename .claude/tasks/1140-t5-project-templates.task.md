# Task 1140: Project templates — create, apply, share

**Tier:** 5 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `0260`/`0290` (tracks/clips), `0510`/`0590` (text/styles), `0130` (project save/open, schema migration), `0630` (markers)
**Spec:** `docs/feature-catalog.md` (`F5.01`, `F5.02`), `docs/design/project-lifecycle.md`, `docs/design/home-screen.md`, `AGENTS.md`

## Why

Recurring formats (intro + main + outtro, chapter cards, Shorts hook, review layout) are rebuilt by
hand every video. A template is a project skeleton with placeholders the user fills with their own
media — no licensed content, no marketplace needed. Users can share their own templates as files.
This closes the `?` rows `F5.01` and `F5.02`.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [ ] `F5.01` Template library: apply a template and swap in own media — *?*
- [ ] `F5.02` Create and share own templates — *?*

## Scope

- **architect:** template format and lifecycle design:
  - A template is a trimmed project snapshot (tracks, placeholder clips with target duration, text
    templates/titles, transitions, effects/adjustments, markers/chapters, canvas settings, music
    slot placeholders, brand-independent; no absolute media paths, no cached analysis, no project
    metadata/title/description). Prefer one file extension (e.g. `.cutframe-template`) that is
    itself a valid project-like container with a schema version and forward migration; decide
    whether a template can be extracted from any open project ("Save as template…") and how slots
    are marked (suggested duration, media kind, label, optional "fit" behaviour).
  - Applying a template: *New from template* on Home and File menu; a slot picker walks the user
    through placeholders (drag media or pick from the bin; reuse media already in the project),
    places clips (trim to fit / keep duration and pad / speed-fit — decide simple default), keeps
    text/effects/transitions; everything is one undoable state or a fresh project; saving creates a
    normal `.cutframe`; the template file itself is read-only.
  - Sharing: export/import template file, a `templates/` folder in app data, a few self-authored
    starter templates bundled (written by us, no third-party assets, tested) — say which; no
    marketplace or online service. Imports validate paths and refuse projects with missing media
    (templates carry no media; or offer "include media as copies" opt-in only if user asks — decide
    against by default for size/licence).
  - Storage of user templates in app data, list on Home next to recent projects (or dialog),
    rename/duplicate/delete like recent projects; translated names/descriptions.
- **backend:** template model (reuse project structs, schema + migration), save/extract, validate,
  import/apply commands (undoable; one new project command path), app-data template store;
  placeholder resolution to real media with the existing import/place helpers; tests for
  round-trip, validation, migrations, applying with nothing/partially picked.
- **frontend:** *New from template* flow with template cards (thumbnail rendered from the template
  or a stored preview), slot picker with drag/drop and keyboard support; *Save as template…* in
  File menu; *Import template…* / *Show templates folder*; Home entry; empty/placeholder clips
  clearly styled on the timeline before media is chosen; component + e2e tests.

## Non-goals

- A public template marketplace, downloads, community accounts (`F5.08`, `F5.06`).
- Templates bundling licensed music/stickers/fonts (only self-authored content or OFL fonts already
  bundled).
- Multiple timelines in one project (`F3.56` n/a).

## Done when

- a user saves a project as a template (with title placeholders, transitions and an empty media
  slot), starts a new project from it on Home, picks two videos for the slots, and gets a timeline
  with effects/text/timing intact that saves, reopens and exports; a template with unfilled slots
  opens with clear placeholders rather than broken clips
- the template file round-trips through export/import on another folder, validates bad/edited files
  with clear errors, and old projects are unaffected (schema migration test)
- at least 2 bundled self-authored starter templates work from a fresh install
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests
  for commands, Vitest for UI logic, e2e; golden frames if rendering changes)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial
  rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no licensed content
  or paid service
