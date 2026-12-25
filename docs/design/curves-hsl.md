# Design: HSL and curves

- **Status:** Implemented (task 0760).
- **Date:** 2026-12-24
- **Features:** F3.25 (HSL), F3.26 (curves).
- **Builds on:** ADR-0008 (effects as data), `effects.md` (packages, "Task 0540 decisions" for
  `adjust`), ADR-0006 (gestures). The working values are those of `render-graph.md` §5.1:
  display-referred R'G'B' in `Rgba16Float`.

## 1. Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Where the values live | New parameters of the `adjust` package | Packages `hsl` and `curves` of their own: a second and third "one per clip" kind, an order between them that the user would have to understand, and separate presets, "apply to all" and adjustment layers. In `adjust` all of that works without new code |
| Curve value | A new parameter type `curve`: a list of points, evaluated by Rust | 16 `point` parameters per curve (no variable count); a baked table in the project (not editable) |
| Interpolation | Monotone cubic (PCHIP) through every point | Natural or Catmull-Rom splines (overshoot: a lifted midpoint darkens its neighbours); linear (visible kinks) |
| Curve in the shader | A 256-sample `R32Float` table per curve, read with `textureLoad` and interpolated in the shader | Evaluating points per pixel (up to 16 segments, eight curves); the linear sampler (about 8 bits of weight, different per GPU: banding on 10-bit sources) |
| HSL ranges | Eight fixed bands with smooth overlap | Movable ranges (the hue curves cover that) |
| Keyframes | HSL sliders yes, curves no | Keyframed curves: points appear and vanish between keyframes, so there is no clear in-between |

## 2. What the user gets

Inspector → Adjust has two more groups, closed at first:

- **HSL:** eight colours (red, orange, yellow, green, aqua, blue, purple, magenta), each with hue,
  saturation and lightness.
- **Curves:** RGB (master), R, G, B, and four that change colour: hue vs hue, hue vs saturation, hue
  vs lightness, brightness vs saturation.

Reset, the eye, presets, "Apply to all", adjustment layers, compare and the AI connector's
`apply_effect` treat them like the other adjustments.

## 3. The `curve` parameter

```jsonc
{ "id": "curveMaster", "type": "curve", "domain": "tone", "name": { "en": "Master curve" } }
```

- `domain`: `tone` (input level to output level, neutral = the diagonal), `hue` (hue to a change,
  neutral = 0.5, cyclic) or `luma` (brightness to a change, neutral = 0.5). A curve has no `default`
  in the manifest: it always starts neutral.
- **Value** (`ParamValue::Curve`): points `{ "x", "y" }` in the unit square, sorted by `x`, at least
  0.01 apart (across the wrap too for `hue`), at most 16; at least 2, or 1 for `hue`. An empty list is
  the neutral curve and the default, so a neutral curve is not stored.
- Beyond its first and last point a curve is flat; a `hue` curve wraps.
- `app_core::effects::curve` checks and evaluates curves. The UI draws them with its own copy of the
  function (`ui/src/features/looks/curve.ts`), because a round trip per drawn line would lag behind
  the pointer; `crates/app-core/tests/fixtures/curve-samples.json` tests both.

`MAX_PARAMS` went from 32 to 64: `adjust` has 49. The 256-byte uniform slot is still the real limit.

## 4. Project file

Schema 22. The new values sit in `EffectInstance.params`, so the migration only raises the number; an
older app then says the file is too new instead of failing on a list where it expects a number. The
`adjust` package stays at version 1: every new parameter is neutral by default (ADR-0008 §5).

## 5. Rendering

`fx::pack_curves` bakes the curves that are not neutral into one table per instance
(`EffectPass::curves`), 256 `f32` changes per row. In `Params` a curve is a `u32` handle: 0 = neutral,
else its row + 1. The runner keeps the last 16 tables on the GPU, so a frame without a curve edit
uploads nothing. Shaders of any package call `fx_curve(params.someCurve, x)`, which returns the change
at `x` (output minus input for `tone`, -1..1 for the others) and 0 for a neutral curve.

Order in `adjust`: LUT, white balance, exposure, levels, highlights and shadows, contrast, brightness,
saturation, vibrance, **curves**, **HSL and colour curves**, clarity, sharpen, fade, vignette, grain.

- **Curves:** the master curve on each channel, then the channel's own curve.
- **HSL and colour curves,** in one step from the pixel's hue `h`, chroma `c` (max - min) and luma:
  - turn the hue by `hue slider x 30°` + `hue-vs-hue x 60°`, keeping chroma and luma;
  - multiply the distance from luma by `(1 + slider)(1 + hue-vs-sat)(1 + luma-vs-sat)`;
  - add `(slider + hue-vs-lightness) x 0.5 c` to all channels.

  The slider values at `h` are a smoothstep blend of the two nearest bands (centres 0, 30, 60, 120,
  180, 240, 270, 300 degrees), so they always add up to one full weight. Every change scales with
  chroma, so greys do not change and noise in near-greys is not amplified.

`app_core::adjust` holds the same maths (`hue`, `hsl_at`, `shift_colour`) as the oracle of the GPU
tests. Nothing in the package quantises or dithers; the output passes do that once.

## 6. UI

`PointGraph` is the draggable-point graph that the speed-curve editor had, now shared by both editors:
drag, double-click to add or remove, arrows (Shift: fine), Home / End, Delete. A drag is one gesture
and one undo step. A neutral hue curve shows six points, one per main colour, so pulling one changes
that colour only. A drag of a hue or luma point snaps to "no change".

## 7. Tests

- `app-core`: curve validity, no overshoot (property test), the shared samples, manifest rules, hue
  and band maths, the schema 22 fixture.
- `engine`: the shader against `app_core` on flat colours, more curve tables in one frame than the
  runner keeps, golden frames (`tests/golden/grading/`).
- UI: Vitest for the point maths and both groups. E2E: `25-curves-hsl`.
