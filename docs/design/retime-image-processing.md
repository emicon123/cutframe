# Design: smooth slow motion, frame blending, motion blur and noise reduction

- **Status:** Implemented (task 0780)
- **Date:** 2026-12-26
- **Features:** F3.35 smooth slow motion, F3.36 frame blending, F3.37 motion blur, F3.42 video denoise
- **Builds on:** `clip-speed-audio.md` §4-§5 (speed, `Pace`, reverse readers), `render-graph.md` §4, §6
  (fetch, convert, source cache), `motion-analysis.md` §6 (stabilisation), `performance.md` §4 (render cache)

## 1. Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Where the work happens | On the GPU, while the frame is drawn, in the one compositor that preview and export share | An analysis job that writes an interpolated file: large files, waiting, and a second source of pictures that goes stale with every speed edit |
| What is stored | Three settings per clip (`VisualProps.frame_fx`) | Stored motion fields: hundreds of MB per minute, and they can be made again |
| Motion | Own coarse-to-fine search with Lucas-Kanade steps, both directions, on a grid of at most 512 texels | Hardware optical flow (one GPU vendor, not on macOS); neural interpolation (a model, its licence and an ADR; far from real time on an integrated GPU) |
| Where the motion is not believable | The two frames are mixed there; at a cut the nearer frame is held | Warping anyway (torn pieces are worse than a ghost) |
| Speeding up | Average of the source frames that a project frame covers, at most 4 | Every frame of a 100x clip |
| Motion blur | Along the measured motion of the footage, one gather pass | Drawing many frames in between and averaging them (16 times the work) |
| Noise | The frame, the one before and the one after, aligned by their motion, plus a small neighbourhood | Only spatial (soft pictures); long recursion (seeks would look different from playback) |
| Keyframes | None: the settings hold for the whole clip | Keyframed settings (no use found; speed curves already change the effect over time) |

**Non-goals:** blur of motion made by position and scale keyframes, transitions and titles; frame effects
on a compound as a whole (its clips have their own); deflicker; rolling shutter.

## 2. What the user sees

Inspector section **Motion and noise**, for clips of video files (a freeze frame has only the last row):

1. **Between frames:** *Off / Blend / Smooth*, with one line on what it does. *Smooth* works in slow
   motion; *Blend* both when the clip is slower and when it is faster.
2. **Motion blur** 0-100 %. 25 % is a 180 degree shutter, 100 % two project frames.
3. **Video noise reduction** 0-100 %.

Every change is an ordinary `setClipProperty` (sliders are gestures), so undo, copy and paste of attributes,
reset and several clips at once work as for other properties. Nothing is measured first.

## 3. Model (`app-core`)

`frame_fx.rs`, schema v24:

```rust
pub struct FrameFx { pub interpolation: FrameInterpolation, pub motion_blur: f32, pub denoise: f32 }
pub enum FrameInterpolation { Off, Blend, Flow }
```

`VisualProps.frame_fx` is omitted from JSON when it is the default. Values: `frameInterpolation`,
`motionBlur`, `videoDenoise` (0..=1). Clips that are not video files keep and ignore it.

`frame_sampling(fx, centre, speed, project frame, source frame) -> FrameSampling { time, work: FrameWork }`
says what one project frame takes from the source. `placement::video_sampling` calls it for a clip; the render
plan, the playback scheduler and the placement of stabilised clips all go through it.

| A project frame covers | *Blend* | *Smooth* | Sample time |
|---|---|---|---|
| under 0.95 source frames | mix of two | picture in between | its **start**, so where frames coincide the source frame itself shows |
| about one | the frame | the frame | its centre, as without effects |
| over 1.05 | average | the frame | its centre |

The speed is the effective one: a speed curve changes it from frame to frame, a compound multiplies it.
Stabilisation is interpolated too (`stabilize_map_between`), or the picture in between would jolt.

`FrameWork::neighbours()` is how many source frames before and after are needed: (0,1) to interpolate,
(1,1) for blur, (1,1) or (1,2) with noise reduction, (2,2) for an average.

## 4. Readers

`FrameProvider::video_span(media, time, neighbours, pace, policy) -> FrameSpan { frame, before, after, complete }`.
`video` is the same with (0,0), so playback without effects decodes nothing more.

- **Forward** (`FrameQueue`): the queue keeps the frames before the one shown and counts how many follow. A seek
  lands early enough for the frames before. `KeptReach` keeps the largest reach that lookups asked for lately, because
  two clips can share a reader.
- **Reverse** (`WindowQueue`): a window also decodes the first frames past its end (its `tail`); the frames before
  its first one come from the window below, which is prepared while paused too.
- **Exact** (export) waits for all neighbours that exist. **BestAvailable** (preview) returns the frame with
  `complete = false`; the layer shows its own frame, counts as stale, and is drawn again when they arrive.
- Fast playback that decodes keyframes only, animated stickers and images have no neighbours.
- The scheduler primes with the same neighbours, so the first frame of a clip is as fast as before.

## 5. Pictures (`render/retime.rs`, `shaders/retime.wgsl`)

All frames of a span are converted like any source and cached. Then, per layer and before clip effects,
stabilisation and crop: **noise reduction → picture in between or average → motion blur**. The result takes the
place of the source.

**Motion** between frames A and B, both ways at once (`rgba16float`, in fractions of the picture):

1. Luma pyramid of each frame, down to about 32 texels, with slopes.
2. Coarsest level: search of ±4 texels (an eighth of the picture).
3. Each level: the best of the motion above, four places around, none, and the opposite of the way back; median;
   two Lucas-Kanade steps on 5x5 texels that count unlike and badly fitting texels less; two more medians, which
   follow the edges of the picture.
   Candidates that are nearly as good share the result, here and in the median. Taking the best alone lets the
   rounding of a GPU decide, which gives other pictures on other cards and flickers with noise.
4. One texel says how much of the picture found no motion. Above 60 % it is a cut.

**Picture in between** at phase φ (from the frames' own timestamps, so variable frame rates are right): each pixel follows
the motion of A forward and of B back to the point that arrives there. Each of the two gives a colour
from both frames, or only from its own one where the other frame hides it. They are weighted by how well they
fit; the plain mix has a small weight that grows when much of the picture has no motion.

**Average:** weights are how long each source frame is shown inside the project frame.

**Motion blur:** velocity = motion × shutter / frame gap, at most 12 % of the width. The longest velocity of the tiles
around (a mean in which long ones count far more, so no stray texel decides) gives the direction; 49 taps along it count when they, or the pixel itself, move that far (after McGuire et
al. 2012, without depth). The last source frame uses the motion before it.

**Noise reduction:** 5x5 places of the frame and 3x3 of each neighbour, moved by the motion, weighted by the likeness
of softened copies. Real edges and wrong motion differ by more than noise and get no weight.

Frames more than 0.25 s apart (still screen recordings) are held, not mixed.

**Kept between composites:** pyramids and motions for 8 composites (a quarter-speed clip uses the same pair four
times), cleaned frames for 2. Everything goes when memory is short (`Compositor::set_budget`).

## 6. Quality

Measured on two natural clips by leaving out every second frame of 25 fps footage and comparing the made frame
with the real one (a hard case: 12.5 fps; the one frame at a cut is left out):

| Mean PSNR | hold | blend | *Smooth* |
|---|---|---|---|
| street with cyclists, 640x272 | 23.9 dB | 26.5 dB | 33.3 dB |
| animated film, 1280x720 | 28.5 dB | 30.5 dB | 35.0 dB |

Noise reduction at 100 % brings footage with strong noise from 22.7 dB to 28.6-29.4 dB.

**Limits.** Fast movement across a detailed background can leave ghosts at the outlines. Repeating patterns can lock on to the
wrong repeat. The preview works on its own render size, so at low quality it is a little rougher
than the export. Not manually tested on phone footage or on real GPUs.

## 7. Cost

Without frame effects nothing changes: no pipeline is made, no frame more is decoded. With them the plan is part
of the render cache's hash, and `segments::frame_cost` counts motion (8), what is drawn from it (2 each), noise
reduction (6) and mixing (1), so such clips are rendered ahead on slower machines.

## 8. Tests

- `app-core`: `frame_fx/tests.rs` (table of §3), command and migration tests, fixture `project-v24.json`.
- Readers: spans of `numbered-gop.mp4` forwards, backwards, after jumps and at both ends, for every reach.
- Goldens on `moving-disc.mkv`: `retime_flow`, `retime_blend`, `retime_average`, `motion_blur`, `denoise`, each with checks
  against where the disc must be; a compound shows the same as its clip.
- Vitest `MotionSection.test.tsx`; e2e `31-frame-effects`.
