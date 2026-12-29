# Task 0990: MCP — AI authoring (title, description, hashtags, chapters)

**Tier:** 3 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0920`
**Spec:** `docs/design/mcp-server.md`, `docs/feature-catalog.md` (`F4.20`), `docs/adr/0002` (project file schema), `CLAUDE.md`

## Why

A host LLM (Claude Desktop / Claude Code / Codex / Antigravity on the user's own subscription) writes
the YouTube packaging from the transcript: title, description, hashtags and chapter list. Cutframe
stores and shows it; there is no key, no API call and no cost on the app side (design §1 already
rejected an embedded LLM/OAuth client).

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [x] `F4.20` AI-written titles, descriptions, hashtags — *done* (via MCP only)

## Scope

- **architect:** extend `docs/design/mcp-server.md` (tool catalog + coverage table). Model the
  packaging metadata in `app-core`: title, description, hashtags (normalised, no leading `#`),
  chapters (`start` + `title`); decide the schema version bump (ADR-0002, backward-compatible
  defaults so older project files open unchanged) and validation (trim, length limits, sorted
  chapters, no duplicates). Add one undoable command `setProjectMetadata` (a single history step).
  Decide whether chapters also create project markers (F2.88) or stay text only. Add copy-paste
  prompts in a new `docs/design/mcp-recipes.md`: title + 3 alternatives, description, hashtags and
  chapters from `get_transcript`; a script-to-video plan (`F4.14`, plan only, built in an empty
  project with existing tools) and caption rewriting. The prompts live in the doc; no app code.
- **backend:** metadata field + schema + serialization + `setProjectMetadata` command (undoable);
  MCP tools `set_project_metadata` and `get_project_metadata`; `get_project_summary` exposes the
  current values so the host can revise them; regenerate `ui/src/bindings.ts` (`pnpm bindings`).
- **frontend:** export dialog gets a "Video details" section with editable title, description,
  hashtags and chapters (same command, undo shows in history) and a "Copy" button that copies the
  description with formatted chapters for the YouTube upload form.

## Done when

- an MCP host session can read the transcript, write title/description/hashtags/chapters into the
  open project, and undo it in one step; the text appears in the export dialog and copies cleanly
- metadata round-trips through save/reopen; project files from before the schema change still open
- `docs/design/mcp-recipes.md` exists and its prompts were tried manually with at least one MCP host
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no API keys or model calls in the app
