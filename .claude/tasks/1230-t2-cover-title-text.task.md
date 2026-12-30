# Task 1230: Text on the video cover (finish F2.105)

**Tier:** 2 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0510` (text engine), `0590` (text styles/presets), `0650` (cover export), `0950` (cover suggestions)
**Coordinate with:** `1200` (social export profiles), `1220` (export dialog details), `1240` (templates), `1180` (small export/dialog gaps, already coordinates with this task)
**Spec:** `docs/feature-catalog.md` (`F2.105`), `docs/design/export-extended.md` §3.3 (Cover), `docs/design/auto-enhance-cover.md` §3, `docs/design/text-advanced.md`, ADR-0009, `AGENTS.md`

## Why

The cover export already takes a timeline frame or an image file, embeds a JPEG as the MP4 `covr`
attached picture and reuses it as the recent-project card. The one missing piece is text on the
cover: F2.105 was left `partial` in 0650 because the text engine (0510/0590) did not exist yet. On
TikTok/Instagram/YouTube a cover title is often the hook, and creators should not need another app
to add it. Use the existing text engine and fonts; no new model, no licensed assets, no cloud.

## Features

- [ ] `F2.105` finish: cover title text set in the export dialog from the existing text styles,
  rendered into the exported cover JPEG (embedded `covr` and home card) for both a frame and an
  image source; update the row to `done` when complete.

## Scope

### Architect first

Decide in `docs/design/export-extended.md` (cover section) or a short new section:

- Cover text data shape and storage: export-only setting (`CoverText` on the export request/cover
  source) versus using a text clip; one text block or a multi-line block (keep scope small — one
  styled block or a title+subtitle if cheap; decide), normalised position/alignment, size and
  wrapping rule, validation (length, fallback font), no project model change unless truly needed;
  export settings are not undoable.
- Rendering path: reuse the existing text layout/raster (cosmic-text + tiny-skia, ADR-0009) and the
  shared offline renderer/cover pipeline so preview and export use the same code; never send pixels
  over JSON IPC. Decide how the dialog previews the cover (for example a small backend-rendered JPEG
  over a `media://` route or the existing suggestion picture pattern) given that the dialog hides
  the native preview (ADR-0005 §4).
- Interaction with `Frame` / `Image` covers, `Suggest frames`, home `covers/` copy, embedded `covr`
  size cap (long side 1920, no upscaling) and the separate *Export frame as image* hint for YouTube
  thumbnails (state whether a still export includes cover text or only the cover file does).
- Keep PL/EN text input and Unicode shaping (Polish diacritics, emoji) working through the existing
  text stack.

### Backend

- Extend the cover request/render path with optional cover text; render with the existing text
  engine at the cover resolution; JPEG encoding, `covr` embedding and home copy unchanged; errors
  map to existing `ExportErrorKind` (or a new kind only if architect requires, with tests).
- Validation/fallback for missing fonts and overlong text; tests: golden/pixel checks for text over
  a frame and an image, component tests for wrapping/fallback, existing cover tests stay green; if
  a preview route is added, route tests and bounds checks.

### Frontend

- Export dialog cover section (`ExportDialog` cover controls): *Cover title* textarea/input, style
  selection using the existing text presets/styles and bundled fonts (compact subset as designed),
  size/colour/outline/shadow controls only if the architect keeps them, position/alignment presets;
  optional preview thumbnail via the designed route; clear hint that it is the file/home cover, not
  the YouTube thumbnail (still exported separately).
- Keep existing `None` / `Frame` / `Image` and suggestion behaviour; no preview-hidden conflicts;
  PL/EN strings, Vitest for payload/validation/UI, e2e cover flow (new or extended from `34`/`07`).

## Non-goals

- No full cover designer, multiple independent text layers (unless the architect chooses a tiny
  title+subtitle), stickers/licensed backgrounds, or a separate poster editor outside export.
- No upload of thumbnails/covers to YouTube/TikTok/Instagram, no API/accounts.
- No new model, cloud font service or paid font; bundled fonts stay OFL.

## Done when

- Pick a frame or image, enter a Polish title, choose a style and export: the MP4's embedded cover
  and the home-screen card show the title with correct shaping and wrapping; a long title wraps or
  is rejected with a clear message rather than overflowing.
- Works on Windows in `pnpm dev` and a player check of the exported MP4; tests added (golden/pixel
  + Vitest + e2e); existing cover suggestion and cover-from-image flows still pass.
- `pnpm check` passes; after IPC changes `pnpm bindings` is re-run and `ui/src/bindings.ts`
  committed; F2.105 is `done` with evidence; PL/EN complete.
- Architecture rules in `AGENTS.md` hold (no pixels over JSON IPC, shared render graph/text engine,
  integer flicks, no licensed assets).
