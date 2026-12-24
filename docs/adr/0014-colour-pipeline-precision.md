# ADR-0014: Colour pipeline: working space, precision, dithering and HDR gamut mapping

- **Status:** Accepted
- **Date:** 2026-12-24
- **Design:** `docs/design/render-graph.md` §5 (working space, source convert), `docs/design/export.md`
  §4.3 (NV12 pass)
- **Tasks:** 0750; relied on by 0760 (curves, HSL)

## Context

Task 0750 asks for a defined working colour space and bit depth, so that curves and HSL (0760) can
stretch a 10-bit source without banding, and allows a refinement of the HDR to SDR tone map if the
Tier 1 operator falls short. Delivery stays SDR Rec.709, 8-bit 4:2:0 (F3.32 and F3.33 are `n/a`).

An audit of the code on 2026-12-24 found most of the pipeline already in place since task 0320:
10-bit planes reach the convert shader untruncated, and the converted source, every effect pass,
transitions, compounds, blurs and the canvas are `Rgba16Float`. Two gaps are left:

1. **The last step rounds.** The canvas becomes 8-bit in two places, the present/offline pass
   (`present.wgsl`) and the export pass (`nv12.wgsl`), and both round to the nearest code. A smooth
   10-bit or tone-mapped gradient, or one a curve has stretched, turns into visible steps there,
   however precise the graph before it was.
2. **The HDR gamut step clips each channel.** After the BT.2390 curve, BT.2020 light is converted
   to BT.709 and every channel is clipped to 0..=1 on its own. Bright saturated colours lose their
   gradation (a P3 red keeps the same lightness from 203 to 800 nits) and shift in hue (a bright
   skin tone turns 11 degrees towards yellow at 800 nits).

## Decision

1. **The working space stays as built and is now a contract.** Between the source convert and the
   output passes every pixel is `Rgba16Float`, premultiplied, Rec.709 primaries, display-referred
   R'G'B' (BT.1886), nominally `0..=1`. No pass between them may use a lower-precision target, and
   no effect may quantise or dither. Effects un-premultiply, work on display-referred values, and go
   through `fx_to_linear` / `fx_to_display` only for operations that need linear light.
2. **Dither once, at the step to 8 bits.** Both output passes add a fixed 8 x 8 ordered (Bayer)
   offset before rounding: `code = floor(v + 0.5 + d)`.
   - `d = 0.875 * ((b + 0.5) / 64 - 0.5)` code values, `b` the Bayer index at the target pixel, so
     `|d| <= 0.431`.
   - The factor 0.875 leaves a dead zone of 0.069 code around each code value, wider than the
     `Rgba16Float` rounding error (at most 0.0625 code at 8 bits). **A value that is an 8-bit code
     stays that code**: an unedited 8-bit SDR clip is written as it was, without noise.
   - R', G' and B' share one offset (the dither is neutral). In NV12, Cb uses `d` at the chroma
     pixel and Cr uses `-d`.
   - The pattern depends on the pixel position only, not on the frame: it is deterministic, equal
     in preview and export, and static, so inter-frame codecs need not code it anew each frame.
   - A 10-bit preview surface (`Rgb10a2Unorm`, chosen only when no 8-bit format exists) uses the
     same rule with 1/1023 steps.
3. **HDR gamut mapping: halfway between clipping and desaturating.** For the HDR paths only, a
   linear BT.709 colour with a channel outside `0..=1` becomes the mean of (a) the per-channel clip
   and (b) the colour moved towards the grey of its own luminance until it fits. Colours inside the
   gamut are not touched. The BT.2390 curve, its 203-nit target and the source-peak rule stay.
4. **CPU and GPU stay in step.** `engine::color` holds the reference of the gamut mapping and of the
   dither offset; `reference_nv12` includes the dither; the parity tests hold the shaders to them.
   HDR posters use the same tone map but are not dithered (small JPEGs).

## Rationale

`Rgba16Float` has 1024 steps between 0.5 and 1 and more below, so it resolves 10-bit code values.
Dithering is what carries that precision through an 8-bit delivery format.

Gamut mapping, measured in OKLab on eight P3 colours at 50 to 800 nits (1000-nit source; hue error
against the unclipped colour; lightness from 203 to 800 nits):

| Mapping | Largest hue error | Skin at 800 nits | Red lightness |
|---|---|---|---|
| Per-channel clip (before) | 11.4° | +11.4° | 0.635 to 0.639 (flat) |
| Desaturate at constant luminance | 9.8° | −2.8° | 0.649 to 0.723 |
| **Mean of both** | **6.3°** | +5.1° | 0.642 to 0.684 |

Rejected options:

- **Linear-light compositing.** Changes every dissolve, blend mode, text edge and saved project, for
  a look users of consumer editors do not expect. It does not affect banding.
- **`Rgba32Float`.** Twice the bandwidth, not filterable everywhere, no visible gain.
- **A wider or scene-referred working space** (BT.2020, ACES). Only pays off for HDR or wide-gamut
  delivery, which is out of scope, and would redefine every existing filter.
- **10-bit export (HEVC Main 10).** The right fix for banding in files, but a delivery format with
  its own encoder matrix and player problems, and YouTube re-encodes SDR to 8 bits. Can be added
  later without touching the graph.
- **Blue-noise or per-frame dither.** Blue noise needs a texture asset; temporal noise costs bitrate
  and breaks "the pixels depend only on the snapshot and the frame".
- **Full ±0.5 amplitude.** Ideal for a gradient, but `f16` rounding would then put noise on
  untouched 8-bit footage.
- **Another tone curve** (BT.2446, Hable, per-scene peaks). No measured defect in the BT.2390 curve;
  the reasons of render-graph.md stand.

## Consequences and risks

- 8-bit output of values between two codes differs by at most one code from plain rounding. Golden
  frames allow it; tests that compare such colours exactly need a tolerance of 1.
- **Encoders may remove the dither.** A lossy encoder at a low bitrate quantises one-code noise away
  and some banding returns in the file. Stills and the preview are not affected.
- **Preview proxies and render-cache segments are 8-bit H.264** (performance.md). Strong curves on a
  proxy of a 10-bit clip can band in the preview only; export reads the originals.
- The gamut mapping changes the look of bright saturated HDR colours, slightly paler than before,
  also in existing projects. It was chosen from the numbers above; it still needs a look at real
  phone footage.
