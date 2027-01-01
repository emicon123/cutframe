# Design: rich text, curved text, text presets, templates and typewriter

- **Status:** Proposed (task 0590). After implementation this file is a record, not a spec.
- **Date:** 2026-12-11
- **Features:** F2.14-F2.20 (`docs/feature-catalog.md`).
- **Builds on:** `text.md` (text clips, `TextStyle`, layout and raster, ADR-0009), `captions.md`
  §3.1 / §5.3 (karaoke fill span, the minimal per-word styling this generalises),
  `effects.md` §4.6 (animations, task 0580), §9.3 and addendum §F (user presets, F2.35),
  `stickers-shapes.md` (shared raster cache), ADR-0003 (IPC), ADR-0006 (gestures, batches),
  ADR-0008 (effects as data).
- **No new ADR:** no architecture rule changes. Model changes are undoable commands, reveal is
  evaluated in the shared render plan, packages stay data. The one new crate dependency
  (`similar` in `app-core`, decision 3) is already in the lockfile (via `insta`), MIT/Apache-2.0,
  pure Rust, with no default dependencies.

## Decisions

| # | Topic | Decision | Rejected (why) |
|---|---|---|---|
| 1 | Rich text storage | `ClipSource::Text.spans: Vec<TextSpan>`: sorted, non-overlapping byte ranges of `content` with a small override set (fill colour, weight, italic, underline, size scale) | Markup in `content` (breaks SRT export, word timings, find-in-text); per-char style arrays (large, mostly empty); stroke/shadow/font family per span (YAGNI for a hobby titler) |
| 2 | Case transform | Spans index the **typed** `content`; layout maps them to the displayed string through the existing `TextCase::apply` byte map, so "ß" → "SS" never invalidates a span | Spans on the displayed string (every case change would have to rewrite them) |
| 3 | Spans on text edits | `set_text` remaps spans with a char-level Myers diff (`similar`) between the gesture's base and the new content: a span start sticks to the char after it, a span end to the char before it and absorbs text typed directly after it; empty spans are dropped | Prefix/suffix diff (a gesture is always applied to its base, so typing at the start and at the end in one session would delete every span in between); UI sends edit operations (fragile with paste, IME, drag-drop; model logic in TS) |
| 4 | Curved text | `TextStyle.curve` in `-1..=1`: the widest line spans `curve × 180°` of a circle; all lines bend around one common centre (concentric arcs) after wrapping. The layer rectangle grows to the bent ink, so `visible_quad` hit-testing works unchanged | Single-line only (needs a rule for wrapped text anyway); text on an arbitrary path (non-goal in `text.md`); per-line centres (lines cross each other) |
| 5 | Bundled text style presets | ~8 `TextStyle` values as TypeScript data in `ui/src/features/text/presets.ts` (typed against `bindings.ts`, Rust validates on apply), names in i18n; shown in a new **Text** tab of the Library. *Task 1006 moves the data to Rust (§6.3)* | Effect packages (`effect.json` is for render passes; a style is model data); a Rust data file (one more IPC list for static UI data) |
| 6 | Applying a style preset | `set_text_style(clips, Preset(style))`: every field except `highlight`, so a caption keeps its karaoke settings; one undo step. With no title selected, a click adds a title with that style at the playhead (`addText`) | `Style(...)` (would switch the karaoke highlight off on captions) |
| 7 | User text presets | A second list `textPresets` in the same app-data `presets.json` (F2.35's store), `{ id, name, style }`; list/save/delete over IPC; applying is decision 6. App data, not undoable | A separate file (a second copy of the store code); storing spans/animations (style presets are style only) |
| 8 | Typewriter / reveal | Animation packages with a new `animation.reveal { unit: char\|word, soft }` block (slots `in` / `out`). The plan evaluates a `TextReveal` (units revealed, quantised) into the `TextLayer`; the raster hides or fades glyphs. Paint only: layout and the layer box never change | A new clip property or command (animations already have slots, durations, library, undo); a shader pass (text is a CPU raster, ADR-0009); hiding by changing `content` (reflows centred text, breaks the cache key per frame) |
| 9 | Templates (F2.19) | 6 self-authored templates = style + localised default text + in/out/combo animation ids (+ optional position), TypeScript data like decision 5. Adding one is `add_text_template` = one `Batch` (add clip + animations + position), history label `addText` | Multi-layer compositions (out of scope); templates as files in app data (no editor for them) |
| 10 | F2.18 text animations | Already done by 0580: text clips have `visual`, so `Clip.animations` evaluates in `text_layer` like any clip. Only a test and the catalog note are missing | |

## 1. Goal and non-goals

Afterwards the user can select part of a title in the docked editor and make it bold, italic,
underlined, another colour or bigger/smaller (F2.14); bend a title into an arch or a smile
(F2.15); pick one of the bundled text styles in the Library (F2.16) or save the selected title's
style as their own (F2.17); add one of six ready-made animated title templates (F2.19); and give a
title a typewriter, word-by-word or letter-fade reveal (F2.20). Everything renders the same in
preview and export.

**Audit of the rows (2026-12-11, code on `main` at 0.7.7):**

| Row | Real status before 0590 | Scope here |
|---|---|---|
| F2.14 rich text | Render-time only: `FillSpan` (`render/plan.rs`) colours the karaoke word; nothing stored | Stored spans, commands, layout + raster, dock toolbar |
| F2.15 curved text | Missing | `TextStyle.curve` |
| F2.16 style presets | Captions only (`ui/src/features/captions/presets.ts`, 5 caption-sized styles in the caption dialog and caption section) | Title presets + Library Text tab |
| F2.17 own presets | `adjust` presets only (`src-tauri/src/presets.rs`) | `textPresets` list |
| F2.18 text in/out/loop | **Done** (see §5.6): `text_layer` → `visual_values` applies `clip.animations`; `SetClipAnimation` accepts every clip with `visual` (titles and captions have it); the inspector's Animation section applies on `hasVisual` and the Library click applies to selected clips | Add one plan test, set the catalog row |
| F2.19 templates | Missing | 6 templates |
| F2.20 typewriter | Missing | 4 reveal packages |

**Non-goals:** font family, stroke, shadow or glow per span; letter-level animation other than the
reveal (no per-letter motion paths, bounce per letter); text on a custom path, full-circle text
(more than 180°); vertical text; drag-and-drop of styles/templates (click only); thumbnails of
style tiles rendered by the engine (tiles are a CSS approximation, §6.3); rich formatting in the
inspector's text field (the docked editor only); spans on SRT import/export (plain text, spans are
dropped on export and absent on import).

## 2. User flow

- **Rich text (F2.14):** the docked editor (`TextEditDock`) gets a one-row toolbar above the
  textarea: **B**, *I*, U, a colour swatch (popover with the shared colour picker), *A−* / *A+*
  (size scale steps 0.5, 0.75, 1, 1.25, 1.5, 2, 3) and *Clear formatting*. The buttons act on the
  textarea's selection; with an empty selection they are disabled and the hint says "Select text to
  format it". `Ctrl+B`, `Ctrl+I`, `Ctrl+U` in the textarea do the same. A button shows pressed when
  the whole selection has that override, mixed otherwise. Pressing a button first commits the open
  `setText` gesture (if any), then sends `set_text_span_style` as `commit`: two history entries
  (*Edit text*, *Format text*). The colour picker drag is a gesture (`update`… `commit`, Escape
  cancels): one *Format text* entry. Undo / redo as usual. Typing inside or right after a
  formatted word continues its format (decision 3).
- **Curve (F2.15):** inspector, *Paragraph* section: a *Curve* slider −100…100 % (model −1…1, 0
  in the middle with a double-click reset). Slider = gesture, one *Change text style* entry.
- **Style presets (F2.16):** Library panel, new **Text** tab (after the effect kinds), category
  chips *Templates*, *Styles*, *My styles*, search by localised name. Clicking a *Styles* tile:
  with text clips selected, applies the style to all of them (one *Change text style* entry);
  with none, adds a 3 s title with that style at the playhead and opens the docked editor (one
  *Add text* entry), exactly like `T`.
- **Own presets (F2.17):** inspector, *Text* section header: *Save style…* (enabled for exactly
  one selected title) opens a small dialog with a name field (1-64 chars) and *Save*. The style
  appears under *My styles*; each tile has a delete (×) button with a confirm. Not undoable (app
  data); errors show as the usual toast.
- **Templates (F2.19):** *Templates* tiles; a click adds the template at the playhead on a free
  text track (as `T` does) and opens the docked editor with the text selected. One *Add text*
  entry undoes the clip with its style, animations and position.
- **Typewriter (F2.20):** the four reveal packages appear in the Library's *Animation* tab,
  category *Text*, and in the inspector's Animation slot pickers **only when every selected clip
  is a title or caption**. A click applies to the selected titles (non-text clips in the
  selection are skipped). Duration editing, in/out window scaling and the combo/in-out exclusivity
  are the existing 0580 behaviour.

## 3. Model changes (`app-core`)

### 3.1 Spans (`text.rs`)

```rust
/// Most spans per text clip.
pub const MAX_TEXT_SPANS: usize = 256;
/// [`SpanStyle::size`]: multiple of the clip's `TextStyle::size`.
pub const SPAN_SIZE_RANGE: RangeInclusive<f32> = 0.25..=4.0;

/// Overrides of the clip's style on a byte range of the typed `content` (F2.14). Ranges are on
/// char boundaries, non-empty, sorted, non-overlapping; at least one override is set; two
/// adjacent spans never have equal styles (they are merged). Glyphs outside every span use the
/// clip's style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextSpan {
    pub start: u32,
    pub end: u32,
    pub style: SpanStyle,
}

/// `None` = inherit from the clip's `TextStyle`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SpanStyle {
    /// Solid fill; replaces a gradient on these glyphs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgba8>,
    /// FONT_WEIGHT_RANGE. Bold in the UI = 700, "not bold" = 400.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    /// SPAN_SIZE_RANGE, multiple of the clip's size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
}
```

`ClipSource::Text` gains
`#[serde(default, skip_serializing_if = "Vec::is_empty")] spans: Vec<TextSpan>`.
`Clip::text` and `AddClips` create it empty.

Pure helpers in `text.rs` (all unit- and property-tested, used by every command that rewrites
`content`):

- `spans_valid(content, spans) -> Result<(), TextStyleField>`: the invariants above,
  `spans.len() <= MAX_TEXT_SPANS`, every value in range (`validate.rs` calls it next to
  `style.check()`, error `ValidationError::TextSpans { clip }`).
- `normalize_spans(Vec<TextSpan>) -> Vec<TextSpan>`: drops empty ranges and spans without
  overrides, merges adjacent equal styles. Every command ends with it.
- `remap_spans(old: &str, new: &str, spans: &[TextSpan]) -> Vec<TextSpan>` (decision 3):
  `similar::capture_diff_slices(Algorithm::Myers, old_chars, new_chars)` without a deadline
  (deterministic; content is at most 10 000 bytes). Walking the ops, an old byte offset `x` maps
  to the new content as: inside an `Equal` run, shifted by the run's offset; inside a `Delete`
  run, the new position where the deletion happened. Boundary rules at an `Insert` at position
  `p`: a span **start** at `p` moves after the inserted text (text typed before a span is not
  styled); a span **end** at `p` moves after the inserted text (typing at the end of a formatted
  word continues it). Then `normalize_spans`. Replacing the whole content drops every span.
- `slice_spans(spans, range: Range<u32>) -> Vec<TextSpan>`: the spans clipped to `range` and
  shifted to start at 0 (caption split, blade split of a caption at a word).
- `concat_spans(parts: &[(u32 /*byte offset*/, &[TextSpan])]) -> Vec<TextSpan>`: caption merge.
- `set_span_style(content, spans, range, value: &SpanStyleValue) -> Vec<TextSpan>`: splits spans at
  `range.start` / `range.end`, fills gaps inside `range` with empty spans, applies `value` to every
  piece in `range`, normalises.
- `reveal_units(content, unit: RevealUnit) -> Vec<u32>`: the byte offset where each reveal unit
  starts (§3.4): `Char` = every char that is neither whitespace nor a combining mark (a mark
  belongs to the char before it, reusing `is_mark`); `Word` = every maximal run of
  non-whitespace chars.

### 3.2 Curve (`text.rs`)

```rust
/// [`TextStyle::curve`]: −1 (smile, centre above) ..= 1 (arch, centre below); 0 = straight.
pub const CURVE_RANGE: RangeInclusive<f32> = -1.0..=1.0;

pub struct TextStyle {
    // ... existing fields ...
    /// Bend of the lines (F2.15): the widest line spans `curve × 180°` of a circle; every line
    /// bends around the same centre. Positive arches up.
    #[serde(default)]
    pub curve: f32,
}
```

`TextStyle::check` checks `CURVE_RANGE`; default 0.0. Not animatable (like every style field).

### 3.3 Commands

- **`SetText`** (changed): also remaps `spans` with `remap_spans(base_content, new_content)`;
  `previous` stores the old spans; `revert` restores them.
- **`SetTextStyle`** (changed): `TextStyleValue` gains `Curve(f32)` (validated against
  `CURVE_RANGE`) and `Preset(TextStyle)` (validated with `check`; sets every field except
  `highlight`).
- **`SetTextSpanStyle`** (new, `command/text.rs`, `HistoryLabel::SetTextFormat`):

  ```rust
  /// One override on a byte range of one title's content.
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[cfg_attr(feature = "specta", derive(specta::Type))]
  #[serde(tag = "key", content = "value", rename_all = "camelCase")]
  pub enum SpanStyleValue {
      /// `None` removes the override (back to the clip's fill).
      Color(Option<Rgba8>),
      Weight(Option<u16>),
      Italic(Option<bool>),
      Underline(Option<bool>),
      Size(Option<f32>),
      /// Removes every override in the range.
      Clear,
  }

  pub struct SetTextSpanStyle { clip: ClipId, range: Range<u32>, value: SpanStyleValue,
                                previous: Option<Vec<TextSpan>> }
  ```

  Fails, changing nothing, with `ClipNotFound`, `TrackLocked`, `InvalidValue` (not a text clip,
  empty range, range past the end or not on char boundaries, value out of range, more than
  `MAX_TEXT_SPANS` after normalising). `changes()` is false when the spans would not change. A
  gesture for the colour picker; buttons commit once.
- **Caption commands** (`cut.rs` `split_clip`, `captions.rs` `SplitCaption`, `MergeCaptions`):
  whenever they assign a new `content`, they assign `slice_spans` / `concat_spans` with it (the
  merge's `' '` separator shifts the following parts by one byte as the words already do). A blade
  split of a title without word timings keeps the whole content on both halves, so the spans are
  cloned with it (no change).
- **`AddTextTemplate`**: no new `app-core` command. The shell builds a `Batch` labelled
  `HistoryLabel::AddText` from `AddClips` (text source with the template style; its clip id is
  known before `apply`), one `SetClipAnimation` per template slot, and `SetClipProperty` for the
  position when the template has one (§4).

One user action is one history entry throughout: a span change, a style change, a template add.

### 3.4 Reveal animations (`effects.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum RevealUnit { Char, Word }

/// The `animation.reveal` block of a package (F2.20).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RevealSpec {
    pub unit: RevealUnit,
    /// Units over which one unit fades in; 0 = cut (typewriter). 0..=8.
    pub soft: f32,
}

pub struct AnimationSpec { /* existing */ pub reveal: Option<RevealSpec> }

/// The reveal at one instant: units with index < `position` are visible; with `soft > 0` unit
/// `i` has alpha `clamp((position − i) / soft, 0, 1)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RevealValue { pub unit: RevealUnit, pub position: f32, pub soft: f32 }

impl ClipAnimations {
    /// The reveal of the in or out slot whose window contains `local` (the same windows and
    /// scaling as `values_at`); `None` outside the windows or without a reveal package.
    /// `units` is `reveal_units(content, unit).len()`, passed by the caller per unit.
    pub fn reveal_at(&self, clip_duration: Time, local: Time, catalog: &EffectCatalog,
                     units: impl Fn(RevealUnit) -> usize) -> Option<RevealValue>;
}
```

With `N` units and window progress `p` (eased linearly, reveal ignores easing): `in` →
`position = p × (N + soft)`; `out` → `position = (1 − p) × (N + soft)` (backspace order: the last
unit goes first). **Quantisation** (cache, §5.4): `soft == 0` → `floor(position)`; `soft > 0` →
rounded to 1/8 unit. After an `in` window ends there is no reveal (the whole text shows), so
`p = 1` and "no reveal" draw the same.

Manifest validation (`effects.rs` parser): `reveal.unit` is `char` or `word`; `soft` in `0..=8`; a
package with `reveal` may only list slots `in` / `out` (a `combo` reveal is a manifest error). It
may also carry motion curves (they compose as today).

## 4. IPC changes

All follow ADR-0003; `pnpm bindings` regenerates `ui/src/bindings.ts`. No new events: every edit
arrives in `project-changed`; preset lists are returned by the commands that change them.

```rust
/// Formats a byte range of one title's typed content (F2.14). `start..end` are UTF-8 byte
/// offsets on char boundaries (the UI converts from the textarea's UTF-16 selection). The colour
/// picker drags as a gesture (`update` per frame, `commit` on release, `cancelGesture` on
/// Escape); buttons send one `commit`. Commit an open `setText` gesture first: a gesture of
/// another kind is rejected. A change that changes nothing records nothing.
/// Errors: `trackLocked`, `invalidEdit` (unknown clip, not a title, bad range, value out of
/// range, too many spans).
#[tauri::command] #[specta::specta]
pub fn set_text_span_style(app: AppHandle, state: State<'_, AppState>, clip: ClipId,
    start: u32, end: u32, value: SpanStyleValue, phase: EditPhase) -> Result<(), IpcError>;

/// What a template adds (F2.19). Data comes from the UI's template list.
#[derive(Debug, Clone, Deserialize, specta::Type)] #[serde(rename_all = "camelCase")]
pub struct TextTemplate {
    /// At most 10 000 bytes (the UI's localised default text).
    pub content: String,
    pub style: TextStyle,
    /// At most one per slot; `combo` together with `in`/`out` is `invalidEdit`.
    pub animations: Vec<TemplateAnimation>,
    /// Clip position (canvas widths/heights from the centre); `None` = centred.
    pub position: Option<Vec2>,
}
#[derive(Debug, Clone, Deserialize, specta::Type)] #[serde(rename_all = "camelCase")]
pub struct TemplateAnimation { pub slot: AnimationSlot, pub effect: EffectId }

/// Adds a 3 s title from `template` at `at` on the topmost free text track (or a new one), with
/// its animations at their packages' default durations and its position: one `addText` history
/// entry. Returns the new clip.
/// Errors: `invalidEdit` (bad style or text, an unknown package, not an animation or without the
/// slot, `at` outside 0..=2^53), `trackLocked`.
#[tauri::command] #[specta::specta]
pub fn add_text_template(app: AppHandle, state: State<'_, AppState>, template: TextTemplate,
    at: Time) -> Result<ClipId, IpcError>;

/// The user's saved text styles (F2.17), oldest first. App data, the same in every project.
#[tauri::command] #[specta::specta]
pub fn list_text_presets(state: State<'_, AppState>) -> Vec<crate::presets::TextPreset>;

/// Saves the committed style of title `clip` as `name` (trimmed, 1..=64 chars; at most 200 text
/// presets). Not an undo step. Returns the new list.
/// Errors: `invalidEdit` (unknown clip, not a title, bad name, too many), `io`.
#[tauri::command] #[specta::specta]
pub fn save_text_preset(state: State<'_, AppState>, clip: ClipId, name: String)
    -> Result<Vec<crate::presets::TextPreset>, IpcError>;

/// Deletes text preset `id`. Not an undo step. Errors: `invalidEdit` (unknown id), `io`.
#[tauri::command] #[specta::specta]
pub fn delete_text_preset(state: State<'_, AppState>, id: String)
    -> Result<Vec<crate::presets::TextPreset>, IpcError>;

// src-tauri/src/presets.rs
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TextPreset { pub id: String /* UUID v7 */, pub name: String, pub style: TextStyle }
```

**Changed contract:**

- `ClipSource::Text` gains `spans: TextSpan[]` (always present in `ProjectState`; may be omitted in
  the file).
- `TextStyle` gains `curve: number`. Every TS `TextStyle` literal (`DEFAULT_TEXT_STYLE`, caption
  presets, test styles) adds `curve: 0`.
- `TextStyleValue` gains `{ key: "curve", value }` and `{ key: "preset", value: TextStyle }`.
- `EffectInfo` gains `textOnly: boolean` (= the package has a `reveal` block) and the animation
  category key `text`.
- `set_clip_animation`: for a `textOnly` package, the listed clips are filtered to titles and
  captions before the command runs; if none remain → `invalidEdit` ("only titles").
- `add_text_template` and `set_clip_animation` share one helper that resolves
  `(EffectId, AnimationSlot, Option<Time>) → ClipAnimation` (kind, slot, default duration snapped
  to frames), extracted from `set_clip_animation`.
- **`presets.json`**: `PresetsFile` gains `#[serde(default)] text_presets: Vec<TextPreset>`
  (`textPresets`); the file `version` stays 1 (additive). On read, a text preset whose style fails
  `check()` is dropped with a warning. A downgraded app ignores the list and drops it on its next
  write: accepted (downgrades are rare; adjust presets are unaffected). The store's `change`
  works on the whole file (both lists); limits as for adjust presets (200, 64 chars).

## 5. Engine impact

No new render-graph node, shader or GPU code: everything happens in the CPU text layout and
raster (`crates/engine/src/text/`) that preview and export already share (ADR-0009), fed by the
same `build_plan`. Audio is not affected.

### 5.1 Plan (`render/plan.rs`)

```rust
pub struct TextLayer {
    pub content: String,
    pub style: TextStyle,
    /// Karaoke fill overrides (unchanged).
    pub spans: Vec<FillSpan>,
    /// Stored rich-text spans of the clip (F2.14). Change the layout.
    pub rich: Vec<TextSpan>,
    /// Reveal at this frame (F2.20). Paint only.
    pub reveal: Option<TextReveal>,
}
pub struct TextReveal { pub unit: RevealUnit, pub position: f32, pub soft: f32 }
```

`layer()` copies `spans` into `rich`; when `t` is inside the clip (not in a transition handle,
where animations do not run) it sets `reveal` from `clip.animations.reveal_at(...)` with
`units = |u| reveal_units(content, u).len()`.

### 5.2 Layout (`text/layout.rs`)

- **Rich spans:** the displayed string is built as today; each `TextSpan` maps to a display byte
  range through the case map (the bytes whose source offset is in `start..end`; the map is
  non-decreasing, so two binary searches). `buffer.set_rich_text` gets the base `Attrs` plus one
  `Attrs` per span with: the nearest available weight of the family for the span's weight and
  italic, `Style::Italic`, `UnderlineStyle::Single` / `None`, and `metrics(Metrics::new(px × size,
  px × size × line_spacing))`. `Glyph` gains `span: Option<u16>` (index into `rich`, for paint)
  and synthetic bold uses the span's requested weight. The block height becomes the sum of the
  runs' line heights (identical to today without size spans, so existing goldens hold).
- **Curve** (after alignment, before the rectangle; skipped when `curve == 0`): `W` = block width,
  `Θ = curve × π`, `s = sign(curve)`, `R = W / |Θ|` at the first line's baseline `b0`, centre
  `C = (cx, b0 + s × R)`. Line `i` with baseline `b_i` uses `R_i = max(R − s × (b_i − b0),
  0.5 × px)`. A glyph whose advance midpoint is `m` from the block centre gets `θ = m / R_i`,
  rotation `α = s × θ` (clockwise, y down), its baseline midpoint at
  `(cx + R_i sin θ, C_y − s R_i cos θ)`, and its pen at that point minus
  `advance/2 × (cos α, sin α)`. `Glyph` gains `angle: f32`. Underlines become per-glyph segments
  with the glyph's transform. Ink bounds use the transformed glyph boxes; the background box is
  the bent ink box plus padding (axis-aligned, rounded); the gradient spans that box. The
  rectangle stays symmetric about the **unbent** block centre, so moving the curve slider does not
  move the middle of the first line. Wrapping happens first, on straight lines (decision 4).
- **Karaoke boxes on curved text** are not drawn (the fill colour still is): a rotated per-glyph
  box is not worth it for captions, which are never curved in practice.

### 5.3 Raster (`text/raster.rs`)

- Glyph paths are pushed with `Transform::from_rotate_at(α, pen)` when `angle != 0` (outlines,
  COLR layers and colour bitmaps).
- **Fill per glyph:** karaoke `FillSpan` → else the rich span's `color` (solid) → else the style's
  fill. Shapes group glyphs by paint (`fill`, one path per distinct span colour, karaoke spans).
- **Reveal:** each glyph's unit index is `partition_point(units, |&s| s <= glyph.source) − 1`
  (clamped to 0). Cut: glyphs with index ≥ `position` are skipped in every pass (fill, stroke,
  silhouette for shadow/glow, colour glyphs, per-glyph underline). Soft: glyph alpha
  `clamp((position − i) / soft, 0, 1)`; glyphs are grouped by alpha (at most `8 × soft + 2`
  levels, in practice ≤ 26) and each group's paints are multiplied by it, also in the silhouette.
  Underlines are per-glyph segments whenever a reveal or a curve is present; otherwise drawn as
  today. The background box is not revealed (it shows from the first frame).

### 5.4 Cache keys (`text/key.rs`)

- `layout_key`: adds `style.curve` and every `rich` span (start, end, each override with a
  presence byte).
- `layer_key` (raster): adds the `reveal` (unit, quantised `position` bits, `soft` bits) next to
  the karaoke spans. Cut reveals produce one raster per unit (a 40-char typewriter = 40 rasters
  over its window, each re-used for all frames until the next char); soft reveals one per 1/8
  unit. The compositor's raster cache LRU evicts them; the backend checks that its entry limit is
  count-based with enough headroom (or that partial reveals do not evict the steady titles) and
  documents the result in `07-preview-and-render.md`.

### 5.5 Export parity

Export builds the same `RenderPlan` and rasters through the same `TextEngine`, so spans, curve and
reveal are identical. Goldens run through `OfflineRenderer` (§9).

### 5.6 F2.18 evidence (no change)

`render/plan.rs` `layer()` → `text_layer()` → `visual_values()` applies
`clip.animations.values_at(...)` to text exactly as to video (`shape_layer` and stickers use the
same code); `command/animation.rs` `SetClipAnimation::updates` only skips clips without `visual`;
`ui/src/features/inspector/registry.ts` shows `AnimationSection` on `hasVisual`, which titles and
captions satisfy. Missing: a test naming text. 0590 adds the plan test
`text_clips_take_in_out_and_combo_animations` and sets the row to `done`.

## 6. UI impact

### 6.1 Docked editor (`ui/src/features/text/`)

- `TextEditDock.tsx`: toolbar (§2) above the textarea; `onMouseDown preventDefault` keeps the
  textarea's selection and focus. New `richText.ts` (pure, Vitest): `utf16ToUtf8(content,
  offset)`, `selectionRange(content, selStart, selEnd) → {start, end} | null` (UTF-8 bytes, null
  when empty), `spanStateIn(spans, range, key) → "on" | "off" | "mixed"` for the button states,
  `nextSizeStep(current, ±1)`. No span arithmetic beyond reading: Rust owns every change.
- `useTextEditor.ts`: `formatSelection(value)` = commit the pending `setText` gesture (await),
  then `commands.setTextSpanStyle(clip, start, end, value, phase)`.
- Keyboard: `Ctrl+B/I/U` handled in the textarea's `onKeyDown` (global shortcuts are off while it
  has focus).

### 6.2 Inspector

- `TextStyleSections.tsx` *Paragraph*: *Curve* slider (`sliderGesture`, `curve` key, shown as
  −100…100 %).
- *Text* section header: *Save style…* button → `SaveTextStyleDialog.tsx` (name field, Save,
  Cancel) → `commands.saveTextPreset(clip, name)`; on success refresh the text-preset store.
- Animation section (`AnimationSection.tsx`, `clipAnimation.ts`): hide `textOnly` packages unless
  every selected item is a text clip.

### 6.3 Library (`ui/src/features/library/`)

- `LibraryPanel.tsx`: a UI-only **Text** tab after the catalog's kinds (`kindsOf` + `"text"`),
  rendering `TextLibrary.tsx` with category chips *Templates*, *Styles*, *My styles* and the
  shared search box (localised names).
- Tiles: name plus an "Aa" sample styled with CSS from the `TextStyle` (fill colour or gradient,
  `-webkit-text-stroke`, background colour, weight, italic, case, the family as `font-family`
  with a `sans-serif` fallback). An approximation is fine: the library is DOM, not the preview.
- New store `textPresetStore.ts` (Zustand): `list_text_presets` on first open; save/delete
  replace the list with the returned one.
- New `ui/src/features/text/presets.ts` (task 1006 moves the data to Rust, see the end of this section): `DEFAULT_TEXT_STYLE`, `DEFAULT_HIGHLIGHT` (moved here
  from `captions/presets.ts`, which re-imports them; caption presets themselves stay where the
  caption dialog uses them), `TEXT_PRESETS` (8 styles) and `TEXT_TEMPLATES` (6), ids only; names
  and template texts in i18n.
- Actions in `textLibraryActions.ts`: `applyTextStyle(style)` (selected titles → `setTextStyle
  (ids, {key:"preset", value: style}, "commit")`; none → `addTextAtPlayhead(style)`),
  `addTemplate(template)` (`addTextTemplate({...template, content: localized(template.text, locale)},
  playhead)` → select, open the docked editor with the text selected).
- `effects.ts` `CATEGORY_ORDER.animation` gains `"text"`.

**Bundled styles** (bundled fonts only, `text.md` §12): `classic` (Noto Sans 600, white, soft
shadow), `boldOutline` (Montserrat 800, black stroke 0.12), `boxed` (Noto Sans 500, black box
70 %), `yellowPop` (Anton, upper, yellow, black stroke, shadow), `neon` (Lobster, pink fill, pink
glow 0.4), `sunset` (Montserrat 900, gradient orange → pink 90°), `bebasBanner` (Bebas Neue,
white on red box, letter spacing 0.05), `minimal` (Noto Sans 300, black on white box).

**Templates** (only existing animation packages plus this task's reveal packages):

| id | Style | Default text en / pl | Animations | Position |
|---|---|---|---|---|
| `bigTitle` | Anton 0.14, upper, white, black stroke, shadow | "Big title" / "Wielki tytuł" | in `zoom-in`, out `fade-out` | centre |
| `lowerThird` | Montserrat 700 0.05, left, black box | "Your name\nWhat you do" / "Twoje imię\nCzym się zajmujesz" | in `slide-in-left`, out `slide-out-left` | (−0.25, 0.32) |
| `subscribe` | Montserrat 900, white on red box, radius 0.5 | "Subscribe!" / "Subskrybuj!" | combo `pulse` | (0, 0.3) |
| `typewriter` | Noto Sans 400 0.06, white, shadow | "Once upon a time…" / "Dawno, dawno temu…" | in `typewriter`, out `fade-out` | centre |
| `neonSign` | Lobster 0.1, neon style | "Tonight" / "Dziś wieczorem" | in `letters-fade-in`, out `fade-out` | centre |
| `arcBadge` | Bebas Neue 0.09, yellow, black stroke, curve 0.45 | "Best of the year" / "Najlepsze w roku" | in `bounce-in`, out `zoom-out` | centre |

**New Polish strings** (`ui/src/i18n/pl.ts`, English in `en.ts` in the same change):

| Key | en | pl |
|---|---|---|
| `library.kinds.text` | Text | Tekst |
| `library.text.templates` / `styles` / `myStyles` | Templates / Styles / My styles | Szablony / Style / Moje style |
| `library.text.applyStyle(name)` | Apply ${name} to the selected titles | Zastosuj ${name} do zaznaczonych tekstów |
| `library.text.addStyled(name)` | Add a title in the ${name} style | Dodaj tekst w stylu ${name} |
| `library.text.addTemplate(name)` | Add ${name} at the playhead | Dodaj ${name} w miejscu głowicy |
| `library.text.deleteStyle(name)` / `confirmDelete(name)` | Delete ${name} / Delete the style ${name}? | Usuń ${name} / Usunąć styl ${name}? |
| `library.text.noOwnStyles` | No saved styles yet. Select a title and use Save style… in the inspector. | Brak zapisanych stylów. Zaznacz tekst i użyj „Zapisz styl…” w inspektorze. |
| `library.categories.text` (animation) | Text | Tekst |
| `inspector.text.saveStyle` / `styleName` / `save` | Save style… / Style name / Save | Zapisz styl… / Nazwa stylu / Zapisz |
| `inspector.text.paragraph.curve` | Curve | Zakrzywienie |
| `text.format.bold` / `italic` / `underline` | Bold / Italic / Underline | Pogrubienie / Kursywa / Podkreślenie |
| `text.format.color` / `bigger` / `smaller` / `clear` | Text colour / Bigger / Smaller / Clear formatting | Kolor tekstu / Większy / Mniejszy / Wyczyść formatowanie |
| `text.format.hint` | Select text to format it | Zaznacz tekst, aby go sformatować |
| `history.setTextFormat` | Format text | Formatowanie tekstu |
| `text.presets.<id>` (in `library.json` since task 1006) | Classic, Bold outline, Boxed, Yellow pop, Neon, Sunset, Banner, Minimal | Klasyczny, Gruby kontur, W ramce, Żółty, Neon, Zachód słońca, Baner, Minimalny |
| `text.templates.<id>.name` (in `library.json` since task 1006) | Big title, Lower third, Subscribe, Typewriter, Neon sign, Arc badge | Wielki tytuł, Belka z podpisem, Subskrybuj, Maszyna do pisania, Neon, Odznaka w łuku |
| `text.templates.<id>.text` (in `library.json` since task 1006) | see the template table | see the template table |
| `errors.onlyTitles` (if the toast needs a key) | This works on titles only | Działa tylko na tekstach |

Reveal package names are catalog data (`effect.json` `name.en` / `name.pl`, ADR-0008 §7):
`typewriter` "Typewriter" / "Maszyna do pisania", `typewriter-out` "Typewriter out" /
"Kasowanie liter", `word-by-word` "Word by word" / "Słowo po słowie", `letters-fade-in` "Letters
fade in" / "Pojawianie się liter".

Nothing draws over the preview: the toolbar and dialog are in the dock and inspector.

#### Home of the bundled styles and templates (task 1006)

**Status: implemented (2027-01-01), in Rust and in the UI.** Replaces "TypeScript data" in decisions 5 and 9 and the
`presets.ts` bullet above. Reason: the MCP tools apply a style or template by name (`mcp-server.md` §6.8), so Rust
needs the data, and there must be one copy.

- **One file:** `crates/app-core/src/text/library.json`, read by `text/library.rs` (`include_str!`, `LazyLock`; a bad file fails
  the unit test, not the user). Three lists in display order: `styles` (15), `captionStyles` (the 5 of
  `captions/presets.ts`), `templates` (13).

  ```json
  { "id": "neon", "name": { "en": "Neon", "pl": "Neon" },
    "style": { "font": { "family": "Lobster" }, "fill": { "color": "#ff4fd8ff" },
               "glow": { "enabled": true, "color": "#ff4fd8cc", "radius": 0.4 } } }
  ```

  `style` has only what differs from `TextStyle::default()`, laid over it key by key; a key the default does not have is an
  error. A template has in addition `text: { en, pl }`, `animations: [{ slot, effect }]` and `position`. A style derived
  from another one (`neonSign` from `neon`) is written out: no inheritance in the file.

  ```rust
  pub struct LocalizedText { pub en: String, pub pl: String }
  pub struct StylePreset { pub id: String, pub name: LocalizedText, pub style: TextStyle }
  pub struct TemplateAnimation { pub slot: AnimationSlot, pub effect: EffectId }
  pub struct TemplatePreset { pub id: String, pub name: LocalizedText, pub text: LocalizedText, pub style: TextStyle,
      pub animations: Vec<TemplateAnimation>, pub position: Option<Vec2> }
  pub struct TextLibrary { pub styles: Vec<StylePreset>, pub caption_styles: Vec<StylePreset>,
      pub templates: Vec<TemplatePreset> }
  pub fn text_library() -> &'static TextLibrary;
  ```

  The IPC type `TemplateAnimation` (`ipc/types.rs`) has the same fields: move it here and use it in both.
- **No IPC command.** The data goes into `bindings.ts` as the constants `TEXT_LIBRARY` and `DEFAULT_TEXT_STYLE`, like
  `SPEED_CURVE_PRESETS`. It is there when the module loads: no request, no empty tab, no flash, and Vitest needs no mock.
  An own style still comes from `listTextPresets`.
- **Numbers:** `Builder::constant` goes through `serde_json::to_value`, which turns `0.08_f32` into `0.07999999821…`. The
  constants are made with `serde_json::from_str(&serde_json::to_string(&value)?)`, which gives `0.08` (the idea of `decimal` in
  `lib.rs`). Otherwise `presetOf` no longer recognises a caption style.
- **Names and default texts** leave `en.ts` and `pl.ts` (`text.presets`, `text.templates`, `captions.presets.names`) and are picked with
  the existing `localized(name, locale)`. This is ADR-0008 §7 (text inside data is relayed, not written by Rust), so no new ADR.
  A new style gets both languages in the same entry; the struct makes that a must.
- **`text/presets.ts` and `captions/presets.ts` stay as thin typed modules** with the exports of today (`TEXT_PRESETS`, `TEXT_TEMPLATES`,
  `DEFAULT_TEXT_STYLE`, `DEFAULT_HIGHLIGHT`, `CAPTION_PRESETS`, `presetStyle`, `presetOf`…), now read from the constants. The id types come from them
  (`(typeof TEXT_LIBRARY.styles)[number]["id"]`). Components change only where they read a name or text. `BUNDLED_FAMILIES` is used by
  a test only and goes: Rust checks the families against `fonts/`.
- **The IPC command `add_text_template` keeps its contract** (the UI sends the template's data). Its body becomes
  `text_template_command(catalog, rate, template, at, duration: Option<Time>) -> Result<(Batch, ClipId), IpcError>`, shared with the MCP tool.
- **Rejected:** a Rust table of `TextStyle` values (Rust would author the names, against ADR-0003 §5); an IPC list command (a request and a loading state for data that never changes);
  the JSON in `ui/` with `include_str!` from Rust (Rust would depend on the UI folder, and the UI would skip the bindings); leaving the
  caption styles in TypeScript (`generate_captions` needs them most).

## 7. Project file

- **`schemaVersion` 13 → 14.** `spans` (`serde(default)`) and `curve` (`serde(default)`) read
  as empty / 0 from older files, so the step `text_advanced_step(value, 14)` only sets
  `schemaVersion` (self-contained like `blend_step`, so a parallel bump only renumbers it). The
  bump exists so a v13 app refuses a v14 file (`TooNew`) instead of silently dropping spans and
  curves on save.
- **Fixture:** `crates/app-core/tests/fixtures/project-v14.json`, written by the new app: a title
  with two spans (bold + colour, size 1.5 on a non-ASCII word, e.g. "Źdźbło"), `curve: 0.4`, case
  `upper` with a "ß" in a span, and a `typewriter` in-animation. Tests: the v13 fixture migrates to
  v14 unchanged except `schemaVersion`; the v14 fixture round-trips byte-identically
  (`to_json(from_json(x)) == x` after the usual normalisation); a v14 file with an invalid span
  (overlap, not on a char boundary) fails `Invalid(TextSpans)`.
- Reveal packages are referenced by `Clip.animations` like every package: no format change.
- `presets.json` stays version 1 (§4).

## 8. Performance budget

- **Preview, 1080p30, Windows mid-range iGPU:** 4 tracks with 2 titles (one curved, one with 6
  spans) plus a running 60-char `letters-fade-in`: no dropped frames during playback. Measure with
  the preview's dropped-frame counter in `pnpm dev` and the compositor's `text_raster` tracing span.
- **Raster cost:** one raster of a 60-char, 2-line title at 1080p with stroke + shadow ≤ 4 ms on
  the CPU (release, the existing ignored timing test in `engine/src/text/tests.rs`, extended with a
  curved + rich + soft-reveal case). Cut reveals raster once per unit; soft reveals at most once
  per frame.
- **Remap:** `remap_spans` on a 10 000-byte content with one edit ≤ 1 ms (Myers is
  O((N+M)·D)); a unit test asserts it finishes under a generous bound in release only (no timing
  asserts in debug).

## 9. Test plan

**`app-core` (unit + proptest, `cargo test -p app-core`):**

- `text/tests.rs`: `spans_valid` accepts / rejects each invariant; `normalize_spans` merges and
  drops; `set_span_style` for split, gap fill, removal (`None`, `Clear`); `reveal_units` for
  ASCII, Polish, combining marks, emoji, whitespace runs, empty text.
- `remap_spans`: typing inside, before, right after a span; deleting a span's text; replacing all;
  typing at the start and the end in one call keeps a middle span (the decision-3 case); proptest:
  for random content, spans and edits the result is always `spans_valid` for the new content, and
  `remap(x, x, s) == s`.
- `command/text/tests.rs`: `SetText` remaps and its revert restores spans; `SetTextSpanStyle`
  apply/revert, `changes() == false` on a no-op, every error; `SetTextStyle` `Curve` range and
  `Preset` keeps `highlight`.
- Caption commands: split at a word, blade split of a caption, merge keep spans on the right bytes
  (`slice_spans`, `concat_spans` property: concatenating slices of a split equals the original).
- `effects.rs`: manifest with `reveal` parses; combo reveal, unknown unit, `soft` out of range are
  errors; `reveal_at` positions at p = 0, 0.5, 1 for in and out, quantisation, window scaling with
  a short clip, `None` outside windows and for packages without a reveal.
- `serialization.rs`: v13 → v14 migration, v14 fixture round trip, invalid spans rejected.
- `tests/bundled_effects.rs`: the 4 new packages load and are `textOnly`.

**`engine`:**

- `text/key.rs`: curve and rich spans change `layout_key`; reveal changes `layer_key` only.
- `text/tests.rs`: a span with size 2 makes its line taller and the box bigger; bold span uses the
  bold face; case `upper` + "ß" in a span styles both "S"; curve 0 equals today's positions;
  curve ±0.5 keeps the middle glyph of the first line in place, the rectangle grows, glyph angles
  are symmetric; reveal cut hides exactly the glyphs of units ≥ position.
- Plan tests (`render/plan.rs`): `text_clips_take_in_out_and_combo_animations` (F2.18 evidence);
  `typewriter_reveal_in_the_plan` (position at 0, mid, end of the in window, none in a transition
  handle, none after the window); `rich_spans_reach_the_text_layer`.
- **Golden frames** (`tests/golden.rs`, existing tolerance rules incl. Metal): `text_rich_spans`
  (bold, italic, underline, colour, size 1.5 in one line), `text_curve_arch` (single line,
  curve 0.6, stroke), `text_curve_multiline` (two lines, curve −0.4, background box),
  `text_typewriter_mid` (cut, p = 0.5), `text_letters_fade_mid` (soft 3, p = 0.5, with shadow).
- `src-tauri`: `presets.rs` tests extended: text presets save/list/delete across instances, an
  invalid style in the file is dropped, adjust presets survive a text save and vice versa, a v1
  file without `textPresets` loads. IPC unit test (if the shell has them for commands):
  `add_text_template` is one undo entry that removes the clip, its animations and position.

**UI (Vitest):**

- `richText.test.ts`: UTF-16 → UTF-8 offsets with Polish letters and emoji (surrogate pairs),
  empty selection → null, `spanStateIn` on / off / mixed, size steps.
- `TextEditDock.test.tsx`: buttons disabled without a selection; Ctrl+B sends
  `setTextSpanStyle(clip, start, end, {key:"weight", value: 700}, "commit")` after committing the
  text gesture; colour drag sends `update` then `commit`.
- `presets.test.ts`: every `TEXT_PRESETS` and template style has the full `TextStyle` shape and
  bundled families only; every template's animation ids exist in `effects/*/effect.json`
  (`import.meta.glob`) with the right slot; every preset/template id has en and pl strings.
- `TextLibrary.test.tsx`: tabs and chips; style click with titles selected → `setTextStyle`
  `preset`; without → `addClips`; template click → `addTextTemplate`; own style delete confirms.
- `AnimationSection.test.tsx`: `textOnly` packages hidden for a video clip, shown for titles.
- `SaveTextStyleDialog.test.tsx`: name validation, calls `saveTextPreset`.

**E2E (`pnpm e2e`, a new spec `e2e/specs/<n>-text-advanced.spec.ts`):** add a title, select a
word in the dock, Ctrl+B and a colour, undo/redo; set curve; apply a Library style; save and
delete an own style; add each template once; apply `typewriter`; save, reload, export a short MP4
(the export spec's existing checks). Update `data-testid`s in the same commit.

**devops:** none (no new binary dependency; `cargo deny --all-features check` once for
`similar` becoming a normal dependency of `app-core`).

## 10. Diagrams

### 10.1 Formatting a selection (F2.14)

```mermaid
sequenceDiagram
    actor U as User
    participant D as TextEditDock (React)
    participant C as commands (bindings.ts)
    participant S as src-tauri (set_text / set_text_span_style)
    participant M as app-core Document
    participant P as Preview engine (build_plan + TextEngine)
    U->>D: selects "world", presses Ctrl+B
    D->>C: setText(clip, content, "commit") (only if a text gesture is open)
    C->>S: set_text
    S->>M: SetText (remap_spans) - history "Edit text"
    D->>D: utf16ToUtf8(selection) -> start..end
    D->>C: setTextSpanStyle(clip, start, end, {weight: 700}, "commit")
    C->>S: set_text_span_style
    S->>M: SetTextSpanStyle - history "Format text"
    M-->>S: new ProjectState (revision + 1)
    S-->>D: project-changed (spans in ClipSource::Text)
    S->>P: new project snapshot
    P->>P: TextLayer.rich = spans, layout_key changes, re-layout + raster
    P-->>U: native preview shows "world" in bold
```

### 10.2 Template with a typewriter, preview and export (F2.19, F2.20)

```mermaid
sequenceDiagram
    actor U as User
    participant L as Library Text tab
    participant S as src-tauri add_text_template
    participant M as app-core Document
    participant B as build_plan (preview and export)
    participant T as TextEngine
    U->>L: clicks "Typewriter" template
    L->>S: addTextTemplate({content, style, animations:[in typewriter, out fade-out]}, playhead)
    S->>S: resolve packages (kind, slot, default duration)
    S->>M: Batch[AddClips, SetClipAnimation in, SetClipAnimation out] "Add text"
    M-->>L: project-changed, clip id
    loop every frame inside the in window
        B->>B: reveal_at(): position = floor(p x N)
        B->>T: TextLayer { reveal: Some(..) } (layer_key has position)
        T-->>B: cached raster or new raster with units >= position hidden
    end
```

### 10.3 Span boundaries on a text edit (decision 3)

```mermaid
stateDiagram-v2
    [*] --> Equal: walk the char diff
    Equal --> Equal: offset shifts with the run
    Equal --> Insert: boundary at the insert position
    Insert --> AfterInsert: start or end moves after the inserted text
    Equal --> Delete: boundary inside deleted text
    Delete --> Collapsed: moves to where the deletion happened
    AfterInsert --> Normalize
    Collapsed --> Normalize
    Equal --> Normalize
    Normalize --> [*]: empty spans dropped, equal neighbours merged
```

## 11. Task breakdown

Each step is reviewable on its own and keeps `pnpm check` green. Backend steps first; the
frontend starts after B4 (bindings) and builds against the regenerated `bindings.ts`.

**backend**

1. **B1 Model: spans and curve.** `TextSpan`, `SpanStyle`, `CURVE_RANGE`, `TextStyle.curve`,
   `ClipSource::Text.spans`, helpers (`spans_valid`, `normalize_spans`, `remap_spans` with
   `similar`, `slice_spans`, `concat_spans`, `set_span_style`, `reveal_units`), validation,
   schema 14 step + `project-v14.json` fixture, serialization tests. Run `cargo deny`.
2. **B2 Commands.** `SetText` remaps spans; `TextStyleValue::Curve` / `Preset`;
   `SetTextSpanStyle` + `HistoryLabel::SetTextFormat`; caption split/merge and blade split keep
   spans; command tests and proptests.
3. **B3 Reveal packages.** `RevealUnit`, `RevealSpec`, manifest parsing and validation,
   `ClipAnimations::reveal_at`; packages `effects/typewriter`, `typewriter-out`, `word-by-word`,
   `letters-fade-in` (category `text`, en + pl names); `EffectInfo.textOnly`; bundled-effects
   test.
4. **B4 IPC.** `set_text_span_style`, `add_text_template` (shared animation-resolve helper),
   `list/save/delete_text_preset` + `PresetsFile.text_presets`; `set_clip_animation` filters
   `textOnly`; `pnpm bindings`; tell the frontend what changed (this doc §4).
5. **B5 Engine: rich layout and raster.** `TextLayer.rich`, plan copy, `set_rich_text` attrs,
   per-glyph span paint, line heights, key changes; engine tests; goldens `text_rich_spans`.
6. **B6 Engine: curve.** Glyph angle, transformed paths and underlines, bent ink box and
   background, rectangle; tests; goldens `text_curve_arch`, `text_curve_multiline`.
7. **B7 Engine: reveal.** `TextLayer.reveal` from the plan, raster hiding/fading by unit,
   `layer_key`, raster-cache headroom check; plan tests (incl. F2.18's
   `text_clips_take_in_out_and_combo_animations`); goldens `text_typewriter_mid`,
   `text_letters_fade_mid`; timing test extended. Update `docs/architecture/02-domain-model.md`,
   `05-ipc-contract.md`, `07-preview-and-render.md`, `04-persistence-and-lifecycle.md` (schema 14,
   `textPresets`).

**frontend**

8. **F1 Shared data.** `features/text/presets.ts` (defaults moved from captions, `curve: 0`
   everywhere, 8 styles, 6 templates), i18n en + pl for every string of §6, `presets.test.ts`.
9. **F2 Rich text in the dock.** `richText.ts`, toolbar, shortcuts, gesture ordering, tests.
10. **F3 Inspector.** Curve slider, *Save style…* dialog, `textOnly` filter in the Animation
    section, tests.
11. **F4 Library Text tab.** `TextLibrary.tsx`, `textPresetStore.ts`, `textLibraryActions.ts`,
    CSS tiles, animation category `text`, tests.
12. **F5 E2E + catalog.** The e2e spec of §9; set F2.14-F2.20 in `docs/feature-catalog.md` with
    evidence (F2.18 `done` with §5.6), manual check in `pnpm dev` with real test media under a
    title (`CUTFRAME_TEST_MEDIA`), and the design doc's status section.

**devops:** nothing beyond the `cargo deny` run in B1.

## Risks

- **cosmic-text rich attrs:** per-span `metrics` changes line heights; if a line mixes sizes the
  baseline handling must match what the raster draws. B5 starts with the size-span golden.
- **Raster cache churn** from cut reveals (§5.4): checked in B7; fallback is to bypass the cache
  for layers with a reveal while keeping the layout cache.
- **UTF-16/UTF-8 offsets** in the dock: the only conversion in TS; covered by tests with
  surrogate pairs, and Rust rejects a range off char boundaries, so a bug fails loudly instead of
  corrupting the model.

## As built (backend, task 0590 B1-B7)

Implemented as designed, with these deviations:

- **`SpanStyleValue` lives in `app_core::text`**, next to `SpanStyle`, not in `command/text.rs`
  (the pure helper `set_span_style` needs it, and `text.rs` must not depend on commands).
  `set_span_style(spans, range, &value)` takes no `content`: the command checks the range against
  the content before calling it.
- **`spans` is optional in TS** (`spans?: TextSpan[]`): `ProjectState` serializes the model's
  `ClipSource`, and the field is `skip_serializing_if = "Vec::is_empty"` so plain titles stay
  unchanged in the file. The UI reads `source.spans ?? []`.
- **The v13 → v14 step is not version-only:** `text_advanced_step` writes `"curve": 0.0` into
  every text style that lacks it, so older fixtures still round-trip byte-for-byte (`curve` is
  always serialized).
- **No separate `TextReveal` type:** `TextLayer.reveal` is `Option<app_core::effects::RevealValue>`
  (`{ unit, position, soft }`, same fields), with `RevealValue::alpha(index)` shared by tests and
  the raster.
- **Packages:** `typewriter` (in, char, 1500 ms), `typewriter-out` (out, char, 1000 ms),
  `word-by-word` (in, word, cut, 1500 ms), `letters-fade-in` (in, char, soft 3, 1500 ms).
- **Raster:** glyphs are grouped by (reveal alpha, paint), so a title without spans, curve or
  reveal draws exactly as before (every existing golden unchanged). Underlines are drawn per glyph
  when the text is curved or revealed, else as whole bars. Karaoke highlight boxes are skipped on
  curved text. Colour bitmaps rotate about their pen.
- **Raster-cache headroom:** checked, no change needed. The cache is LRU by last composite and
  never evicts an entry used in the current composite; a reveal's partial rasters are used until
  the next step and then never again, so they are evicted first and steady titles stay cached
  (documented at `RASTER_CACHE_ENTRIES` and in `07-preview-and-render.md`).

## As built (frontend, task 0590 F1-F5)

Implemented as designed, with these deviations:

- **Save style…** sits under the content field of the inspector's Text section (sections have no
  header actions); it shows for one selected title or caption.
- **Colour swatch** in the dock toolbar is the native colour input (the same picker the inspector's
  `ColorField` uses), not a popover; its byte range is taken when the picker is pressed. Focus
  moving from the textarea to it keeps the dock open.
- **Toggle values:** a button sends the override only where the clip style differs; toggling back
  to the clip's own value sends `null`, so no empty span is left (`richText.ts` `toggleValue`).
  A size of 1 is sent as `null` the same way.
- **Library:** a text-only animation tile (reveals) applies on click only when a title or caption
  is selected (else it is just a drag source), so a click on a video selection does not end in an
  `invalidEdit` toast. The Text tab hides the favourites star (styles and templates have no
  favourites).
- `presets.test.ts` reads `effects/*/effect.json` with `node:fs` instead of `import.meta.glob`.
