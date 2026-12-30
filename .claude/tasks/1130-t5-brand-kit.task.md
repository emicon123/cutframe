# Task 1130: Brand kit

**Tier:** 5 — **Agents:** `architect`, `backend`, `frontend` — **Depends on:** `0510`/`0590` (text styles, fonts, presets), `0350` (transform/layers), `0230` (media/previews)
**Spec:** `docs/feature-catalog.md` (`F5.05`), `docs/design/text.md`, `docs/design/text-advanced.md`, `docs/design/preferences.md`, `AGENTS.md`

## Why

A YouTube channel uses the same logo, colours, fonts and end-card style on every video. A local
brand kit makes these one click away instead of re-picking fonts and colours each project. It needs
no licensed content or paid service: the user supplies their own logo, colours and fonts. This
closes the `?` row `F5.05`.

## Features

This row has not been audited yet (`?`). First check the code, set its status in the catalog, and
drop it from the scope if already `done`.

- [ ] `F5.05` Brand kit (logos, colours, fonts) — *?*

## Scope

- **architect:** design for an app-data brand kit (global, not per project, so it follows the
  channels; exports/imports as a small `.cutframebrand` file without secrets):
  - Logos: one or more user images (PNG/WebP/SVG if rasterised support is chosen; otherwise
    PNG/WebP only and say so), name, default corner/position/scale, optional link to a URL shown
    in the About/description? Keep simple.
  - Colours: named palette (e.g. primary, accent, background, text) with hex values.
  - Fonts: preferred title/body families picked from bundled/system/imported fonts, plus default
    text style (stroke/background/shadow) and caption style.
  - Usage: add your logo/watermark at a chosen corner with one click (creates a normal image clip
    or effect-like overlay with keyframable transform, opacity), palette swatches in every colour
    picker (text, shapes, backgrounds, captions), default style dropdown in Library → My styles,
    "apply brand to selected/all text", "add brand watermark to all exports" opt-in setting
    (export-time overlay, never baked into the project unless chosen). Everything maps to existing
    model objects/undoable commands; no new render feature except the export-time watermark toggle
    if accepted.
  - Storage: app-data `brand.json` + images/fonts under app data, importable/exportable; projects
    reference brand assets by copied media/fonts so they stay portable/collectable (F3.60).
- **backend:** brand store with validation/migration, import/export file (path-safe, size limits),
  IPC commands (`bindings.ts`), applying brand elements via existing commands/one undo step; no
  network; tests for store, import/export and commands.
- **frontend:** *Brand kit…* dialog (from Preferences/Home/Library): logo list with previews,
  palette editor, font/style pickers; palette swatches in colour pickers; Library tab/section
  *Brand* for logos and styles; watermark quick action in the timeline toolbar/title; export
  dialog toggle if designed; keyboard reachable, component tests, e2e happy path.

## Non-goals

- Downloading brand assets, licensed logos or fonts, accounts/cloud sync.
- Team brand sharing or approval workflows (`F5.08`).
- Replacing project-level styles or making project files depend on global brand data (projects stay
  self-contained).

## Done when

- a user creates a brand kit with a logo, 4 colours and fonts; the logo inserts at the corner with
  one click; colour pickers show the palette and set text/shape/caption colours; brand title style
  applies to a selected title; projects save, reopen and stay identical when the brand kit is
  deleted on another PC; import/export round-trips
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core`/store unit tests,
  Vitest for UI logic, e2e)
- the row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows
  say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON
  IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no paid service,
  licence or account needed
