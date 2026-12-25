# ADR-0014: Colour pipeline: working space, precision and output dither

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
transitions, compounds, blurs and the canvas are `Rgba16Float`. Two gaps are left.

**LUTs were read with 8 bits.** `fx_lut` used the hardware's trilinear filter, whose weights have
only 8 fractional bits. `adjust` reads a LUT for every pixel (a 2 x 2 x 2 identity when there is
none), so any adjusted 10-bit clip was cut to about 256 levels. WARP showed it in CI; the Linux
software adapter filters more precisely and did not.

**The last step rounds.** The canvas becomes 8-bit in two places, the present/offline pass (`present.wgsl`) and the
export pass (`nv12.wgsl`), and both round to the nearest code. A smooth 10-bit or tone-mapped
gradient, or one a curve has stretched, turns into visible steps there, however precise the graph
before it was.

## Decision

1. **The working space stays as built and is now a contract.** Between the source convert and the
   output passes every pixel is `Rgba16Float`, premultiplied, Rec.709 primaries, display-referred
   R'G'B' (BT.1886), nominally `0..=1`. No pass between them may use a lower-precision target, and
   no effect may quantise or dither. Effects un-premultiply, work on display-referred values, and go
   through `fx_to_linear` / `fx_to_display` only for operations that need linear light.
   Tables (LUTs, curves) are read with `textureLoad` and interpolated in `f32`, never with a linear
   sampler: `fx_lut` now does this.
2. **Dither once, at the step to 8 bits.** Both output passes add a fixed 8 x 8 ordered (Bayer)
   offset before rounding: `code = floor(v + 0.5 + d)`.
   - `d = 0.75 * ((b + 0.5) / 64 - 0.5)` code values, `b` the Bayer index at the target pixel, so
     `|d| <= 0.369`.
   - The factor 0.75 leaves a dead zone of 0.13 code around each code value, wider than the error of
     an 8-bit value stored in `Rgba16Float` (0.0625 code when the GPU rounds, 0.125 when it truncates,
     which Direct3D allows). **A value that is an
     8-bit code stays that code**: an unedited 8-bit SDR clip is written as it was, without noise.
   - R', G' and B' share one offset (the dither is neutral). In NV12, Cb uses `d` at the chroma
     pixel and Cr uses `-d`.
   - The pattern depends on the pixel position only, not on the frame: it is deterministic, equal
     in preview and export, and static, so inter-frame codecs need not code it anew each frame.
   - A 10-bit preview surface (`Rgb10a2Unorm`, chosen only when no 8-bit format exists) uses the
     same rule with 1/1023 steps.
3. **The Tier 1 HDR operator stays** (BT.2390 to 203 nits, BT.2020 to BT.709 with a per-channel
   clip). HDR sources gain from the dither like every other 10-bit source. See "Rationale" for the
   alternative that was tried.
4. **CPU and GPU stay in step.** `engine::color::dither_offset` is the reference of the dither,
   `reference_nv12` includes it, and the parity tests hold the shaders to them. HDR posters are not
   dithered (small JPEGs).

## Rationale

`Rgba16Float` has 1024 steps between 0.5 and 1 and more below, so it resolves 10-bit code values.
Dithering is what carries that precision through an 8-bit delivery format.

**Gamut mapping, tried and not adopted.** The per-channel clip has a measurable weakness in bright
saturated colours. In OKLab, on eight P3 colours at 50 to 800 nits (1000-nit source):

| Mapping | Largest hue error | Skin at 800 nits | Red lightness, 203 to 800 nits |
|---|---|---|---|
| Per-channel clip (kept) | 11.4° | +11.4° | 0.635 to 0.639 (flat) |
| Desaturate at constant luminance | 9.8° | −2.8° | 0.649 to 0.723 |
| Mean of both | 6.3° | +5.1° | 0.642 to 0.684 |

Up to reference white (203 nits), where most of a phone picture lies, the clip is at most 4.6° off
(green) and exact on skin. The mean of both was implemented and rendered: it turned the saturated
red and yellow of the HLG test pattern pink and cream. That is a change of look for a gain in
highlights only, so it needs real phone footage to judge. Revisit it if real clips show flat or
shifted highlights in saturated colours.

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

- The `adjust` golden references held the 8-bit LUT sampling (on average 0.4 code too dark) and were
  recorded again on the Linux software adapter, whose numbers match WARP here. The HDR, transition and
  other references that moved by the dither were recorded again on WARP.
- 8-bit output of values between two codes differs by at most one code from plain rounding. Golden
  frames allow it; tests that compare such colours exactly need a tolerance of 1.
- **How much of the dither an export keeps depends on the encoder.** Share of 8x8 tiles that still
  hold the pattern, measured on a still 1080p grey ramp at Recommended quality (RTX 3070 Ti, Iris Xe,
  2026-12-25):

  | Encoder | H.264 | HEVC |
  |---|---|---|
  | NVENC | 97.8% | 97.3% |
  | Quick Sync | 97.8% | 97.1% |
  | Media Foundation, hardware | 39.7% | 89.3% |
  | Media Foundation, software | 0% | - |
  | OpenH264 | 0% | - |

  AMF was not measured. Where the pattern is smoothed away, the file has the same one-code bands as
  without it. What always survives is the 10-bit precision before the output: a graded 10-bit ramp
  has one-code steps where an 8-bit one jumps by three. Files without any bands on every encoder
  need 10-bit delivery (see the rejected options).
- **Preview proxies and render-cache segments are 8-bit H.264** (performance.md). Strong curves on a
  proxy of a 10-bit clip can band in the preview only; export reads the originals.
- The HDR look was not judged on real phone footage in this task (synthetic fixtures only).
