# Design: text clips and styling

- **Status:** Proposed (task 0510). After implementation this file is a record, not a spec.
- **Date:** 2026-11-29
- **Decision record:** ADR-0009 (cosmic-text + swash + tiny-skia on the CPU, fonts, emoji,
  imported fonts, `TextMeasure`).
- **Features:** F2.01-F2.13. Leaves room for 0710 (caption tracks, karaoke fill override) and
  0590 (per-character styling, text presets).
- **Builds on:** `effects.md` §4.7 (text clip frame, inline editor), §5.5, §8 (schema bump
  table); `render-graph.md` §4 (plan, compositor); `preview-manipulation.md` (layout published to
  the UI, hit-testing on `visible_quad`); ADR-0003, ADR-0006 (gestures).
- **Replaces** the `TextStyle` sketch of `effects.md` §4.7 with the concrete type in §3 (sub-styles
  carry `enabled` instead of being `Option`, so a toggle keeps the user's values and the UI needs
  no default values of its own).

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Stack | ADR-0009: cosmic-text layout in canvas pixels, CPU raster with swash + tiny-skia into one premultiplied RGBA8 image per text layer | glyphon atlas, WGSL styling (ADR-0009) |
| Units | `size` = fraction of canvas height; every other length (stroke, shadow, glow, padding, radius, letter spacing) in **em** (multiples of the font size), so the look scales with the size; `wrap_width` in canvas widths; angles in degrees, clockwise, 0 = pointing right | Pixels (change with canvas size); fractions of the canvas height for decorations (a bigger title would get a relatively thinner stroke) |
| Opacity | The alpha of each `Rgba8` colour; the UI shows it as an opacity slider | Separate opacity fields (two values for one thing) |
| Toggles | Stroke, shadow, background, glow, gradient and wrap have an `enabled` flag; values persist while off | `Option<T>` (re-enabling would lose values; the UI would need defaults) |
| Adding text | `add_clips` with a new `NewClipSource::Text` and a new `Placement::Overlay { at }`; no separate add command | An `add_text_clip` command (duplicates placement, track creation and the drop path the library will use) |
| Editing text | `set_text` gesture, one history entry per editing session | A command per keystroke (floods history) |
| Styling | `set_text_style(clips, value, phase)` with one `TextStyleValue` variant per field plus `Style(TextStyle)` (whole style: presets, 0710 batch styling) | Whole-style only (a slider on a mixed selection would overwrite every other field) |
| Inline editor | Text field docked below the native preview; IME works because it is a real `<textarea>` | Drawing a caret in the engine (re-implements text input and IME) |
| Text box | Size = laid-out text (longest line, at most `wrap_width` when wrapping) + background padding + effect margins; centred on the clip position; `fit` and `crop` ignored | A fixed box from the model (users would resize boxes by hand) |
| Raster scale | Render scale x the layer's on-canvas scale, rounded **up** to quarter-octave buckets, capped at 4096 px per side | Raster at render scale only (scaled-up titles blur); exact scale (re-raster every frame of a zoom animation) |
| Imported fonts | Copied to `<app_data>/fonts/`; projects reference family + weight + italic | Copy into the project (ADR-0009 §6) |
| Missing font | Render with the default family; the UI shows a badge (the UI compares the clip's family with `list_fonts`) | Failing the load or blocking the render |

## 1. Goal and non-goals

Afterwards the user can add a title at the playhead (`T`), type multi-line text inline under the
preview or in the inspector, pick a bundled, system or imported font, set size, colour, bold,
italic, underline, case, alignment, letter and line spacing and auto-wrap, and switch on stroke,
shadow, background box, glow and a gradient fill. Polish, emoji, CJK, Arabic and Hebrew render the
same in preview and export. Text clips move, trim, split, copy, delete, undo and take transform and
opacity like any video-track clip; later effects, animations and keyframes apply unchanged.

**Non-goals:** animated style values (font size or colour keyframes); per-character styling,
text templates and presets library (0590); caption tracks, word timings and the karaoke highlight
(0710: §5.4 only keeps the input open); vertical writing; justified alignment; text on a path;
COLR v1 emoji gradients; removing imported fonts from the UI; font previews in the font list
(names are shown in the UI font).

## 2. User flow

- **Add text:** `T`, the *Text* button in the timeline toolbar, or *Edit -> Add text* adds a 3 s
  text clip with the default style at the playhead, on the topmost unlocked text track that is
  free there, or on a new text track at the top of the overlay section. Content is the UI's
  localised placeholder ("Your text"). The clip is selected and the docked editor opens with the
  text selected. One undo step (`addText`).
- **Docked editor (F2.02):** a `<textarea>` directly below the preview, the width of the preview,
  2-4 rows, opened by: adding text, double-clicking a text layer in the preview (hit-test on the
  published layout quads) or a text clip on the timeline, `Enter` on a selected text clip. Typing
  sends `set_text(clip, content, update)` at most once per animation frame; blur, `Ctrl+Enter` or
  clicking elsewhere commits (one history entry `setText`); `Escape` cancels the gesture (text
  goes back to what it was) and closes. `Enter` inserts a line break (F2.03). Global shortcuts are
  off while it has focus. The preview shows the result live; there is no caret in the preview.
- **Inspector, Text tab** (text clips): the same text field (bound to the same gesture), then
  *Font* (searchable family list grouped Bundled / Imported / System, *Import font...* button,
  missing-font badge), *Size*, *Colour* (+ opacity), **B** / *I* / U toggles, *Case* (as typed,
  UPPER, lower, Title), *Align* (left, centre, right), *Letter spacing*, *Line spacing*,
  *Auto-wrap* (toggle + width), and collapsible sections with an on/off switch: *Gradient*,
  *Stroke*, *Shadow*, *Background*, *Glow*. Sliders are gestures (`update` per frame, `commit` on
  release, `cancelGesture` on Escape); toggles, selects and typed values are one `commit`. A
  multi-selection of text clips edits all of them (mixed values show as empty / indeterminate).
  The existing Transform / Opacity sections apply to text as to any visual clip.
- **Import font (F2.05):** *Import font...* opens the file dialog (`.ttf`, `.otf`, `.ttc`); the
  new families appear in the list under Imported and the first imported family is applied to the
  selection (one `setTextStyle` entry). Not an undoable edit itself (app data, not the project).

## 3. Model changes (`app-core`)

New module `crates/app-core/src/text.rs` (types, ranges, defaults, `TextCase::apply`), re-exported
from `lib.rs`. All types derive `Debug, Clone, PartialEq, Serialize, Deserialize`, `specta::Type`
behind the `specta` feature, `#[serde(rename_all = "camelCase")]`. Every `f32` is finite.

```rust
// model.rs
pub enum ClipSource {
    Media { .. }, Freeze { .. }, Color { .. },
    /// A title. `content` is the text as typed (line breaks are '\n'); 0710 adds `words`.
    Text { content: String, style: TextStyle },
}
pub const DEFAULT_TEXT_DURATION: Time = Time::from_seconds(3);

// text.rs
pub const DEFAULT_FONT_FAMILY: &str = "Noto Sans";
pub const MAX_TEXT_LEN: usize = 10_000;          // bytes of `content`

pub struct TextStyle {
    pub font: FontRef,
    /// Font size as a fraction of the canvas height. 0.01..=1. Default 0.08 (86 px at 1080p).
    pub size: f32,
    pub fill: TextFill,
    pub underline: bool,                        // default false
    pub case: TextCase,                         // default AsTyped
    pub align: TextAlign,                       // default Center
    /// Extra advance after each grapheme, in em. -0.2..=1. Default 0.
    pub letter_spacing: f32,
    /// Line height as a multiple of the font size. 0.5..=3. Default 1.2.
    pub line_spacing: f32,
    /// Wrap lines longer than `wrap_width` (F2.03). Default true.
    pub wrap: bool,
    /// Maximum line width in canvas widths. 0.05..=2. Default 0.9.
    pub wrap_width: f32,
    pub stroke: TextStroke,
    pub shadow: TextShadow,
    pub background: TextBackground,
    pub glow: TextGlow,
}

pub struct FontRef {
    /// Family name as the font reports it (typographic family, else family). 1..=256 bytes.
    pub family: String,
    /// 100..=900. Bold in the UI is 700, regular 400. Default 400.
    pub weight: u16,
    pub italic: bool,                           // default false
}

pub struct TextFill {
    pub color: Rgba8,                           // default #ffffffff
    pub gradient: TextGradient,
}
/// Linear gradient from `fill.color` to `to` across the text block (F2.12).
pub struct TextGradient {
    pub enabled: bool,                          // default false
    pub to: Rgba8,                              // default #ffd400ff
    /// Direction, degrees clockwise, 0 = left to right. -180..=180. Default 90 (top to bottom).
    pub angle: f32,
}

#[serde(rename_all = "camelCase")]
pub enum TextCase { AsTyped, Upper, Lower, Title }
#[serde(rename_all = "camelCase")]
pub enum TextAlign { Left, Center, Right }

/// Outline outside the glyphs (F2.08). Not applied to colour glyphs (emoji).
pub struct TextStroke {
    pub enabled: bool,                          // default false
    pub color: Rgba8,                           // default #000000ff
    /// em, 0..=0.3. Default 0.08.
    pub width: f32,
}
/// Drop shadow of the glyphs, stroke and underline (F2.09).
pub struct TextShadow {
    pub enabled: bool,                          // default false
    pub color: Rgba8,                           // default #00000099 (alpha = opacity)
    /// Blur radius in em (Gaussian sigma = blur / 2). 0..=0.5. Default 0.06.
    pub blur: f32,
    /// Offset length in em. 0..=0.5. Default 0.06.
    pub distance: f32,
    /// Offset direction, degrees clockwise, 0 = right, 90 = down. -180..=180. Default 45.
    pub angle: f32,
}
/// Rounded rectangle behind the whole text block (F2.10).
pub struct TextBackground {
    pub enabled: bool,                          // default false
    pub color: Rgba8,                           // default #000000b3
    /// em, 0..=1. Default 0.25.
    pub padding: f32,
    /// em, 0..=1, clamped to half the box height when drawn. Default 0.2.
    pub corner_radius: f32,
}
/// Soft halo around the glyphs (F2.11). Strength = colour alpha.
pub struct TextGlow {
    pub enabled: bool,                          // default false
    pub color: Rgba8,                           // default #ffffffcc
    /// em (Gaussian sigma = radius / 2). 0.01..=1. Default 0.3.
    pub radius: f32,
}

impl TextCase {
    /// The displayed string and, per byte of it, the byte offset in `content` of the char it came
    /// from (non-decreasing, on char boundaries). Upper/lower/title use Unicode case mapping
    /// (`char::to_uppercase`, which may change lengths: "ß" -> "SS"); title case upper-cases the
    /// first letter of each word (UAX #29 word starts) and lower-cases the rest.
    pub fn apply(self, content: &str) -> (Cow<'_, str>, Vec<u32>);
}
```

`Rgba8` is the existing straight-alpha `"#rrggbbaa"` type. `Default` exists for every struct with
the values above; `Clip::text(name, start, duration, content)` uses `TextStyle::default()`.

**Invariants added to `Project::validate`** (`validate.rs`): every text source has
`content.len() <= MAX_TEXT_LEN`, a non-empty family of at most 256 bytes, `weight` in 100..=900 and
every number finite and in its range above. Text clips stay on text tracks only (already checked).
Ranges are constants in `text.rs` (`TEXT_SIZE_RANGE` ...) shared by validation and the commands;
the UI keeps its slider limits inside them and the command rejects anything outside.

### 3.1 Commands

| Command | Label key | G | Effect |
|---|---|---|---|
| `AddClips` (changed): `NewClipSource::Text { content: String, style: Option<TextStyle> }` | `addText` when every source is text, else `addClips` | | A text clip of `DEFAULT_TEXT_DURATION` (snapped to whole frames like images) with `style` or the default, default `VisualProps`, no audio. New `Lane::Text` fits `TrackKind::Text`. |
| `Placement::Overlay { at: Time }` (new placement) | | | The clips start at `at` on the topmost unlocked track of their lane in the overlay section that is free over their whole range; if none is, on a new track at the top of the overlay section. Valid for video and text lanes; the audio lane fails with `InvalidValue`. |
| `SetText { clip: ClipId, content: String }` | `setText` | G | Replaces the content of one text clip. `changes()` is false when equal. Errors: `ClipNotFound`, `TrackLocked`, `InvalidValue` (not a text clip, longer than `MAX_TEXT_LEN`). Empty content is allowed (draws nothing but keeps a selectable box, §5.2). |
| `SetTextStyle { clips: Vec<ClipId>, value: TextStyleValue }` | `setTextStyle` | G | Applies `value` to every listed text clip; other clips are skipped. Errors: `TrackLocked` (a listed text clip is on a locked track), `InvalidValue` (no text clip listed, out-of-range value, empty list, unknown clip). Nothing changes when every clip already has the value. |

```rust
#[serde(tag = "key", content = "value", rename_all = "camelCase")]
pub enum TextStyleValue {
    /// The whole style (presets, paste style, 0710 batch caption styling).
    Style(TextStyle),
    /// Keeps each clip's weight and italic.
    FontFamily(String),
    Weight(u16),
    Italic(bool),
    Size(f32),
    Fill(TextFill),
    Underline(bool),
    Case(TextCase),
    Align(TextAlign),
    LetterSpacing(f32),
    LineSpacing(f32),
    Wrap(bool),
    WrapWidth(f32),
    Stroke(TextStroke),
    Shadow(TextShadow),
    Background(TextBackground),
    Glow(TextGlow),
}
```

Sub-styles (`Fill`, `Stroke`, `Shadow`, `Background`, `Glow`) are set as a whole: on a mixed
selection the UI sends the **primary** (first selected) clip's sub-style with the edited field
changed, so every clip ends up with the same sub-style. This keeps the enum small; field-level
variants can be added later without a migration.

Existing commands need no change: split, copy, paste, duplicate, move, trim and delete already
clone `ClipSource`. `ReplaceClipMedia` keeps rejecting text tracks.

## 4. IPC changes

All commands follow ADR-0003. `TextStyle`, `TextStyleValue` and the font types are exported
through tauri-specta; `pnpm bindings` regenerates `ui/src/bindings.ts`. No new events: text edits
arrive in `project-changed`; the font list is fetched again after an import.

```rust
// existing, gains NewClipSource::Text and Placement::Overlay
pub fn add_clips(app, state, sources: Vec<NewClipSource>, placement: Placement)
    -> Result<Vec<ClipId>, IpcError>;

/// Typing in the docked editor or the inspector field: `update` at most once per animation
/// frame, `commit` on blur / Ctrl+Enter, `cancelGesture` on Escape.
/// Errors: `trackLocked`, `invalidEdit` (unknown clip, not a text clip, too long).
#[tauri::command] #[specta::specta]
pub fn set_text(app: AppHandle, state: State<'_, AppState>, clip: ClipId, content: String,
                phase: EditPhase) -> Result<(), IpcError>;

/// One style field on every listed text clip. Sliders are gestures; toggles and selects commit.
/// Errors: `trackLocked`, `invalidEdit` (no text clip, value out of range, unknown clip).
#[tauri::command] #[specta::specta]
pub fn set_text_style(app: AppHandle, state: State<'_, AppState>, clips: Vec<ClipId>,
                      value: TextStyleValue, phase: EditPhase) -> Result<(), IpcError>;

/// Every font family, sorted case-insensitively by family name. Waits for the start-up font
/// scan (decision 4 of ADR-0009). Family names are font data, not app text (ADR-0003 §5 holds).
#[tauri::command] #[specta::specta]
pub async fn list_fonts(state: State<'_, AppState>) -> Result<Vec<FontFamilyInfo>, IpcError>;

/// Copies font files into `<app_data>/fonts/` (deduplicated by blake3 hash; a name clash gets a
/// numeric suffix), adds them to the font library (new generation) and returns the result.
/// Errors: `io` (app-data folder not writable). Per-file failures are in `rejected`.
#[tauri::command] #[specta::specta]
pub async fn import_fonts(state: State<'_, AppState>, paths: Vec<String>)
    -> Result<FontImport, IpcError>;

/// The file dialog for `import_fonts` (filter `.ttf .otf .ttc`, label from the UI like
/// `import_media_dialog`). `None` when cancelled.
#[tauri::command] #[specta::specta]
pub async fn import_fonts_dialog(app: AppHandle, state: State<'_, AppState>,
                                 filter_label: String) -> Result<Option<FontImport>, IpcError>;

#[derive(Serialize, specta::Type)] #[serde(rename_all = "camelCase")]
pub struct FontFamilyInfo {
    pub family: String,
    pub source: FontSource,
    /// Available faces, sorted by (italic, weight).
    pub styles: Vec<FontStyleInfo>,
}
#[serde(rename_all = "camelCase")]
pub enum FontSource { Bundled, Imported, System }   // a family in several sources: the first
pub struct FontStyleInfo { pub weight: u16, pub italic: bool }

pub struct FontImport {
    /// Families added or already present, in file order, without duplicates.
    pub families: Vec<String>,
    pub rejected: Vec<RejectedFont>,
}
pub struct RejectedFont { pub path: String, pub reason: FontRejectReason }
#[serde(rename_all = "camelCase")]
pub enum FontRejectReason { NotAFont, Unreadable }
```

`AppState` gains `fonts: engine::text::FontLibraryHandle` (cheap clone, `ArcSwap` inside), built
in `setup` on a thread: bundled fonts first (generation 1, so the preview can draw text at once),
then system and imported fonts (generation 2). The preview engine and every export get a clone.

## 5. Engine impact

New module `crates/engine/src/text/`: `fonts.rs` (`FontLibrary`, `FontLibraryHandle`),
`layout.rs` (cosmic-text layout, layout cache, `TextMeasure` impl), `raster.rs` (the drawing order
below), `blur.rs` (box blur). Nothing in it knows about wgpu; the compositor uploads the image.

```rust
pub struct FontLibraryHandle(Arc<ArcSwap<FontLibrary>>);
pub struct FontLibrary {
    pub generation: u64,
    pub db: Arc<fontdb::Database>,                 // `cosmic_text::fontdb`
    pub families: Vec<FontFamilyInfo>,             // engine copy of the IPC type's data
}
impl FontLibraryHandle {
    pub fn load(sources: FontSources) -> Self;     // bundled dir, imported dir, system: bool
    pub fn import(&self, files: &[PathBuf], into: &Path) -> io::Result<ImportReport>;
}

/// One per renderer (preview render thread, each export, tests). Owns a cosmic-text
/// `FontSystem` built from the library snapshot; rebuilt (caches cleared) when the generation
/// changes, checked once per frame.
pub struct TextEngine { .. }
impl TextEngine {
    pub fn new(fonts: FontLibraryHandle) -> Self;
    /// Premultiplied RGBA8 of `layer` at `scale` raster pixels per canvas pixel.
    pub fn raster(&mut self, layer: &TextLayer, canvas: (u32, u32), scale: f32) -> TextImage;
}
impl TextMeasure for TextEngine { .. }
pub struct TextImage { pub width: u32, pub height: u32, pub pixels: Vec<u8> }
```

### 5.1 Plan (`render/plan.rs`)

```rust
pub trait TextMeasure {
    /// Size in canvas pixels of the layer's rectangle: text block + background padding + effect
    /// margins (§5.2). Deterministic for one font library.
    fn measure(&mut self, layer: &TextLayer, canvas: (u32, u32)) -> (f32, f32);
}
pub fn build_plan(project: &Project, t: Time, render_size: (u32, u32),
                  text: &mut dyn TextMeasure) -> RenderPlan;

pub enum LayerContent { /* existing */ Text(TextLayer) }

#[derive(Debug, Clone, PartialEq)]
pub struct TextLayer {
    pub content: String,
    pub style: TextStyle,
    /// Fill overrides on byte ranges of `content` (char boundaries, sorted, non-overlapping).
    /// Always empty in 0510; 0710's karaoke puts the spoken word here.
    pub spans: Vec<FillSpan>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct FillSpan { pub range: Range<u32>, pub fill: TextFill }
```

- Text tracks are drawn like overlay video tracks (same bottom-to-top order, hidden tracks skip).
- The layer's base rectangle is the measured size, centred, with `fit` and `crop` ignored (crop
  stays zero); then flip, scale, rotation, position and opacity as for every layer. So
  `visible_quad`, hit-testing, handles and snapping work unchanged. The quad includes the effect
  margins (a shadowed title has a slightly larger selection box); margins are symmetric, so
  switching a shadow on never moves the text.
- Callers: `preview.rs` and `offline.rs` pass their `TextEngine`; tests pass `NoText` (returns a
  fixed 100 x 40 box) or `FixedMeasure`, both behind `test-support`.
- Plans stay comparable (`PartialEq`): a text edit changes the plan, an unchanged title does not.

### 5.2 Layout and raster

1. **Displayed string:** `TextCase::apply` -> string + byte map (spans and 0710's word ranges are
   source offsets, mapped through it).
2. **Layout** (cosmic-text `Buffer`, cached by a blake3 key over content, style and canvas):
   font size `px = size x canvas_h`, line height `px x line_spacing`, letter spacing added to
   each glyph advance (grapheme starts only), wrap width `wrap_width x canvas_w` when `wrap`,
   alignment per line. Font: `FontRef` -> fontdb query (family, nearest weight, style); when the
   family is missing, `DEFAULT_FONT_FAMILY`; per-glyph fallback by cosmic-text. Faces lighter than
   a requested weight >= 600 get swash emboldening; a missing italic gets a 12 degree skew.
   Text block = widest line x (lines x line height); empty content = 0.5 em x one line.
3. **Margins:** `m = max(stroke.width, shadow.distance + 1.5 x shadow.blur, 1.5 x glow.radius)`
   (enabled ones only), in em -> px. Rectangle = block + 2 x padding (background enabled) + 2 x m.
4. **Raster** at `scale` into a tiny-skia pixmap of `ceil(rect x scale)`, bottom to top:
   1. background: rounded rect (block + padding), colour;
   2. shadow: silhouette (alpha of 4-6 below), blurred (sigma `blur / 2` em), offset by
      `distance` at `angle`, tinted with the colour;
   3. glow: silhouette blurred (sigma `radius / 2` em), tinted;
   4. stroke: glyph and underline paths stroked at `2 x width` with round joins (the fill covers
      the inner half, so the visible outline is `width` outside);
   5. fill: glyph and underline paths, solid colour or linear gradient over the block (angle,
      `color` -> `to`); glyphs in a `FillSpan` use the span's fill instead (paint only, positions
      unchanged, so lines never reflow);
   6. colour glyphs (swash colour outline / bitmap images), untouched by fill and stroke.
   Underline: per line, from the first to the last glyph, position and thickness from the
   primary face's `post` table. The pixmap is premultiplied sRGB-encoded RGBA, which is the
   working space of the layer pass (display-referred R'G'B', render-graph §5.1).
5. **Upload:** the compositor uploads it as `Rgba8Unorm` and the layer pass samples it like a
   converted source (premultiplied over, opacity). No new shader.

### 5.3 Raster cache (compositor)

- Scale: `s = (render_h / canvas_h) x max(|u column|, |v column|)` of the layer transform's linear
  part divided by the base size, bucketed as `2^(ceil(4 log2 s) / 4)` (at most 19 % oversampling,
  never undersampled), clamped so both sides stay <= 4096 px and `s >= 1/16`.
- Key: blake3 over `(content, style, spans, canvas)` (floats by `to_bits`) + the bucket. Value:
  texture + view + bind group + byte size + last-used frame.
- LRU, at most 64 entries and 256 MB; entries not used for 300 rendered frames are dropped too.
- Invalidation is by key only, plus a full clear when the font library generation changes. Preview
  and each export have their own cache (no sharing between threads).
- During a slider drag each update is a new key: one re-raster per update, the old entry ages out.

### 5.4 Open for 0710 (karaoke)

`TextLayer.spans` and step 4.5 are the whole hook: 0710 builds a `FillSpan` from the active word
and `TextStyle.highlight`, and adds an optional span background (a rounded rect behind the span's
glyphs, drawn after step 1) to `FillSpan`. 0510 implements and tests the fill override with a
hand-made span (engine test), but the plan never emits spans.

### 5.5 Threads, audio, export

Layout and raster run on the render thread (preview) and the export thread, never on the main
thread; nothing touches audio. Export renders through `OfflineRenderer` with its own `TextEngine`
on the same font library snapshot, so preview and export run the same layout and raster code;
only the raster scale differs, and layout does not depend on it (ADR-0009 §1). Burned-in captions
(0710 F3.06) are this path.

## 6. UI impact

- `ui/src/features/text/` (new): `TextEditDock.tsx` (docked editor + its gesture hook
  `useTextGesture.ts`, shared with the inspector field), `fonts.ts` (fetch/cache `list_fonts`,
  grouping and search, missing-font check), `FontPicker.tsx`, `addText.ts` (the `add_clips`
  call with `Placement.overlay` at the playhead and the localised placeholder).
- `ui/src/features/editor/`: the dock goes in the preview column layout directly below the
  preview slot (the preview rectangle shrinks while it is open; `set_preview_rect` follows as
  today); `T` in `shortcuts.ts`, *Add text* in `actions.ts` and the Edit menu; shortcuts ignore
  key events from the dock.
- `ui/src/features/inspector/`: `TextSection.tsx` and `TextStyleSections.tsx` registered for text
  clips in `registry.ts`; values from the clip's `source.style` in `project-changed`; mixed
  selections send the primary clip's sub-style (§3.1).
- `ui/src/features/timeline/`: *Text* toolbar button; text clips show the first line of
  `content`; double-click on a text clip opens the dock.
- `ui/src/features/preview/`: double-click on a text layer's published quad opens the dock.
  Nothing is drawn over the preview.
- i18n (`en`, `pl`): placeholder text, labels, history labels `addText`, `setText`,
  `setTextStyle`, font group names, reject reasons.

## 7. Project file

`CURRENT_SCHEMA_VERSION` goes up by one: **5** on today's `main`. Task 0630 is changing the model
in parallel; whichever lands second takes the next number and renames its fixture. The step is
self-contained so the rebase only renumbers it:

- `text_style_step` (`vN-1 -> vN`): for every clip whose `source.kind == "text"` and that has no
  `style`, insert the default style as a **JSON literal** (`V5_DEFAULT_TEXT_STYLE`, the §3 defaults
  frozen; later default changes do not touch the migration), and set `schemaVersion`.
- `v2_to_v3` today serializes the live `ClipSource::Text`; change it to write the literal
  `{"kind": "text", "content": ...}` so the old step keeps producing its own version's shape (the
  new step then adds the style).
- Fixtures (`crates/app-core/tests/fixtures/`): `project-v4.json` (has a text clip) migrates to the
  default style; new `project-v5.json` with two text clips: one with every sub-style enabled,
  gradient, underline, title case, left align, wrap off, an imported family name and content
  `"Zażółć gęślą jaźń 👋\n你好 مرحبا שלום"`; the other with the default style. Round-trip test:
  load -> save -> load equal.
- ADR-0002 §3 applies: a newer file is rejected, an older one gets a backup on first save.

## 8. Performance budget

Measured on the reference iGPU machine (render-graph §13) by an ignored timing test
(`cargo test -p engine --test text_timing -- --ignored`) and the existing playback counters.

| What | Budget |
|---|---|
| Layout, 1080p canvas, 3 lines, 60 characters (cache miss) | <= 1 ms |
| Raster + upload of that at 1080p, stroke on | <= 4 ms CPU (effects.md §10) |
| Same with shadow and glow on | <= 8 ms CPU |
| Static title during playback (cache hit) | no measurable cost; 1080p30 with 4 tracks + 2 titles: no dropped frames |
| Font library start-up (bundled + system, ~400 faces) | <= 300 ms on the start-up thread; first text frame never waits for system fonts |
| Typing in the dock (one re-raster per frame) | preview keeps up at 30 updates/s at full quality |

If the shadow/glow budget fails, the first remedy is blurring at half resolution and upsampling
(the look stays resolution independent); moving blur to WGSL needs an ADR-0009 amendment.

## 9. Test plan

**`app-core`** (`cargo test -p app-core`):
- Validation: one failing case per range in §3, empty family, weight 0, NaN, content too long.
- `AddClips` text: default and given style; `Placement::Overlay` picks the topmost free unlocked
  text track, skips locked and occupied ones, creates a new top track otherwise; audio lane fails;
  label `addText`; undo removes clip and created track; redo recreates the same ids.
- `SetText`: apply/revert, gesture update + commit = one entry, cancel restores, equal content
  records nothing, locked track, non-text clip, too long.
- `SetTextStyle`: each variant on a mixed selection (text + video clips: video skipped), out of
  range rejected, unchanged records nothing, `FontFamily` keeps weight/italic, `Style` replaces all.
- `TextCase::apply` proptest: byte map length equals output length, non-decreasing, every entry on
  a char boundary of the input; `AsTyped` is identity; Polish upper/lower round trip
  ("zażółć" <-> "ZAŻÓŁĆ"); "ß" upper-cases to "SS".
- Serde: `TextStyle` round trip proptest; migration v4 -> v5 on the fixture; v5 fixture loads and
  round-trips.

**`engine`** (font library from `fonts/` + `tests/fixtures/fonts/`, no system fonts):
- Golden frames (`tests/golden/text/*.png`, 640 x 360 canvas, `CUTFRAME_UPDATE_GOLDEN=1` to
  regenerate, existing tolerance): `polish` (diacritics, bold, stroke), `emoji` (colour emoji from
  the fixture font, with shadow), `cjk` (Chinese, Japanese kana, Hangul), `rtl` (Hebrew, Arabic
  with joining, mixed "Hello مرحبا 123"), `styles` (gradient, background radius, glow, underline,
  right align, letter and line spacing, a wrapped long line), `transform` (scaled 2x and rotated:
  checks the raster scale bucket).
- Parity: the `styles` scene through the preview compositor path and `OfflineRenderer` gives the
  golden-identical result; layout at canvas resolution gives the same line breaks and glyph
  positions (scaled) for render scales 0.25, 0.5 and 1 (unit test on the layout output).
- `FillSpan`: a span over one word changes only that word's pixels (pixel probe, no golden).
- System emoji smoke test: with system fonts, "😀" renders >= 3 distinct hues (skips when Segoe UI
  Emoji is missing; this is the ADR-0009 §5 spike made permanent).
- Bundled fonts: every file in `fonts/` loads, has an `OFL.txt` or `LICENSE.txt` beside it, and
  covers "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ".
- `build_plan` insta snapshot with a text layer (via `FixedMeasure`); cache: same key hits,
  generation change clears.

**`ui`** (Vitest): dock gesture (updates throttled to frames, commit on blur and Ctrl+Enter,
cancel on Escape, Enter inserts a newline, shortcuts suppressed); font grouping, search and
missing-font badge; each inspector control sends the right `TextStyleValue` and phase; mixed
selection sends the primary sub-style with the edited field; `T` adds text at the playhead with
`Placement.overlay`.

**devops:** installer smoke test checks `fonts/NotoSans/NotoSans-Regular.ttf` in the installed
tree; `cargo deny --all-features check` with the new crates.

## 10. Diagrams

```mermaid
sequenceDiagram
  participant Dock as TextEditDock (UI)
  participant IPC as set_text (main thread)
  participant Doc as Document (gesture)
  participant RT as Preview render thread
  participant TE as TextEngine
  participant C as Compositor
  Dock->>IPC: set_text(clip, content, update)
  IPC->>Doc: edit(Update, SetText)
  Doc-->>Dock: project-changed (revision n)
  IPC->>RT: new snapshot
  RT->>TE: build_plan(.., &mut TextEngine) measures the layer
  RT->>C: render(plan, &mut TextEngine)
  C->>C: cache lookup (content, style, spans, scale bucket)
  C->>TE: raster on a miss
  TE-->>C: TextImage (premultiplied RGBA8)
  C->>C: upload, layer pass, present
  Dock->>IPC: set_text(clip, content, commit) on blur
  IPC->>Doc: one history entry setText
```

```mermaid
stateDiagram-v2
  [*] --> Closed
  Closed --> Editing: add text / double-click text layer or clip / Enter on text clip
  Editing --> Editing: typing sends update (gesture open)
  Editing --> Closed: blur or Ctrl+Enter, commit (one history entry)
  Editing --> Closed: Escape, cancelGesture (text restored)
  Editing --> Closed: clip deleted or deselected, commit first
```

## 11. Task breakdown

**backend** (in order, each reviewable alone):
1. Spike + crates: add `cosmic-text` 0.19 (`default-features = false`, features `std`, `swash`;
   check the 0.19 feature names), `swash` 0.2, `tiny-skia` 0.12 (`default-features = false`,
   `std`, `simd`) to `engine`; render "Zażółć 😀 你好 مرحبا" with system fonts to a PNG in an ignored
   test; confirm Segoe UI Emoji colour on this machine (ADR-0009 §5). `cargo deny` passes.
2. `app-core`: `text.rs` types, defaults, ranges, `TextCase::apply`; `ClipSource::Text.style`;
   validation; schema step + `v2_to_v3` literal + fixtures; tests.
3. `app-core`: `NewClipSource::Text`, `Lane::Text`, `Placement::Overlay`, `SetText`,
   `SetTextStyle`, history labels; tests.
4. `fonts/` folder with the bundled families (static TTFs + licence files, `fonts/README.md`
   with source and version): Noto Sans (Regular, Italic, Bold, Bold Italic; default), Montserrat
   (Regular, Bold, Black), Bebas Neue, Anton, Lobster; drop any that fails the Polish coverage
   test. OFL subset fixtures in `crates/engine/tests/fixtures/fonts/` (Noto Sans SC, Noto Sans
   Arabic, Noto Sans Hebrew, Noto Color Emoji; subset commands in its README).
5. `engine::text`: `FontLibrary`/handle, `TextEngine` layout + raster + blur, unit tests.
6. Plan + compositor: `TextMeasure`, `LayerContent::Text`, `build_plan` signature (update every
   caller), raster cache, upload; goldens, parity and span tests; timing test.
7. `src-tauri`: `AppState.fonts` start-up load, `set_text`, `set_text_style`, `list_fonts`,
   `import_fonts`, `import_fonts_dialog`, preview/export get the handle; `pnpm bindings`; tell
   frontend what changed. Update `docs/architecture/02-domain-model.md`, `05-ipc-contract.md`,
   `07-preview-and-render.md` and `docs/feature-catalog.md` rows.

**devops** (after backend 4): `bundle.resources` gains `"../fonts/": "fonts/"`; font licence
texts reach `licenses/fonts/` in the installed tree (or stay beside the fonts, whichever the
existing licence listing reads); installer smoke test checks a bundled font; `cargo deny` in CI
unchanged (crates are permissive).

**frontend** (after backend 7): `features/text/` (dock, gesture hook, fonts, picker, add text),
layout slot below the preview, `T` + menu + timeline button, inspector Text and style sections,
double-click entry points, i18n `en` + `pl`; Vitest per §9; feature-catalog rows.

## 12. As built (backend, task 0510)

Where the implementation differs from or adds to the sections above:

- **Spike (§11 step 1, ADR-0009 §5).** cosmic-text 0.19 (`default-features = false`, features
  `std`, `swash`), swash 0.2.10 and tiny-skia 0.12 (`std`, `simd`) compile on stable and pass
  `cargo deny`. swash draws Segoe UI Emoji's COLR v0 layers on Windows 11 (build 26300): "😀" has
  6 layers in 4 palette colours. Windows 10 was not available to check. The ADR's fallback (bundled
  Noto Color Emoji) is **not** needed; the check stays as `system_emoji_are_in_colour` (skips when
  the font is missing). The test fixture colour font is Noto Color Emoji **CBDT** from
  `googlefonts/noto-emoji` tag `v2.051` (the repository's `fonts/` folder is gone from `main`, and
  the Google Fonts copy is COLR v1 only, which swash does not draw), so both colour paths (COLR
  layers and CBDT bitmaps) are covered.
- **Who owns the `TextEngine`.** The compositor owns it (`Compositor::set_fonts`,
  `Compositor::text_engine()`), instead of `render(plan, &mut TextEngine)`: callers pass
  `compositor.text_engine()` as the plan's `TextMeasure`, so plan and raster share one layout cache
  and `Compositor::render`'s signature is unchanged. `OfflineRenderer::set_fonts`,
  `PreviewSetup::fonts`, `ExportRequest::fonts`, `StillExportRequest::fonts` and the shell's
  `ExportEnv::fonts` carry the library; a new compositor has an empty library.
- **Layer rectangle.** Besides block, padding and effect margins it includes the glyphs' **ink**
  overhang (italic, swashes, line spacing below 1) and 1 px for antialiasing, still symmetric about
  the block centre, so nothing is clipped and effects never move the text.
- **Layout details.** cosmic-text lays out with `Align::Left` and `Wrap::WordOrGlyph`; alignment
  inside the block is ours (per visual line). The underline comes from cosmic-text's decoration
  spans (font `post` metrics; 0.1 em below the baseline, 0.05 em thick when a font has none).
  Synthetic bold is a 0.025 em swash embolden; synthetic italic a 12 degree skew on cosmic-text's
  `FAKE_ITALIC` flag. An empty font library lays out nothing (cosmic-text panics without a face).
  The layout cache key is the raster key (content, style incl. colours, spans, canvas): a colour
  change re-lays out, which costs about 0.2 ms.
- **Title case** treats a word as a run of letters, digits and combining marks, with apostrophes
  between letters inside it ("don't" -> "Don't"); not full UAX #29 (no extra crate in `app-core`).
- **Adding titles.** `Placement::Append` puts titles at 0 through the overlay rule; a drop on a
  new track creates a text track. A new title's name is its first non-empty line (at most 40
  characters, "Text" when empty).
- **Fonts on start-up.** `src-tauri/src/fonts.rs` loads on a `fonts` thread; `list_fonts` and
  `import_fonts` wait for it. In a debug build without the Tauri resource folder the repository's
  `fonts/` is used. `import_fonts` takes the `AppHandle` (for the app data folder) instead of
  `State`. Constants `MAX_TEXT_LEN` and `DEFAULT_FONT_FAMILY` are exported to the bindings.
- **Bundled fonts** (`fonts/README.md`): Noto Sans (4 faces), Montserrat (Regular, Bold, Black),
  Bebas Neue, Anton, Lobster; all pass the Polish coverage test; 3.7 MB in total.
- **Performance (§8), first measurement** (`cargo test -p engine --lib text_timing -- --ignored`,
  debug profile: the engine crate builds at `opt-level = 1`): layout 0.17 ms; raster + stroke
  9.7 ms; raster + shadow + glow 50 ms (1080p, three lines); library with system fonts 17 ms.
  The raster numbers are over budget in this profile; the release build was not measured (disk
  space). If release is also over, the §8 remedy (blur at half resolution) comes first.
- **Snapshots.** The plan snapshots `t0`-`t3` and `t5` changed: their text track now draws a text
  layer. New snapshot `a_text_layer_snapshot`.
