# Task 0440: Native preview on macOS

**Tier:** 2 · **Agents:** `backend`, `frontend` · **Depends on:** `0430`
**Spec:** ADR-0005, ADR-0010 (task 0410), `docs/design/` render/playback design, `CLAUDE.md` rule 2

## Why

ADR-0005 ships only the native preview (wgpu renders into a window over the webview). The macOS
equivalent of `src-tauri/src/preview/windows.rs` is needed; the `frames` mode is a legacy
development path and too slow for 4K playback.

## Scope

- **backend:** `src-tauri/src/preview/macos.rs`: an `NSView` with a `CAMetalLayer`, added above the
  WKWebView in the window's content view; wgpu (Metal) renders into it on the `preview-render`
  thread. Same contract as Windows: `set_preview_rect` (convert the UI's physical pixels to points
  with the window's `backingScaleFactor`, flipped y), `set_preview_visible`, both inputs required to
  show (ADR-0005 rule 3).
- **backend:** pointer input: the view lets events through to the webview (`hitTest:` returns nil),
  matching the 2026-11-29 ADR-0005 amendment (the UI receives pointer events over the preview).
- **backend:** full screen, window moves between displays with different scale factors, minimise,
  Retina/non-Retina. The layer is SDR (`Bgra8Unorm`) for now (ADR-0010 decision 4); EDR output is
  out of scope. AppKit calls run on the main thread.
- **backend:** fallback (ADR-0005 amendment 2026-11-30): if the native view cannot be created, the
  macOS build falls back to the `frames` mode automatically (logged, reported in
  Preferences → Performance); the `frames` mode stays impossible on Windows.
- **backend:** `--smoke-test` reports `mode=Native backend=Metal presented>=30` on the macOS arm64
  runner.
- **frontend:** `PreviewArea` uses the native mode on macOS (no `frames` polling).

## Done when

- the ADR-0005 §7 checks (z-order, scale factors, minimise/full screen, hiding for dialogs,
  1080p60 present rate) are done on the friend's Mac and recorded in ADR-0010; if it is not
  available, they are marked "not manually tested" and done before the first release that ships
  the native macOS preview to the friend (a failure switches macOS to the `frames` default)
- the smoke test passes on a macOS runner if it has a Metal device, otherwise the reason is recorded
- no frames over JSON IPC; Windows preview unchanged; `pnpm check` passes on Windows

## Status (2026-12-03)

Done, **not manually tested** (no Mac; the user tests on Windows only).

- [x] `src-tauri/src/preview/macos.rs`: `CutframePreviewView` (NSView subclass, CAMetalLayer backing
  layer, `hitTest:` → nil) above the WKWebView; the engine renders through
  `SurfaceTargetUnsafe::CoreAnimationLayer` on `preview-render`; same rect/visibility contract
  as Windows; SDR; automatic `frames` fallback with a logged reason
- [x] smoke test on the macOS CI VM: `mode=Native backend=Metal presented=31` (ci.yml run
  46510397836); Windows smoke test unchanged (`mode=Native backend=Dx12 presented=30`)
- [x] `pnpm check`, `cargo deny` and bindings drift pass on Windows; no frames over JSON IPC
- [ ] ADR-0005 §7 checks on a real Mac (z-order, Retina/non-Retina and display moves, minimise /
  full screen, hiding for dialogs, 1080p60 present rate): not manually tested
