# Task 0850: Dependency refresh and UI crash hardening (2026-12)

**Tier:** chore · **Agents:** `devops`, `backend`, `frontend` · **Depends on:** nothing
**Spec:** `docs/adr/0001-tech-stack.md`, `docs/architecture/00-repository-and-stack.md`, `CLAUDE.md`
(quality gates), audit of 2026-12-02

## Why

Ten days after task 0010 several patch/minor releases landed (Tauri 2.13, Vite 8.4, Vitest 5.1.2,
ESLint 10.16, lucide 1.86), Rust 1.101 is stable, and the UI has no error boundary: an exception in
any render leaves an empty WebView2 with no way back.

## Scope

- **Toolchain:** `cargo update`; Rust 1.101 was tried on 2026-12-03 and reverted: the stable channel
  advertises 1.101.0, but `static.rust-lang.org` returns 404 for its artifacts and
  `channel-rust-1.101.toml`, so 1.100 stays until the release is actually downloadable.
- **Tauri group (bump together):** `tauri` 2.13, `tauri-build` 2.8, `tauri-plugin-dialog` 2.9,
  `@tauri-apps/api` 2.13, `@tauri-apps/plugin-dialog` 2.9, `@tauri-apps/cli` 2.13.
- **UI:** the patch/minor bumps from `pnpm -r outdated` (Vite, Vitest, ESLint, lucide,
  react-resizable-panels, `@types/*`, typescript-eslint, tailwind-merge, `@vitejs/plugin-react`).
- **Crash handling:** `react-error-boundary` around `<App />`, translated fallback with a reload
  action, error logged to the console, `createRoot`'s `onUncaughtError` logging escapes.
- **Testing:** `@testing-library/user-event` (used by the interaction tests it touches),
  `@testing-library/jest-dom` in the Vitest setup, `@vitest/coverage-v8` behind `test:coverage`,
  `prettier-plugin-tailwindcss` in the Prettier config.
- **Docs:** pinned versions in `docs/architecture/00-repository-and-stack.md`; remove the stale
  "there is no `insta` crate" claim; note the optional `cargo-nextest` runner.

## Constraints

- No major/alpha upgrades: FFmpeg stays 7.1 (see task 0860), `windows` stays 0.62 (0.101 is two days
  old and a renumbered line), `sha2` stays 0.10 (wry still uses it), specta stays on the existing RC.
- Every new npm dependency is permissive (MIT) and must pass the licence generator.
- Regenerate `ui/src/bindings.ts` if the Tauri bump changes it.

## Done when

- `pnpm check` and `cargo deny --all-features check` pass locally on Windows.
- The error boundary has a Vitest test that renders its fallback.
- `prettier --check .` passes after the Tailwind plugin reformat.
- One commit per area (`chore(deps)`, `feat(ui)`, `chore(ui)`, `docs`).
