# Task 0600: Own stickers and shapes

**Tier:** 2 · **Agents:** `backend`, `frontend` · **Depends on:** `0580`
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`

## Why

Overlays from the user's own files and simple vector shapes.

## Features

Audited (2026-12-10): all three rows were `partial`/`missing` and are in scope.

- [x] `F2.73` Import own stickers (PNG, GIF, APNG, animated WebP)
- [x] `F2.74` Sticker in/out/loop animations
- [x] `F2.75` Shapes (rectangle, circle, arrow, line) with fill/stroke

## Scope

- **backend:** animated GIF/APNG/WebP decode as clips, sticker animations (reuse clip animations), vector shapes with fill/stroke in the render graph.
- **frontend:** sticker import, shape tools.

## Done when

- [x] animated stickers loop correctly at any project frame rate — `source_time = (source_in + t) mod
      loop_len` in `app-core`, goldens `sticker_alpha`/`sticker_loop`, `e2e/specs/13-stickers-shapes`
      (2 s and 5 s identical, 1 s different)
- [x] every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests
      for commands, Vitest for UI logic, golden frames for rendering) — 501 `app-core` tests, 1316
      Vitest tests, 7 new goldens, `pnpm e2e` spec 10 green
- [x] each row above is updated in `docs/feature-catalog.md` (status + short evidence note)
- [x] `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts`
      committed — every step of `pnpm check` is green except `src-tauri` clippy, which fails only on
      the unrelated in-progress MCP bridge in this shared checkout (`jobs.rs` `JobSnapshot`/`status`/
      `wait`); `cargo clippy -p app-core -p engine --all-targets -- -D warnings` and
      `cargo test -p app-core -p engine` are green, `cargo deny --all-features check` is green
- [x] architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over
      JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)

## Result

- Design `docs/design/stickers-shapes.md` §12 "As built", ADR-0012 for animated WebP (`image-webp`
  0.2), schema v13 with fixture `project-v13.json` and the v10 GIF upgrade test (0550 landed v11
  and 0560 v12 first, so this step runs as 12 → 13).
- New files: `crates/app-core/src/shape.rs`, `command/shape.rs`, `crates/engine/src/shape/`,
  `media/webp.rs`, `ui/src/features/{shapes,stickers}/`, `inspector/ShapeSection.tsx`,
  `e2e/specs/13-stickers-shapes.spec.ts`.
- Animated WebP needed a rustsec-driven `serde_json` 1.0.154 → 1.0.157 bump (RUSTSEC-2026-0649) to
  keep `cargo deny` green.
