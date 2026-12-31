# ADR-0019: Local video upscaling (a compact 2x model on our own wgpu compute runtime)

- **Status:** Accepted (2026-12-31). The owner did not want a model with an unverified licence chain, so the milder `multijpg_ldl` ships
- **Date:** 2026-12-30
- **Design:** `docs/design/video-upscaling.md`
- **Tasks:** 0980 (F4.05); extends ADR-0013 §2 (embedded model) and ADR-0016 (generated pixels are project media)

## Context

F4.05 makes low-resolution clips (360p to 1080p) look cleaner, locally and offline. The task asks for a model with a
permissive licence, a runtime, limits for memory and time, and a place for the result, the same in preview and export.

The work is large: the chosen network has 600,652 weights and applies nearly all of them at every input pixel, so about
138 GMAC for a 640 x 360 frame and 553 GMAC for 1280 x 720 (calculated).

## Decision

1. **Model: SRVGGNetCompact, 2x** (64 features, 16 body convolutions of 3 x 3, PReLU, pixel shuffle, plus the input
   enlarged by nearest neighbour), trained by Philip Hofmann. The spike compares two files and **one** is used:

   | File | Hugging Face repository and commit | Bytes | SHA-256 |
   |---|---|---|---|
   | `2xNomosUni_compact_otf_medium.safetensors` (JPEG, noise, blur) | `Phips/2xNomosUni_compact_otf_medium` `3241c877a6e09036f9e466c840822bb066f11c44` | 2,406,816 | `4082ee58d31c565e5790984cede8f896873de30db15f4418caab6b7a411fd537` |
   | `2xNomosUni_compact_multijpg_ldl.safetensors` (JPEG, milder; **chosen**) | `Phips/2xNomosUni_compact_multijpg_ldl` `65a50da3ae0ca7dc89cbea49d913b510405483ee` | 2,406,816 | `dec25af2672783ce2214c38d6a70caf8c3d8a640d6f4d87b543b264cafd74110` |

   Both model cards say CC BY 4.0. Both files were downloaded on 2026-12-30 with the owner's consent. `multijpg_ldl` is the one in the app: the
   licence of its base is known (see "Consequences"). The picture of `otf_medium` is clearly better, the gain of `multijpg_ldl` is modest.
2. **Embedded, not downloaded by the app.** The chosen file is converted once to 16-bit floats (about 1.2 MB) and committed
   to `crates/engine/models/upscale/` with the licence text and a `SOURCE.md` (author, link, commit, SHA-256 of both
   files, "converted to 16-bit floats"). The credits name the author, the licence and the change.
3. **Runtime: our own wgpu compute code** in `crates/engine` (`upscale`), for this one architecture. The arithmetic is
   `f32`; weights and intermediate values are stored as packed 16-bit floats (`unpack2x16float`). `SHADER_F16` is not
   used: on D3D12 wgpu needs shader model 6.2 for it, which needs the DXC compiler, and Cutframe ships none.
4. **Hardware GPU only.** Without one the job ends `unavailable`. Software rendering (WARP) is for tests.
5. **2x only,** output at most 3840 pixels on the long side. 4x is left out of the first version.
6. **The result is project media:** a full-size H.264 copy of the worked-on range, beside the project like the patches of
   ADR-0016. The render graph converts it *in place of* the source frame. The clip keeps its original media.
7. **A detail filter over time runs after the network** (design §4.4): the result is a smooth enlargement of the input plus 0.7 of the detail the
   network adds, without its low-frequency part, averaged with the frames before where the input does not change. No motion search.
8. **Making it is a background job** that waits for playback and export; showing the original or the result is an undoable edit.

## Backend spike (before the steps that depend on it)

Measured on 2026-12-30 where a result is given, on the dev PC (RTX 3070 Ti Laptop, Iris Xe,
i7-12700H, release build; `CUTFRAME_GPU=integrated` for the second GPU). S1 needs no model file.

| # | Question | Pass | Otherwise | Result |
|---|---|---|---|---|
| S1 | GPU code against the CPU reference, synthetic weights, on WARP and both GPUs | largest difference 1/255 | find the bug; no fallback | **Pass.** Largest difference 0.20 of a step of 1/255 on WARP (small network), the RTX and Iris Xe (full size) |
| S2 | Does the chosen file load (names, shapes, count) and match the CPU reference on one 64 x 64 picture? | as S1 | the other file | **Pass** for both, the same on WARP, the RTX and Iris Xe: `otf_medium` 0.50, `multijpg_ldl` 0.43 of a step. First 1.56 and 1.15, because `pack2x16float` cuts off instead of rounding on D3D12; the shader now rounds |
| S3 | Speed of decode, network and encode together, RTX | 640 x 360: 6 frames/s; 1280 x 720: 1.5 frames/s | tune tile and workgroup; below half: back to the architect | **Pass from a cool start** (69 to 71 °C), whole job with its start-up, 9 to 25 frames: 7.10 and 1.69 frames/s. **Not sustained on this laptop:** at 85 °C the GPU slows down from heat (`clocks_event_reasons` 0x20, 210 to 1,290 MHz at 98 to 100 % load), and a run from 77 °C gave 2.23 frames/s at 640 x 360, below the half line. 75 frames from 80 °C ran at 210 MHz throughout, at about 1.1 frames/s (worked out from the GPU memory log) |
| S4 | The same on Iris Xe | 640 x 360: 0.5 frames/s; 1280 x 720: 0.12 frames/s | offer it on discrete GPUs only | **Pass**, whole job: 1.84 and 0.52 frames/s; steady: 2.00 frames/s at 640 x 360 over 45 s. On this laptop that is faster than the RTX once it is hot |
| S5 | Longest single submission; preview while the job runs and nothing plays | 50 ms; scrubbing stays usable by eye | smaller bands | Longest submission **passes**: 24.5 ms on the RTX, 20.3 ms on Iris Xe. Preview while the job runs (e2e build, a 640 x 360 clip, RTX): a jump on the ruler showed its frame in 27 to 53 ms, three tries |
| S6 | GPU memory of the job; process memory | 400 MB; 500 MB | smaller tiles | GPU memory **passes**: 256 MB reserved, all of the job. Process memory: not measured |
| S7 | Quality against bicubic: 1080p test clips made half as large and compressed (H.264, low bitrate) | by eye clearly cleaner on 4 of 5 clips, and PSNR at most 0.5 dB below bicubic | the other file; then stop | By eye **pass**: clearly cleaner on 5 of 5. PSNR **misses on 1 of 5**: 23381 is 1.55 dB below bicubic, the other four +0.04 to -0.48. The reason: perceptual networks trade PSNR for sharpness. `multijpg_ldl` passes the line everywhere (+0.24 to +0.45 dB), but its gain is modest |
| S8 | Flicker: mean change between frames in still areas, output against the enlarged input | at most 1.2 times the input's | the other file; then a temporal filter (new design) | **Pass** with the detail filter: at most 1.16 times (`multijpg_ldl` 1.07). Without it both failed, 1.28 to 1.81 and 1.19 to 1.31 |
| S9 | Colour: difference of the mean of each channel, output made small against input | at most 1/255 | add the low-frequency difference back | **Pass** with the detail filter: at most 0.06 of a step. Without it up to 2.9 steps darker |
| S10 | H.264 at the design's bitrate against the network's output | at least 42 dB PSNR | higher bitrate | **Pass:** 50.2 dB at 1280 x 720, 52.3 dB at 2560 x 1440 (Y', NVENC) |

PSNR alone does not decide S7: such networks trade it for sharpness.

### Spike outcome

S7 to S9 used 20 frames each of five real clips from the test media (`people/talking-1080p`, all four of `faces/`), made half as
large and encoded with OpenH264 at 400 kb/s (640 x 360) or 700 kb/s (960 x 540). "Still" is an 8 x 8 block of the original that changes by less
than 1.5 steps on average between two frames.

| Clip | PSNR: bicubic / otf / multijpg (dB) | Flicker against bicubic: otf / multijpg | The same with the S9 correction |
|---|---|---|---|
| talking | 32.47 / 30.43 / 32.71 | 1.81 / 1.31 | 1.85 / 1.33 |
| 41813 | 31.55 / 30.75 / 31.88 | 1.28 / 1.19 | 1.32 / 1.21 |
| 42323 | 28.67 / 27.80 / 28.81 | 1.36 / 1.19 | 1.40 / 1.21 |
| 23381 | 33.85 / 30.02 / 34.29 | 1.81 / 1.20 | 1.85 / 1.21 |
| 315 | 32.53 / 31.43 / 32.95 | 1.41 / 1.30 | 1.47 / 1.33 |

That was the first round, without the detail filter. For scale: a mild sharpening of the bicubic picture (`unsharp=5:5:0.5`) gives 1.08 to 1.18 on
the same clips.

**Second round, with the detail filter** (output of the GPU code, the same 20 frames; talking and 23381 were used to tune, the others to
confirm; phone is synthetic test media). Differences from bicubic:

| Clip | PSNR: otf / multijpg (dB) | The same in moving blocks | Flicker: otf / multijpg |
|---|---|---|---|
| talking | -0.48 / +0.38 | -0.45 / +0.48 | 1.16 / 1.07 |
| 23381 | **-1.55** / +0.43 | -2.17 / +0.99 | 1.13 / 1.04 |
| 41813 | -0.09 / +0.24 | -0.21 / +0.25 | 0.99 / 1.00 |
| 42323 | -0.04 / +0.24 | -0.25 / +0.14 | 1.07 / 1.04 |
| 315 | +0.04 / +0.45 | -0.12 / +0.56 | 1.02 / 1.02 |
| phone (synthetic) | +0.44 / +0.82 | +0.68 / +0.66 | 0.97 / 0.90 |

At strength 1.0 `otf_medium` was 0.1 to 3.3 dB below bicubic, with flicker up to 1.27; hence 0.7.

What it makes up: sharper eyelids, ears and hair, and skin lines that were not filmed; print that can hardly be read turns into invented strokes. Single frames
with moving edges showed no ghosts.

**Speed of the network and the filter alone** on the RTX, runs of 3 s from 70 °C, by submissions in flight:

| In flight | 640 x 360 | 1280 x 720 |
|---|---|---|
| 1 | 8.58 frames/s | 1.86 |
| 2 | 10.55 | 2.07 |
| 3 (used) | 11.66 | 2.37 |

One run each. On Iris Xe there was no clear gain (measured while a game was running). The low speeds of the first round were heat, not an idle GPU:
the load was 80 to 100 % throughout.

## Rationale

| Option | Why not |
|---|---|
| `realesr-general-x4v3` (Real-ESRGAN) | Upstream never confirmed that its BSD-3-Clause licence covers the weights (open issues xinntao/Real-ESRGAN #677 and #1016). Twice the work per pixel as well |
| Larger networks (RRDB, transformers) | Many times the work per pixel |
| Video networks with memory of earlier frames | Steadier, but larger, and need motion alignment on the GPU. The detail filter is enough for S8 |
| `tract-onnx` on the CPU (ADR-0013) | Expected to need seconds per frame (estimate, not measured) |
| `ort` with DirectML or CUDA | A native library in both installers (ADR-0013, rejected options) |
| DXC for `SHADER_F16` | A compiler DLL or a large static library for speed we do not know we need. An amendment if S3 fails |
| 4x as two runs | The second run costs four times the first, and works on pixels the first one made up. 2x covers 720p to 1440p and 1080p to 2160p |
| Upscaling while rendering | Far slower than real time |
| A new media file that replaces the clip's source | Tracks, mattes, motion paths and removals belong to the original media and would be lost |
| In the preview cache, as a proxy | Clearing the cache or its size limit would throw away hours of work, and the export needs the file |
| FFV1, as patches | Expected to be gigabytes per minute at this size (estimate) |

## Consequences and risks

- **Heat.** The job keeps the GPU at full load. A thin laptop slows down within seconds and takes several times longer than the numbers above.
- **Licence chain.** The card of `multijpg_ldl` names `2x-Compact-Pretrain` (zarxrax; WTFPL according to OpenModelDB) as its
  base. The card of `otf_medium` names `2xNomosUni_compact_otf_strong`, whose page could not be opened, so that file's base is
  **not verified**, and `otf_medium` is not used. Neither card names a licence for the training pictures (`nomosuni`).
- **A second wgpu device is not a separate D3D12 device.** Microsoft documents D3D12 devices as one per adapter and
  process. If a submission passes Windows' limit (2 s by default) the preview loses its device too. Hence S5.
- wgpu creates its D3D12 queues with normal priority, so the job competes with the preview. It waits while something
  plays, is edited or exported.
- Files are large: about 530 MB per minute for 720p30 to 1440p30 (design §5). They stay on disk after *Remove*, so that undo works.
- One more lossy generation, at a high bitrate (S10).
- The network makes detail up. Faces and small text can come out wrong.
- An older app cannot open projects of schema 28.
- macOS uses the same code on Metal; not tested on a Mac.

Sources: the model cards; [`D3D12CreateDevice`](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-d3d12createdevice);
[TDR registry keys](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/tdr-registry-keys);
[2x-Compact-Pretrain](https://openmodeldb.info/models/2x-Compact-Pretrain); source of `wgpu-types` and `wgpu-hal` 30.0.2.
