# Task 1006: MCP — fonts, text styles, presets and templates

**Tier:** 3 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0510`, `0590`, `0920`, all done
**Coordinate with:** `1240` (multi-layer templates, uses the same list and apply tools), `1010`, `1220` (caption styles), `1230`
**Spec:** `docs/design/mcp-server.md`, `docs/design/text.md`, `docs/design/text-advanced.md` §6.3, `docs/feature-catalog.md` (`F2.04`–`F2.19`), `AGENTS.md`

## Why

`add_text` takes only content, time, size, colour and a vertical position; `update_text` even less. The app
has bundled fonts (Montserrat, Bebas Neue, Anton, Lobster, Noto Sans) and system fonts, outline, shadow,
background box, glow, gradient, curved text, 15 style presets and a set of templates. A client had to
build title bars out of shapes (reported 2026-12-31) because it could not reach any of it.

## Scope

### Architect first

- Tool names and schemas in `mcp-server.md`; remove text templates and presets from "Not covered".
- **Where the bundled presets and templates live.** They are TypeScript data in
  `ui/src/features/text/presets.ts` with texts in `ui/src/i18n/`, so Rust cannot apply one by name.
  Recommended: move the data into one source that Rust owns and the UI reads over IPC (generated
  bindings); do not keep a second copy.

### Backend

- `list_fonts` (bundled first, then system families, weights; a filter, because a PC can have hundreds)
  and `list_text_styles` (bundled and own presets, templates with their default text).
- One text style schema shared by `add_text` and `update_text`, every field optional and only the given
  ones changed: font family, weight, italic, size, fill or gradient, underline, case, alignment, letter
  and line spacing, wrap width, outline, shadow, background box (colour, opacity, padding, corner
  radius), glow, curve; `positionX` and `positionY`; `preset` as the base that the other fields override.
  Map to `TextStyleValue`. One call is one undo step.
- `update_text` on several clips, so that all captions can be restyled at once; karaoke highlight for
  captions with word times; style of a part of the text (`SetTextSpanStyle`) by a word or character range.
- `add_text_template` by id with own text, through the existing `add_text_template` helper.
- `generate_captions` and `import_subtitles` accept the same style or `preset`.
- An unknown family is an error that names near matches, not a silent fallback. `get_project_summary`
  reports the style where it differs from the default, so nothing is write-only.
- Keep the existing arguments (`fontSize`, `color`) and their meaning.

### Frontend

- Only what moving the presets needs; the Text library and the inspector look and work as before.

## Non-goals

- Multi-layer templates (`1240`), new presets, installing fonts from the network.

## Done when

- a client makes a title in Anton with an outline and shadow, and a lower third with a background box,
  without a shape; `capture_frame_at` and the export show them
- it lists and applies every bundled preset and template, and restyles all captions in one undo step
- handler tests for every field, bad values and unknown fonts; the preset tests of the UI still pass
- `mcp-server.md`, a recipe in `mcp-recipes.md` and the catalog notes are updated; bindings regenerated;
  `pnpm check` and the text specs of `pnpm e2e` pass
