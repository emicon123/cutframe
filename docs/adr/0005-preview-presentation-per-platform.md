# ADR-0005: Preview presentation per platform

- **Status:** Accepted (2026-11-22, after the spike results below), amended 2026-11-22 (the Linux
  `frames` mode is legacy, see "Amendment 2026-11-22" at the end) and 2026-11-22 (render on change,
  preview resolution, full screen, see "Amendment 2026-11-22: render graph and playback") and
  2026-11-29 (pointer input over the preview, see "Amendment 2026-11-29: pointer input") and
  2026-11-30 (macOS presentation, see "Amendment 2026-11-30: macOS (ADR-0010)")
- **Date:** 2026-11-21

## Context

ADR-0001 decides that the preview is rendered natively by wgpu in a child window over the UI's
preview rectangle. It names compositing with WebView2 as the main risk, asks for a Windows spike in
stage 0, and allows a simpler development-only mode on Linux. The stage-0 code implements three modes
(`PreviewMode` in `src-tauri/src/ipc/types.rs`):

- `native` (Windows): a `WS_CHILD | WS_CLIPSIBLINGS` Win32 window, a sibling of the WebView2
  controller above it in z-order (`src-tauri/src/preview/windows.rs`). wgpu (D3D12 only,
  `crates/engine/src/render/gpu.rs`) renders into it on the `preview-render` thread. The UI reports
  the rectangle with `set_preview_rect` and hides the window with `set_preview_visible`.
- `frames` (Linux development): the UI pulls `media://…/preview/frame?w=&h=`, which returns an
  8-byte header and raw RGBA8, at up to 30 fps and up to 1920×1080, and paints it on a 2D canvas
  (`ui/src/features/preview/PreviewArea.tsx`).
- `unavailable`: no GPU adapter. The app runs without a preview.

The frames mode and the visibility and input rules were not documented anywhere. The spike result is
recorded in "Spike results (2026-11-22)" below.

## Decision

1. **Windows ships only the `native` mode.** wgpu uses only the D3D12 backend on Windows. The software
   fallback is WARP, and `WGPU_BACKEND` is a debugging override only.
2. **Geometry:** the rectangle is in physical pixels relative to the webview's top-left corner,
   computed from `getBoundingClientRect() × devicePixelRatio`. The UI reports it on resize, on window
   resize and on DPI changes.
3. **Visibility** has two independent inputs: the UI's request (`set_preview_visible`) and a non-empty
   rectangle. The window is shown only when both allow it. `set_preview_rect` never shows a window
   that the UI has hidden (fixed in task 0003; it used to, see the review).
4. **Nothing in the DOM draws over the preview.** A menu, popover or dialog that has to overlap the
   preview area hides the preview first and shows it again after it closes. Selection handles, guides
   and safe areas are drawn by the engine.
5. **Linux `frames` mode is development-only.** It is never shipped, never tuned and never used for
   performance numbers. It stays functional because the Pi is a development machine. It uses the same
   renderer as the native path, so only presentation differs. *(Amended 2026-11-22: the Pi is no
   longer a development machine, so the mode is legacy: unmaintained, not tested in CI, and it may be
   removed later. See the amendment.)*
6. **Renderer independence:** renderers encode into any `wgpu::TextureView` (window surface,
   offscreen texture, encoder input). The presentation mode never changes what is rendered.
7. **Spike acceptance (ADR-0001 stage 0).** The native mode counts as validated when all of the
   following are checked on real Windows hardware, including one hybrid-GPU laptop, and the results
   are added to this ADR:
   - correct z-order over WebView2, with no flicker while panels or the window are resized
   - correct position after moving the window between monitors with different scale factors
   - minimize, restore, maximize and full-screen keep the window aligned
   - hiding for an overlapping dialog works, and the preview does not reappear on layout changes
   - 1080p at 60 Hz present rate without dropped frames on an integrated GPU, with the UI responsive
   - the CI `--smoke-test` presents frames into the child window on WARP, not only offscreen
   If the spike fails, Plan B from ADR-0001 (frames into the WebView through
   `ICoreWebView2SharedBuffer`) is decided in a new ADR.

**Open question:** pointer input over the preview (needed for on-canvas transform handles). Today the
child window returns `HTTRANSPARENT`. The design doc for on-canvas transforms decides between (a) the
child window's window procedure forwarding pointer events to the engine, which hit-tests them and
issues edits, and (b) the UI receiving them over a transparent region. It must work with rule 4.
*(Decided 2026-11-29: option (b), see "Amendment 2026-11-29: pointer input".)*

## Spike results (2026-11-22)

**Setup:** release build `target/release/cutframe.exe` from `main` at commit `3df4a66`, driven by
PowerShell Win32 scripts with screenshots. Hybrid-GPU laptop: NVIDIA GeForce RTX 3070 Ti Laptop GPU
(driver 32.0.16.1742) and Intel Iris Xe Graphics (driver 31.0.101.3413), Windows 11 build 26300, one
internal display 2560×1440 at 125 % (120 DPI), 165 Hz. DXGI enumerates three adapters (dGPU, iGPU,
WARP). Default selection: RTX 3070 Ti, D3D12, `DiscreteGpu`.

**Diagnostics used** (commit `3df4a66`): `CUTFRAME_GPU=integrated|discrete` sets the GPU kind tried
first. `RUST_LOG=info,engine::preview=debug` logs `preview present rate` every 5 s: `avg_fps`,
`max_gap_ms`, `p99_gap_ms` and `long_gaps` (intervals longer than 1.5× the average).

| §7 check | Result | Notes |
|---|---|---|
| Z-order over WebView2, no flicker on resize | Pass | The `CutframePreview` child window matched the UI's preview rectangle to the pixel in every screenshot (initial, maximized, 1100×700, 1800×1100). After a splitter drag (20 steps at 16 ms) and a window resize sweep (12 steps at 16 ms), screenshots taken right after the last step showed the preview aligned with no gaps or stale areas. Still screenshots cannot prove the absence of flicker; a visual check during live drag-resize is recommended, not required. |
| Monitors with different scale factors | Not checked | Only one display attached. |
| Minimize, restore, maximize, full-screen | Pass, full-screen not checked | Restore from minimized returns to maximized with the preview aligned. The app has no full-screen mode yet. |
| Hiding for an overlapping dialog | Not checked | The UI has no dialog or menu that overlaps the preview yet. |
| Present rate on an integrated GPU, UI responsive | Pass, with caveat | See the table below. Every interval on the iGPU stayed below the 60 Hz frame budget (16.7 ms). Process CPU time about 2–3 s over about 20 s including start-up. The UI stayed interactive during the splitter drag; responsiveness was not measured numerically. Only the stage-0 test pattern is rendered, so decode and compositing load is not measured. |
| CI `--smoke-test` presents into the child window on WARP | Pass | Commits `e1c7aa3`, `936f8bd`: CI fails unless the log shows `mode=Native`, `backend=Dx12` and at least 30 presented frames. The Windows job passed on `main` (run 45017240951, `8ca0c64`): `adapter=Microsoft Basic Render Driver backend=Dx12 software=true mode=Native presented=30`. The overall CI run was red for an unrelated reason (`cargo deny` on the Linux ARM64 job). |

Present rate, `AutoVsync`, 165 Hz display, three 5 s windows per run:

| Adapter | Surface | avg fps | max gap (ms) | p99 gap (ms) | long gaps |
|---|---|---|---|---|---|
| Iris Xe | 1432×730 (maximized) | 165.0 | 13.8 / 8.8 / 9.3 | 6.7–7.0 | 2 / 0 / 1 |
| Iris Xe | 1927×1196 (window larger than the screen) | 164.9–165.0 | 14.6 / 7.1 / 7.3 | 6.8–6.9 | 4 / 0 / 0 |
| RTX 3070 Ti | 1432×730 | 164.4–165.0 | 21.8 / 7.0 / 11.5 | 6.7–6.9 | 3 / 0 / 1 |

The 21.8 ms gap on the RTX 3070 Ti occurred only in the first window after start-up.

**Outcome:** no check failed, so the native mode is accepted and Plan B is not needed.

**Remaining checks.** Each must be done before the first public release, or when the feature it
depends on lands, whichever comes first. A failure of any of them reopens this ADR (Plan B per
ADR-0001).

- Correct position after moving the window between monitors with different scale factors.
- Full-screen keeps the preview aligned (when full-screen mode lands).
- Hiding for an overlapping dialog works and the preview does not reappear on layout changes (when the
  first menu, popover or dialog over the preview lands).
- The performance budget (1080p at 60 Hz without dropped frames, UI responsive) is re-measured on the
  integrated GPU with real decode and compositing (when video playback lands).
- Optional: a person watches a live drag-resize of panels and the window for flicker.

## Rationale

- Native presentation is the only option without a CPU round trip per frame (CLAUDE.md rule 2).
- D3D12-only avoids wgpu choosing a Vulkan adapter that cannot present to the window on hybrid-GPU
  laptops (fixed in commit `f5ee53a`) and matches ADR-0001.
- Pulling frames over `media://` is the smallest dev-mode that works on WebKitGTK and still keeps
  pixels out of JSON IPC.

Rejected:

- **`frames` mode on Windows:** a CPU read-back and copy per frame. It is reserved as the basis of
  Plan B only if the spike fails.
- **WebGPU inside the WebView:** the engine's textures and decode surfaces live in the native device,
  and moving them into the WebView would mean frames over a shared buffer (Plan B) anyway.
- **A separate top-level, borderless window:** focus, z-order and taskbar problems, and it moves
  independently of the main window.
- **A GTK child window on Linux:** effort for a development-only platform.

## Consequences and risks

- Any UI overlay that might cover the preview must use the hide/show protocol. This is a review item
  for `frontend`.
- The `frames` mode can hide performance problems. Performance budgets are measured on Windows only
  (ADR-0001).
- The native mode is validated on one hybrid-GPU laptop with the stage-0 test pattern only. The
  remaining checks in "Spike results" are release blockers, and any failure among them reopens this
  ADR.

## Amendment 2026-11-22: the Linux `frames` mode is legacy

Since the ADR-0001 amendment of 2026-11-22, Windows 10/11 x64 is the only platform for shipping,
development and CI, and Linux ARM64 is no longer a development or CI platform.

- **`frames` mode (§5) is legacy.** The code (`media://…/preview/frame`, the canvas path in
  `PreviewArea.tsx`, the Linux branch of `preview/mod.rs`) stays for now but is not maintained and not
  tested in CI. New work does not have to keep it working, and it may be removed in a later decision.
  It must still never be used on Windows (rejected option above).
- **`native` (§1) is the only supported mode**, and `unavailable` stays as the no-GPU fallback.
- **Rule 4 is now testable during development.** Airspace bugs (DOM over the preview) show up on every
  development machine, so the hide/show protocol is verified on Windows directly.
- §6 (renderer independence) is unchanged: renderers still encode into any `wgpu::TextureView`,
  because export and the `--smoke-test`/GPU tests use offscreen targets.

## Amendment 2026-11-22: render graph and playback

Accepted for task 0310. Details are in `docs/design/render-graph.md` §7–§8 and
`docs/design/playback.md` §5. Rules 1–6 stand; this adds to them.

1. **When the preview draws (review F14).** While paused, the render thread draws only when an
   input changes (snapshot, playhead or skim, size, quality or zoom, visibility, a frame it waited
   for, device reset) and presents nothing otherwise. During playback it stays vsync-paced
   (`AutoVsync`, maximum frame latency 2, unchanged), composites only when the project frame or the
   plan changes, and presents a scale pass of the last canvas on every vsync. The stage-0
   "continuous while visible" loop is historical.
2. **Surface format.** The surface uses a non-sRGB 8-bit format (`Bgra8Unorm`). The working values
   of the render graph are already display-referred R'G'B', so an `*Srgb` surface would encode them
   twice.
3. **Render resolution.** The canvas is composited at `min(canvas, fitted preview size × zoom) ×
   quality` (quality: full, half, quarter; F1.61) and scaled to the window in the present pass.
   The UI sets quality and zoom with fire-and-forget commands (`set_preview_quality`,
   `set_preview_view`).
4. **Engine overlays.** Anything the engine draws for editing (selection handles and guides from
   task 0360) is drawn in the present pass, after the shared render graph, so export never contains
   it. This keeps rule 4 (nothing in the DOM over the preview) and rule 3 of `CLAUDE.md` together.
5. **Full screen (F1.63)** is the main window in full-screen mode with the UI's preview area
   covering the whole webview; the child window follows the reported rectangle as always. No
   second top-level window (rejected option above). The remaining spike check "full-screen keeps
   the preview aligned" applies to this.
6. **Remaining check, made concrete:** the performance re-measure "when video playback lands" is
   the 0330 budget in `docs/design/playback.md` §11, including 4K HEVC 10-bit HLG on the iGPU.
7. The pointer-input open question above is unchanged; task 0360 decides it.

## Amendment 2026-11-29: pointer input

Accepted for task 0360. Details are in `docs/design/preview-manipulation.md`. Rules 1-6 and the
earlier amendments stand; this answers the open question above.

1. **Pointer input goes to the webview (option (b)).** The child window keeps answering
   `WM_NCHITTEST` with `HTTRANSPARENT`, so presses, moves, the wheel and the CSS cursor over the
   preview belong to the DOM element under it (the preview slot). The UI owns the interaction and
   the gesture lifecycle (`gesture.ts`, ADR-0006), as on the timeline. The child window never
   handles input and the engine never issues edits.
2. **Geometry comes from the engine.** The render thread publishes the layout of the frame on
   screen (`preview-layout`: per layer the visible quad's corners and the pivot in window pixels,
   the canvas rectangle, the handle positions). The UI hit-tests it and turns pointer travel into
   absolute `position` / `scale` / `rotation` values with view math only; the transform
   composition stays in `build_plan`.
3. **Handles and guides are engine overlays** (amendment 2026-11-22 §4): the UI sends the selection
   and the guides (`set_preview_overlay`), the present pass draws them after the shared graph, and
   only while paused. Rule 4 is unchanged: nothing in the DOM draws over the preview.
4. **Risk and fallback.** `HTTRANSPARENT` forwards input only to windows of the same thread. The
   WebView2 host window under the main window belongs to the main thread, so this is expected to
   work (0340's pan and Ctrl+wheel zoom already rely on it), but it has not been checked on
   hardware yet; the first step of task 0360 is that check in `pnpm dev`. If it fails, the
   fallback is decided in a new amendment along these lines: the child window answers `HTCLIENT`,
   its window procedure captures the mouse on a press and forwards button, move (coalesced to one
   per frame) and wheel messages with modifiers and window-pixel coordinates to the shell, which
   emits them as a `preview-pointer` event; the cursor is set by a `set_preview_cursor` command.
   The UI's state machine takes window-pixel input, not DOM events, so only its input adapter
   changes; the engine still issues no edits.
   *(Failed on hardware 2026-12-15: on Windows §1's input path is replaced by "Amendment
   2026-12-15: native pointer input on Windows".)*

Rejected: option (a), the engine hit-testing and issuing edits from the window procedure. It would
add a second gesture driver next to `gesture.ts` (breaking its single ordered queue), native cursor
and capture handling, and an awaited round trip for every hover.

## Amendment 2026-11-30: macOS (ADR-0010)

Accepted for task 0410; implemented by task 0440. macOS 13+ on Apple Silicon is a second platform
(ADR-0010). Rules 2–6 and the earlier amendments apply to it unchanged; this adds to rule 1 and §7.

1. **macOS ships the `native` mode too:** an `NSView` backed by a `CAMetalLayer`, a sibling above
   the WKWebView in the window's content view, rendered by wgpu on the Metal backend only (no
   software fallback; `unavailable` without an adapter). `set_preview_rect` keeps rule 2's
   physical pixels; the shell converts them to points with the window's `backingScaleFactor`.
   AppKit calls run on the main thread. The layer is SDR (`Bgra8Unorm`).
2. **Pointer input:** the view's `hitTest:` returns nil, so input belongs to the webview, as in
   the 2026-11-29 amendment.
3. **`frames` fallback on macOS only.** The `frames` mode may be used on macOS when the native
   view cannot be created, and as the macOS default if the native view fails the §7 checks on a
   real Mac, until fixed. For that use it is maintained on macOS (WKWebView). It stays forbidden
   on Windows, and the Linux build stays unmaintained (amendment 2026-11-22).
4. **§7 on macOS:** the CI `--smoke-test` reports `mode=Native backend=Metal` and at least 30
   presented frames on the `macos-latest` runner (if it has a Metal device; otherwise the reason is
   recorded). The hardware checks (z-order, scale factors, minimise and full screen, hiding for
   dialogs, 1080p60 present rate) are done on a real Mac when one is available and recorded in
   ADR-0010; until then macOS releases ship with them marked "not checked". A failure applies
   point 3 and reopens the preview part of ADR-0010, not the Windows decision.

## Amendment 2026-12-15: native pointer input on Windows

Accepted. Rules 1-6 and the earlier amendments stand. This replaces the input path of amendment
2026-11-29 §1 **on Windows only** and carries out its §4 fallback, with the changes below. macOS is
unchanged (`hitTest:` returns nil; the `NSView` is in the same process, so input reaches the
WKWebView).

**Finding (checked on hardware 2026-12-15, e2e build, real OS input through `SetCursorPos` +
`mouse_event`):** over the `CutframePreview` child window the page receives no pointer events at
all, not even `pointermove`; over the media panel the same input arrives. `HTTRANSPARENT` only
passes input to windows of the same thread, and WebView2's input window belongs to
`msedgewebview2.exe`. So every preview interaction (select, move / scale / rotate, mask handles,
the chroma key eyedropper, Ctrl+wheel zoom, pan, double-click to edit text) was dead with a real
mouse. The e2e suite never saw it: Playwright dispatches input through CDP straight into the DOM.

1. **The child window takes the mouse.** It answers `WM_NCHITTEST` with the default (`HTCLIENT`)
   and its window procedure (main thread) handles `WM_MOUSEMOVE`, `WM_LBUTTONDOWN/UP`,
   `WM_MBUTTONDOWN/UP`, `WM_RBUTTONDOWN/UP`, `WM_LBUTTONDBLCLK` (the class gets `CS_DBLCLKS`),
   `WM_MOUSEWHEEL`, `WM_CAPTURECHANGED` and `WM_SETCURSOR`. The first button press calls
   `SetCapture`, the release of the last held button `ReleaseCapture`, so a drag continues outside
   the preview. Losing capture any other way (another window takes it, the preview is hidden, the
   app is deactivated) emits `cancel`; the window procedure keeps a "capturing" flag and clears it
   before its own `ReleaseCapture`, so that release does not cancel. The window never calls
   `SetFocus`: keyboard focus stays in the webview (Escape, shortcuts).
2. **The shell emits `preview-pointer`** (tauri-specta event, type `PreviewPointer`, below), one
   per message, no coalescing (Windows merges pending `WM_MOUSEMOVE`s). `WM_LBUTTONDBLCLK` emits
   `down`, and the `up` after it is followed by `dblclick`, the DOM order. `WM_MOUSEWHEEL` carries
   screen coordinates; the shell converts them with `ScreenToClient`. With "scroll inactive
   windows" turned off, Windows sends the wheel to the focused window, which is the webview, so
   the DOM gets that wheel event directly; either way each notch arrives once.
3. **The cursor is set natively.** `set_preview_cursor(cursor: PreviewCursor)` stores the cursor;
   `WM_SETCURSOR` with `HTCLIENT` applies it, and the command applies it at once (main thread)
   when the pointer is over the window. Variants map to system cursors (`LoadCursorW(None, IDC_*)`),
   no custom cursor resources. A no-op on other platforms.
4. **The UI's state machine is unchanged.** An input adapter (`ui/src/features/preview/nativeInput.ts`)
   turns each `preview-pointer` into an untrusted DOM event on the preview slot, which bubbles to
   the element `pointer.ts` listens on, and mirrors the CSS cursor `pointer.ts` sets to
   `set_preview_cursor`. `pointer.ts` calls `setPointerCapture` / `releasePointerCapture` only for
   trusted events (native capture is the shell's). CDP-driven e2e specs keep dispatching trusted
   DOM events and keep working; they cannot cover the native path, so the computer-use checklist
   in `docs/testing-e2e.md` §4 gets a real-mouse row.
5. **The engine still issues no edits** and option (a) stays rejected: the window procedure maps
   messages, it does not hit-test.

```rust
/// Mouse input over the native preview window (Windows only; never emitted elsewhere).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct PreviewPointer {
    pub kind: PreviewPointerKind,
    /// Preview-window physical pixels, origin top left (the `preview-layout` space). Outside the
    /// window (negative or past the size) while the mouse is captured.
    pub x: i32,
    pub y: i32,
    /// The button that changed (`down`, `up`, `dblclick`): 0 left, 1 middle, 2 right (DOM
    /// `button`); 0 for the other kinds.
    pub button: u8,
    /// Buttons held after the message (DOM `buttons`): 1 left, 2 right, 4 middle.
    pub buttons: u8,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    /// `wheel` only, DOM sign and pixels: positive scrolls down; one notch (`WHEEL_DELTA` 120)
    /// is 100, as Chromium. 0 for the other kinds.
    pub delta_y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum PreviewPointerKind { Down, Move, Up, Cancel, Wheel, Dblclick }

/// A cursor over the native preview; the UI maps its CSS cursor onto these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum PreviewCursor {
    #[default]
    Default,     // IDC_ARROW
    Move,        // IDC_SIZEALL
    Crosshair,   // IDC_CROSS
    Grab,        // IDC_HAND
    Grabbing,    // IDC_SIZEALL
    EwResize,    // IDC_SIZEWE
    NsResize,    // IDC_SIZENS
    NwseResize,  // IDC_SIZENWSE
    NeswResize,  // IDC_SIZENESW
    Rotate,      // IDC_CROSS
    NotAllowed,  // IDC_NO
}

#[tauri::command] #[specta::specta]
pub fn set_preview_cursor(app: AppHandle, cursor: PreviewCursor);
```

The struct is named `PreviewPointer` because tauri-specta derives the event name from the type
name (`preview-pointer`, `events.previewPointer`). `NotAllowed` is needed because `pointer.ts`
shows `not-allowed` on a drag of a locked layer.

**Risk.** Without coalescing, a 1000 Hz mouse can send up to 1000 `move` events a second over the
preview. If the computer-use check shows lag, the shell drops a `move` equal to the previous one
and then, if still needed, keeps one `move` per 4 ms; `down`/`up`/`cancel` are never dropped.
