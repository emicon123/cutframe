# Task 1220: Social caption and hashtag details with per-platform limits and copy

**Tier:** 2 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0990` (project metadata, F4.20), `0390` / `0650` export dialog
**Coordinate with:** `1200` (export profiles and shared platform limits table), `1210` (export dialog / queue), `1000` and `1005` (metadata MCP tools)
**Spec:** `docs/feature-catalog.md` (`F2.116`, extends `F4.20`), `docs/design/mcp-server.md`, `docs/design/mcp-recipes.md`, `docs/design/export.md`, `AGENTS.md`

## Why

The project already stores a title, description, hashtags and chapters (`Project.metadata`, schema
v27) and the export dialog shows them as *Video details for YouTube* with character limits, chapter
checks and copy-to-clipboard. For TikTok and Instagram the thing a creator needs beside the export
file is a **post caption with hashtags** that fits the platform's limits — and they currently write
it in a notes app. Add social caption details, counters/warnings and one-click copies, and keep the
existing metadata reachable to MCP hosts (no paid service, no API key, no upload).

## Features

- [ ] `F2.116` Social caption and hashtags with per-platform limits and copy: caption + hashtags
  editing in the project, per-platform character/hashtag counters and non-blocking warnings, copy
  buttons for caption, hashtags and caption + hashtags, all local.
- [ ] `F4.20` extension: make the details section platform-aware in the export dialog and keep
  `set_project_metadata` / `get_project_metadata` in MCP in sync with the new fields/validation.

## Scope

### Architect first

Decide in `docs/design/social-export.md` (shared with `1200`) or a short section in the metadata/MCP
design:

- Model shape: reuse `description` + `hashtags` for the social caption, or add an explicit social
  caption field (e.g. `socialCaption`) to `ProjectMetadata`; if the schema changes, bump the schema
  version, write the migration and fixture, and make the edit one undoable metadata command with
  validation (length, hashtag normalisation as today, no new undoable fields hidden in export
  settings).
- One data table of platform limits (character count, hashtag count, whether emoji count differently
  if relevant, source/date), shared with task `1200`; warnings only, never blocking export.
- MCP contract: extend the existing closed `set_project_metadata` / `get_project_metadata` shapes if
  fields are added; no new tool if reuse is enough; keep MCP tests and docs in step.
- Clipboard path: use the existing copy implementation (`detailsText.ts` / preview/export UI) rather
  than pixels or custom IPC; decide whether copying needs a Rust command or the Tauri clipboard
  plugin path already in use.

### Backend

- Metadata fields/command/migration/validation and `MetadataView` changes if the model changes;
  app-core tests and fixtures; keep `upload_text()` and existing YouTube limits untouched unless
  the architect changes their wording deliberately.
- MCP handlers/schemas/tests for the new fields; `pnpm bindings` for any IPC change.
- If the architect chooses to reuse existing fields, no model change: extend the derived view or
  validation only where needed.

### Frontend

- Export dialog details section becomes platform-aware (tabs or labelled groups: *YouTube* and
  *Social post*, or a single panel with clear fields — architect decides): caption textarea, hashtag
  field, character/hashtag counters, warning list for each platform from the shared table, and copy
  actions (*Copy caption*, *Copy hashtags*, *Copy caption + hashtags*). Keep the existing YouTube
  copy/details behaviour and inline validation.
- Editing follows the existing save-on-Enter/blur pattern with undo/redo; re-open and project reopen
  keeps values; manual copy check on Windows clipboard; PL/EN strings and note about hashtag
  formatting.
- Vitest for counters, parsing, copy payloads and warnings; update e2e details/export flow; add
  recipe mention only if MCP workflow changes.

## Non-goals

- No TikTok/Instagram/YouTube upload, OAuth or scheduling.
- No automatic caption/hashtag generation inside the app (the user's own MCP host can do that, as in
  `F4.20`); no translation model (`1010` covers translated captions).
- No cloud sync, accounts, analytics, UTM/short-link management or licensed trend hashtags.
- No blocking of export because of caption limits.

## Done when

- A caption and hashtags survive edit → undo/redo → save → reopen; counters show limit usage per
  platform and warnings appear for over-limit text without blocking export; copy buttons put the
  exact expected text on the Windows clipboard (manual check + e2e/Vitest).
- Existing YouTube details (title, description, chapters, copy upload text, issues) still work; MCP
  can set and read the social fields with handler tests and updated docs/recipes where needed.
- Migration/fixture tests pass if the schema changed; `pnpm check` passes; after IPC changes
  `pnpm bindings` is committed; catalog rows F2.116 / F4.20 updated with evidence; PL/EN complete.
- Architecture rules in `AGENTS.md` hold (undoable metadata edits, integer flicks not involved,
  no frames over JSON IPC, no API keys).
