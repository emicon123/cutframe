# Design: compositing (blend modes, masks, chroma key, alpha, split screen, canvas presets, guides)

- **Status:** Implemented by task 0560. After implementation this file is a record, not a spec.
- **Date:** 2026-12-10
- **Features:** F2.62-F2.71.
- **Builds on:** `render-graph.md` §4 (layer pass; §4.4 said blend modes slot in here),
  `effects.md` (packages, `EffectInstance`, keyframed parameters, inspector widgets),
  `preview-manipulation.md` (layout, engine-drawn overlay, UI drag math), ADR-0006 (gestures).
- **ADR:** none. No `CLAUDE.md` rule changes: masks and chroma key are effect packages (rule 5),
  blend modes are a layer property set by an undoable command (rule 1), the colour picker reads
  one pixel back through a command (no frames over IPC, rule 2).

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Blend modes | `VisualProps.blend: BlendMode` (13 modes, default `normal`, not animatable), set with `SetClipProperty(Blend)`. `normal` keeps the hardware premultiplied-over draw. Any other mode draws the layer into a transparent render-sized texture, copies the canvas so far and runs one full-screen blend pass (W3C Compositing Level 1 formulas on un-premultiplied colour) back into the canvas | Hardware blend states only (only add, multiply-like, darken, lighten are expressible; overlay, soft light, burn, dodge need the backdrop); a blend effect package (an effect has no access to the canvas below the layer) |
| Masks | A hidden `effect` package `mask` (`single`: one per clip): shape, centre, size, rotation, roundness, feather, invert as ordinary parameters. It runs in source space at the end of the stack, so it moves, scales and rotates with the clip, and every parameter is keyframable with no new keyframe code | A `VisualProps.mask` field (a second keyframe target type, a second render path, a schema migration) |
| Chroma key | A hidden `effect` package `chroma-key` (`single`), inserted first in the stack: key colour, intensity, edge softness, spill suppression, in Y'CbCr chroma distance | Canvas-space keying (would key the layers below too) |
| One per clip | New optional manifest flag `"single": true`: `addEffect` replaces an existing instance of the same package | Hard-coded ids in the IPC handler |
| Colour picker | `pickPreviewColor(clip, point)` renders the current frame of that clip alone with its effect stack left out (the `OfflineRenderer`, small size) and returns the colour at a canvas point. The UI arms the picker, the next press on the preview picks | Reading the preview canvas (the key is already applied there, so the picked colour would be transparent) |
| Mask handles | Drawn by the engine (overlay pass) for the mask the inspector is editing: the shape outline, a centre handle (move), width and height handles (the middles of the mask box's right and bottom edges, each one parameter, so each drag is one `setEffectParam` gesture) and a rotation handle. Their window positions and the source-UV-to-window mapping are published in the preview layout, and the UI does the drag math there (view math, as for the transform handles) | A DOM layer (impossible, ADR-0005 rule 4); engine-side drags (design `preview-manipulation.md`) |
| Video with alpha | A stream whose pixel format has alpha converts with straight alpha like an image. VP9 in WebM with `alpha_mode=1` decodes with `libvpx-vp9` when the FFmpeg build has it (the Windows build does), in software | Ignoring alpha in video (the old rule) |
| Split screen | `ApplySplitLayout { clips, layout }`: one undo step that sets position, scale, crop and fit of 2-4 clips so that each fills one cell of the layout, cropped centre to the cell's aspect | A layout object in the model (YAGNI: after applying, the clips are ordinary clips the user can tweak) |
| Canvas presets | More presets in Project settings: 16:9, 9:16, 1:1, 4:3, 3:4, 4:5, 21:9, 2.35:1, custom | A ratio picker independent of the resolution (the size is the real setting) |
| Preview guides | UI toggles (safe areas, rule of thirds, centre lines, a generic vertical-video UI overlay) sent with the existing `setPreviewOverlay`; drawn by the engine overlay pass, never in export. The choice is a preference | Guides drawn in the composite (would end up in export) |

## 1. Blend modes

`BlendMode`: `normal`, `darken`, `multiply`, `colorBurn`, `lighten`, `screen`, `colorDodge`,
`add`, `overlay`, `softLight`, `hardLight`, `difference`, `exclusion`. Stored on `VisualProps`
(omitted from JSON when `normal`; schema v12, no migration step needed beyond the version bump).
`PropertyKey::Blend` resets it.

`LayerPlan.blend` carries it. Adjustment layers, the background and transition sides are always
normal; a transition's result uses side A's blend.

The compositor splits the layer passes at every non-normal layer (like an adjustment layer):

1. finish the open canvas pass;
2. draw the layer with the normal layer pipeline into a cleared transparent render-sized
   texture `L`;
3. copy the canvas into `B` (backdrop);
4. draw a full-screen triangle into the canvas, blending disabled, with
   `blend.wgsl`: for premultiplied `Cs, as` (from `L`) and `Cb, ab` (from `B`), with `cs`, `cb`
   the un-premultiplied colours and `f` the separable blend function,
   `rgb = (1 - ab) Cs + (1 - as) Cb + as ab f(cb, cs)`, `a = as + ab (1 - as)`. `add` is
   `min(Cs + Cb, 1)` with the same alpha.

Golden frames: one per mode, a fixed gradient layer over a fixed backdrop.

## 2. Masks (`effects/mask`)

| Param | Type | Range / default | Meaning |
|---|---|---|---|
| `shape` | choice | `linear`, `mirror`, `circle`, `rectangle`, `heart`, `star`; `circle` | |
| `center` | point | (0.5, 0.5) | input UV |
| `width`, `height` | float | 0.01..4, 0.6 / 0.6 | input heights; `mirror` uses `height` as the band width; `linear` ignores both |
| `rotation` | float (degrees, angle) | -360..360, 0 | clockwise |
| `roundness` | float | 0..1, 0 | rectangle corner radius, fraction of the shorter half side |
| `feather` | float | 0..0.5, 0.02 | edge width, input heights |
| `invert` | bool | false | |

The shader computes a signed distance in input heights in the mask's rotated frame (circle and
rectangle as ellipse / rounded box of the given size, star and heart scaled by `height`, linear =
half plane below the line through the centre, mirror = band) and multiplies the premultiplied
input by `1 - smoothstep(-f/2, f/2, d)` (inverted on `invert`). `mix` is the mask strength.

Golden frames: one per shape plus feather and invert.

## 3. Chroma key (`effects/chroma-key`)

| Param | Type | Range / default |
|---|---|---|
| `key` | color | `#00ff00ff` |
| `intensity` | float | 0..1, 0.35: chroma distance below which the pixel is removed |
| `edge` | float | 0..1, 0.1: width of the soft edge above that distance |
| `spill` | float | 0..1, 0.5: how much of the key's hue is removed from what remains |

In BT.709 Y'CbCr: `d = |CbCr(pixel) - CbCr(key)|` (scaled so the six primaries are about 1
apart), `alpha = smoothstep(t, t + e, d)` with `t = 0.5 intensity`, `e = 0.5 edge + 1e-3`.
Spill: the chroma component along the key's chroma direction is reduced by
`spill * max(dot - 0, 0)` of its excess over the neutral axis, luma kept. Output premultiplied.

## 4. Colour picker

`pickPreviewColor(clip: ClipId, point: {x, y} canvas pixels) -> Rgba8`: clones the project,
leaves only that clip visible (other clips removed, background transparent black), clears the
clip's effect stack, renders the frame at the playhead with the export renderer at a size whose
long side is at most 960 px, and reads the pixel at the scaled point. `invalidEdit` when the clip
has no picture at the playhead.

## 5. Mask handles

`setPreviewOverlay` gains `mask: { clip, instance } | null`: the enabled mask of the one selected
clip that draws (its linked audio aside); the handles show while that clip is the handle clip. The layout gains `mask: LayoutMask | null`:

```ts
type LayoutMask = {
  instance: EffectInstanceId;
  // Window pixels of input UV (0,0), and the window vectors of +1 u and +1 v.
  origin: Point; u: Point; v: Point;
  center: Point; width: Point | null; height: Point | null; rotate: Point;   // handle positions
};
```

The engine computes it from the handle clip's layer (`transform`, `crop`: the unit quad shows the
UV rectangle of the crop, so UV (0,0) is extrapolated) and the instance's evaluated parameters,
and draws the outline (polyline of the shape) plus the centre, width, height and rotation handles. The UI hit-tests the handles
and, with the inverse of `origin/u/v`, turns a drag into `center`, `width`/`height` or `rotation`
parameter values in one gesture (`setEffectParam`). Effects with `pad` before the mask shift the
mapping slightly; the mask runs last so this only happens when a padded effect is added after it.

## 6. Split screen

Layouts (cells as canvas fractions `x, y, w, h`):

| Layout | Cells |
|---|---|
| `sideBySide` | (0, 0, ½, 1), (½, 0, ½, 1) |
| `topBottom` | (0, 0, 1, ½), (0, ½, 1, ½) |
| `threeColumns` | thirds of the width |
| `oneTwo` | (0, 0, ½, 1), (½, 0, ½, ½), (½, ½, ½, ½) |
| `grid` | 2 x 2 quarters |

The clips are taken bottom track first (the main track's clip gets the first cell). Each clip
must have a picture (media, freeze frame or colour) and the count must match the layout. Per
clip: fit `fit`, rotation 0, crop centred to the cell's pixel aspect (media; colour clips ignore
crop), scale so the cropped picture covers the cell exactly, position at the cell centre. Keyframes
on position, scale, rotation and crop are replaced by the static values. One history entry,
`applySplitLayout`.

## 7. Preview guides

`PreviewOverlay.guides_shown: { safeAreas, thirds, center, socialUi }` (all false by default),
remembered as a per-user UI preference in `localStorage` (`preview.guides.v1`, like preview quality). Drawn in window pixels over the canvas rectangle,
semi-transparent white with the dark halo:

- safe areas: action safe 93 % and title safe 90 % rectangles (EBU R 95), centred;
- thirds: two vertical and two horizontal lines at 1/3 and 2/3;
- centre: a vertical and a horizontal line through the centre;
- vertical-video UI: generic shaded blocks where short-video apps put their controls (a column of
  five circles on the right at 75 % down, a caption band at the bottom 15 %, a top bar 8 %). No
  logos or app names.
