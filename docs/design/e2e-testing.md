# End-to-end and AI-driven app testing

- **Status:** Proposed (2026-11-30), implemented by task 0490
- **Scope:** how an AI agent (Claude Code on the Windows PC, or a CI job) drives the real Cutframe
  app: clicks the UI, checks state, captures the preview and records results. Covers Windows
  (WebView2) now and macOS (WKWebView, ADR-0010) once the port runs.

## 1. Problem

Unit tests (Vitest, `cargo test`, golden frames) cover the parts. Nothing exercises the assembled
app: the feature catalog has many rows that end with "manual check in `pnpm dev` on Windows
pending", and no person runs those checks often. An agent can run them if it can:

1. drive the UI in the real webview (click, type, keyboard shortcuts, read the DOM);
2. get past native dialogs (file open/save) that no webview driver can reach;
3. see the preview, which is **not in the webview**: on Windows it is a native child window over
   WebView2 (ADR-0005), so a webview screenshot shows an empty rectangle there;
4. run without touching the user's own preferences, recent projects and autosave files;
5. run the same scenarios on macOS, where only CI is available (no Mac, ADR-0010).

## 2. Options considered

| Option | Windows | macOS | App changes | Verdict |
|---|---|---|---|---|
| **Playwright over CDP** (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`, `chromium.connectOverCDP`) | yes, full Playwright incl. Playwright MCP (`--cdp-endpoint`) | **no**: WKWebView has no CDP | none | interactive layer on Windows |
| **WebdriverIO + `@wdio/tauri-service`**, embedded provider (`tauri-plugin-wdio-webdriver`, plus `tauri-plugin-wdio` for `browser.tauri.execute`, IPC mocks and log capture) | yes | **yes** (the only way the official Tauri docs list for macOS, page updated 2026-11-25) | debug/feature-gated Rust plugins | **scripted suite** |
| `tauri-driver` + msedgedriver (official, external provider) | yes | no (no WKWebView driver) | none | fallback provider on Windows only |
| `tauri-plugin-playwright` (`@srsholmes/tauri-playwright`, 0.3) | yes | yes | Rust plugin | single maintainer, young; not chosen |
| `tauri-webdriver-automation` (macOS-only WebDriver, 0.1.x) | no | yes | Rust plugin | superseded by the wdio embedded provider |
| MCP bridge (`@hypothesi/tauri-mcp-server` + `tauri-plugin-mcp-bridge`) | yes | yes | Rust plugin | reconsider if interactive AI testing on macOS is ever needed |
| **Computer use** (Claude desktop app screenshots and controls the real screen) | yes | yes (on a Mac, rarely) | none | **visual layer** for what only the real screen shows |

## 3. Decision

Three layers, each used for what only it does well:

1. **Scripted suite: WebdriverIO + `@wdio/tauri-service` (embedded provider).** One set of specs in
   `e2e/` runs on Windows (locally on the PC, `pnpm e2e`) and in the manual macOS CI job. It is the
   only option that reaches WKWebView with the Tauri project's own recommendation behind it, so
   the macOS gate (ADR-0010) gets real UI coverage without a Mac. The plugins are compiled only
   with a cargo feature `e2e` (off by default, never enabled by `release.yml`), so shipped builds
   carry no WebDriver server. If the embedded provider misbehaves on WebView2, the Windows run
   switches to the `external` provider (`tauri-driver` + msedgedriver) with the same specs.
2. **Interactive AI testing on Windows: Playwright MCP over CDP.** `pnpm e2e:app` starts the e2e
   build with `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222` and an isolated
   data folder; Claude Code on the PC connects Playwright MCP with
   `--cdp-endpoint http://127.0.0.1:9222` and explores freely (accessibility snapshots, clicks,
   console and network logs, `evaluate` for IPC). No app code is needed for this layer. Findings
   that should stay checked become WebdriverIO specs.
3. **Visual checks: preview readback plus computer use.**
   - *Content* of the preview: the existing `media://…/preview/frame?w=&h=` route renders the
     current frame offscreen through the same render graph as the native window (ADR-0005 rule 6,
     CLAUDE.md rule 3) and returns RGBA. An e2e helper fetches it from the page, writes a PNG next
     to the test results and optionally compares it with a tolerance (same metric as
     `crates/engine/tests/golden.rs`). This covers "the clip/text/transform shows up correctly".
   - *Presentation* (child window z-order and alignment, HDR look on the real display, playback
     smoothness, the hide-for-overlay rule of ADR-0005 §4): only the real screen shows these.
     A short checklist in `docs/testing-e2e.md` is run by Claude with computer use through the
     Claude desktop app on the PC, on demand, not on every change. The smoke test keeps covering
     "frames are presented" in CI.

Rejected as the main tool: Playwright alone (no macOS path without a young third-party plugin),
computer use alone (slow, flaky coordinates, no assertions, cannot run in CI).

## 4. Test hooks in the app (feature `e2e` only)

All of these compile only with `--features e2e` (Rust) or `VITE_E2E=1` (UI); a release build has
none of them, and a unit test asserts that the default feature set does not register the plugins.

| Hook | Why |
|---|---|
| `tauri-plugin-wdio-webdriver`, `tauri-plugin-wdio` registered in `lib.rs` | embedded WebDriver server, `browser.tauri.execute`, IPC mocks |
| `CUTFRAME_DATA_DIR=<dir>` overrides app data, config, cache and log folders | tests never touch the user's preferences, recent list, autosave or logs |
| updater check off, single instance off (`CUTFRAME_SINGLE_INSTANCE` already exists) | no network, parallel test app next to a normal one |
| native dialogs: specs mock `plugin:dialog|open` / `plugin:dialog|save` with `tauri-plugin-wdio` IPC mocks; Playwright MCP sessions call the same import/open commands through `invoke` | no native file dialog ever opens |
| `data-testid` on the controls the specs use (menus, media bin items, inspector fields, export dialog) | stable selectors that survive copy and i18n changes |
| `window.__cutframeE2E` (UI, `VITE_E2E` only): read-only timeline geometry (time ↔ x, track ↔ y, clip rectangles) and the current model snapshot from the stores | the timeline is a canvas, so specs need coordinates to click and drag clips |

No hook adds model logic to TypeScript or bypasses commands: specs change the project only through
the UI or through the existing tauri-specta commands (CLAUDE.md architecture rule 1).

## 5. Fixtures and scenarios

Fixtures come from `crates/engine/tests/fixtures/media/` (generated by its `generate.sh`), so no
new binary media enters the repository: `h264-aac.mp4`, `hevc-hlg-dv84.mov` (HDR phone-like),
`hevc-portrait-cw90-vfr.mov` (rotated, VFR), `image.png`, `mono-48k.wav`.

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

- **Windows (PC):** `pnpm e2e` (builds `cargo build --features e2e` once, then runs the specs) via
  Remote Control in the task's worktree, like other long runs. Not part of `pnpm check`: it needs
  a built app and takes minutes. Run it for changes to user-facing flows and before a release tag.
- **Windows CI:** optional step in the manual `ci.yml` job after the smoke test.
- **macOS CI:** a step in the manual macOS job from task 0470 (Apple Silicon runner). This is the
  macOS UI gate until someone tests on a real Mac.
- **Interactive:** `pnpm e2e:app` + Playwright MCP, Windows only.

## 7. Risks

- `@wdio/tauri-service` embedded provider and its plugins are young: pin exact versions, check
  their licences with `cargo deny` (MIT expected), keep the `external` provider as the Windows
  fallback.
- The WebView2 CDP port is open only on `127.0.0.1` and only in the e2e build started by the
  script; never set the variable for a normal run.
- Canvas interactions depend on `__cutframeE2E` geometry staying in sync with the renderer of the
  timeline; a Vitest test checks the helper against the timeline layout code.
- Preview readback checks the render graph, not the native presentation; presentation stays with
  the smoke test and the computer-use checklist.
