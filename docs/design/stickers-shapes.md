# Design: own stickers and shapes

**Task:** `0600-t2-stickers-shapes` · **Features:** F2.73 (import own stickers), F2.74 (sticker
animations, audited), F2.75 (shapes) · **Status:** proposed, 2026-12-07 · **Agents:** `backend`,
`frontend`, `devops`

F2.74 needs no work: task 0580 shipped in/out/combo animations with a looping combo for every visual
clip, and a sticker is an image or video clip. The audit is in §1.3 and in the catalog.

## Decisions

1. **Animated stills are media, not a new clip kind.** GIF, APNG and animated WebP probe as
   `MediaKind::Video` with `MediaInfo::animated = true` (GIF/APNG through FFmpeg, animated WebP
   through `image-webp`, ADR-0012). They import, trim, split and export like video; only sampling
   (loop) and alpha differ.
2. **A clip of an animated still loops automatically.** `ClipSource::Media` gains
   `loop_len: Option<Time>`, set by `AddClips` from the probed duration. There is no "play once"
   toggle (YAGNI; trim the clip for one pass). The mapping stays in `Clip::source_time`, so the
   preview, the scheduler, freeze frames and export cannot disagree.
3. **Animated stills use straight alpha.** Today `ConvertParams::for_video` forces
   `AlphaMode::Opaque`; a transparent GIF/APNG/WebP would render black. `build_plan` uses
   `ConvertParams::for_image` for `animated` media (the readers deliver packed RGBA; §5.3).
4. **Animated WebP is decoded by `image-webp`, not FFmpeg.** FFmpeg 7.1's `webp_pipe` skips the
   `ANIM`/`ANMF` chunks and reports a 0 x 0 stream ("image data not found"), so an animated WebP
   cannot be imported today. FFmpeg 9.0 is the first release with the animated WebP demuxer and
   decoder, and task 0860 targets 8.x (`rsmpeg` 0.18), so there is no FFmpeg route this cycle.
   Recorded in ADR-0012.
5. **Shapes are content, not effects.** `ClipSource::Shape { style }` on video overlay tracks,
   rastered with `tiny-skia` (the ADR-0009 stack) into a premultiplied RGBA8 texture, cached like
   text. No WGSL, no effect package: ADR-0008 is about *effects over* content, and a rectangle is
   content. Rejected: an SDF shader per shape (new pipelines, arrow maths in WGSL) and a
   full-canvas base box with normalised geometry (worse handles and inspector values).
6. **Shape transform and opacity are animated; fill and stroke are plain values** (like
   `TextStyle`). Style edits are per field (`ShapeStyleValue`, like `SetTextStyle`), so a mixed
   selection keeps every shape's other fields. Callout animations on a shape work through
   `Clip.animations`; keyframed colours are out of scope. The kind is fixed when the shape is added
   (§1.2).
7. **Sticker import is a frontend flow over existing commands.** "Add sticker…" =
   `importMediaDialog` → wait for the job → `addClips(…, Placement::Overlay { at: playhead })`.
   No new command and no new event.
8. **Schema v10**, one step (`stickers_shapes_step`). New fields are optional on read; the step
   also derives `animated` and `loop_len` for animated GIF/APNG assets of v9 files (§7). Animated
   WebP never reached a v9 project (the import failed), so nothing migrates for it.

## 1. Goal and non-goals

### 1.1 Goal

After this task the user can:

- import their own sticker files (PNG, animated GIF, APNG, animated WebP) and place them at the
  playhead on an overlay video track in one action;
- stretch an animated sticker to any length and see it loop seamlessly at 24, 25, 30, 50 or 60 fps,
  with its transparency preserved;
- add a rectangle, ellipse, arrow or line at the playhead, with fill and/or stroke, edit its size,
  corner radius, colours and stroke width in the inspector, and move, scale, rotate, fade and
  animate it like any other clip.

### 1.2 Non-goals

- Sticker *library* / licensed assets (F2.72 is out of scope by decision).
- Sticker-specific animation presets or a separate "Stickers" media-bin category: 0580's presets
  apply and the media bin keeps its flat list.
- SVG (or Lottie) import: it would need a new vector parser. PNG/GIF/APNG/WebP only.
- Shape styles beyond fill/stroke: gradients, per-corner radii, dash patterns, blur, blend modes,
  masks, boolean path operations, text on a path.
- Changing an existing shape's kind in place: the menu picks the kind, and swapping it means
  deleting the clip and adding another (the kind is in the model so a future command can allow it).
- Keyframed fill/stroke (plain values, §Decisions 6) and a colour-picker history per drag pixel
  (ADR-0006 gestures already make one undo step).
- Changing the loop count stored in the file (`LoopCount` is ignored; Cutframe always repeats).
- Speed, reverse or audio on a looping sticker (validation forbids them, §3.5).

## 2. User flow

**Add a sticker.** Media bin toolbar `+ ▾` → *Add sticker…* (also a context-menu item, and
*File → Add sticker…*). The native dialog is filtered to media files; the chosen files import with
the normal progress job, land in the media bin and are placed in order at the playhead on the
topmost unlocked video overlay track that is free over their range, or a new track at the top of the
overlay section (`Placement::Overlay`). A still gets the image-duration preference (5 s default); an
animated file gets one loop as its initial length. One undo step removes the clips and any track the
command created; the media stays imported (as for every import). Importing an already-imported file
places the existing media (the job reports `alreadyImported`).

**Loop a sticker.** Drag either edge of an animated sticker to any length: it repeats. There is no
toggle and no badge to set. Trimming the start shifts the phase (the content does not jump), and
splitting keeps the phase in both halves.

**Add a shape.** Timeline toolbar *Shape ▾* (Rectangle, Ellipse, Arrow, Line; no keyboard shortcut
in this task — `T` is text and single letters would collide with transport keys) inserts a default
shape at the playhead on the topmost free overlay video track, selected. The inspector shows a
**Shape** section; the preview's transform handles work unchanged (the layer's base box is the shape
box). Undo removes the clip.

**Edit a shape.** The section shows the kind as a label (fixed at creation), width and height as
% of the canvas width, corner radius (rectangles), fill (colour + alpha, on/off), stroke (colour,
width as % of the canvas width, on/off). The last paint cannot be switched off (its toggle is
disabled while the other is off), so a shape is never invisible. Dragging a colour or a slider sends
update phases and commits once (one history entry; the preview shows Rust's in-progress state);
toggles commit immediately. Crop and fit are hidden (ignored, like text).

## 3. Model changes (`app-core`)

### 3.1 Media: animated stills

```rust
// media.rs
pub struct MediaInfo {
    // existing: container, origin, duration, video, audio ...
    /// An animated still (GIF, APNG, animated WebP): clips from it loop and use straight alpha.
    /// Only on `MediaKind::Video` (always with a duration, §3.5).
    #[serde(default, skip_serializing_if = "is_false")]
    pub animated: bool,
}

impl MediaInfo {
    /// An animated WebP: decoded outside FFmpeg (ADR-0012).
    pub fn webp_animation(&self) -> bool {
        self.animated && self.video.as_ref().is_some_and(|v| v.codec == "webp")
    }
}
```

`MediaKind` is unchanged: GIF/APNG already probe as `Video`, and animated WebP joins them. A still
WebP stays `Image`. `VideoStreamInfo::frame_rate` remains informational; for an animated WebP the
probe writes the average rate (`num_frames / loop_duration`), reduced.

`validate_asset` gains `MediaProblem::AnimatedWithoutVideo` for `animated && kind != Video`.
`MediaView` gains `animated: bool` (regenerated bindings) for the inspector and the media bin.

### 3.2 Looping media clips

```rust
// model.rs
pub enum ClipSource {
    Media {
        media: MediaId,
        source_in: Time,
        speed: Speed,
        reverse: bool,
        /// Animated stills only: one loop of the source, in media time. The clip repeats
        /// `0..loop_len` for its whole (freely trimmable) length; `source_in` is the phase.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        loop_len: Option<Time>,
    },
    Freeze { .. },
    Color { .. },
    Text { .. },
    /// A vector shape (design `stickers-shapes.md` §3.3). Video tracks only; no audio.
    #[serde(rename_all = "camelCase")]
    Shape { style: ShapeStyle },
}
```

`ClipSource::media_at` keeps `loop_len: None`; `AddClips` sets it (§3.4).

**Mapping** (the extension of the block at `model.rs` "Source mapping"; `L = loop_len`, `a =
source_in`, `o = t - start`, `p = speed`, `k = floor(o p / 100)`):

```
loop clip (validation guarantees p = 100, forward, 0 <= a < L):
  source_time(t) = a + (k mod L)            for t in start..end()
  source_end()   = Some(L)                   // the loop's range, not the clip's content length
  extend_room(_) = (i64::MAX, i64::MAX)      // repeat forever in both directions
  sub_source_in(offset, _) = (a + floor(offset p / 100)) mod L
  content_at(t)  = (a + k) mod L
  offset_of_content(c) = min(ceil((c - a) mod L), duration)
non-loop clips: exactly today's formulas.
```

`source_time` keeps returning `None` outside the clip. `reverse` loop clips are invalid; the arm is
unreachable after validation. `frame_sample_time` is unchanged and therefore wraps the phase too,
which is what makes the loop frame-rate independent: a 12 fps, 2 s GIF shows each source frame by
time (sample and hold), not by project frame count.

**Edits.** `SplitClips`/`CutClips`/`TrimClip`/`RippleTrimClip`/`SetClipDuration` already go through
`sub_source_in`/`extend_room`, so they wrap the phase and may extend the clip freely. `content_at`
(anchors, timeline-editing §3.7) and `offset_of_content` use the same wrap, so markers and anchors
stay on their content moment. `Pace::of` answers `Forward { speed: NORMAL }`; at each wrap the
requested sample time jumps backwards and the reader seeks, exactly like a scrub.
`InsertFreezeFrame` uses `frame_sample_time`, so a freeze of a looping sticker is the frame the
preview showed.

**Retime commands skip loop clips**: `command/speed.rs::targets` (shared by `SetClipSpeed` and
`SetClipReverse`) adds `clip.source.loop_len.is_none()`, `isRetimable` in
`ui/src/features/timeline/retime.ts` adds `source.loopLen == null` (which also excludes them from
`reverseState`), and `isRetimableItem` in
`ui/src/features/inspector/sections.ts` does the same, so no Speed/Reverse section appears. The loop
mapping ignores speed and direction. `ReplaceClipMedia` derives `loop_len` from the new asset (its
duration when `animated`, else `None`; speed and reverse stay today's rules) and keeps the clip
range valid as it does for `source_in` today.

### 3.3 Shapes

New `crates/app-core/src/shape.rs` (sibling of `text.rs`):

```rust
pub struct ShapeStyle {
    pub kind: ShapeKind,
    /// Box width and height as fractions of the canvas **width** (both axes), so a circle is
    /// (d, d) at every project aspect. The layer is centred on the clip's position; the
    /// transform's scale, rotation and flip apply on top.
    pub size: Vec2,
    /// Rectangles only: fraction of the shorter box side (0..=0.5); ignored by the other kinds.
    pub corner_radius: f32,
    /// Straight alpha.
    pub fill: Option<Rgba8>,
    pub stroke: Option<ShapeStroke>,
}

pub struct ShapeStroke { pub color: Rgba8, pub width: f32 }  // width: fraction of the canvas width

#[serde(rename_all = "camelCase")]
pub enum ShapeKind { Rectangle, Ellipse, Arrow, Line }
```

Defaults and ranges (frozen as JSON in the migration fixture):

| Kind | Default `size` | Geometry |
|---|---|---|
| `Rectangle` | `(0.40, 0.25)` | box, corners rounded by `corner_radius` |
| `Ellipse` | `(0.30, 0.30)` | oval inscribed in the box (a circle when the sides are equal) |
| `Arrow` | `(0.40, 0.18)` | block arrow pointing right: shaft 45% of the height, head 40% of the width |
| `Line` | `(0.40, 0.004)` | horizontal round-capped bar across the box, thickness `size.y` |

| Field | Range |
|---|---|
| `size.x`, `size.y` | `0.001..=4.0` canvas widths (a shape may bleed past the canvas) |
| `corner_radius` | `0..=0.5` of the shorter box side |
| `stroke.width` | `0.0005..=0.25` canvas widths (0.05% to 25%) |

Default style: `kind` as asked, `size` from the table, `corner_radius = 0.0`,
`fill = Some(Rgba8::rgb(255, 255, 255))`, `stroke = None`, for every kind (the line's paint is its
fill). All fields are finite-checked (`f32::is_finite`, no NaN/infinity).

```rust
pub fn check(&self) -> Result<(), ShapeStyleField>   // ShapeStyleField = &'static str
```

Checks the three ranges and that the style has a paint: `fill.is_some() || stroke.is_some()`, else
`Err("fill")`. There is no kind-specific rule: every kind paints the same way, and the kind cannot
change after creation (§1.2), so no command has to re-normalise a style.

`DEFAULT_SHAPE_DURATION = DEFAULT_IMAGE_DURATION` (5 s), snapped to whole project frames like text.

### 3.4 Commands

- `NewClipSource::Shape { style: ShapeStyle }` → validated style, one shape clip of
  `DEFAULT_SHAPE_DURATION`, `Lane::Video`, `visual: Some(default)`, `audio: None`,
  `source: ClipSource::Shape { style }`, name `style.kind.name()` (`"Rectangle"`, `"Ellipse"`,
  `"Arrow"`, `"Line"`: user-editable clip-name data, like the `"Text"` fallback; the UI's menu
  labels are localized).
- `new_clip` (called from `AddClips::clips`) sets
  `ClipSource::Media.loop_len = asset.info.animated.then(|| asset.info.duration)` for media sources
  (media without a duration cannot be animated, §3.5). `label()` answers `HistoryLabel::AddShape`
  when every source is a shape (new variant), `AddText`/`AddClips` as today.
- `SetShapeStyle { clips: Vec<ClipId>, value: ShapeStyleValue }` (mirrors `SetTextStyle`): applies
  one field to every listed shape clip; non-shape clips in the list are skipped when at least one
  shape is listed, and it fails `InvalidValue` for an empty list, an unknown clip or no shape clip
  at all, an invalid value, a resulting style that fails `check`, `TrackLocked` for a locked track.
  Equal values record nothing. `HistoryLabel::SetShapeStyle`.

```rust
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "key", content = "value", rename_all = "camelCase")]
pub enum ShapeStyleValue {
    Size(Vec2),
    CornerRadius(f32),
    Fill(Option<Rgba8>),
    Stroke(Option<ShapeStroke>),
}
```

All commands validate their result, so a hand-edited file can never enter memory (§3.5).

### 3.5 Invariants added to `Project::validate`

- `ClipSource::Shape` only on `TrackKind::Video`; `visual` is `Some`, `audio` is `None`; the style
  passes `check()` (`ValidationError::Shape { clip, field }`).
- `loop_len`: only with media whose `animated` is true, whose audio list is empty and whose clip has
  no audio props; `0 < loop_len <= media.duration`; `0 <= source_in < loop_len`;
  `speed == NORMAL`, `reverse == false` (`ValidationError::ClipLoop { clip }`).
- `MediaInfo::animated`: only `MediaKind::Video` (`MediaProblem::AnimatedWithoutVideo`).

## 4. IPC changes

ADR-0003 applies. `ShapeStyle`, `ShapeKind`, `ShapeStroke`, `ShapeStyleValue` and
`NewClipSource::Shape` are exported through tauri-specta; `pnpm bindings` regenerates
`ui/src/bindings.ts`. No new events: edits arrive in `project-changed`, and the dialog/job flow is
the existing import one.

```rust
// unchanged signature; NewClipSource gains `shape`
pub fn add_clips(app, state, sources: Vec<NewClipSource>, placement: Placement)
    -> Result<Vec<ClipId>, IpcError>;

/// One style field on every listed shape clip. Dragging a colour/shape slider sends `update`
/// phases and `commit` on release; toggles commit at once. The UI never turns off the last paint.
/// Errors: `trackLocked`, `invalidEdit` (unknown clip, no shape clip, value out of range).
#[tauri::command] #[specta::specta]
pub fn set_shape_style(state: State<'_, AppState>, clips: Vec<ClipId>,
                       value: ShapeStyleValue, phase: EditPhase) -> Result<(), IpcError>;
```

`MediaView` gains `animated: bool`. No new dialog command: `import_media_dialog` already takes the
filter label and the media extensions (`.apng` is added to `MEDIA_EXTENSIONS`, §11).

## 5. Engine impact

### 5.1 Probe and the animated kind

`crates/engine/src/media/probe.rs`:

```rust
pub fn probe(path: &Path, cancel: &AtomicBool) -> Result<Probed, MediaError> {
    // A WebP with an ANIM chunk bypasses FFmpeg (ADR-0012); still WebP files fall through.
    if let Some(probed) = webp::probe_animation(path, cancel)? { return Ok(probed); }
    // ... today's FFmpeg path ...
    let animated = kind == MediaKind::Video && matches!(container.as_str(), "gif" | "apng");
    // info.animated = animated
}
```

`webp::probe_animation` reads the RIFF/WEBP signature and the chunk table: a WebP with a `VP8X`
animation flag and both `ANIM` and `ANMF` chunks is an animation; anything else (not a WebP, or a
still WebP) returns `None` and falls through to FFmpeg. For an animation it opens `WebPDecoder` and
returns `Probed { kind: Video, info: MediaInfo { container: "webp", origin: Time::ZERO,
duration: Some(ms_to_flicks(loop_duration)), video: Some(VideoStreamInfo { stream_index: 0,
codec: "webp", width, height, sample_aspect: 1/1, rotation: Rotation::None,
frame_rate: Some(average), pixel_format: "rgba", bit_depth: 8, color: ColorInfo::default(),
hdr: None }), audio: vec![], animated: true } }`. Zero frames, a zero duration or a file the
decoder rejects after the ANIM/ANMF sniff is `Damaged`. `is_still_image`'s doc comment loses its
"animated WebP is a still" sentence and points to ADR-0012.

### 5.2 Animated WebP decode

New `crates/engine/src/media/webp.rs` (pure Rust, no FFmpeg; `image-webp = "0.2"` in the workspace,
licensed MIT OR Apache-2.0, no `unsafe`):

```rust
pub(crate) struct Animation { pub size: (u32, u32), frames: Vec<WebpFrame> }
pub(crate) struct WebpFrame { pub start: Time, pub duration: Time, pub frame: FrameRef }
pub(crate) fn decode_animation(path: &Path, cancel: &AtomicBool) -> Result<Animation, MediaError>;
pub(crate) fn frame_at(anim: &Animation, t: Time) -> &WebpFrame;   // sample and hold
pub(crate) fn still_rgb(path: &Path, t: Time, cancel: &AtomicBool) -> Result<RgbImage, MediaError>;
```

`decode_animation` opens `WebPDecoder::new(BufReader<File>)`, checks `is_animated()` (the method
panics otherwise), then calls `read_frame` repeatedly. In 0.2.5 `read_frame` composites the internal
full canvas (disposal, alpha blending, background colour) and returns the frame's duration in
milliseconds; it can return RGB when `has_alpha()` is false, so every frame is expanded to RGBA8
before it becomes a `CpuFrame { layout: Packed, depth: U8, visible: size, planes: [Some(PlaneBuf {
stride: w * 4, bytes }), None, None] }`. Frame times are cumulative; a zero duration is treated as
`WEBP_MIN_FRAME_MS = 10` (the spec allows 0; browsers clamp it), so `loop_len = sum(duration)` is
never zero.

Budgets, checked while decoding and between frames (cancel included): at most
`WEBP_MAX_FRAMES = 1024`, each frame at most 4096 x 4096, at most `WEBP_MAX_BYTES = 128 MiB` of
RGBA, and one loop at most `WEBP_MAX_LOOP = 10 min`; beyond that the media is `Damaged` with
"animated WebP too large/long" (a sticker never is). The crate's `set_memory_limit` is not trusted
alone (its docs say some allocations ignore it). Each frame is wrapped once in
`FrameRef::new(FrameId { media, source, pts: Some(start) }, Arc<DecodedVideoFrame>)`; a lookup
clones the cheap `FrameRef`.

`ReaderPool` gains `webp: HashMap<MediaId, (u64, Arc<Animation>)>` (the binding's `source`, so a
relink drops it) with an LRU (`WEBP_CACHE_ENTRIES = 4`, `WEBP_CACHE_BYTES = 128 << 20`). In
`FrameProvider::video`, a binding whose media is `webp_animation()` serves from that map (decode on
first use on the asking thread, cancel-aware; `set_project` keeps entries whose binding `source`
still matches) and answers `FrameLookup::Exact`; a decode failure answers
`FrameLookup::Failed(DecodeError)` and logs once. `Binding` carries the flag, so no string lookup per
frame.

`previews.rs` (`poster_image`, `upright_picture`, `filmstrip_tile_image`) branches to
`webp::still_rgb` (a full-size `RgbImage`, alpha dropped, decoded forward only up to the wanted
time) for `info.webp_animation()` and keeps `VideoReader` for everything else; the filmstrip decodes
the animation once and samples it at `layout.frame_time`. Still WebP, GIF and APNG keep FFmpeg.

### 5.3 Alpha of animated stills

In `plan.rs` (`layer()`), for `MediaKind::Video`:

```rust
let convert = if asset.info.animated {
    ConvertParams::for_image(info)      // packed RGBA, straight alpha, premultiplied by the pass
} else {
    ConvertParams::for_video(info)
};
```

GIF/APNG frames arrive as packed RGBA8 already (`CpuFrameConverter` maps `pal8` and `bgra` to
RGBA), and the WebP frames are RGBA8; `for_image` is exactly the "RGBA, full range, no matrix" case.
The key includes `ConvertParams`, so no cache change is needed.

### 5.4 Shapes: plan, raster, cache

`plan.rs`:

```rust
pub enum LayerContent {
    // ... Video, Image, Color, Placeholder, Text ...
    /// A vector shape, rastered by the compositor's raster cache (design `stickers-shapes.md` §5.4).
    Shape(ShapeStyle),
}
```

`build_plan` returns early for `ClipSource::Shape`, like text:
`size = (style.size.x * canvas.0, style.size.y * canvas.0)` (both axes in canvas widths);
`shape_layer()` is `text_layer()` with `LayerContent::Shape(style)` and the same
`place_box(size, (scale, rotation), position, flip, canvas)` call, so crop and fit are ignored and
`visible_quad` is the shape's box (handles and hit-testing work without change). `effects.md` §5.1
lists the new variant.

New `crates/engine/src/shape/raster.rs` (tiny-skia only, no wgpu): builds the path for the kind
(rounded rect, oval, arrow polygon, line bar), fills with `PaintStyle::Fill` when `fill`, then
strokes with `PaintStyle::Stroke` (`stroke.width * canvas.0 * raster_scale`, round joins, mitred for
rectangles). The path is inset by half the stroke, so the outline lies inside the box and is never
cut by it; a stroke wider than the box is limited to its shorter side. It draws into a
transparent `Pixmap` of the base box times the raster scale. The output is premultiplied RGBA8, the
same `TextImage` type `text/raster.rs` produces, so the compositor uploads both without a second
code path.

Compositor (`render/compositor.rs`): the text cache is generalised, not duplicated —

```rust
enum RasterKind { Text, Shape }
struct RasterKey { kind: RasterKind, layer: [u8; 32], scale: u32 }
struct RasterCache { /* today's TextCache: entries, bytes */ }
```

`TextKey`/`TextEntry`/`TextCache`/`text_scale` become `RasterKey`/`RasterEntry`/`RasterCache`/
`raster_scale` (same quarter-octave bucket, `MAX_RASTER_SIDE = 4096`, `MIN_RASTER_SCALE = 1/16`);
the constants keep their values (`ENTRIES = 64`, `BYTES = 256 << 20`, `AGE = 300`) and both kinds
share the budget. `fetch` handles `LayerContent::Shape(style)` like `Text`: base box from
`ShapeStyle` + `canvas`, key `{ Shape, shape::layer_key(style, canvas) (blake3, like
`text::layer_key`), raster_scale(...).to_bits() }`, a miss pushes to `raster_misses`, and step 3
rasterises and uploads it into the same `Rgba8Unorm` texture + bind group path. `Resolved::Text`
becomes `Resolved::Raster(RasterKey)` and `Bind::Text` becomes `Bind::Raster(RasterKey)`, drawn by
the layer pass like today (premultiplied over). The font reload (`TextEngine::refresh`) clears only
`RasterKind::Text` entries. No new pipeline, shader or sampler.

### 5.5 What does not change

No WGSL, no `effects/` package, no audio path, no preview-window/overlay code (handles already use
`visible_quad`), no export code: the offline renderer executes the same plan, so preview/export
parity (architecture rule 3) is automatic. Thumbnails and posters for GIF/APNG keep using FFmpeg.
A shape on the main track is legal (it is a video track) but the UI only adds shapes with
`Placement::Overlay`; a blurred background whose main clip is a shape has no main fill to blur, like
a main-track text clip would (it cannot exist) — the background stays a plain fill.

## 6. UI impact

| Area | Change |
|---|---|
| `ui/src/features/stickers/stickerActions.ts` | `addStickerFromDialog()`: dialog → track the import job → `waitForJob` → `addClips(ids, { kind: "overlay", at: playhead })`; reuses `importStore` progress and toasts |
| `ui/src/features/media-bin/MediaBrowser.tsx` | *Add sticker…* in the `+` menu and the context menu; an *Animated* badge on `media.animated` |
| `ui/src/features/shapes/shapeActions.ts` | `addShape(kind)` → `addClips([{ kind: "shape", style }], { kind: "overlay", at: playhead })` |
| `ui/src/features/timeline/Toolbar` | *Shape ▾* menu (Rectangle, Ellipse, Arrow, Line), next to *Text* |
| `ui/src/features/inspector/ShapeSection.tsx` + `shapeStyle.ts` | kind label, width/height % of canvas width, radius, fill (colour + alpha + enable), stroke (colour + width + enable); gestures use `setShapeStyle` with `EditPhase`; the last paint's toggle is disabled |
| `ui/src/features/inspector/sections.ts`, `registry.ts` | `isShape`; the section shows when every selected clip is a shape (one item), after *Clip*; crop/fit hidden for shapes, like text |
| `ui/src/features/timeline/retime.ts` | `isRetimable` returns false for a media clip with `source.loopLen != null` (it also feeds `reverseState`) |
| `ui/src/features/inspector/sections.ts` | `isRetimableItem` the same, so the Speed section is hidden for a looping sticker |
| `ui/src/i18n/en.ts`, `pl.ts` | every new string (menu, filter label, section, fields, history labels, badge) |
| `ui/src/features/editor/actions.ts` | *Edit → Add shape* submenu and *File → Add sticker…* (labels from i18n) |
| `ui/src/features/inspector/AnimationSection` | no change: shapes and sticker clips are visual clips and get the 0580 animations |

Nothing draws over the native preview (ADR-0005): shape selection uses the engine's handles.

## 7. Project file

`CURRENT_SCHEMA_VERSION` goes from 9 to **10**. One self-contained step:

- `stickers_shapes_step(value, 10)` (`v9 -> v10`): new fields are optional on read, so it bumps
  `schemaVersion` and additionally makes existing stickers loop: for every media asset with
  `kind == "video"` and `container` `"gif"` or `"apng"`, set `info.animated = true`; for every clip
  whose `source.kind == "media"` references such an asset and whose `sourceIn` is below its
  `duration`, insert `source.loopLen = info.duration`. An animated WebP cannot be in a v9 file: the
  v9 probe fails on one (0 x 0 stream), so the import never produced a valid asset; a still WebP
  asset stays a still. Later steps only renumber this one.
- Fixtures (`crates/app-core/tests/fixtures/`):
  - `project-v9-gif.json` — a hand-written v9 document with a GIF media asset (Video, `duration`
    2 s, `frameRate` 12/1) and a Media clip of it, used to test the derivation;
  - `project-v10.json` — the full new shape: a GIF asset and a 10 s looping clip, an animated WebP
    asset and its looping clip, a still PNG asset, a rectangle (fill + stroke + radius), an ellipse
    (fill only), an arrow (fill + stroke) and a line (fill only), each with visual props, one shape
    carrying an in-animation; plus a text clip. Load -> save -> load is equal.
- Serialisation sketch:

```json
"source": { "kind": "media", "media": "019a...", "sourceIn": 0, "speed": 100,
            "reverse": false, "loopLen": 1411200000 }
"source": { "kind": "shape",
            "style": { "kind": "rectangle", "size": { "x": 0.4, "y": 0.25 },
                       "cornerRadius": 0.05, "fill": "#ffc400ff",
                       "stroke": { "color": "#000000ff", "width": 0.002 } } }
"info":   { "container": "gif", "origin": 0, "duration": 1411200000,
            "video": { ..., "frameRate": { "num": 12, "den": 1 } }, "audio": [],
            "animated": true }
```

ADR-0002 §3: a v14+ file is rejected, a v12 file gets a backup on its first save (as built: the
step runs as 12 → 13, see §12).

## 8. Performance budget

Measured on the reference iGPU machine (render-graph §13), with the playback counters and an ignored
timing test for the raster and the WebP decode.

| What | Budget |
|---|---|
| Shape raster, full-canvas 1080p box, fill + stroke, cache miss | <= 4 ms CPU |
| Cached shape or sticker frame during playback | no measurable cost; 1080p30, 4 tracks, 2 shapes + 1 animated WebP sticker: no dropped frames |
| Shape raster memory | <= 32 MB per entry (4096 px side cap), shared 64-entry / 256 MB raster budget |
| Animated WebP decode, 240 x 240 x 24 frames | <= 20 ms once per animation, <= 12 MB decoded, at most 4 animations / 128 MB cached |
| A loop wrap while playing | one backward seek per loop; preview may show one stale frame, export is exact (`FetchPolicy::Exact`) |
| Adding a shape at the playhead | one undo step, no preview stall |

If the WebP decode becomes a hitch on very large animations, the first remedy is decoding on a
reader thread (the existing queue machinery) rather than growing the caps.

## 9. Test plan

**`app-core`** (`cargo test -p app-core`):

- Loop mapping (proptest over `start`, `duration`, `L`, `a`, frame rate): `source_time` is in
  `a..a+L` wrapped into `0..L`, periodic with period `L`, equal to today's formula when `loop_len`
  is `None`; `frame_sample_time` equals the centre sample; `source_end() == L`; `sub_source_in`,
  `content_at` and `offset_of_content` wrap; `extend_room` is unlimited.
- Edits on a loop clip: split at every offset keeps the phase in both halves; trim start/end and
  extend both ways; freeze of a wrapped frame; `SetClipSpeed`/`SetClipReverse` leave it unchanged;
  `ReplaceClipMedia` re-derives `loop_len`.
- Validation: `loop_len` on non-animated media, `loop_len > duration`, `source_in >= loop_len`,
  speed != 100, reverse, audio on the media or the clip; `animated` on an image; every `ShapeStyle`
  range, finite checks and the "no paint" rule; shape on an audio/text track; shape with audio props.
- Commands: `AddClips` sets `loop_len` only for animated media and leaves stills alone; `AddShape`
  label and duration; `SetShapeStyle` equal value records nothing, mixed selection skips non-shapes,
  locked track, invalid value, gesture update + commit = one entry, undo restores.
- Serde: `ShapeStyle` round-trip proptest; migration on `project-v9-gif.json` (GIF becomes
  `animated`, its clip gains `loopLen`); `project-v10.json` loads and round-trips.

**`engine`**:

- Media: animated WebP probe (dimensions, duration = `loop_duration`, average frame rate,
  `animated`, `webp_animation()`); a still WebP still probes as `Image`; a corrupt animated WebP is
  `Damaged`; a WebP whose frames have zero durations gets the 10 ms floor; `frame_at`
  sample-and-hold on the fixture; a no-alpha animation expands RGB to RGBA; poster and filmstrip of
  an animated WebP; the alpha golden below.
- Golden frames (`tests/golden/…`, 640 x 360, `CUTFRAME_UPDATE_GOLDEN=1`, existing tolerance):
  `sticker_alpha` (transparent GIF/APNG/WebP over a colour background: no black fringe),
  `sticker_loop` (frames at `t` and `t + loop_len` are identical), `shape_rect` (fill + stroke +
  radius), `shape_ellipse`, `shape_arrow`, `shape_line_rotated` (scaled 2x: checks the raster scale
  bucket), `shape_alpha_overlay` (overlapping shapes and a sticker: premultiplied blending).
- Committed fixtures stay tiny (`tests/fixtures/media/`): a 3-frame 32 x 32 transparent GIF, an
  APNG and an animated WebP (each < 20 KB). `generate-testmedia.ps1` writes
  `sticker-animated-gif-3s.gif`, `sticker-animated-apng-3s.png` and `sticker-animated-webp-3s.webp`
  (240-480 px, 12 fps, 3 s, alpha).

**`ui`** (Vitest): `stickerActions` (dialog result → `addClips` overlay at the playhead; an empty
job places nothing); `shapeActions` (payload per kind); `ShapeSection` (one style per update/commit,
toggles commit, mixed selection disabled); `sections.test` (`isShape`); `MainMenu`/toolbar entries;
i18n key parity.

**End to end** (`pnpm e2e`, needs `CUTFRAME_TEST_MEDIA`): *Add sticker…* with the animated GIF and
WebP, stretch the clip, scrub across the wrap, save/reload; add each shape, edit fill/stroke,
undo/redo; export a short H.264 file and check the frame count and a golden still. Without the media
variable the spec skips with a reason.

## 10. Diagrams

```mermaid
sequenceDiagram
    actor U as User
    participant UI as Media bin (React)
    participant T as src-tauri
    participant E as engine (probe/previews)
    participant M as app-core
    U->>UI: + ▾ → Add sticker… → files
    UI->>T: import_media_dialog / import_media
    T->>E: probe (WebP sniff, FFmpeg) + poster job
    E-->>T: MediaInfo { animated, duration, webp_animation }
    T-->>UI: job files → media ids
    UI->>T: add_clips([{ kind: "media", media }], { kind: "overlay", at })
    T->>M: AddClips (loop_len = duration when animated)
    M-->>T: Project::validate ok, project-changed
    T-->>UI: new clip ids
```

```mermaid
sequenceDiagram
    participant UI as ShapeSection
    participant T as src-tauri
    participant M as app-core
    participant R as preview render thread
    UI->>T: set_shape_style(clips, style, update)
    T->>M: SetShapeStyle (gesture)
    M-->>T: project-changed
    T-->>R: new RenderPlan
    R->>R: LayerContent::Shape → raster (cache miss) → upload → draw
    UI->>T: set_shape_style(clips, style, commit)
    T->>M: one history entry
```

```mermaid
flowchart LR
    A[Clip at t] --> B{source}
    B -->|Shape| S[LayerContent::Shape<br/>raster cache]
    B -->|Media, animated| C{webp_animation?}
    C -->|yes| W[ReaderPool webp frame list<br/>straight alpha]
    C -->|no| V[VideoReader: GIF/APNG<br/>straight alpha, loop mapping]
    B -->|any other Media| F[VideoReader / Image]
    S --> P[layer pass]
    W --> P
    V --> P
    F --> P
```

## 11. Task breakdown

**backend** (in order; `pnpm bindings` after the IPC change):

1. `app-core` model: `MediaInfo::animated` + `Media::loop_len` + `ClipSource::Shape` + `shape.rs`
   (`ShapeStyle`, kinds, defaults, ranges, `check`), source mapping (`source_time`, `source_end`,
   `sub_source_in`, `extend_room`), `Pace::of`, constructors, retime exclusions,
   `ReplaceClipMedia`; validation. Tests and proptests of §9.
2. `app-core` commands and file: `NewClipSource::Shape`, `AddClips` loop length and `AddShape`
   label, `SetShapeStyle`, history labels; `CURRENT_SCHEMA_VERSION = 10`,
   `stickers_shapes_step`, fixtures, serde tests.
3. `engine` media: add `image-webp`; `media/webp.rs`; probe branch + `animated` for GIF/APNG;
   `Binding` flag, `ReaderPool` WebP cache and `video()` branch; `previews.rs` branches; alpha in
   `build_plan`; media and golden tests of §9.
4. `engine` render: `LayerContent::Shape`, `shape_layer`, `shape/raster.rs`, `RasterKey`/`RasterCache`
   generalisation, compositor `fetch`/step 3, goldens.
5. `src-tauri`: `set_shape_style`, `MediaView.animated`, `.apng` in `MEDIA_EXTENSIONS`, tests,
   `pnpm bindings`; bundled-package/command tests.
6. `docs/architecture/02-domain-model.md` and `06-media-pipeline.md`, `docs/design/media-import.md`
   §3/§5: the shape kind and `loop_len` are already noted (architect, 2026-12-07); keep the media
   import chapters current when the probe and extensions change. Feature catalog statuses.

**frontend** (after 5; 1 and 2 may start once the bindings exist):

1. Shapes: `shapeActions.ts`, `ShapeSection` + `shapeStyle.ts`, `sections.ts`/`registry.ts`,
   toolbar and Edit menu, i18n, Vitest.
2. Stickers: `stickerActions.ts`, media-bin menu and badge, File menu, i18n, Vitest; the e2e spec
   (with `CUTFRAME_TEST_MEDIA` and the `__cutframeE2E` hooks it needs).

**devops**:

1. `cargo deny --all-features check` and the licence list (`pnpm gen:licenses`) pick up
   `image-webp`; About shows it. No FFmpeg/DLL change.
2. `scripts/generate-testmedia.ps1`: add the APNG and the transparent sticker fixtures (tiny,
   committed ones live in `crates/engine/tests/fixtures/media/`).
3. Run the manual macOS CI job (the engine and the new crate) and `pnpm e2e` on Windows before the
   release tag; feature-catalog rows to `done`.

## 12. As built

Implemented in task 0600 (2026-12-10), with these differences from the design above:

- The schema bump is **12 → 13** (`CURRENT_SCHEMA_VERSION = 13`, `stickers_shapes_step`, fixtures
  `project-v13.json` and the v10 GIF migration case): the transitions step (task 0550) landed as
  11 and the blend step (task 0560) as 12 first, as their designs say whoever lands later renumbers. The step is otherwise as §7:
  animated GIF/APNG v10 assets gain `info.animated` and their clips `source.loopLen`.
- The main menu model has no submenus, so *Edit → Add shape* is four flat entries (Rectangle,
  Ellipse, Arrow, Line). The timeline has a real *Shape ▾* dropdown next to *Text*.
- *Add sticker…* lives in the media bin's `+ ▾` menu, the media item's context menu and *File*; it
  reuses `importPathsForPlacement` (the normal import job, `waitForJob`) and then
  `addMediaClips(ids, { kind: "overlay", at: playhead })`.
- The UI builds a new shape's `ShapeStyle` itself (`shapeStyle.ts`, mirroring
  `ShapeKind::default_size` and `ShapeStyle::new`) because `NewClipSource::Shape` takes a full style.
- `Animated` clips are excluded from Speed/Reverse both in `retime.ts` (`isRetimable`) and in the
  inspector (`sections.ts`).
- Golden frames (`tests/golden/`): `sticker_alpha`, `sticker_loop`, `shape_rect`, `shape_ellipse`,
  `shape_arrow`, `shape_line_rotated`, `shape_alpha_overlay`. `animated.gif` is now a pulsing disc
  on a transparent background, so `sticker_alpha` also proves the straight-alpha path.
- `scripts/generate-testmedia.ps1` generates `sticker-animated-gif-3s.gif`,
  `sticker-animated-apng-3s.png` and `sticker-animated-webp-3s.webp` (480 × 480, 12 fps, 3 s, alpha)
  for the manual and e2e checks.
- `e2e/specs/13-stickers-shapes.spec.ts` covers §9: *Add sticker* with the generated GIF and WebP,
  a stretched clip whose frames at `t` and `t + loop_len` match, save/reload, each shape kind from
  the timeline menu, the stroke toggle and a typed width with undo/redo, and a 720p H.264 export
  whose first frame holds the shapes. `window.__cutframeE2E` needed no change: the spec reads the
  existing snapshot, timeline geometry and dialog queue, plus the new `media-animated`,
  `inspector-shape-*-switch` test ids.

## Risks

- **`image-webp` behaviour.** Verified against 0.2.5 source: `read_frame` composites the canvas
  itself (disposal, blend, background colour) and returns milliseconds; with `has_alpha() == false`
  it writes RGB, which §5.2 expands to RGBA. The one surprise to pin down in task 3 is the exact
  byte count (`output_buffer_size` vs the allocated buffer): the golden of the first frame catches a
  wrong stride or a missing alpha expansion before the rest is built.
- **A second decoder path.** ADR-0012 records it as temporary until FFmpeg 9 and `rsmpeg` 9 make the
  FFmpeg path possible; the probe flag and `webp.rs` are the whole surface to delete then.
- **Loop seeks.** A very short loop (a 250 ms animation dragged to 10 minutes) seeks 2400 times per
  playback; the readers already seek per loop from a sticky position, and the preview tolerates one
  stale frame. If it shows, the remedy is a looping reader mode, not a model change.
- **Shape raster cost at 4K.** The 4096 px side and the shared 256 MB budget cap it; a full-canvas
  shape at 4K is one entry. If playback misses, raster at the render size (the scale bucket already
  does this) — no model change.
