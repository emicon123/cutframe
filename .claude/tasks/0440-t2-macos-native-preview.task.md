# Task 0440: Native preview on macOS

**Tier:** 2 · **Agents:** `backend`, `frontend` · **Depends on:** `0430`
**Spec:** ADR-0005, ADR-0009 (task 0410), `docs/design/` render/playback design, `CLAUDE.md` rule 2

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
  Retina/non-Retina, HDR (EDR) display output: decide whether the layer is SDR-only for now.
- **backend:** `--smoke-test` reports `mode=Native backend=Metal presented>=30` on macOS.
- **frontend:** `PreviewArea` uses the native mode on macOS (no `frames` polling).

## Done when

- the ADR-0005 §7 checks are repeated on a real Mac and recorded in ADR-0005 or ADR-0009
  (z-order, scale factors, minimise/full screen, hiding for dialogs, 1080p60 present rate)
- the smoke test passes on a macOS runner if it has a Metal device, otherwise the reason is recorded
- no frames over JSON IPC; Windows preview unchanged; `pnpm check` passes on Windows
