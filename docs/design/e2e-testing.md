# End-to-end and AI-driven app testing

- **Status:** Proposed (2026-11-30), implemented by task 0490. Revised the same day: Windows only
  (the user has only a Windows PC; macOS is assumed to work and is not tested end to end).
- **Scope:** how an AI agent (Claude Code on the Windows PC) drives the real Cutframe app: clicks
  the UI, checks state, captures the preview and records results.

## 1. Problem

Unit tests (Vitest, `cargo test`, golden frames) cover the parts. Nothing exercises the assembled
app: the feature catalog has many rows that end with "manual check in `pnpm dev` on Windows
pending", and no person runs those checks often. An agent can run them if it can:

1. drive the UI in the real webview (click, type, keyboard shortcuts, read the DOM);
2. get past native dialogs (file open/save) that no webview driver can reach;
3. see the preview, which is **not in the webview**: on Windows it is a native child window over
   WebView2 (ADR-0005), so a webview screenshot shows an empty rectangle there;
4. run without touching the user's own preferences, recent projects and autosave files.

## 2. Options considered

| Option | App changes | Verdict |
|---|---|---|
| **Playwright over CDP** (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`, `chromium.connectOverCDP`) | none for the connection | **chosen**: full Playwright for scripted specs, and the same connection serves Playwright MCP (`--cdp-endpoint`) for interactive AI testing |
| WebdriverIO + `@wdio/tauri-service` (embedded provider, Rust plugins) | Rust plugins | its advantage is macOS (WKWebView) support, which is not needed; more moving parts |
| `tauri-driver` + msedgedriver (official WebDriver) | none | works, but WebDriver is weaker than Playwright for agents (no MCP, no accessibility snapshots, slower) |
| MCP bridge (`@hypothesi/tauri-mcp-server` + `tauri-plugin-mcp-bridge`) | Rust plugin | unofficial; Playwright MCP gives the same on Windows without a plugin |
| **Computer use** (Claude desktop app screenshots and controls the real screen) | none | **visual layer** for what only the real screen shows |

## 3. Decision

Playwright over CDP to WebView2 is the single automation stack. Three layers:

1. **Scripted suite: Playwright Test** in `e2e/`. A global setup starts the e2e build of the app
   with the CDP port on `127.0.0.1` and an isolated data folder, connects with
   `chromium.connectOverCDP`, and the specs drive the existing page. `pnpm e2e` runs it on the PC
   (via Remote Control, like other long runs).
2. **Interactive AI testing: Playwright MCP over the same CDP port.** `pnpm e2e:app` starts the
   same build and leaves it running; Claude Code connects Playwright MCP with
   `--cdp-endpoint http://127.0.0.1:9222` and explores freely (accessibility snapshots, clicks,
   console and network logs, `evaluate` for IPC). Findings worth keeping become specs.
3. **Visual checks: preview readback plus computer use.**
   - *Content* of the preview: the existing `media://…/preview/frame?w=&h=` route renders the
     current frame offscreen through the same render graph as the native window (ADR-0005 rule 6,
     CLAUDE.md rule 3) and returns RGBA. An e2e helper fetches it from the page, writes a PNG next
     to the test results and optionally compares it with a tolerance (same metric as
     `crates/engine/tests/golden.rs`). This covers "the clip/text/transform shows up correctly".
   - *Presentation* (child window z-order and alignment, HDR look on the real display, playback
     smoothness, the hide-for-overlay rule of ADR-0005 §4): only the real screen shows these.
     A short checklist in `docs/testing-e2e.md` is run by Claude with computer use through the
     Claude desktop app on the PC, on demand, not on every change. The CI smoke test keeps
     covering "frames are presented".

macOS: not tested end to end (no Mac available). Nothing in this design is macOS-specific, and the
hooks below compile on every platform, so a later macOS run would only need a WebDriver-based
runner, not app changes.

## 4. Test hooks in the app (e2e build only)

The hooks compile only with the cargo feature `e2e` (Rust) or `VITE_E2E=1` (UI). A release build
has none of them; a unit test asserts that the default build ignores the variables below.

| Hook | Why |
|---|---|
| `CUTFRAME_DATA_DIR=<dir>` overrides app data, config, cache and log folders | tests never touch the user's preferences, recent list, autosave or logs |
| updater check off, single instance off (`CUTFRAME_SINGLE_INSTANCE` already exists) | no network, test app can run next to a normal one |
| one dialog wrapper `ui/src/lib/dialogs.ts` used by every `@tauri-apps/plugin-dialog` call; in a `VITE_E2E` build it first takes queued answers from `window.__cutframeE2E.dialogs` | no native file dialog ever opens; specs queue the paths they want to "pick" |
| `data-testid` on the controls the specs use (menus, media bin items, inspector fields, export dialog) | stable selectors that survive copy and locale changes |
| `window.__cutframeE2E` (UI, `VITE_E2E` only): the dialog queue, read-only timeline geometry (time ↔ x, track ↔ y, clip rectangles) and the current model snapshot from the stores | the timeline is a canvas, so specs need coordinates to click and drag clips |

No hook adds model logic to TypeScript or bypasses commands: specs change the project only through
the UI or through the existing tauri-specta commands (CLAUDE.md architecture rule 1). The CDP port
is set only by the e2e scripts, never for a normal run.

## 5. Fixtures and scenarios

Fixtures come from `crates/engine/tests/fixtures/media/` (generated by its `generate.sh`), so no
new binary media enters the repository: `h264-aac.mp4`, `hevc-hlg-dv84.mov` (HDR phone-like),
`hevc-portrait-cw90-vfr.mov` (rotated, VFR), `image.png`, `mono-48k.wav`.

### Real test media (prepared by the user, not committed)

The generated fixtures prove formats work; real phone footage finds what they miss (metadata,
sizes, HDR flavours, long files). The user keeps a folder of real files on the PC, outside the
repository (size and privacy), e.g. `D:\cutframe-testmedia\`. Specs and agents read it from
`CUTFRAME_TEST_MEDIA`; specs that need it are skipped with a reason when it is not set.

| File | Why |
|---|---|
| iPhone 4K HEVC HDR (Dolby Vision / HLG), 30 fps, ~30 s | the main source; HDR → SDR tone mapping, hardware decode |
| iPhone or Android 4K60 HEVC | decode and playback load |
| Android HEVC HDR10 (PQ), if available | the other HDR flavour |
| portrait 9:16 phone video, ~30 s | Shorts, rotation metadata |
| slow motion 120/240 fps clip | VFR and high frame rate, speed changes |
| 1080p H.264 SDR MP4 (older phone or screen recording) | the common SDR case |
| one long clip, 5–10 min | scrubbing, thumbnails, waveform, autosave timing |
| photos: iPhone HEIC, JPG with EXIF rotation, PNG with transparency | stills on the timeline |
| audio: MP3 song, WAV voice-over, M4A voice memo | music track, mixing, waveforms |
| a copy of one clip in a folder with Polish letters and spaces (`D:\testy wideo\źdźbło ąę\`) | non-ASCII Windows paths |
| a truncated copy of a video (first few MB cut off with a hex editor or `fsutil`) | readable error, no crash |

The relink scenario renames or moves a copy at run time, so no "missing" file has to be prepared.

First scenarios (one spec file each):

1. launch, home screen, new project, save, reopen from the recent list;
2. import (incl. HEVC HLG and the portrait VFR clip), thumbnails appear, missing-media relink;
3. add to timeline, select, move, trim, split, delete, undo/redo (model snapshot checked);
4. transform in the inspector, preview readback shows the change;
5. add a title, edit text and style, preview readback shows it;
6. playback start/stop with Space, playhead advances;
7. export a 2-second 1080p H.264 file, then probe it (duration, size, streams) with `ffprobe`
   from `.ffmpeg/`;
8. preferences: switch to the Polish locale and back, restart keeps it.

They also close the "manual check in `pnpm dev` on Windows pending" rows in
`docs/feature-catalog.md` where a spec covers the check.

## 6. Where it runs

- **PC:** `pnpm e2e` via Remote Control in the task's worktree. Not part of `pnpm check`: it needs
  a built app and takes minutes. Run it for changes to user-facing flows and before a release tag.
- **Windows CI:** optional step in the manual `ci.yml` job after the smoke test.
- **Interactive:** `pnpm e2e:app` + Playwright MCP on the PC.

## 7. Risks

- `connectOverCDP` to WebView2 exposes fewer features than a Playwright-launched browser (no
  tracing of the browser start, no new contexts); specs use the existing page only.
- Canvas interactions depend on `__cutframeE2E` geometry staying in sync with the timeline
  renderer; a Vitest test checks the helper against the timeline layout code.
- Preview readback checks the render graph, not the native presentation; presentation stays with
  the smoke test and the computer-use checklist.
