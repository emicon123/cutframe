# ADR-0001: Tech stack — Rust + Tauri 2 + React 19 + wgpu

- **Status:** Accepted, amended 2026-11-22 (Windows is the only platform; private use, no code
  signing), 2026-11-30 (macOS as a second platform, ADR-0010) and 2026-12-27 (FFmpeg 8.1, ADR-0015); see the amendments at the end
- **Date:** 2026-11-21

## Context

We are building an easy, consumer-style desktop video editor (in the spirit of editors such as
CapCut, with our own design and no code or assets from them). The target platform is **Windows 10/11 (x64)**.
Top-level requirements:

1. The most modern technology stack available.
2. **Easy installation:** one small installer, no admin rights, automatic updates.
3. Smooth real-time preview (1080p/4K, multiple tracks, GPU effects).
4. ~~Development must also work on a Raspberry Pi 5 (Linux ARM64). Logic, UI and rendering must be
   cross-platform, even though the shipped product is Windows-only.~~ **Withdrawn 2026-11-22:**
   Windows 10/11 x64 is the only platform for shipping, development and CI.

Options considered: C++20 + Qt 6/QML, Rust + Tauri 2 + React, Electron + native addon, C#/WinUI 3.

## Decision

**Rust (engine and app backend) + Tauri 2 (shell) + React 19/TypeScript (UI) + wgpu (GPU rendering) +
FFmpeg (media I/O).**

| Area | Technology |
|---|---|
| App shell | Tauri 2 (WebView2) |
| UI | React 19, TypeScript (7 for `tsc`; 6 API kept for typescript-eslint, see ui/package.json), Vite, Tailwind CSS v4, shadcn/ui |
| UI state | Zustand (a mirror of the Rust-side model) |
| Timeline | Canvas 2D (not DOM, so it stays fast with thousands of clips) |
| Typed IPC | `tauri-specta` (TypeScript types generated from Rust) |
| Engine language | Rust (edition 2024, latest stable) |
| GPU rendering | `wgpu` (D3D12, WARP as the software fallback), WGSL shaders |
| Text / 2D graphics | `cosmic-text` + `glyphon`, `vello` (vectors, stickers, Lottie via `velato`) |
| Decode / encode | FFmpeg 8.1 (LGPL, shared) via `rsmpeg` 0.18 (ADR-0015); HW: D3D11VA/D3D12VA, NVENC/QSV/AMF |
| Audio | `cpal` (WASAPI), resampling via FFmpeg `swresample` |
| AI | `whisper-rs` (auto-captions), `ort` (ONNX Runtime + DirectML: background removal) |
| Media index / cache | SQLite (`rusqlite`) |
| Project format | JSON (`serde`) with a `schemaVersion` field + migrations |
| Tests | `cargo test`, `insta` (snapshots), golden-frame tests; Vitest for the UI |
| Installer | Tauri bundler → **NSIS** `.exe` (`currentUser` mode, no admin), WebView2 `embedBootstrapper` |
| Updates | `tauri-plugin-updater` + GitHub Releases |
| Code signing | None (private use, see "Amendment 2026-11-22: private use") |
| CI/CD | GitHub Actions on `windows-latest`: checks, NSIS installer + smoke test; `tauri-action` (build, release) |

## Architecture

```
┌──────────────── Tauri process (Rust) ──────────────────────────────┐
│                                                                    │
│  WebView2 (React UI)                    Preview window (wgpu)      │
│  media bin │ timeline │ inspector  ◄──► native child window placed │
│        ▲  invoke/events (tauri-specta)   over the UI's preview area│
│        │  media:// (thumbnails, waveforms)              ▲          │
│        ▼                                                │          │
│  app-core: project model, Command + Undo/Redo,          │ model    │
│            serialization, snapping, selection ──────────┘ snapshot │
│        │                                          (copy-on-write)  │
│  engine: media (FFmpeg, HW decode, cache, proxies)                 │
│          render graph (wgpu: transform, blend, filters,            │
│                        transitions, text, masks, keyframes)        │
│          audio (cpal, mixing, master clock)                        │
│          export (same graph → hardware encoder)                    │
│        │                                                           │
│  jobs: thumbnails, waveforms, proxies, AI (whisper, segmentation)  │
└────────────────────────────────────────────────────────────────────┘
```

Principles:

1. **Rust is the source of truth.** The UI sends commands (`invoke`). Rust applies them to the model,
   records them in the undo/redo history and emits events/patches back to the UI. The UI never mutates
   the model on its own.
2. **The preview is rendered natively by wgpu** in a child window placed over the preview rectangle of
   the UI. React reports the rectangle through `ResizeObserver` and a command. The engine draws the
   transform handles. Frames never go through IPC.
3. **Zero-copy on Windows:** hardware decode → GPU texture → wgpu, without a CPU round-trip.
4. **One render graph** for preview and export, so the export looks exactly like the preview.
5. **Audio is the master clock.** Video syncs to audio and drops frames when overloaded.
6. **Effects are data:** each filter/transition is a directory with `effect.json` (parameters, UI
   metadata) + `shader.wgsl`.
7. **Heavy UI assets** (thumbnails, waveforms) are served over a custom `media://` protocol, not
   through JSON IPC.

## Rationale

- **Modern:** Rust is memory-safe at C++ speed, wgpu is native WebGPU over D3D12/Vulkan, and
  React 19 + Tailwind v4 is the current state of the art for UI.
- **Easy installation:** Tauri produces a small NSIS installer (a few dozen MB including FFmpeg). It
  installs per user without admin rights and has a built-in auto-updater. WebView2 ships with
  Windows 10/11.
- **UI velocity:** React/TS + shadcn/ui makes it fast to build a rich consumer-editor interface.
- **Cross-platform (historical):** the same code builds on the Pi (Linux ARM64) for development and on
  Windows for release. Since 2026-11-22 this is no longer a requirement, and the decision rests on the
  reasons above.

Rejected:
- **Qt 6/C++:** mature, but an older ecosystem, slower UI development and no memory safety.
- **Electron:** installer of ~150 MB+ and high RAM use. It has the same preview problem as Tauri.
- **C#/WinUI 3:** Windows-only, so there would be no way to develop on the Pi. *(2026-11-22: this
  reason is historical, because Windows is now the only platform. The decision is not reopened: the
  stack stands on the reasons above, and the code is already built on it.)*

## Consequences and risks

- **Main risk: compositing the native wgpu window with WebView2.** This must be validated first, as a
  spike in stage 0 on Windows. Plan B: pass frames to the WebView through `ICoreWebView2SharedBuffer`
  (shared memory) and display them with WebGPU in the UI. This is slower but has no compositing issues.
- *(Historical since 2026-11-22.)* On Linux (Pi) the child-window mechanism works differently (GTK).
  A simpler development-only preview mode is acceptable there.
- *(Historical since 2026-11-22.)* The Pi 5 has hardware decode for HEVC only, so H.264 is decoded in
  software. Measure performance on Windows only.
- **Licensing:** FFmpeg is used only as an LGPL build, dynamically linked (DLLs next to the `.exe`).
  No x264/x265 (GPL). Encoding goes through NVENC/QSV/AMF and Media Foundation (OpenH264 opt-in only, F28).
- **Branding:** use our own name and assets. No CapCut logos, names or materials in the product.
- MSI (WiX) installers can only be built on Windows, so releases are built in CI on `windows-latest`.

## Amendment 2026-11-22: Windows is the only platform

*(Partly superseded on 2026-11-30: macOS is a second shipping platform, see "Amendment 2026-11-30"
below and ADR-0010. Windows stays the development and primary CI platform; the Linux rules stand.)*

Decided by the user on 2026-11-22.

- **Windows 10/11 x64 is the only platform** for shipping, development and CI. Linux ARM64 (Raspberry
  Pi 5, Debian 13) is no longer a development or CI platform, and requirement 4 is withdrawn.
- **Quality gates:** the local checks on the Windows development machine (`pnpm check`) are the
  gate. Windows CI runs only when started manually (`workflow_dispatch`, no push or PR trigger):
  an optional clean checkout running the same checks, plus the NSIS installer and the
  `--smoke-test`, used before a release or after packaging changes.
- **Existing Linux code paths** (the `frames` preview mode, the lavapipe software fallback,
  `cfg(not(windows))` branches) stay in the code for now but are no longer maintained or tested.
  Removing them is a separate, later decision (see the ADR-0005 amendment).
- **Unchanged:** the stack, the architecture principles and the licensing and branding rules.
  Performance budgets are measured on Windows hardware, including a low-end integrated-GPU machine.

## Amendment 2026-11-22: private use

Decided by the user on 2026-11-22.

- **Cutframe is for private, hobby use** (one person editing their own YouTube videos and Shorts), not
  a commercial or publicly distributed product. `CLAUDE.md` ("Purpose") states which features this
  rules out; the dropped rows are `n/a` in `docs/feature-catalog.md`.
- **No code signing:** Azure Trusted Signing / Authenticode is dropped. The installer stays unsigned;
  the SmartScreen warning on the user's own machine is accepted.
- **Unchanged for now:** the auto-updater, the LGPL-only FFmpeg rule and the branding rules. LGPL
  obligations only bite on distribution, so relaxing the FFmpeg licence rule (GPL encoders such as
  x264/x265) would be a separate decision with its own ADR.

## Amendment 2026-11-22: encoder chain (task 0380)

- The H.264 encoder chain is NVENC → Quick Sync → AMF → Media Foundation (hardware, then
  Microsoft's software encoder); OpenH264 only when `CUTFRAME_ENCODERS` names it (amended
  2026-11-29, below); HEVC uses the hardware encoders only. Details, probing
  and fallback rules: `docs/design/export.md`.
- OpenH264 is compiled into the pinned LGPL FFmpeg build, so Cisco's patent licence does not cover
  it. Amendment 2026-11-29 (releases are public): the app no longer uses it on its own; it is
  opt-in through `CUTFRAME_ENCODERS` for tests, CI and debugging (export.md decision F28). The code
  still ships in `avcodec-61.dll`.

## Amendment 2026-11-30: macOS as a second platform (ADR-0010)

Decided by the user on 2026-11-29/30 (task 0410). Details and rejected options: ADR-0010.

- **Platforms:** Windows 10/11 x64 stays the primary platform (development, primary CI,
  performance budgets). **macOS 13+ on Apple Silicon** (`aarch64-apple-darwin`) is a second
  shipping platform; no Intel or universal build (revisit trigger: a user with an Intel Mac).
  Linux stays unmaintained, with no CI.
- **Stack table, macOS column:** shell webview WKWebView; GPU wgpu on Metal (no software fallback,
  `unavailable` without an adapter); hardware decode VideoToolbox (copy-back first, zero copy
  later); encode `h264_videotoolbox` / `hevc_videotoolbox`; audio `cpal` on CoreAudio; FFmpeg our
  own LGPL shared build (dylibs in `Contents/Frameworks`); packaging an ad-hoc signed `.dmg` plus
  the updater bundle; CI a manual `macos-latest` (arm64) job. Requirement 2 (easy installation, no admin
  rights, automatic updates) applies on macOS too.
- **Principle 3 (zero copy)** applies to macOS only after the VideoToolbox zero-copy step (task
  0450); until then macOS copies decoded frames back to the CPU path.
- **Code signing:** still none on Windows. On macOS the bundle is ad-hoc signed only; Developer ID
  signing and notarization (task 0480) were dropped on 2026-12-31: the user will not pay for the
  Apple Developer Program.
- **Quality gates:** `pnpm check` on the Windows machine stays the primary gate. The manual
  macOS CI job is the gate for macOS-specific changes and runs before every release tag;
  manual tests on a real Mac are occasional (ADR-0010 decision 10).
- **Unchanged:** the stack, the architecture principles, the LGPL-only FFmpeg rule and the
  branding rules.

## Amendment 2026-12-27: FFmpeg 8.1 (ADR-0015)

- FFmpeg moves from 7.1 to **8.1** and `rsmpeg` from 0.17 to **0.18** (`rusty_ffmpeg` 0.16.7), on
  both platforms from the same source commit. The LGPL-only, dynamically linked rule is unchanged.
- NVENC now needs NVIDIA driver 570.0 or newer; older drivers fall back along the encoder chain.
