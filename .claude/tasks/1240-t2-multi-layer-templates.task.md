# Task 1240: Multi-layer social templates (built-in and own)

**Tier:** 2 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0510` (text), `0580` (animations), `0590` (text styles/rich text/templates), `0600` (stickers/shapes)
**Coordinate with:** `1006` (text styles and templates over MCP, and where the bundled template data lives), `1230` (cover title), `1200` (social export profiles), `1250` (stylised effects), `1140` (project templates: keep layer-template storage/format clearly separate from or shared with the project-skeleton format)
**Spec:** `docs/feature-catalog.md` (`F2.114`, related `F2.19`, `F2.17`, `F5.01`/`F5.02` stay out of scope), `docs/design/text-advanced.md`, `docs/design/stickers-shapes.md`, `docs/design/effects.md` §4.6, `AGENTS.md`

## Why

Existing templates (F2.19) are single text layers: a style, default text and one animation. Popular
short-form templates are compositions — a hook title, a highlighted word or underline shape, a
sticker/callout, an end card — applied in one click and editable layer by layer. Creators also want
to save a composition they built once and reuse it in another project. Cutframe can do this locally
with existing text, shape, sticker and animation primitives; no marketplace, no third-party or
licensed assets.

## Features

- [ ] `F2.114` Multi-layer templates: built-in self-authored compositions (text, shapes, own
  stickers/images, animations/transforms, EN/PL defaults), applied at the playhead as one undo step;
  save selected layers as an own template in app data and apply/save/delete across projects.

## Scope

### Architect first

Write `docs/design/templates.md` (or extend `text-advanced.md` / `stickers-shapes.md` if small):

- Template model: ordered layers relative to the template start (start/duration on the project
  frame grid, clip kind/source, `TextStyle`/rich spans, shape style, image/sticker reference,
  transform/opacity, animations/reveal, maybe transition-free). Decide the supported layer kinds and
  explicitly exclude video/audio clips and transitions if that keeps the first version clean; state
  how media placeholders (if any) work — otherwise templates are pure graphics/text.
- Storage and assets: built-in templates are code/data in the repo using bundled OFL fonts, shapes
  and no external media; own templates live in app data (`templates.json` or equivalent) beside
  `presets.json`, with own image/sticker files copied into app-data asset storage (hash/dedupe,
  cleanup on delete, defensive parse on load). Localised names/descriptions; ids stable; no schema
  change to the project file unless truly needed.
- Application: one undoable `addTemplate` command (`Batch`) that creates all clips/tracks in one
  history entry and selects the new clips; opening the text editor on a text layer; layer editing
  stays normal clip editing after apply.
- Previews: reuse the existing text tile approximation or render engine previews if cheap; do not
  invent a second renderer; no pixels over JSON IPC.

### Backend

- Template store and commands (list/save/delete/apply) and asset handling if own image/sticker
  layers are supported; built-in template definitions and validation; app-core tests for batch
  creation, layer timings on the frame grid, font fallback, undo/redo; src-tauri store tests for app
  data round trip and bad data; IPC and `pnpm bindings`.
- Built-in content: roughly 8–12 self-authored templates useful for short-form (hook/title beats,
  lower third, callout arrow, quote, reaction, end card/CTA), default text localised EN/PL, only
  bundled OFL fonts and shapes/own generated assets.

### MCP

- An AI client had to glue title bars together from shapes (reported 2026-12-31), so the templates are also
  reachable over MCP: list the built-in and own templates (id, name, layers, default texts, length) and
  apply one at a time with own texts per layer, as one undo step; the answer has the new clip ids. Use the
  list and apply tools of `1006` if it lands first. The built-in definitions therefore live where Rust can
  read them, not only in the UI. Handler tests and an entry in `docs/design/mcp-server.md`.

### Frontend

- Library Templates tab (extend the existing Text tab / Library panel pattern): built-in and *My
  templates* tiles, search/categories, click applies at playhead and selects the layers; own
  templates with delete (confirm) and rename if cheap; *Save as template…* action for a selection of
  supported clips (dialog asks for name; disabled/hinted for unsupported clips) and clear errors.
- After apply, editing works through existing inspector/TextEditDock/animation/library paths;
  multi-layer selection/cycling works as elsewhere; PL/EN strings; Vitest for library/apply/save
  UI; e2e new spec `templates` covering apply, edit text, save own, reopen project, cross-project
  apply and delete.

## Non-goals

- No template marketplace, sharing, downloads, cloud sync or accounts.
- No licensed music, stickers, stock footage or fonts; no third-party template import formats.
- No CapCut-style media-swap studio if the architect keeps layers to text/shapes/images; no video or
  audio clips/transitions inside templates in this version unless the design includes them.
- No script/JSON template editor UI for end users; own templates are created from timeline layers.

## Done when

- A built-in multi-layer template adds its text/shape/sticker layers + animations at the playhead as
  one undo step, renders identically in preview and export and has editable layers; PL/EN defaults
  and UI strings are complete.
- Selecting a 3-layer composition and saving it as an own template survives app restart and applies
  correctly in a different project (own image/sticker assets still resolve); deleting it removes
  its assets; unsupported selections show a clear message.
- An MCP client applies a built-in template (background, text and animation as a whole) with its own texts,
  and one undo removes it.
- Tests: app-core commands/properties, backend store, Vitest UI, golden/export check and e2e;
  manual check in `pnpm dev` on Windows; `pnpm check` passes; `pnpm bindings` committed; F2.114
  updated with evidence; architecture rules in `AGENTS.md` hold.
