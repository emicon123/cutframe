# Task 0410: macOS as a second platform (ADR)

**Tier:** 2 · **Agents:** **user**, `architect` · **Depends on:** `0400`
**Spec:** `docs/adr/0001-tech-stack.md`, `docs/adr/0005-preview-presentation-per-platform.md`, `CLAUDE.md`

## Why

The user wants a friend to install Cutframe on a Mac (request of 2026-11-29). Today Windows 10/11 x64
is the only platform by decision (ADR-0001 amendment 2026-11-22, CLAUDE.md "Hard constraints"), so a
macOS port first needs a recorded decision that amends both. Tasks 0420–0470 implement it; 0480
(signing and notarization) is optional.

## Windows-specific code found on 2026-11-29 (input for the ADR)

- **FFmpeg:** `scripts/ffmpeg.json` pins a BtbN `win64-lgpl-shared` zip; `scripts/fetch-ffmpeg.ps1`
  and `scripts/check-ffmpeg-license.ps1` are PowerShell; `tauri.conf.json` bundles
  `../.ffmpeg/bin/*.dll`. BtbN ships no macOS builds, and Homebrew's `ffmpeg` is built with GPL
  parts (x264, x265), so it cannot be used.
- **Hardware decode:** `crates/engine/src/media/d3d12.rs` (D3D12VA frames shared with wgpu's own
  device, `GpuFrame`), wired in through `#[cfg(windows)]` in `media/readers/{mod,worker}.rs`,
  `media/frame.rs`, `render/{compositor,frames}.rs`. The `cfg(not(windows))` branches fall back to
  CPU frames.
- **Encode:** `export/encoders.rs` probes `*_nvenc`, `*_qsv`, `*_amf`, `h264_mf`/`hevc_mf`
  (Media Foundation) and opt-in OpenH264; `export/{output,run}.rs` have `cfg(windows)` branches.
- **GPU:** `render/gpu.rs` forces `Backends::DX12` on Windows (ADR-0005 rule 1); WARP fallback.
- **Preview:** `src-tauri/src/preview/windows.rs` is a Win32 `WS_CHILD` window over WebView2;
  `preview/mod.rs` has 12 `cfg(windows)` sites; the non-Windows path is the legacy `frames` mode.
- **Shell:** `updater.rs` installs updates only on Windows (`install_ready`); `smoke_test.rs`,
  `media_paths.rs` (drive letters, case-insensitive paths), `audio/feeder.rs`
  (`SetThreadPriority`); file associations and single instance assume argv (macOS delivers files
  through `RunEvent::Opened`).
- **UI:** shortcuts and their labels are `Ctrl+…` (`features/editor/shortcuts.ts`, `actions.ts`);
  the in-window `MainMenu` has no macOS app menu; WKWebView instead of WebView2.
- **Packaging:** `bundle.targets: ["nsis"]`, `release.yml` runs on `windows-latest` only and writes
  `latest.json` with `windows-x86_64` entries only; `ci.yml` is Windows only.

## Scope

- **user:** confirm the open questions below (the architect proposes defaults).
- **architect:** ADR-0009 "macOS as a second platform", amending ADR-0001 and ADR-0005, and update
  `CLAUDE.md` ("What this is", "Hard constraints", "Quality gates") and
  `docs/architecture/README.md`. Decide:
  - **targets:** Apple Silicon only (`aarch64-apple-darwin`) or also Intel/universal; minimum macOS
    version (proposal: arm64 only, macOS 13+).
  - **preview presentation** on macOS: a native `NSView` with a `CAMetalLayer` over the WKWebView
    (same contract as the Win32 child window: rect, visibility, pointer rule), with the `frames`
    mode as the fallback if the native view fails the ADR-0005 §7 checks.
  - **hardware decode:** VideoToolbox with a copy back to CPU frames first, zero-copy
    `CVPixelBuffer` → `IOSurface` → Metal texture → wgpu later (task 0450).
  - **encode:** `h264_videotoolbox` / `hevc_videotoolbox` in the encoder chain (task 0460).
  - **FFmpeg:** our own LGPL shared build from source in CI with VideoToolbox/AudioToolbox, dylibs
    in `Contents/Frameworks`, pinned by sha256 (task 0420).
  - **distribution:** an unsigned (ad-hoc signed) `.dmg` first, with documented "Open Anyway"
    steps; Developer ID signing + notarization only if the user buys the Apple Developer Program
    (task 0480). The updater signature (minisign) is independent of Apple signing.
  - **quality gates:** Windows stays the development machine; macOS is checked by a manual
    `macos-latest` CI job plus manual tests on a real Mac. Say who tests on a Mac and how often.
- **architect:** add macOS rows to `docs/feature-catalog.md` (one per task 0420–0480).

## Open questions for the user

- Is there a Mac available for testing (the friend's, or another), and which model/macOS version?
- Apple Developer Program (99 USD/year) now, later or never?

## Done when

- ADR-0009 is accepted, ADR-0001 and ADR-0005 carry amendments pointing to it, and `CLAUDE.md`
  no longer says Windows is the only platform
- tasks 0420–0480 are updated if the ADR changes their scope
- no production code changes in this task

## Status (2026-11-30)

Done (docs only, no production code). ADR-0009 was already taken by text rendering (task 0510), so
the decision is **ADR-0010** `docs/adr/0010-macos-second-platform.md`.

- [x] **ADR-0010 accepted;** ADR-0001 and ADR-0005 carry 2026-11-30 amendments pointing to it;
  `CLAUDE.md` ("What this is", "Hard constraints", Stack/Packaging, "Quality gates") no longer says
  Windows is the only platform; `docs/architecture/README.md` and `00-repository-and-stack.md`
  mark macOS as a Target.
- [x] **Feature catalog:** section "Platform: macOS", F2.106–F2.112 (tasks 0420–0480).
- [x] **Tasks 0420–0480 updated:** ADR-0010 references, Apple Silicon only (no `darwin-x86_64`),
  deployment target 13.0, the WebKit floor (Safari 16.4), the macOS CI job as the gate, manual
  checks on the friend's Mac or "not manually tested", SDR preview and the macOS-only `frames`
  fallback (0440), zero copy only if copy-back misses the budget (0450), 0480 deferred.
- User answers: Apple Silicon only (M1–M4), macOS 13+; no Mac available now, a friend's Mac later
  for occasional manual tests; Apple Developer Program not joined (0480 deferred). Intel is a
  revisit trigger (a user with an Intel Mac), not in scope.
