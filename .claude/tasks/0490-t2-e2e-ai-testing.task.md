# Task 0490: End-to-end and AI-driven app testing (Windows)

**Tier:** 2 · **Agents:** `devops`, `backend`, `frontend` · **Depends on:** none
**Spec:** `docs/design/e2e-testing.md`, ADR-0005 (native preview), `CLAUDE.md`

## Why

Many feature-catalog rows end with "manual check in `pnpm dev` on Windows pending". An AI agent
should be able to drive the real app on the Windows PC: a scripted suite, interactive exploration,
and a way to see the native preview, which is outside the webview. Windows only: the user has no
Mac, and macOS is assumed to work.

## Scope

- **backend:** cargo feature `e2e` in `src-tauri` (off by default, never used by `release.yml`):
  honours `CUTFRAME_DATA_DIR` for app data, config, cache and logs, turns the updater check off and
  single instance off. A unit test asserts the default build ignores `CUTFRAME_DATA_DIR`.
- **frontend:** `ui/src/lib/dialogs.ts` wraps every `@tauri-apps/plugin-dialog` call; `VITE_E2E=1`
  build flag; `window.__cutframeE2E` with the dialog answer queue, read-only timeline geometry
  (time ↔ x, track ↔ y, clip rectangles) and the current model snapshot, with a Vitest test
  against the timeline layout code; `data-testid` on the controls the specs use. No model logic in
  TypeScript.
- **devops:** `e2e/` package with Playwright Test (exact version): global setup starts the e2e build
  with `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222` on `127.0.0.1` and a
  temp `CUTFRAME_DATA_DIR`, connects with `chromium.connectOverCDP`, and stops the app afterwards;
  helpers for the dialog queue, preview readback (`media://…/preview/frame` → PNG + tolerant compare
  like `crates/engine/tests/golden.rs`) and `ffprobe` checks; fixtures from
  `crates/engine/tests/fixtures/media/`.
- **devops:** root scripts `pnpm e2e` (build with `--features e2e` + `VITE_E2E=1`, run all specs,
  results and screenshots in `e2e/results/`, git-ignored) and `pnpm e2e:app` (start that build with
  the CDP port and leave it running for Playwright MCP with `--cdp-endpoint http://127.0.0.1:9222`).
- **user:** prepare the real test media folder listed in the design §5 ("Real test media") and
  set `CUTFRAME_TEST_MEDIA` on the PC; specs and the computer-use checklist use it, and specs that
  need it skip with a reason when it is missing.
- **devops + frontend + backend:** the eight first scenarios from the design §5 as spec files.
- **devops:** `docs/testing-e2e.md`: how to run the suite, how Claude Code connects Playwright MCP
  for exploratory tests (registered locally, not committed), and the computer-use checklist for
  presentation checks (preview z-order and alignment, hide for overlays, HDR look, playback
  smoothness). Optional manual-`ci.yml` step that runs `pnpm e2e` after the smoke test.
- **all:** update the feature-catalog rows whose pending manual check a spec now covers;
  `docs/architecture/` mentions the `e2e` feature and hooks; `CLAUDE.md` quality gates say when to
  run `pnpm e2e` (user-facing flow changes, before a release tag).

Out of scope: macOS and Linux runs, testing the NSIS installer UI (the CI smoke test covers it).

## Done when

- `pnpm e2e` passes on the Windows PC with all eight scenarios, and the preview readback PNGs show
  the expected frames
- an agent session connects Playwright MCP to `pnpm e2e:app`, imports a clip and takes a snapshot,
  and the steps are documented
- the computer-use checklist was run once on the PC and its results noted in `docs/testing-e2e.md`
- a release build ignores `CUTFRAME_DATA_DIR` and opens no CDP port
- `pnpm check` passes
