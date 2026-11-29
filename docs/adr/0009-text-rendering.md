# ADR-0009: Text rendering: shaping, rasterisation and fonts

- **Status:** Accepted
- **Date:** 2026-11-29
- **Design:** `docs/design/text.md` (task 0510); frame in `docs/design/effects.md` §4.7, §5.5

## Context

Task 0510 adds text clips (F2.01-F2.13): titles with styling (stroke, shadow, glow, gradient,
background box, underline) that must render Polish diacritics, colour emoji, CJK and right-to-left
scripts identically in preview and export (CLAUDE.md rule 3). `effects.md` §4.7 already decides
that text is a layer content kind (`LayerContent::Text`), so effects, animations and keyframes
apply without text-specific code. Still open: which crates shape and rasterise text (permissive
licences only, `deny.toml`), where the styling is drawn (CPU or WGSL), how system fonts are found
on Windows, how emoji get colour, where imported fonts live, and how the pure `build_plan` gets a
text box size that depends on fonts. `render-graph.md` §4.4 named `glyphon` as a placeholder.

## Decision

1. **Shaping and layout: `cosmic-text` 0.19** (MIT OR Apache-2.0). It bundles what the
   requirements need: HarfRust shaping (HarfBuzz port; Arabic, Hebrew, CJK, ligatures, marks),
   `unicode-bidi` (mixed LTR/RTL paragraphs), UAX #14 line breaking with a maximum width, per-script
   font fallback (browser fallback lists, including the Windows ones: Segoe UI, Segoe UI Emoji,
   Microsoft YaHei, Yu Gothic, Malgun Gothic, Segoe UI Historic...) and `fontdb` font enumeration.
   Layout is unhinted and done **once in canvas pixels**; the raster scales the laid-out glyph
   positions, so line breaks and glyph placement are identical at every preview quality and every
   export resolution.
2. **Rasterisation and styling on the CPU, one image per text layer.** Glyph outlines and colour
   glyphs come from `swash` 0.2 (MIT OR Apache-2.0, the crate `cosmic-text` already uses); paths
   are filled and stroked with `tiny-skia` 0.12 (BSD-3-Clause). One function draws, bottom to top:
   background box (rounded rect), shadow (silhouette, blurred, offset), glow (silhouette, blurred),
   stroke (round joins), fill (solid or linear gradient) with underline, colour glyphs. Blur is a
   small own separable box blur (3 passes, alpha only). The result is one premultiplied RGBA8
   texture that the existing layer pass draws like any source, so the compositor gains no
   text-specific shader and export parity is automatic (same function, same input).
3. **Raster cache, not per-frame drawing.** The compositor caches the uploaded texture per
   `(content, style, spans, raster scale bucket)`; a static title costs nothing per frame. The
   raster scale follows the layer's on-canvas size (render scale x clip scale, rounded up to
   quarter-octave buckets), so a scaled-up title stays sharp.
4. **Fonts: one `FontLibrary`** (a `fontdb::Database` snapshot + generation number) built once at
   start-up off the main thread from three sources: **bundled** fonts (`fonts/` in the repository,
   Tauri resources, OFL or Apache-2.0 only), **system** fonts (`fontdb` scans the Windows font
   folders: `%WINDIR%\Fonts` and the per-user `%LOCALAPPDATA%\Microsoft\Windows\Fonts`), and
   **imported** fonts (app data, decision 6). Every renderer (preview render thread, each export)
   builds its own `cosmic_text::FontSystem` from the snapshot and rebuilds it when the generation
   changes. No DirectWrite code.
5. **Colour emoji from the system font `Segoe UI Emoji`** (present on every Windows 10/11), drawn by
   swash's layered colour outlines (COLR v0): vector, sharp at any size, no installer growth.
   COLR v1 gradients (Windows 11) are not drawn; the font's COLR v0 layers are. Emoji keep their
   own colours (fill and stroke do not apply), but shadow and glow include them. If no colour font
   is found the fallback chain gives monochrome glyphs (`Segoe UI Symbol`). Backend task 1 is a
   spike that confirms the COLR v0 path on Windows 10 and 11; if it fails, the fallback decision
   is to bundle Noto Color Emoji (CBDT bitmaps, OFL, about 10 MB) and draw its bitmaps instead.
6. **Imported fonts are copied into app data** (`<app_data>/fonts/`), not into the project.
   Projects reference fonts by family name, weight and italic (`FontRef`); a project opened where
   the font is missing renders with the default family and the UI shows a missing-font badge.
   Import accepts `.ttf`, `.otf`, `.ttc`; files are deduplicated by content hash.
7. **The plan measures text through a trait.** `build_plan` gains a `&mut dyn TextMeasure`
   argument that returns a text layer's size in canvas pixels; the engine's text engine
   implements it with a layout cache, tests pass a fixed fake. The plan stays deterministic for a
   given font library and keeps working without a GPU.
8. **Determinism in tests**: golden tests build a `FontLibrary` without system fonts, from the
   bundled fonts plus OFL subset fonts committed under `crates/engine/tests/fixtures/fonts/`
   (CJK, Arabic, Hebrew, colour emoji).

## Rationale

The stack is the smallest one that covers bidi, complex shaping and fallback without writing them
ourselves, stays pure Rust (testable on WARP without system state), and keeps the render graph
unchanged: text is just another texture source.

Rejected options:

- **`glyphon`** (cosmic-text + a wgpu glyph atlas, named in render-graph §4.4): draws glyphs
  straight into a render pass, but text must be a texture anyway (effects, animations, transitions
  sample it), it has no stroke, shadow, glow or gradient, and it pins a wgpu version (we are on
  wgpu 30; glyphon releases lag), which would block wgpu upgrades.
- **`parley` + `swash` (+ `fontique`)**: more capable rich-text layout, but a larger and still
  moving API; nothing in 0510 or 0710 needs more than cosmic-text's attribute spans. Can be
  revisited by 0590 (rich text) behind the same `TextMeasure` / raster interface.
- **`rustybuzz` + `ttf-parser` + `tiny-skia` by hand**: we would write bidi reordering, line
  breaking and the fallback chain ourselves: exactly what cosmic-text already does.
- **`ab_glyph` / `fontdue`**: no shaping, so Arabic, Hebrew, Indic and ligatures render wrongly
  (fails F2.13).
- **DirectWrite + Direct2D** via the `windows` crate: native shaping, fallback and COLR v1 emoji,
  but a large amount of COM code, custom font collections for bundled and imported fonts, and
  output that changes with the installed Windows font versions (golden tests would not be stable).
- **Styling in WGSL** (shadow and glow blur on the GPU, reusing `blur.wgsl`): faster per redraw,
  but needs extra textures, passes and a second compositing path for text; with the raster cache
  the CPU work happens only when the text, style or scale bucket changes. Revisit only if the
  re-raster budget (design §8) fails.
- **Bundled colour emoji font** (Noto Color Emoji CBDT): +10 MB installer and bitmaps that blur
  above 136 px; kept only as the spike's fallback. Twemoji (CC-BY-4.0 graphics) needs attribution
  and adds the same weight.
- **Imported fonts copied into the project**: the project is a single JSON file next to media it
  references by path (ADR-0002); a fonts folder beside it would be a second artefact to move.
  The editor is a one-machine hobby tool, so app data is enough.

## Consequences and risks

- New dependencies in `engine`: `cosmic-text`, `swash`, `tiny-skia` (plus transitive `fontdb`,
  `harfrust`, `skrifa`, `read-fonts`, `unicode-bidi`, `unicode-linebreak`, `memmap2`, `slotmap`,
  `self_cell` (Apache-2.0 OR GPL-2.0, satisfied by Apache-2.0)...). All are in `deny.toml`'s allow
  list; `cargo deny --all-features check` must pass when they are added.
- `build_plan`'s signature changes (one more argument); every caller and test passes a measure.
- Bundled fonts add a few MB to the installer and their licence texts ship under
  `licenses/fonts/`.
- System font enumeration costs about 100-300 ms; it runs on a start-up thread and `list_fonts`
  waits for it. A text layer drawn before it finishes uses the bundled fonts only.
- Text rendered with system fonts can differ between machines with different Windows font
  versions; this only matters for the golden tests, which do not use system fonts.
- Colour emoji depend on Segoe UI Emoji having COLR v0 glyphs (spike, decision 5).
- CPU re-raster cost grows with blur radius and text area; a dragged blur slider re-rasters every
  update. The budget is in the design (§8).
