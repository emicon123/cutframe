# 07 — Preview and render

> **Audience:** `backend` (engine + shell) and `frontend`. How a frame reaches the screen, what the
> preview thread does, the rules that keep a native window from covering the UI, GPU fallback and
> device-loss recovery, and the render graph that preview, export and tests share.

---

## 1. What the preview is

The preview shows the **composed timeline at the playhead**, drawn by the shared render graph
(task 0320, `docs/design/render-graph.md`, [§9](#9-the-render-graph)): background, main track and
overlays, SDR and HDR sources, decoded in hardware where the GPU can. The engine owns the playhead:
the transport (`crates/engine/src/playback/`) plays, pauses, shuttles, steps, seeks and loops, and the
UI mirrors it from `playback-tick` (task 0330, `docs/design/playback.md`).

| Piece | Where | State |
|---|---|---|
| Preview thread, messages, render on change, device loss | `crates/engine/src/preview.rs` | implemented |
| Transport atomics (state, rate, loop, playhead, shown frame, seek generation) | `crates/engine/src/transport.rs` (`TransportShared`) | implemented |
| Transport state machine, `Playback` front door, audio seam (`AudioSink`, `NoAudio` wall clock), frame pacing, tick throttle, lookahead | `crates/engine/src/playback/` (`EngineAudio` adapts `engine::audio::AudioEngine`) | implemented |
| GPU context, adapter order, WARP fallback, optional `NV12`/`P010`/`16BIT_NORM` | `crates/engine/src/render/gpu.rs` | implemented |
| `build_plan` (pure) | `crates/engine/src/render/plan.rs` | implemented |
| `Compositor`, source cache, layer and present passes | `render/compositor.rs`, `present.rs`, `shaders/layer.wgsl`, `present.wgsl` | implemented |
| Source convert + HDR tone map | `render/convert.rs`, `shaders/convert.wgsl`, `crates/engine/src/color.rs` | implemented |
| Video readers, hardware decode (D3D12VA zero-copy; macOS: VideoToolbox copy-back) | `crates/engine/src/media/readers/`, `media/d3d12.rs`, `media/videotoolbox.rs` | implemented (macOS: task 0450 step 1) |
| Clip speed, reverse (GOP-reverse reader mode), freeze frames | `render/plan.rs`, `render/frames.rs` (`Pace`), `media/readers/window.rs`, `playback/scheduler.rs` | implemented (task 0370, [§9.1](#91-speed-reverse-and-freeze-frames-task-0370)) |
| `OfflineRenderer` (export entry point) | `render/offline.rs` | implemented; the export loop drives it (`engine::export::run`, [06](06-media-pipeline.md) §11) |
| Offscreen read-back | `crates/engine/src/render/offscreen.rs` | implemented |
| Native child window | `src-tauri/src/preview/windows.rs` | implemented (Windows) |
| Native `CAMetalLayer` view | `src-tauri/src/preview/macos.rs` | implemented (macOS, task 0440; checked on CI only, not on a real Mac yet) |
| Visibility rules, `frames` mode | `src-tauri/src/preview/mod.rs` | implemented |
| Smoke test through the real path | `src-tauri/src/smoke_test.rs` | implemented |
| Golden-frame tests (WARP) | `crates/engine/tests/golden.rs`, `tests/golden/*.png` | implemented |
| Quality, zoom and pan (`preview_render_size`, `present_rect`) | `crates/engine/src/render/view.rs`, `present.rs` | implemented (task 0340, [§4](#4-the-preview-thread)) |
| Skim, source preview (`PlaySource`, `source_project`) | `crates/engine/src/playback/source.rs`, `playback/mod.rs`, `preview.rs` | implemented (task 0340, [09](09-audio-and-playback.md) §8) |
| Preview layout and editing overlay (outlines, handles, guides) | `crates/engine/src/render/overlay.rs`, `shaders/overlay.wgsl`, `preview.rs` | implemented (task 0360, [§4.1](#41-layout-and-overlay-task-0360)) |
| Transitions (both sides, handles, transition pass, reader priming) | `render/plan.rs` (`TransitionPlan`), `render/compositor.rs`, `render/fx.rs`, `playback/scheduler.rs`, `effects/` | implemented (task 0550, [§9.3](#93-transitions-task-0550-design-effectsmd-45-51-54)) |

## 2. Two ways to put a frame on screen

`PreviewMode` (`ipc/types.rs`) is decided once at start-up and can change to `unavailable` at runtime:

| Mode | Platform | How the pixels get there |
|---|---|---|
| `native` | Windows, macOS | the engine renders into a Win32 child window (Windows) or a `CAMetalLayer`-backed `NSView` (macOS) placed over the preview rectangle; frames never touch IPC |
| `frames` | macOS fallback; the legacy Linux build | the UI polls `media://…/preview/frame?w=&h=` and draws the RGBA bytes on a canvas. macOS uses it only when the native view or a surface for it cannot be created (logged; Preferences → Performance shows the mode, ADR-0010 decision 4) |
| `unavailable` | any | no GPU adapter, or the preview gave up after repeated device losses; the UI shows a placeholder |

```mermaid
flowchart LR
  ui["PreviewArea: ResizeObserver"] -->|"setPreviewRect / setPreviewVisible"| shell["Preview"]
  shell --> vis["Visibility: requested AND has_area"]
  vis -->|"shown"| child["Win32 child window"]
  shell --> engine["PreviewHandle: messages"]
  engine --> thread["preview-render thread"]
  thread --> gpu["GpuContext + surface"]
  gpu --> child
  thread -->|"RenderFrame"| frame["OffscreenFrame → /preview/frame"]
```

The child window is created **hidden** before the engine starts, as a `WS_CHILD | WS_CLIPSIBLINGS`
sibling of the WebView2 controller, on top in z-order, and the black background brush avoids a
white flash. It takes the mouse itself (ADR-0005 amendment 2026-12-15): `HTTRANSPARENT` cannot pass
input to WebView2, whose input window is in another process. The window procedure (main thread)
captures the mouse on a press, maps button, move, double-click, wheel and lost-capture messages to
the `preview-pointer` event (`PreviewPointer`, preview-window physical pixels, DOM button numbering)
and shows the cursor last set by `set_preview_cursor` on `WM_SETCURSOR`. It never takes keyboard
focus. The UI re-dispatches the events as DOM events (`nativeInput.ts`, see `08`). The engine picks
an adapter that can present to that window before the device is created, so there is one device and
no late re-creation.

**macOS** (`preview/macos.rs`, ADR-0010 decision 4). The `CutframePreviewView` (`NSView` subclass)
is created **hidden** on the main thread and added as the last (topmost) subview of the window's
content view, above the WKWebView. It is layer-backed with a `CAMetalLayer` from
`makeBackingLayer`, so AppKit keeps the layer's bounds in step with the view's frame; its redraw
policy is `Never` (AppKit never draws into it) and `hitTest:` returns nil, so pointer input reaches
the webview. The engine gets the **layer** (`PreviewHandle::spawn_with_metal_layer`,
`SurfaceTargetUnsafe::CoreAnimationLayer`): unlike an `NSView` handle, wgpu creates a surface from
a layer on any thread, so the `preview-render` thread creates (and after a device loss recreates)
it. `set_rect` converts the UI's physical pixels to points with the window's `backingScaleFactor`,
flips y unless the content view is flipped (an autoresizing mask keeps the top margin until the UI's
next report) and sets the layer's `contentsScale`; the engine sets the drawable size (the surface
size, physical pixels). The layer is SDR `Bgra8Unorm`. Moving the window to a display with another
scale changes `devicePixelRatio` without a `resize` event in WKWebView, so the UI also watches the
ratio (`ui/src/lib/pixelRatio.ts`) and reports the rectangle again. The view and the layer are
retained for the app's lifetime. If the view cannot be created or the engine cannot present to it,
`Preview` reports the `frames` mode instead.

## 3. Visibility

`Visibility` (`src-tauri/src/preview/mod.rs:174`) is two booleans: the UI's **request** and whether
the rectangle **has area**. The preview is shown only when both are true.

- It starts `{ requested: false, has_area: false }`, so a start screen drawn in the DOM is never
  covered by a leftover native window (ADR-0005 §4).
- `set_rect` records `has_area = width > 0 && height > 0`; an empty rectangle hides the preview even
  while the UI requests it.
- A rectangle update **never** overrides a hide request: while a dialog overlaps the preview area the
  UI asks hidden, and resizing the window underneath does not bring the preview back.
- Every change dispatches only on the shown/hidden **transition**, so repeated reports are cheap.
- The window (the view on macOS) is moved **before** it is shown, so it never flashes at the old
  position. All window and view calls run on the main thread (`run_on_main_thread`).

`PreviewArea` in the UI calls `set_preview_visible(true)` on mount and `false` on unmount, and
reports the rectangle from a `ResizeObserver` in physical pixels (`devicePixelRatio` applied).

## 4. The preview thread

`PreviewHandle` owns a thread named `preview-render`. All communication is a channel; callers never
block on rendering.

| Message | Effect |
|---|---|
| `Resize { width, height }` | new surface configuration (physical pixels); resets the present-rate window |
| `SetVisible(bool)` | pauses/resumes drawing; a pause is not counted as a dropped frame |
| `SetQuality(PreviewQuality)` / `SetView(PreviewView)` | `setPreviewQuality` / `setPreviewView` (the view already clamped); redraw and present on the next frame |
| `SetOverlay(PreviewOverlay)` | `setPreviewOverlay` (already clamped); while paused the last canvas is presented again with the new overlay, without a composite ([§4.1](#41-layout-and-overlay-task-0360)) |
| `SnapshotChanged` | sent by `AppState::publish` after it stores a new project in the shared `ArcSwap` |
| `SourcesChanged` | sent by `PreviewHandle::set_sources` after it stored new `PreviewSources` ([§4.2](#42-proxies-task-0700)) |
| `Seek { generation, mode }` | sent by `Playback` after a seek, step, target change or project reset updated `TransportShared` |
| `Transport` | sent by `Playback` after a play, pause, shuttle, loop toggle, preroll end or end of playback |
| `Skim` | sent by `Playback::set_skim` when the skim time changed; a redraw without a tick |
| `FrameReady` | a reader decoded a frame a lookup was waiting for (coalesced by an `AtomicBool`) |
| `Redraw` | an explicit redraw request (smoke test) |
| `RenderFrame { width, height, reply }` | one offscreen frame through the compositor, answered on the same channel |
| `DeviceLost { generation }` | sent by that context's device-lost callback; stale generations are ignored |
| `Shutdown` | the thread exits; dropping the handle sends it and joins |

**Render on change** (render-graph §7). The loop blocks on the channel; each batch of wake messages
(above, plus device recreation) produces at most one draw: `build_plan` at the playhead (or the skim
time while one is set), the compositor with `FetchPolicy::BestAvailable`, and a present. The project
is what `PlaySource` plays: the timeline snapshot, or a media item's source project. When the plan
and the frame identities
equal the last composite there is no acquire and no present, so a paused, idle preview costs no CPU
and presents nothing (`--smoke-test` logs `idle_presents=0`). A layer whose frame is missing (not
just stale) keeps the previous canvas for up to 250 ms, then is left out. The render thread owns the
compositor and its own `ReaderPool`; `MediaUnavailable` from a reader goes to the shell, which calls
`AppState::report_missing`.

**Playback** (playback.md §5, §7). While `TransportShared` is not paused the loop does not block:
each iteration handles queued messages, then `play_step` acquires the surface (the swap chain's latency
waitable paces it to vsync), asks the `AudioSink` for the audible time, picks the frame
`floor((t_audible + 2 x refresh x rate) / frame)` with `FramePicker` (never backwards within one
generation and loop epoch at positive rates, wrapping while looping), composites (the compositor skips
an unchanged plan) and always presents. Preroll ends when the first frame has no stale or missing
layer and the audio ring is ready, or after 300 ms (`Playback::preroll_done` sets `started`). The end
of the timeline (clock at `duration` forward, at 0 in reverse) pauses on the last frame
(`Playback::end`). Dropped frames are frames skipped at 1x plus frames first composited with a stale or
missing layer; they reset at play start and go into the tick. After each new frame the scheduler's
lookahead (1.5 s x rate, 0.5 s under critical memory pressure, wrapping at the loop end) primes readers for clips that start soon
(`ReaderPool::prime`, A/B readers per media; split points continue the same reader, also the halves
of a reversed clip and a freeze frame at a split point). The pool gets the transport rate
(`ReaderPool::set_rate`) and steers each reader by its layer's `Pace` ([§9.1](#91-speed-reverse-and-freeze-frames-task-0370)):
above 2x transport rate or an effective rate (transport rate x clip speed) above 4x readers decode
keyframes only; below that a reader more than two source frames behind discards non-reference
frames, more than 500 ms behind it jumps 250 ms ahead. A reader seeks only when the new sample time
is out of reach (`media/readers/queue.rs`, `FrameQueue::reachable`): reachable are times inside its
queue, up to 1 s past its last decoded frame, and, while it still decodes forward to the target of
its last seek, up to 1 s past that target (a seek into a long GOP lands seconds early and a playhead
moving meanwhile must not restart it; until 0.7.3 the first clip of a playback started
mid-GOP re-sought on every frame). Anything else, a far scrub included, seeks at once. With the preview hidden the loop wakes every
16 ms for ticks and end detection and presents nothing. Ticks go through the `on_tick` callback (the
shell emits `playback-tick` and pauses background jobs while playing), at most 60 Hz on average and
always once after a change.

**Present configuration.** `AutoVsync`, `desired_maximum_frame_latency = 2`, a **non-sRGB** surface
format (`Bgra8Unorm`, else `Rgba8Unorm`, else the first non-sRGB one): working values are already
display-referred R'G'B'. The present pass scales the `Rgba16Float` canvas bilinearly, dithered to 8 bits
(`dither.wgsl`, ADR-0014; the export's NV12 pass uses the same pattern), into the surface
at `present_rect`: letterboxed at `Fit`; at a zoom percentage the canvas (project pixels) times the
percentage with the panned canvas point at the window centre, black outside the canvas. A failed
acquire is retried after 16 ms (`Timeout`, `Outdated`, `Lost`) or
100 ms (`Occluded`, validation); `Suboptimal` presents and then reconfigures.

**Present statistics.** Once per `PRESENT_STATS_WINDOW = 5 s` of continuous drawing, the thread logs
`frames`, `avg_fps`, `max_gap`, `p99_gap` and `long_gaps` (an interval above 1.5× the window's
average). While playing it adds `dropped`, `skipped`, `late`, `av_offset_ms` (largest |frame start -
t_show|), `underruns`, `ring_min_fill` (from the audio sink) and `refresh_ms`. Pauses reset the window,
so they never look like dropped frames. It is a debug log line, not an IPC event.

### 4.1 Layout and overlay (task 0360)

`docs/design/preview-manipulation.md`. The UI owns pointer input over the preview (on Windows the
child window forwards it as `preview-pointer`, ADR-0005 amendment 2026-12-15; the macOS view's
`hitTest:` returns nil, amendment 2026-11-29) and needs to know where each picture is on
screen; the engine draws the editing chrome because the DOM cannot draw over the native window.

- **Geometry from one place.** `LayerPlan::visible_quad()` (the unit quad through
  `LayerPlan::transform`: the corners of the cropped source, top left, top right, bottom right,
  bottom left of the upright source) and `LayerPlan::pivot()` (its centre, the clip centre after
  position) are what the layer pass draws. `overlay::layout(plan, project, present_rect, overlay)`
  (pure) maps them from canvas pixels into window pixels with the present rectangle
  (`x = rect.x + cx x rect.w / canvas.w`, likewise `y`), so render size, quality, zoom, pan and
  window size are all accounted for; it sets `locked` from the clip's track and picks the handle
  clip: exactly one selected clip with a layer at the frame, on an unlocked track. The rotation
  handle sits 24 logical px (x `pixel_ratio`) beyond the midpoint of the edge
  `corners[0]-corners[1]`, away from the pivot. A source preview has no layers.
- **The plan on screen.** `Canvas` keeps the plan of the frame it holds (set only when the
  compositor actually drew), so while a missing frame keeps the previous canvas the layout still
  describes what is visible.
- **Publishing.** Only while paused: after each present, `LayoutPublisher` stores the layout into
  the handle's `ArcSwap<PreviewLayout>` (`PreviewHandle::layout`, `get_preview_layout`) and calls
  `PreviewSetup::on_layout` (the shell emits `preview-layout`) when it differs (`PartialEq`) from
  the last one published: at most once per composite and only on change. A layout that differs
  forces a present even when the plan did not change (a track lock changes the handles). A new
  playback run marks the publisher stale, so the first paused draw after playback publishes again.
  During playback nothing is published.
- **Drawing.** `overlay::tessellate` (pure) makes solid-colour triangles in window pixels: a 1
  logical px white outline on a dark halo around every selected layer, 1 px magenta guides across
  the canvas rectangle (on whole pixels), and for the handle clip a stem and 10 px disc for the
  rotation handle and 8 x 8 white squares with a dark border on the corners (about 200 vertices).
  `OverlayPass` (`shaders/overlay.wgsl`, straight-alpha blending, `LoadOp::Load`) draws them right
  after the present pass into the surface. Never during playback, never in `render_frame`
  (offscreen) and never in export: the compositor, the offline output pass and `OfflineRenderer` do
  not know it, so golden frames cannot contain it (a WARP test checks both).
- **Tracking box (task 0766, `overlay/region.rs`).** `PreviewOverlay.region` (`RegionTarget { clip,
  draft?, tracked? }`) fills `PreviewLayout.region` whenever the clip has an exposed layer, with or
  without handles: the window point of source UV (0, 0) and the window vectors of +1 u and +1 v,
  from `SourcePlacement::canvas_point` (so rotation, flip and crop are followed). `tessellate`
  draws, after the handles, the stored region's box at the layer's sample time (1.5 px `#FFD400`
  on a halo, only inside the region's span) and the box being drawn (white 15 % fill, 1 px white
  outline on a halo).
- **Face boxes (task 0775).** `PreviewOverlay.faces` (`FacesTarget { clip, marks: { region, chosen }
  }`) draws a box with the region's number (seven-segment digits made of rectangles: the overlay has
  no text) around each listed face seen at the layer's sample time, white when not chosen and yellow
  when chosen, and publishes the corners in `PreviewLayout.faces` for the UI's clicks.

### 4.2 Proxies (task 0700)

The render thread's pool is made with `ReaderPool::for_preview`, the only constructor that takes
derived files (`PreviewSources`: proxies by fingerprint hash, [06](06-media-pipeline.md) §6.1).
`ReaderPool::new`, used by `OfflineRenderer` and so by exports, stills, covers, colour sampling and MCP
frames, reads originals only; a test puts a red proxy under a blue video's hash to prove it.

A proxied media keeps the original's stream info, so the plan, the quad and the colour conversion do
not change; only the file, its origin, stream index and frame source id do. When the sources change the pool
binds again and closes readers of other files, also while the preview is hidden. A proxy that cannot be
read is reported once (`on_derived_failed`) and the same lookup goes on with the original.
`on_proxy_layers` reports how many visible layers come from proxies.

### 4.3 Memory budgets (task 0700)

`crates/engine/src/budget.rs` holds the policy as pure functions (design `performance.md` §6):
`budgets` picks the limits for the adapter and the RAM, `pressure` turns a reading into `Normal`,
`Tight` or `Critical` with hysteresis, `degraded` lowers the limits. The render thread
(`MemoryState` in `preview.rs`) reads the GPU memory once a second while it is awake
(`QueryVideoMemoryInfo` of wgpu's own adapter; no reading on macOS, so always `Normal`) and applies
a new level at once: `Compositor::set_budget`, `ReaderPool::set_limits`, the lookahead, and `Half`
instead of `Full` quality while playing. Nothing on screen is dropped: a reader, image or texture
used by the last frame stays until it falls idle.

`PreviewSetup::on_memory_pressure` tells the shell, which holds its derived job lane while
`Pressure::holds_derived_work()`. While a level other than `Normal` holds, an idle preview wakes once
a second to notice its end, without presenting. Exports use `OfflineRenderer` with
`CacheBudget::EXPORT` and are not affected.

`CUTFRAME_VRAM_BUDGET_MB=<n>` forces the budget for manual checks. The 5 s "preview present rate"
line (`engine::preview=debug`) shows the level, the usage and p50/p95 of `plan`, `fetch`, `convert`,
`composite` and `present`; the same steps are spans at `trace` level.

### 4.4 Render cache (task 0700)

Heavy stretches of the timeline are rendered ahead into video files and played from them.

- **What is heavy** (`render/segments.rs`): `frame_cost` adds up fixed weights over a `RenderPlan`;
  a run of frames that reach `Budgets::heavy_threshold` is cut every 5 s into `Segment`s. A
  segment's hash covers everything its picture depends on: the plans of its frames (without frame
  number and time), media, LUT, effect-package and font contents, frame rate, size and app version.
  Mattes (§9.6) are named by their content in the plan. A frame whose mattes are not all there is not
  rendered ahead, so a segment is never without a cutout.
  The same picture elsewhere, or again after an undo, is the same file.
- **Who renders:** the `renderCache` job (`src-tauri/src/derived/render.rs`) on the derived lane. It
  analyses the snapshot the preview shows, then renders the missing segments nearest to the playhead
  with `run_export` and `OutputKind::PreviewSegment`: the export's renderer and encoder, originals
  only, with up to 8 readers instead of 4. An edit cancels it and queues the next one. By itself it fills at most half of
  `videoCacheLimitGb`.
- **Who plays them:** only `Scene::compose` (`preview/render_cache.rs`), while playing forwards at
  1x or 2x without compare. `SegmentMap` names the `Arc<Project>` and the LUT and font generations
  it was computed for, and anything else on screen is drawn live: after an edit no old picture can
  show, however late the shell is. So are paused, scrubbed and reverse frames, and a frame whose
  segment is not decoded yet. The live plan is built every time, for hit-testing and the overlay.
- **Lookahead:** the segment's reader opens before playback enters it, and the readers of the clips
  after it before playback leaves. Preroll waits for a segment under the playhead.
- `OfflineRenderer` has no way to a segment; a test exports a blue project while the preview plays a
  red segment of it.

## 5. GPU selection and fallback

`GpuContext` (`crates/engine/src/render/gpu.rs`) creates the surface **first**, then enumerates
adapters and picks one that can present to it, so the device is created once.

- Backends: D3D12 only on Windows, Metal only on macOS (ADR-0010 decision 3; `WGPU_BACKEND`
  overrides for debugging). macOS has no software adapter: without a Metal device the preview is
  `unavailable`.
- Order: discrete, integrated, other, then software (`WARP` on Windows). `CUTFRAME_GPU=integrated`
  swaps the first two; `WGPU_FORCE_FALLBACK_ADAPTER` forces the software adapter (CI uses it).
- Tests render on `GpuContext::for_tests()`: WARP on Windows, the Metal device on macOS (golden
  frames are shared and compared with the same tolerances).
- If an adapter cannot present, or its device cannot be created, it is skipped and the next is tried.
- If no adapter can present, the context still renders offscreen and the preview reports
  `presentsToWindow: false`; the UI then has no native picture.
- `FallbackReason` is a stable key: `forcedByEnv`, `preferredCannotPresent`, `noHardwareAdapter`,
  `deviceLost`. `GpuInfoView.software` is true for WARP.

`AppInfo` (`version`, `gpu`, `previewMode`) is fetched once with `get_app_info`; the status bar shows
the adapter. `AppInfoChanged` replaces it after a runtime change.

## 6. Device loss

A driver reset (TDR) or a crash in the device is caught by `set_device_lost_callback`. Our own
`Destroyed` is not a loss. On a loss the thread calls `recover()`, which follows
`after_device_loss(losses)`:

| Loss | Action |
|---|---|
| 1st | recreate on `AdapterMode::Auto` — the (possibly reset) hardware gets another chance |
| 2nd | recreate on `AdapterMode::SoftwareOnly` — WARP (none on macOS: counts as the 3rd) |
| 3rd and later | give up: `available = false`, `previewMode = unavailable`, nothing is drawn |

Every successful recovery marks `fallback = deviceLost`, publishes the new `GpuInfo`, and emits
`AppInfoChanged` with `available = true`. Giving up emits it with `available = false`. The surface is
dropped before a new context is created (one swap chain at a time) and recreated at the last known
size. A device-lost message from an old context carries an old `generation` and is ignored. The context is
an `Arc<GpuContext>`; recovery publishes a new one (`PreviewHandle::gpu`) and drops the compositor,
readers and caches made on the old device.

The preview never panics on a GPU error: uncaptured errors are logged.

## 7. Offscreen frames

`render_frame(width, height)` sends `RenderFrame` and waits up to 5 s. The shell clamps the request
to `MAX_FRAME_SIZE = 1920 × 1080` before it reaches the engine.

The frame is composited by the same compositor at the playhead, converted to `Rgba8Unorm` R'G'B'
(`OUTPUT_FORMAT`, non-sRGB), copied to a buffer whose rows are padded to wgpu's 256-byte alignment,
read back and stripped into a tightly packed `OffscreenFrame { width, height, rgba }`.

`/preview/frame?w=&h=` returns that as `application/octet-stream`: `u32` width, `u32` height (little
endian), then RGBA8 rows. `Cache-Control: no-store`; it is a live frame, never cached. A missing GPU
or a timed-out render is `503`.

The same read-back is used by golden-frame tests and the smoke test, which is why it is in the engine
and not in the shell.

## 8. Smoke test

`--smoke-test` runs the real preview path against an installed build (`release.yml` on the shipped
installer and bundle, `ci.yml -f package=true` on a CI build, through
`scripts/check-windows-installer.ps1` / `scripts/check-macos-bundle.sh`: WARP on Windows, the
runner's paravirtual Metal device on macOS) and exits with a status code:

1. one offscreen frame (all platforms);
2. Windows and macOS: show the native preview (child window, `CAMetalLayer` view) through the same
   calls the UI makes (a macOS build that fell back to `frames` fails with `3`), request redraws until
   `FRAMES_TO_PRESENT = 30` presents within `PRESENT_TIMEOUT = 20 s` (the compositor's output for
   the startup project), then check that nothing is presented while idle (`idle_presents`).

A watchdog exits with `Timeout` after `OVERALL_TIMEOUT = 90 s`. Codes: `0` passed, `1` no offscreen
frame, `2` no GPU, `3` no preview surface, `4` too few frames, `5` timeout, `6` the release build
refused a non-LGPL FFmpeg (`ffmpeg_check`).

## 9. The render graph

`docs/design/render-graph.md` is the spec; §5.4 records the zero-copy spike and its "as built" notes
record where 0320 differs. The parts that constrain every other document:

- **One graph for preview and export.** A pure `build_plan(project, t, render_size, text) -> RenderPlan`
  on the CPU; one `Compositor::render(plan, frames, canvas)` on the GPU. Preview, `OfflineRenderer`
  (export, 0390), `--smoke-test` and golden tests call the same two functions and differ only in the
  fetch policy (`BestAvailable` vs `Exact`, a `CompositorConfig` setting) and the output pass.
- **Working colour** is `Rgba16Float`, premultiplied alpha, Rec.709, display-referred R'G'B'. HDR
  sources (HLG, PQ, Dolby Vision 8.x base layer) are tone-mapped per source (BT.2390 EETF to 203
  nits, BT.2020 to BT.709) inside the convert pass; 10-bit stays 10-bit up to it. `engine::color`
  holds the reference functions the shader is tested against, and HDR posters use the same operator.
- **Passes per frame:** one convert pass per distinct source frame (YUV to R'G'B', tone map,
  rotation, coded-padding exclusion, downscale; cached as `Rgba16Float` in an LRU keyed by frame id,
  size and `ConvertParams`), the background, then a layer pass per clip bottom to top (affine quad,
  crop UV sub-rectangle, opacity, premultiplied over; colour clips; striped placeholders for offline
  and decode error), then the present pass or the offline output pass.
- **Layer placement (task 0350, `render/plan.rs` module docs).** Every property is evaluated at
  the clip-local time of the frame start by `VisualProps::values_at` (keyframe interpolation and
  easing through `Animated::at`, then clamped into range, task 0520), so a keyframed layer moves
  per frame identically in preview and export (pinned by the plan test
  `animated_position_and_opacity_follow_the_keyframes_per_frame`, the golden
  `keyframed_position_and_opacity_animate_per_frame` and the keyframed overlay of the offline
  parity scene `the_preview_path_gives_the_offline_pixels`). Clip animations (task 0580) then
  modify the same values: `ClipAnimations::values_at(local)` resolves each slot's package in the
  session catalog and applies its motion curves (opacity multiplies, scale and rotation compose,
  position adds) before the transform is built. The plan test
  `clip_animations_modify_the_plan_only_with_the_catalog` pins it, and the goldens
  `animation_fade_in_mid` / `animation_zoom_in_mid` render the real bundled packages. Crop first: insets cut fractions of the display-oriented
  source, and only the visible part is fitted (`fit` contain, `fill` cover, `stretch`), centred.
  Then, about the layer's centre, `position + R · S · F · local`: flip mirrors in the layer's own
  axes, non-uniform scale stretches along them, rotation turns clockwise (degrees, y down), and
  the centre moves by `position` in canvas widths and heights. `LayerPlan.transform` maps the unit
  quad to canvas pixels; `LayerPlan.crop` is the UV sub-rectangle it shows. Colour clips and plan
  placeholders are canvas-sized and ignore crop. Pinned by the plan test
  `placement_is_position_plus_rotation_scale_flip_of_local` and the `t5_transformed_blur` snapshot.
- **Stabilisation** (task 0770, design `motion-analysis.md` §6). `LayerPlan.stabilize:
  Option<StabilizeMap>` of video layers comes from `app_core::motion::stabilize_map` at the sampled media
  time. The layer pass applies its two rows (`source0`, `source1`) to the UV after the crop, so it moves the
  picture inside the layer: the quad, clip effects and masks stay where they are. Without it the rows are the identity.
  Layers are sized for the clip's constant zoom, never for the map of one frame. Goldens `stabilize`,
  `stabilize_crop_flip`, `stabilize_blur_background`.
- **Frame effects** (task 0780, design `retime-image-processing.md`). `LayerContent::Video.frames`
  (`app_core::FrameWork`) says what is made of the source frames around the sample time. The compositor then
  looks the layer up with `FrameProvider::video_span`, and `render/retime.rs` makes one picture of the converted
  frames (noise reduction, optical flow or average, motion blur) that takes the place of the source, before
  stabilisation, crop and clip effects. `FrameWork::NONE` costs nothing. A layer whose neighbours are not decoded yet
  shows its own frame and counts as stale. Goldens `retime_*`, `motion_blur`, `denoise`.
- **Removed objects** (task 0940, design `object-removal.md` §6). `LayerContent::Video.patches` lists the patch
  video of every removal the clip shows, with its place at the sampled media time. The convert pass draws each
  patch over the converted source (scissored to its tile, same matrix, range and rotation), so everything after it
  (retiming, effects, masks) sees a video without the object. A patch that is not decoded yet counts as stale in the
  preview and is waited for in exports. "Compare" (`bypass_looks`) shows the original. Golden test
  `a_patch_covers_its_own_pixels_only`.
- **Larger pictures** (task 0980, design `video-upscaling.md` §6). `LayerContent::Video.upscale` names a file with one frame, twice as wide and
  high, per source frame. The convert pass draws that frame instead of the source's, up to twice the display size; patches are
  drawn over it. The source is still decoded, for its timestamps. Until the larger frame is ready the preview shows the source and counts
  the layer as stale; an export waits. Outside the stretch that has one, and with "Compare", the source shows. Golden test
  `an_upscaled_clip_uses_the_larger_picture`.
- **Canvas background.** `Color` is the clear colour. `Blur { amount }`: the main-track layer
  (`BackgroundPlan::Blur.main`: its index and its cropped, flipped picture placed with fill) is
  drawn into a quarter-render-size texture over black and blurred by a separable Gaussian
  (`shaders/blur.wgsl`, sigma = `amount` x 0.06 x the texture's short side, kernel cut at 3 sigma or
  128 taps), then drawn over the whole canvas; no main-track layer (or its frame missing) gives
  black. The fill can raise the main source's convert size. `Image { media }`: the image with fill
  over black, the first quad of the layer pass; offline media shows the placeholder stripes (and
  fails an export like any layer).
- **Time and sampling.** `build_plan` quantises the playhead to the project frame grid and samples a
  video at the **centre** of that frame with sample-and-hold, so a 29.97 fps clip in a 30 fps
  project does not repeat frames. The mapping lives in `app-core`: `Clip::frame_sample_time(t_n,
  frame)` maps the frame centre through the clip's speed and direction and clamps it into the used
  source range (at 1x forward it is `source_time + frame_duration/2`). Images have no time; a
  freeze frame samples its fixed `source_time`.
- **Decode.** One reader thread per (media, stream, direction), at most 8 (4 in hardware, 2 in
  GOP-reverse mode): D3D12VA on wgpu's own `ID3D12Device`, frames sampled in place as
  `NV12`/`P010`; per-stream fallback to hardware decode with download, then software;
  `CUTFRAME_HWDECODE=off` forces software. A software frame out of a hardware decoder counts as a
  hardware failure and reopens the stream in software: the format was refused, and with several
  slices per picture FFmpeg returns such frames without an error but with the first slice missing
  (a green strip at the top). A sampled hardware frame is transitioned back to `COMMON`
  and released only after its submission completed. Reverse readers always download (§9.1).
  **macOS** (task 0450 step 1, ADR-0010 decision 5): one `AV_HWDEVICE_TYPE_VIDEOTOOLBOX`
  device context per pool (pools without a GPU decode in software, as on Windows); `get_format`
  takes `AV_PIX_FMT_VIDEOTOOLBOX` for 4:2:0 8/10-bit streams of at least 256 x 256, and every
  frame is copied back with `av_hwframe_transfer_data` to `NV12`/`P010` CPU planes
  (`DecodePath::Download`). Other formats, a codec without a VideoToolbox hwaccel, a session
  that fails to open (H.264 without a hardware decoder, e.g. on a VM) or a mid-stream error
  reopen the stream in software, remembered per media and logged once. Zero copy is step 2,
  only if copy-back misses the playback budget on a real Mac.
- **Threads.** `AppState.snapshot` is an `Arc<ArcSwap<Project>>` shared with the engine, so engine
  threads never take the document lock (ADR-0004). The preview thread owns its compositor and reader
  pool; an `OfflineRenderer` has its own on the same device.

### 9.0 Text layers (task 0510, ADR-0009, design `text.md` §5)

- **Model to plan.** Text tracks draw like overlay video tracks. `build_plan(project, t,
  render_size, text: &mut dyn TextMeasure)` emits `LayerContent::Text(TextLayer { content, style,
  spans, rich, reveal })`; its base rectangle is `TextMeasure::measure` (text block + background padding +
  effect margins + ink overhang, symmetric about the block centre), centred, `fit` and `crop`
  ignored, then flip, scale, rotation, position, opacity. Caption tracks draw exactly like text
  tracks. `spans` holds the karaoke span (task 0710, design `captions.md` 5.3): with
  `style.highlight.enabled` and word timings, the word active at `t - clip.start`
  (`captions::active_word`) becomes one `FillSpan { range, fill: highlight colour, background:
  box colour when the box is on }`; otherwise empty. `rich` is the source's rich-text spans
  (task 0590) and `reveal` the `RevealValue` of a reveal animation at `t`
  (`ClipAnimations::reveal_at`, quantised; `None` outside its window). Preview and export share the plan, so the
  highlight and burn-in are identical; a hidden caption track is neither previewed nor exported. Tests pass `NoText` (100 x 40) or `FixedMeasure`.
- **Layout and raster** (`crates/engine/src/text/`, no wgpu): `TextEngine` owns a cosmic-text
  `FontSystem` built from the `FontLibrary` snapshot (fixed locale `en-US`) and lays text out once
  in canvas pixels (shaping, bidi, UAX #14 wrapping, per-glyph font fallback; alignment applied by
  us inside the block; synthetic bold/italic for missing faces). The raster (swash outlines,
  tiny-skia) draws background box, shadow, glow (own 3-pass box blur of the silhouette), stroke
  (round joins, twice the width under the fill), fill (solid or linear gradient, underline, span
  fills; a span with `background` first gets a rounded box per visual line behind its glyphs,
  padded 0.12 em, radius 0.2 em, drawn after the text background), then colour glyphs (COLR layers with the font palette, or CBDT bitmaps) into one
  premultiplied RGBA8 image. Rich text (task 0590, design `text-advanced.md` §5): spans lay out
  through cosmic-text `set_rich_text` (per-span weight, italic, underline, size; a size span makes
  its line taller), colour spans paint their glyphs (a karaoke span wins over a rich colour).
  `curve` bends each line's baseline onto a circle arc (radius `block width / (curve·π)`) about
  the block's horizontal centre: glyphs are moved and rotated about their pen, the middle glyph
  stays put, the rectangle grows by the bent ink box, gradients span the bent ink box, karaoke
  boxes are skipped on curved text. A reveal hides glyphs of units past its position and draws
  the fading ones with their alpha in every pass (the background box is not revealed); glyphs are
  grouped by alpha and paint, so a plain title draws exactly as before (goldens unchanged).
- **Compositor.** Owns the `TextEngine` (`Compositor::set_fonts`, `text_engine()` is the plan's
  measure, so plan and raster share one layout cache). A text layer's raster scale is the
  on-target pixels per base pixel rounded up to a quarter octave (max 4096 px per side, min 1/16);
  rasters are uploaded as `Rgba8Unorm` and drawn by the ordinary layer pass. Cache: key = blake3 of
  (content, style, rich spans, karaoke spans, reveal, canvas) + scale (the layout cache key leaves
  the karaoke spans and the reveal out, so a new karaoke word or a typed char re-rasters without a
  new layout; the box margin is reserved whenever the highlight
  box is on, so the layer rectangle never changes between words); at most 64 entries / 96–256 MB ([§4.3](#43-memory-budgets-task-0700)), dropped after 300 unused
  composites, cleared when the font library generation changes. Reveal headroom (task 0590): a
  cut reveal makes one raster per unit, a soft one per 1/8 unit; each is drawn until the next
  step and then never again, so the LRU evicts these first, and entries used in the current
  composite (every steady title on screen) are never evicted. No reveal-specific bypass was
  needed.
- **Fonts.** `FontLibraryHandle` (`ArcSwap<FontLibrary>` + generation): bundled `fonts/`, imported
  `<app data>/fonts/`, system fonts (`fontdb`: `%WINDIR%\Fonts`, per-user font folders). The shell
  loads it on a `fonts` thread (generation 1: bundled; 2: + imported + system) and hands the same
  handle to the preview (`PreviewSetup::fonts`) and every export (`ExportRequest::fonts`,
  `StillExportRequest::fonts`), so preview and export draw identical titles. Each new generation
  asks the preview to redraw.
- **Tests.** Golden scenes `text_polish`, `text_emoji`, `text_cjk`, `text_rtl`, `text_styles`,
  `text_transform`, `text_karaoke` (task 0710) (640 x 360, WARP) with a library of bundled fonts + OFL subsets in
  `crates/engine/tests/fixtures/fonts/` (never system fonts); the offline-vs-preview parity scene
  includes a styled title; `system_emoji_are_in_colour` checks Segoe UI Emoji's COLR layers when
  installed.

### 9.1 Speed, reverse and freeze frames (task 0370)

`docs/design/clip-speed-audio.md` §5.1–5.2 is the spec. What the render side does:

- **`Pace`** (`render/frames.rs`): `Forward { speed }`, `Reverse { speed }` or `Still`, from the
  clip at the frame's time (`Pace::of(clip, t)`: a speed curve changes the pace from frame to frame). `LayerContent::Video` carries it and `FrameProvider::video(media,
  sample_time, pace, policy)` receives it. It only steers decoding; the answer is always the last
  frame with `pts <= sample_time`.
- **Freeze frames** (`ClipSource::Freeze`) are video layers at their `source_time` with
  `Pace::Still`: the reader decodes the exact frame and a little ahead (paused steering), and every
  later frame of the freeze is a source-cache hit. `InsertFreezeFrame` takes `source_time` from the
  same `frame_sample_time`, so the freeze shows exactly the frame the preview showed.
- **Steering** (`ReaderPool::steering`): a source moving forward while playing decodes ahead, every
  frame up to an effective rate of 4x (`KEYFRAMES_ONLY_ABOVE`, with catch-up), keyframes only
  above it or above the shuttle's 2x. A reversed clip with the transport paused or playing forward
  goes to a **GOP-reverse reader**; J over a forward clip stays the timed scrub on a forward reader,
  J over a reversed clip runs forward. `FetchPolicy::Exact` (export, golden tests) never skips a
  frame.
- **Neighbours** (task 0780): `video_span` also returns the source frames right before and after the one shown.
  `FrameQueue` keeps and counts them; a reverse window has a `tail` past its end and takes the frames before its
  first one from the window below.
- **GOP-reverse mode** (`media/readers/window.rs`, `WindowQueue`): for a sample time no window
  covers, the reader seeks to the keyframe at or before it (`VideoReader::seek_floor`) and decodes
  forward into a CPU ring of at most 160 MB (`REVERSE_WINDOW_BYTES`, newest frames kept) until a
  frame lies past it. Lookups then go downwards through the window. While playing, the reader
  prepares the next earlier window (ending at the current window's first frame) meanwhile, so at
  most two windows (2 x 160 MB) exist per reverse reader. A window being decoded while playback
  moves down ends early at the playhead. Hardware frames are downloaded (`DecodePath::Download`),
  because the decoder's surface pool cannot hold a GOP. A seek that lands on a keyframe past the
  window (MP4 indexes seek by decode time, a few frames before the presentation time) is retried
  0.5 s further back; landing on the same frame twice means the stream starts there. The next
  earlier window's seek starts 250 ms before its end for the same reason. Forward readers retry the
  same way when a seek's first frame comes after the target.
- **Pool binding**: readers serve one media in one direction for their whole life; at most 2 reverse
  readers (`MAX_REVERSE_READERS`), counted against the 8.
- **No free reader** (every one already serves another layer of this frame): the preview leaves the
  layer out until one is free. An `Exact` lookup (export, stills, `capture_frame_at`) never does: it
  goes over the renderer's own limit up to 8 readers (`EXACT_READERS`), then reopens the reader used
  last, whose frame is already taken. The next frame closes readers over the limit that are idle.
- **Scheduler** (`playback/scheduler.rs`): `Need` carries the pace; reversed clips are primed at
  their first sample time near the end of their range on a reverse reader, freeze frames at their
  source time. A clip continues its predecessor (no priming) when, in the direction its reader
  decodes, its first sample time is at most two project frames of source past the previous clip's
  last one (one flick back allowed for split rounding at speeds other than 1x);
  the distance comes from `Clip::source_advance`, so it holds for speed curves too.
- **Measured** (2026-11-27, ignored `tests/playback_hw.rs` with `CUTFRAME_PLAYBACK_SPEED` and
  `CUTFRAME_PLAYBACK_REVERSE`, release, 1280 x 720 composite, 1 s GOPs): on the Iris Xe, 1080p30
  H.264 at 2x, 0.5x and 4x (audio clock) and reversed (30 s) drop no frames; 4K30 HEVC at 2x drops
  0.1 %. Reversed 4K drops 9 % (H.264) to 66 % (HEVC Main 10) on the Iris Xe and 6 % / 65 % on an
  RTX 3070 Ti: a 25 MB P010 frame leaves room for about 6 frames per window, so each GOP is decoded
  and downloaded several times (design §5.2; export stays exact). The known fix, if wanted, is to
  download or keep only the frames a window keeps, or to scale them to the preview size.

```mermaid
flowchart TB
  snap["AppState snapshot (ArcSwap)"]
  render["preview-render thread: build_plan + Compositor"]
  readers["reader threads (ReaderPool)"]
  gpu["Arc GpuContext (one D3D12 device)"]
  export["OfflineRenderer (export, tests)"]
  snap -. "lock-free load" .-> render
  render -- "decode from time s" --> readers
  readers -- "frames, FrameReady" --> render
  readers --> gpu
  render --> gpu
  export --> gpu
```

### 9.2 Filters, adjust, LUTs and adjustment clips (task 0540, design `effects.md` §5 + addendum)

- **Plan data.** `build_plan_with` gives every drawn layer `effects: Vec<EffectPass>`: one pass
  per enabled instance whose package is installed (kind `filter`, `adjust`, `effect`; `mix <= 0`
  and missing packages are skipped) with its `Params` bytes, `mix`, clip time, progress, frame,
  seed and `lut`. An active adjustment clip becomes a `LayerContent::Adjustment` layer in
  `RenderPlan.layers` at its track's place. `PlanOptions { bypass_looks }` drops all of them
  (the before/after split); `build_plan_with` is `build_plan_options` with the defaults.
- **Running packages** (`render/fx.rs`). The engine generates every pass module: a prelude
  (`FxFrame` uniform, `src`/`prev`/`src_b`/`fx_lut_tex`/`fx_curve_tex`/`fx_matte_tex`/`fx_face_tex` bindings, `fx_sample`, `fx_luma`,
  `fx_(un)premultiply`, `fx_hash`, `fx_to_linear`/`fx_to_display` (2.2), `fx_saturation`,
  `fx_lut`), the `Params` struct laid out from the manifest (f32/i32/u32, `vec2`, `vec4` colours,
  at most 256 bytes), the package's `shader.wgsl`, and a fullscreen-triangle wrapper that calls the
  pass's entry (and blends the last pass with `fx.mix` for packages with `mix`). Pipelines are
  cached per package and pass; intermediate textures come from a pool. `compile_catalog` compiles
  every bundled package on WARP in a test.
- **Where they run.** Clip effects run in **source space**: the layer's picture (convert output,
  text or a solid colour filled into a pool texture) goes through its passes before the layer quad
  is drawn, so transform, crop and opacity apply to the graded picture. Adjustment layers run in
  **canvas space**: the compositor splits the layer pass at the marker, copies the canvas drawn so
  far into a pool texture, runs the passes into the canvas and continues with the layers above.
- **LUTs.** `LutStore` (`Arc<RwLock<HashMap<LutId, Arc<CubeLut>>>>` plus a generation) is filled by
  the shell and shared by the preview and every `OfflineRenderer` (`set_luts`). A pass with a LUT
  binds an `Rgba16Float` 3D texture uploaded on first use and cached per LUT `Arc`; without one (or
  with a missing one) a 2x2x2 identity texture, which is exact under trilinear filtering. A new
  store generation redraws the paused preview.
- **Before/after** (`PreviewHandle::set_compare`): after composing the frame, the preview
  composites the `bypass_looks` plan into a second canvas, copies its left half over the first
  and copies a 2-pixel white divider column into the centre. The offscreen `render_frame` honours
  it; export never sees it.
- **Auto adjust sampling** (`render/sample.rs`): `sample_clip` renders one clip alone (no effects,
  transform or animations, fill) at 256 px through its own `OfflineRenderer` on the preview's
  device, on a worker thread.
- **Tests.** `tests/golden/effects/` (the 18 adjust scenes, the LUT, 12 filters, the adjustment
  layer), the CPU oracle of white balance / exposure / levels, identity and missing LUTs, mix
  linearity and keyframes, disabled = absent, and a headless-preview test that checks
  preview/export parity and the split frame pixel by pixel against offline renders on the same
  device.

### 9.3 Transitions (task 0550, design `effects.md` §4.5, §5.1-§5.4)

- **Plan data.** `RenderPlan.transitions: Vec<TransitionPlan>` is the design's
  `PlanItem::Transition` with the sides kept in `RenderPlan.layers`: for a video track whose frame
  lies in a transition window (`app_core::transition::active_transition`), the left clip (side A)
  and the next clip (side B) are two consecutive ordinary layers, and `TransitionPlan { from, to,
  pass, after_cut }` names them. Fetching, conversion, clip effects, the reader lookahead and
  hit-testing therefore see both sides like any other layer. `pass` is an `EffectPass` of the
  transition package: `progress` = window progress, `time` / `frame` since the window start, `mix`
  1, `seed` from both clip ids. A package that is unknown, of another kind, of a newer version or
  with values that no longer fit (`EffectCatalog::check`) is a plain cut: the clip under the frame
  alone, as without a transition; `build_plan` without a catalogue never draws transitions.
- **Handles.** A side outside its own range samples its source with `Clip::handle_sample_time`,
  clamped to the media (`MediaInfo.duration`, else the used source range): where the media runs
  out the edge frame is **held** for the rest of the window, which keeps running for its full
  duration (the documented degradation; goldens `transition-dissolve-held-*`). Its properties and
  effect parameters are evaluated at `Clip::handle_local_time` (keyframes hold their edge values),
  its in / out / combo animations do not run, and effect `time` / `frame` run on.
- **Compositing.** `Compositor::run_transitions` draws each side's layer quad (effects, crop,
  transform and opacity included) into its own transparent render-sized pool texture, runs the
  pass with `src` = A and `src_b` = B (`FxRunner::run_transition`; the wrapper never blends a
  transition with `fx.mix`) and draws the premultiplied result over the canvas, at side A's place
  in the layer order, with a whole-canvas quad. A pass that cannot run (a shader that does not
  compile) shows the side a plain cut would. Preview and `OfflineRenderer` share this code.
- **Background and hit-testing.** A blurred background uses the side a plain cut would show
  (`TransitionPlan::cut_layer`); the preview layout exposes one side per transition: the selected
  one (B when both are), else the cut side.
- **Readers.** The lookahead (`playback/scheduler.rs`) treats a clip with an incoming transition
  as starting at the window start and primes its reader for the handle's first sample time, also
  when it continues the left clip's source (both sides are drawn at once). The left clip's reader
  decodes on into its handle. During a window a track uses two readers, counted against the
  pool's limits like an overlay.
- **Packages.** 23 transition packages in `effects/` (basic: `cross-dissolve`, `fade-black`,
  `fade-white`, `wipe`, `spin`; slide: `slide`, `push`, `whip-pan`; zoom: `zoom`; blur: `blur`;
  glitch: `glitch`, `pixelize`; light: `flash`, `light-leak`; shape: `ink`, `shape-reveal`,
  `blinds`, `barn-door`, `clock-wipe`, `mosaic`; other: `page-curl`, `swirl`, `ripple`), each
  with a golden frame (`tests/golden/effects/transition-*.png`) and a preview strip.
- **Tests.** Plan tests (both sides and their sample times, held edge frames, keyframes holding
  and animations off in the handle, plain-cut fallbacks, blurred background, the `t6_transition`
  snapshot), the overlay exposure test, scheduler and reader tests (priming before the window, no
  waiting through it), goldens per package and parameter set, cross dissolve at progress 0.25 /
  0.5 / 0.75 with and without handles checked as the exact mix of the sides rendered alone, and a
  headless-preview parity test. The ignored `playback_hw` scenario `transitions` measures playback
  with two decoding readers on real clips.

### 9.4 Blend modes, masks, chroma key and alpha video (task 0560, design `compositing.md`)

- **Blend modes.** `VisualProps.blend` (`BlendMode`, 13 modes, not animated) reaches
  `LayerPlan.blend`; adjustment layers are always normal. In the layer pass a non-normal layer ends
  the current canvas pass: the layer quad is drawn into a transparent pool texture, the canvas is
  copied to a backdrop texture, and `BlendPass` (`shaders/blend.wgsl`, one pipeline per mode via
  the `MODE` override constant, in `BlendMode::ALL` order) writes the W3C separable blend of the
  premultiplied layer over the backdrop back into the canvas. A transition draw uses side A's
  mode. Normal layers keep the plain premultiplied-over path, so projects without blend modes
  render exactly as before.
- **Masks and chroma key** are hidden, `single` effect packages (`effects/mask`,
  `effects/chroma-key`): they run in source space like every clip effect, so crop, transform and
  animation apply after them. `single` makes `add_effect` replace an existing instance of the
  same package. The mask is an SDF per shape (linear, mirror, circle, rectangle with roundness,
  heart, star) with feather in source heights and invert; chroma key keys on CbCr distance with
  intensity, edge softness and spill reduction.
- **Mask handles.** `PreviewOverlay.mask` names a clip and mask instance; when it is the handle
  clip, `PreviewLayout.mask` (`overlay/extras.rs`, `LayoutMask`) gives the mask's origin and
  u/v axes in window pixels, its centre, size and rotation handles, and the engine draws the
  shape outline. The UI does the drag math on these axes.
- **Canvas guides.** `PreviewOverlay.canvas_guides` (safe areas 93 % / 90 %, thirds, centre lines,
  a generic social-app UI frame) are drawn by `tessellate_guides`, also during playback, never in
  export.
- **Colour picker.** `render::pick_color` renders one clip alone (transform kept, effects
  cleared) at most 960 px on the long side and reads the pixel under a canvas point
  (`pick_preview_color`).
- **Alpha video.** `frame::has_alpha` (pixel format flags) makes `ConvertParams::for_video` treat
  the frame as straight-alpha full-range RGB; ProRes 4444 decodes with FFmpeg's decoder, VP8/VP9
  with an alpha layer (`alpha_mode = 1`) with `libvpx-vp9` / `libvpx` where the FFmpeg build has
  them (Windows; the macOS build has no libvpx, so VP9 alpha shows opaque there), and never with a
  hardware decoder.
- **Tests.** `tests/golden/compositing/` (every blend mode, every mask shape, feather, invert, a
  moved rotated rectangle, chroma key, ProRes 4444 and VP9 alpha), the flat-colour formula test,
  overlay mask layout tests.

### 9.5 Compound clips (task 0640, design `compound-group-speed-curves.md` §4.6)

- **Plan.** `LayerContent::Compound(Box<RenderPlan>)`: the timeline inside, planned at
  `Clip::nested_frame_time` with a transparent background and the same canvas and render size. At 1x every
  nested layer samples exactly what it would without the compound; reversed, the mirrored frame; in a
  transition handle the edge frame holds. `Pace::within` multiplies the speeds and combines the directions.
- **Compositor.** One child `Compositor` per depth, made with the first compound and sharing the parent's
  pipelines. It draws the nested plan into a render-size `Rgba16Float` texture in its own submission,
  because uniform buffers are written once per submission. The parent uses the texture as a premultiplied
  source, so effects, masks, crop, blend and transitions are the ordinary ones. `LayerKey::Nested`
  counts child draws: an unchanged compound is not drawn again. Without a compound there is no
  child, texture or extra pass.
- **Frames.** Only the outermost `fetch` calls `begin_frame`, so inner and outer layers never share a
  reader. Missing and stale counts add up over the levels. The playback scheduler primes the starts and
  cuts inside a compound that plays forward; for a reversed one only its own start.
- **Hit testing** and the preview layout see the compound as one clip. While one is open, the preview
  shows only what is inside it ([03](03-edit-model.md)).
- **Tests.** `tests/golden_effects/compounds.rs` (combined equals uncombined within 1/255, effect, mask,
  transition, blend inside, reversed and curved, offline equals preview) and the plan and scheduler tests.
  `render/timing.rs` measures the first frame; `tests/playback_hw.rs` has the `compound` scenario.

### 9.6 Mattes: cutouts and effects that follow the person (task 0930, design `local-cutout.md` §6)

A matte is a picture of how much each pixel belongs to the person or the object, 0 to 1. Where they are
kept is in [06](06-media-pipeline.md) §6.3.

- **Plan.** A package with a `matte` block in its manifest reads the matte of its clip. `LayerPlan.matte`
  (`MattePlan`) names it: key, step, media time, whether two are mixed (`between`: the picture is
  interpolated) and the earlier ones for a trail (`history`, 0.08 s of timeline apart, through
  `Clip::handle_sample_time`, so speed and reverse are right and a split changes nothing). The plan
  never asks whether a matte exists. A pass is left out where none is possible: text, colour, shapes,
  compounds, animated stickers and adjustment clips.
- **Compositor.** `set_mattes(MatteStore)`, compounds included. The matte is looked up at the timestamp
  of the frame that is drawn, so a stale frame has its own. *Ready*: a pooled `R8Unorm` array
  texture (`render/matte.rs`, layer 0 now, then the history), and its identity goes into the layer keys, so an
  arriving matte redraws a paused frame. *Loading* (from disk): a missing layer, the preview
  keeps its canvas as for a late frame. *Missing*: the passes that read it are skipped and
  `RenderOutcome.missing_mattes` counts the layer.
- **Export.** `OfflineRenderer` waits for files, never for an analysis. With `FailedMedia::Error` a missing
  matte is `RenderError::MatteMissing(clip)` (`ExportErrorKind::CutoutMissing`); with `Placeholder` the clip
  is drawn whole.
- **Shaders.** Group 1 binding 5 is `fx_matte_tex`; the prelude has `fx_matte(uv)` and
  `fx_matte_past(uv, n)`. UV is that of the whole upright source, like `src`: crop, stabilisation,
  placement and transitions come after the effects and move picture and matte together.
- **Packages.** `cutout` (hidden, `single`), `person-outline`, `person-glow` and `person-trail`. The last
  three draw behind the subject and over the background, also after `cutout`.
- **Removed objects** (§9) are painted into the picture before the effects. The matte is made from the source
  picture and its key does not depend on the removals, so removing something does not ask for
  a new analysis. If a removed person is in the People matte, `cutout` keeps the filled-in background there.
- **Faces** (task 1040, design `face-retouch.md` §4.2, §5). A package with `"faces": true` reads the points of up to four
  faces: `LayerPlan.faces`, looked up like a matte and uploaded as `fx_face_tex` (group 1 binding 6, one row per face). The prelude has
  `fx_face_weight`, `fx_face_point`, `fx_face_near`, `fx_face_distance` and `fx_face_size`. Without the points an export fails with
  `MatteMissing` and the preview draws the clip without these effects. Goldens: `tests/golden/retouch/`.
- **Tests.** `tests/golden/cutout/` and the three packages in `tests/golden/video-effects/`, all with the
  synthetic mattes of `tests/support/mattes.rs`; plan tests in `render/plan.rs`.

## 10. Failure handling summary

| Failure | Behaviour |
|---|---|
| No adapter at all | `Preview::create` returns `None`; `previewMode = unavailable`; the app still runs |
| Adapter cannot present | offscreen only, `fallback = preferredCannotPresent` |
| Device lost | recover per `after_device_loss`; compositor, readers and caches are recreated; report via `AppInfoChanged` |
| Repeated device loss | give up, `previewMode = unavailable` |
| Offscreen render timeout | `503` from `/preview/frame`; `render_frame` returns `None` |
| Missing media in a layer | `Offline` placeholder; one `MediaUnavailable` per media, then `AppState::report_missing` |
| Corrupt frame | the previous frame is held; three failures in 1 s stop that reader (`DecodeError` placeholder) |
| A matte is missing | preview: the clip is drawn without the effects that read it; export: fails with `CutoutMissing` |
| A matte file is damaged | it is deleted and counts as missing |
| A proxy cannot be read | the original is read instead, no placeholder; one `on_derived_failed` per file |
| A render-cache segment cannot be read | the timeline is drawn live; one `on_derived_failed`, the shell deletes the file and does not make it again by itself this session |
| Hardware decoder fails or cannot wrap | that stream reopens with download or software decode, remembered per file for the session |

## Links

- [ADR-0001 — Tech stack](../adr/0001-tech-stack.md): wgpu, one render graph, zero-copy decode
- [ADR-0004 — Threading and model ownership](../adr/0004-threading-and-model-ownership.md)
- [ADR-0005 — Preview presentation per platform](../adr/0005-preview-presentation-per-platform.md)
- [render-graph design](../design/render-graph.md), [playback design](../design/playback.md)
- [compound-group-speed-curves design](../design/compound-group-speed-curves.md) (task 0640): nested render plans
- [05 — IPC contract](05-ipc-contract.md): preview commands, `AppInfo`
- [06 — Media pipeline](06-media-pipeline.md): `/preview/frame`, preview products
- [diagrams/070 — Preview presentation](diagrams/070-preview-presentation.md)
