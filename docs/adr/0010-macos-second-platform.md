# ADR-0010: macOS as a second platform

- **Status:** Accepted
- **Date:** 2026-11-30
- **Amends:** ADR-0001 ("Amendment 2026-11-22: Windows is the only platform"), ADR-0005 (rule 1, §7)
- **Tasks:** 0410 (this ADR), 0420–0470 (implementation), 0480 (optional, deferred)

## Context

On 2026-11-29 the user asked for Cutframe to run on a friend's Mac. Since the ADR-0001 amendment of
2026-11-22, Windows 10/11 x64 is the only platform for shipping, development and CI, and
`CLAUDE.md` repeats that as a hard constraint. A port therefore needs a recorded decision.

Most of the code is platform-neutral (the `app-core` model, the render graph, WGSL, the React UI,
IPC), but every platform-facing piece was written for Windows only. The audit in task 0410 found:

- **FFmpeg:** `scripts/ffmpeg.json` pins a BtbN `win64-lgpl-shared` zip fetched by PowerShell.
  BtbN publishes no macOS builds, and Homebrew's `ffmpeg` links GPL parts (x264, x265).
- **Hardware decode:** `media/d3d12.rs` (D3D12VA frames shared with wgpu's device, `GpuFrame`)
  behind `cfg(windows)`; the other branches decode on the CPU.
- **Encode:** the encoder chain (NVENC → QSV → AMF → Media Foundation, OpenH264 opt-in) has no
  member that exists on macOS.
- **GPU and preview:** `render/gpu.rs` forces D3D12 (WARP fallback); the preview is a Win32
  `WS_CHILD` window over WebView2 (`preview/windows.rs`); the only non-Windows path is the legacy
  `frames` mode (ADR-0005 amendment 2026-11-22).
- **Shell:** the updater installs only on Windows; paths assume drive letters and case-insensitive
  comparison; the audio feeder raises its priority with `SetThreadPriority`; file opening assumes
  argv (macOS delivers files through `RunEvent::Opened`).
- **UI:** shortcuts and labels are `Ctrl+…`; the in-window `MainMenu` has no macOS app menu; the
  webview is WKWebView (Safari engine) instead of WebView2.
- **Packaging:** NSIS only; `release.yml` runs on `windows-latest` and `latest.json` lists only
  Windows platforms.

Constraints that shape the decision: the user has **no Mac**, a friend's Mac may be borrowed later
for occasional tests, the user has **not joined the Apple Developer Program**, and development stays
on Windows. Cutframe is a hobby project (`CLAUDE.md` "Purpose"), so the port must stay small.

## Decision

1. **macOS is the second supported platform; Windows stays the primary one.** Windows 10/11 x64
   remains the development machine, the primary CI platform and the platform performance budgets
   are measured on. Linux stays unmaintained (ADR-0001 and ADR-0005 amendments of 2026-11-22): no
   Linux CI, no effort to keep Linux builds working.
2. **Target: Apple Silicon only (M1 and later, `aarch64-apple-darwin`), macOS 13 (Ventura) or
   later.** No Intel (`x86_64-apple-darwin`) or universal build.
   - The deployment target is 13.0 everywhere it matters: Rust (`MACOSX_DEPLOYMENT_TARGET=13.0`),
     the FFmpeg build (`-mmacosx-version-min=13.0`) and the bundle
     (`bundle.macOS.minimumSystemVersion: "13.0"`).
   - **The WebKit floor is Safari 16.4.** WKWebView is the system WebKit, which macOS updates with
     Safari. The UI's CSS (Tailwind v4: cascade layers, `@property`, `color-mix()`) needs Safari
     16.4 or later; macOS 13.0 shipped with Safari 16.0 and receives 16.4+ through Software Update.
     The supported system is therefore "macOS 13 or later with updates installed"; the install
     guide says so. Nothing else in the stack needs more: Tauri 2 supports macOS 10.15+, Rust's
     aarch64 floor is 11.0, and wgpu's Metal backend and VideoToolbox decode and encode (including
     HEVC Main10) work on every Apple Silicon Mac.
   - **Revisit trigger:** a user with an Intel Mac. Intel would then be added as a separate
     `x86_64-apple-darwin` build (its own FFmpeg archive, `.dmg` and `darwin-x86_64` updater entry),
     not as a universal binary, with its own minimum macOS and weaker-hardware notes in a new
     amendment.
3. **GPU: wgpu on the Metal backend only** (`Backends::METAL`), the macOS equivalent of ADR-0005
   rule 1. There is no software fallback like WARP: every supported Mac has Metal, and without an
   adapter the app runs in the existing `unavailable` mode. `WGPU_BACKEND` stays a debugging
   override.
4. **Preview: native presentation, same contract as Windows** (ADR-0005 rules 2–6 and the
   amendments of 2026-11-22 and 2026-11-29 apply unchanged):
   - an `NSView` backed by a `CAMetalLayer`, added as a sibling **above** the WKWebView in the
     window's content view; wgpu presents into the layer from the `preview-render` thread;
   - `set_preview_rect` takes the same physical pixels relative to the webview's top-left corner;
     the shell converts them to points (`backingScaleFactor`) and to AppKit's y-up coordinates
     where needed, and keeps the layer's `contentsScale` and drawable size in physical pixels;
   - AppKit calls (creating the view, frame, hidden state) run on the main thread; the render
     thread only renders and presents;
   - visibility needs both inputs (ADR-0005 rule 3); nothing in the DOM draws over the preview
     (rule 4);
   - pointer input belongs to the webview (ADR-0005 amendment 2026-11-29): the view's `hitTest:`
     returns nil, so presses, moves, the wheel and the CSS cursor reach the WKWebView under it;
   - the layer is SDR (`Bgra8Unorm`, as on Windows); EDR output is out of scope.

   **Fallback:** the `frames` mode (ADR-0005 §5) may be used on macOS, and only there, as a
   fallback: automatically when the native view cannot be created, and as the macOS default if
   the native view fails the ADR-0005 §7 checks on a real Mac, until that failure is fixed. It
   stays forbidden on Windows. Using it on macOS makes the `frames` path maintained again **for
   macOS** (WKWebView); the Linux build stays unmaintained.
5. **Hardware decode: VideoToolbox, in two steps** (task 0450). Step 1 opens decoders with
   `AV_HWDEVICE_TYPE_VIDEOTOOLBOX` and copies frames back (`av_hwframe_transfer_data`, NV12/P010)
   into the existing CPU frame path, with the Windows fallback rules (unsupported codec or profile,
   minimum extent, device errors → software). Step 2, later and only if step 1 cannot hold the
   playback budget: zero copy `CVPixelBuffer` → `IOSurface` → `MTLTexture` per plane → wgpu
   through `wgpu-hal` Metal, a `GpuFrame` variant next to the D3D12 one.
6. **Encode: VideoToolbox** (task 0460). On macOS the H.264 chain is `h264_videotoolbox`, then
   the same encoder with software allowed; HEVC uses `hevc_videotoolbox` (Main and Main10) with
   the `hvc1` tag in MP4. OpenH264 keeps its Windows rule: opt-in through `CUTFRAME_ENCODERS` only
   (ADR-0001 amendment "encoder chain", export.md F28). Audio stays FFmpeg's native `aac` encoder
   on both platforms so the export is the same. The Windows chain is unchanged.
7. **FFmpeg: our own LGPL shared build** (task 0420). A `workflow_dispatch` job on a GitHub
   `macos-latest` arm64 runner builds FFmpeg (8.1 since ADR-0015) from source at the same release as the Windows
   pin: shared, no `--enable-gpl`, no `--enable-nonfree`, with `--enable-videotoolbox
   --enable-audiotoolbox`, install names `@rpath/lib*.dylib`. The archive, the exact configure line
   and the source commit are published as a release asset of this repository (tag
   `ffmpeg-macos-*`, never `v*`), pinned by sha256 in `scripts/ffmpeg.json` next to the Windows
   entry (`macos-arm64`). The dylibs ship in `Cutframe.app/Contents/Frameworks` with an
   `@executable_path/../Frameworks` rpath. The licence check that guards the Windows build runs on
   this one too, and the About dialog's FFmpeg notice and source offer name it.
8. **Distribution: an ad-hoc signed `.dmg`, no Apple Developer ID** (task 0470). The bundle is
   ad-hoc signed (`signingIdentity: "-"`; arm64 code must carry a signature to run at all). It is
   not notarized, so on first launch Gatekeeper blocks it until the user allows it once:
   System Settings → Privacy & Security → Open Anyway (macOS 15 removed the Control-click bypass),
   or `xattr -dr com.apple.quarantine /Applications/Cutframe.app`. `docs/install-macos.md`
   documents this. Developer ID signing and notarization (task 0480) are **deferred**: they need
   the Apple Developer Program, which the user has not joined, and the task stays optional until
   the user decides otherwise.
9. **Updates: the existing updater, one feed.** `tauri-plugin-updater` updates the macOS bundle
   from a `Cutframe.app.tar.gz` signed with the existing minisign key
   (`TAURI_SIGNING_PRIVATE_KEY`). The minisign signature is independent of Apple code signing, so
   updates are verified with or without a Developer ID. One `latest.json` per release lists the
   Windows entries and `darwin-aarch64`. The release stays a draft until every asset of both
   platforms is uploaded (the current rule). No admin rights: the friend installs into
   `/Applications` (as an admin user) or `~/Applications`, and the app updates in place.
10. **Quality gates.**
    - **Windows stays the primary gate.** `pnpm check` on the Windows machine before every commit,
      as today; for a change that does not touch macOS-specific code, that is the whole gate.
    - **The macOS gate is a manual CI job.** `ci.yml` gets a `macos-latest` (arm64) job, still
      `workflow_dispatch` only (no push or PR trigger), that sets up FFmpeg, runs the `pnpm check`
      steps, builds the app bundle and runs the smoke test. A change to macOS-specific code
      (`cfg(target_os = "macos")` branches, macOS packaging, the macOS FFmpeg build or setup)
      passes this job before it is pushed. Shared code is checked by it before every release tag,
      because the release builds macOS anyway.
    - **Manual tests on a real Mac are occasional.** No Mac is available now. When the friend's
      Mac is available, the user (or the friend, following written steps) runs a manual test
      before a release that changes macOS code. A task whose only open items are manual Mac tests may move
      to `done/` with those items marked "not manually tested", as is already done for
      `pnpm dev` checks on Windows.
    - GPU tests on the runner use its Metal device; if the runner has none, they are skipped with a
      logged reason, never silently. Golden frames are shared between D3D12 and Metal within the
      existing tolerances; task 0430 decides per-platform references only if Metal exceeds them.
      *Amended 2026-12-10 (task 0495):* Metal exceeds them in the `adjust` shader's `pow`/`exp2`
      (up to 5/255 on a fifth of the pixels) and in rotated sampling. The references stay shared;
      on macOS a frame may differ by up to 16/255 on any share of pixels, which still catches a
      broken shader. Every macOS frame beyond the WARP limit is logged and uploaded with the run
      (`golden-frames-macos`), so per-platform references can be added from it if ever needed.
11. **Platform-specific code** lives behind `cfg(target_os = "macos")` and `cfg(windows)`. The
    legacy `cfg(not(windows))` branches are reused for macOS only where they are correct there
    (task 0430 audits each site). The UI detects the platform once (Tauri `platform()`) and maps
    `Mod` to ⌘ on macOS and Ctrl elsewhere; Rust never sends display text (ADR-0003).

## Rationale

- **Apple Silicon only:** every Mac sold since 2021 is Apple Silicon, and macOS 26 is the last
  release for Intel Macs. An Intel build would double the FFmpeg build, the CI jobs, the release
  assets and the test matrix (with weaker hardware: HEVC Main10 hardware decode only from Kaby
  Lake) for a machine nobody uses today. The revisit trigger in decision 2 keeps the door open.
- **macOS 13:** every Apple Silicon Mac runs macOS 13 or later (M1 models with updates, newer ones
  out of the box), and its updated WebKit covers Tailwind v4. Going lower (11, 12) would add OS
  versions nobody can test, since CI runners only offer current releases.
- **Native preview:** the only presentation without a CPU round trip per frame (`CLAUDE.md`
  rule 2), and it keeps ADR-0005's contract, so the UI code does not change. A sibling `NSView`
  above the webview is the direct counterpart of the Win32 child window.
- **VideoToolbox copy-back first:** a few dozen lines on top of the existing CPU frame path, shared
  fallback rules, measurable before the bigger zero-copy work; the zero-copy step only happens if
  the numbers demand it (YAGNI).
- **Own FFmpeg build:** there is no prebuilt LGPL-only macOS FFmpeg we could pin; building it in
  our own CI keeps the configure line, the source offer and the sha256 under our control.
- **Ad-hoc signing:** free and enough for a few known users; minisign keeps updates verified.
- **CI as the macOS gate:** with no Mac, a clean `macos-latest` runner is the only automated
  evidence; running it manually matches the existing Windows CI policy.

Rejected:

- **Intel builds now (separate or universal):** cost above; revisit trigger in decision 2. A
  universal binary would also need a `lipo` merge of two FFmpeg builds and double every dylib in
  one download.
- **macOS 12 as the minimum:** no user needs it, and it cannot be tested.
- **`frames` mode as the main macOS preview:** a CPU read-back and copy per frame; too slow for 4K
  playback, and it contradicts ADR-0005's native-first rule. Kept as the fallback only.
- **A separate borderless top-level window for the preview:** focus, z-order and Spaces problems;
  rejected for Windows in ADR-0005 for the same reasons.
- **WebGPU inside WKWebView:** decode surfaces and the render graph live in the native device; see
  ADR-0005 "Rejected".
- **Homebrew FFmpeg, or a third-party macOS build:** Homebrew links GPL x264/x265; other builds are
  either GPL, static, or not reproducible with a known configure line.
- **Apple Developer ID signing and notarization now:** 99 USD per year, which the user has not
  chosen to pay; kept as optional task 0480.
- **A Mac development machine or a rented remote Mac as a gate:** cost and setup out of proportion for
  a hobby project; the manual CI job covers builds and tests.
- **`cargo check --target <arch>-apple-darwin` on Windows as a gate:** the FFmpeg bindings and the
  Objective-C crates need macOS headers and SDKs; the CI job is simpler and complete.
- **Reviving Linux** as a step towards "Unix" support: not requested; macOS shares little of the
  Linux presentation (GTK) or packaging code.

## Consequences and risks

- **Untested on hardware.** Until the friend's Mac is used, the native preview, VideoToolbox
  decode and encode, audio and the updater are verified only on a virtualised CI runner. ADR-0005
  §7 checks on macOS (z-order, scale factors, minimise and full screen, hiding for dialogs, 1080p60
  present rate) are recorded in this ADR when done; a failure switches macOS to the `frames`
  fallback (decision 4) and reopens the preview part of this ADR.
- **CI runners are virtual machines** with a paravirtual Metal device and possibly no hardware
  VideoToolbox. Smoke and GPU tests prove that the code runs, not that it is fast; performance on
  macOS is not measured until a real Mac is available, and budgets stay Windows-measured.
- **Gatekeeper friction:** every new install needs "Open Anyway" once. If the bundle's signature
  is broken (for example a dylib changed after signing), macOS reports the app as "damaged"
  instead; the signing step must sign the dylibs and then the bundle, and `codesign --verify
  --deep --strict` runs in CI. A quarantined app started from the `.dmg` or Downloads runs
  translocated (read-only, random path) and cannot update itself; the install guide says to drag
  it to Applications first.
- **macOS 13 is not tested.** GitHub's runners run newer releases; the deployment target keeps
  the binaries loadable on 13, but behaviour there is unverified. A Mac without updates (WebKit
  below 16.4) renders the UI wrongly; the app does not detect this, the install guide asks for
  updates.
- **WKWebView differences** (CSS, canvas, drag and drop, scrollbars, `media://localhost/` URLs,
  fonts, IME) can break the UI on macOS only; task 0430 checks them. macOS also needs a native app
  menu with at least the standard Edit items, or ⌘C/⌘V/⌘Z do not reach text fields in the webview;
  task 0430 decides between a full native menu from the action registry and a minimal one beside
  the in-window `MainMenu`.
- **File systems:** APFS volumes are usually case-insensitive but can be case-sensitive, and paths
  have no drive letters. `media_paths.rs` must not assume either case behaviour on macOS.
- **Every Windows-facing rule stays:** NSIS `currentUser`, no admin rights, LGPL-only FFmpeg,
  no Authenticode signing (ADR-0001 amendment "private use"), the `app.cutframe.editor`
  identifier (also the macOS bundle identifier), no CapCut names or assets.
- **Maintenance cost:** platform branches in the preview, decode, encode, updater and paths, a
  second FFmpeg pin to update, and a macOS release job. Shared-code changes can break macOS
  without anyone noticing until the next manual macOS CI run; the release rule in decision 10
  catches that at the latest before a tag.
