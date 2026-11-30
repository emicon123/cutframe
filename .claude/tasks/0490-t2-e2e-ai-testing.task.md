# Task 0490: End-to-end and AI-driven app testing

**Tier:** 2 · **Agents:** `devops`, `backend`, `frontend` · **Depends on:** none for Windows; `0470` for the macOS CI step
**Spec:** `docs/design/e2e-testing.md`, ADR-0005 (native preview), ADR-0010 (macOS gate), `CLAUDE.md`

## Why

Many feature-catalog rows end with "manual check in `pnpm dev` on Windows pending", and the macOS
port has no Mac to check the UI on. An AI agent should be able to drive the real app: a scripted
suite that runs on Windows and in the macOS CI job, interactive exploration on the PC, and a way to
see the native preview, which is outside the webview.

## Scope

Phase A (Windows, can start now):

- **backend:** cargo feature `e2e` in `src-tauri` (off by default, never used by `release.yml`):
  registers `tauri-plugin-wdio-webdriver` and `tauri-plugin-wdio` (exact versions pinned,
  `cargo deny` clean), honours `CUTFRAME_DATA_DIR` for app data, config, cache and logs, turns the
  updater check off and single instance off. A unit test asserts the default build registers none
  of this.
- **frontend:** `VITE_E2E=1` build flag; `window.__cutframeE2E` with read-only timeline geometry
  (time ↔ x, track ↔ y, clip rectangles) and the current model snapshot, with a Vitest test
  against the timeline layout code; `data-testid` on the controls the specs use. No model logic
  in TypeScript.
- **devops:** `e2e/` package (WebdriverIO + `@wdio/tauri-service`, embedded provider, exact
  versions): config, helpers for IPC dialog mocks (`plugin:dialog|open`/`save`), preview readback
  (`media://…/preview/frame` → PNG + tolerant compare like `crates/engine/tests/golden.rs`),
  `ffprobe` checks; fixtures taken from `crates/engine/tests/fixtures/media/`.
- **devops:** root scripts `pnpm e2e` (build with `--features e2e` + `VITE_E2E=1`, run all specs,
  results and screenshots in `e2e/results/`, git-ignored) and `pnpm e2e:app` (start that build
  with `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222` on `127.0.0.1` and a
  temp `CUTFRAME_DATA_DIR`, for Playwright MCP with `--cdp-endpoint http://127.0.0.1:9222`).
- **devops + frontend + backend:** the eight first scenarios from the design §5 as spec files.
- **devops:** `docs/testing-e2e.md`: how to run the suite, how Claude Code connects Playwright MCP
  for exploratory tests (registered locally, not committed), and the computer-use checklist for
  presentation checks (preview z-order and alignment, hide for overlays, HDR look, playback
  smoothness). Optional manual-`ci.yml` step that runs `pnpm e2e` after the smoke test.
- **all:** update the feature-catalog rows whose pending manual check a spec now covers;
  `docs/architecture/` mentions the `e2e` feature and hooks; `CLAUDE.md` quality gates say when to
  run `pnpm e2e` (user-facing flow changes, before a release tag).

Phase B (macOS, after `0470`):

- **devops:** the manual macOS CI job runs `pnpm e2e` on the arm64 runner; specs that cannot run
  there are skipped with a reason, not deleted.
- **backend:** any `cfg(target_os = "macos")` fixes the embedded provider needs, without changing
  Windows behaviour.

Out of scope: a Linux run, interactive AI testing on macOS (reconsider the Tauri MCP bridge from the
design §2 if needed), testing the NSIS installer UI (the CI smoke test covers it).

## Done when

- `pnpm e2e` passes on the Windows PC with all eight scenarios, and the preview readback PNGs show
  the expected frames
- an agent session connects Playwright MCP to `pnpm e2e:app`, imports a clip and takes a snapshot,
  and the steps are documented
- the computer-use checklist was run once on the PC and its results noted in `docs/testing-e2e.md`
- a release build (`release.yml` path) contains no WebDriver server and ignores `CUTFRAME_DATA_DIR`
- `pnpm check` and `cargo deny --all-features check` pass
- Phase B: the manual macOS CI job runs the suite green (or the task stays open for Phase B only)
