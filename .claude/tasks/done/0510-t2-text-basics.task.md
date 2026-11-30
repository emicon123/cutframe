# Task 0510: Text clips and styling

**Tier:** 2 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0500`
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`
**Design:** `docs/design/effects.md` §4.7 (text clip model frame, inline editing), §5.5, §8 (schema bump), ADR-0008

## Why

Titles and captions are the most used creative feature in short-form editing.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [ ] `F2.01` Add a default text clip on a text track — *?*
- [ ] `F2.02` Edit text in the inspector and inline in the preview — *?*
- [ ] `F2.03` Multi-line text, text box with auto-wrap — *?*
- [ ] `F2.04` Font family from system fonts and bundled fonts — *?*
- [ ] `F2.05` Import custom font files — *?*
- [ ] `F2.06` Size, colour, bold, italic, underline, case — *?*
- [ ] `F2.07` Alignment, letter spacing, line spacing — *?*
- [ ] `F2.08` Stroke / outline (colour, width) — *?*
- [ ] `F2.09` Shadow (colour, opacity, blur, distance, angle) — *?*
- [ ] `F2.10` Background box (colour, opacity, padding, corner radius) — *?*
- [ ] `F2.11` Glow — *?*
- [ ] `F2.12` Gradient fill — *?*
- [ ] `F2.13` Emoji and full Unicode (RTL, CJK, Polish diacritics) — *?*

## Scope

- **architect (short ADR):** text shaping and rasterisation stack (e.g. a permissive Rust shaping crate) rendering on the GPU inside the render graph; system font enumeration on Windows.
- **backend:** `ClipSource::Text { content, style: TextStyle }` per effects.md §4.7 (schema bump with a migration that writes the default style, fixture), `LayerContent::Text` drawn as an ordinary layer (so effects, animations and keyframes from 0520-0580 apply without text-specific code), raster cache, commands `add_text_clip` / `set_text` (gesture) / `set_text_style` (multi-clip, gesture for sliders: 0710 uses it for batch caption styling); bundled fonts as Tauri resources only with permissive licences (OFL is fine). Keep the renderer's span input open for a per-range fill override (0710 adds karaoke highlight on it).
- **frontend:** add text, inspector styling panel, inline editing as a text field docked below the preview (the DOM cannot draw over the native preview, effects.md §4.7).
- **devops:** `bundle.resources` entry for bundled fonts.
- Not in scope: animated text style values, per-character styling (0590).

## Done when

- Polish diacritics, emoji, CJK and RTL render correctly in preview and export (golden frames)
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)
