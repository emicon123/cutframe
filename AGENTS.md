# AGENTS.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

For any task that leads to code changes:
- cross-cutting or architectural work (project model, IPC, render graph, audio, project-file format)
  starts with the `architect` agent — a design doc or ADR in `docs/`
- big tasks get one or more `<name>.task.md` files in `.claude/tasks/`
- then spawn `backend` / `frontend` / `devops` agents with the design as context

See "Agent orchestration" and "Task workflow" below.

Whatever can be done locally, prefer to do it locally. E.g. local tests are faster than on CI

## What this is

**Cutframe** is a free, open-source (GPL-3.0-or-later, ADR-0007) consumer-style desktop video editor: a free alternative to
editors such as CapCut (nominative comparison only, see "Hard constraints"). Shipped product: **Windows 10/11
x64** (the primary platform) with an easy NSIS installer (no admin rights) and automatic updates,
and, since ADR-0010 (2026-11-30), **macOS 13+ on Apple Silicon** (`aarch64-apple-darwin`) as a
second platform: an ad-hoc signed `.dmg` with automatic updates (port in progress, tasks 0420–0480). Development happens on Windows
only (decision of 2026-11-22; no Mac is available): Linux and the Raspberry Pi are no longer
development or CI platforms (ADR-0001 and ADR-0005 amendments). The legacy Linux code paths
(`frames` preview mode) are still in the code but unmaintained on Linux.

**Purpose: hobby use, developed in the open.** Cutframe is built for one person's own hobby video
editing (e.g. YouTube videos and Shorts), not as a commercial product. The source is public and
GPL-licensed so others can use and improve it, but the feature scope is still the author's. Judge every feature
against that goal: keep what helps cut, polish and export a YouTube video quickly; drop professional
post-production workflows (interchange with other NLEs, broadcast/delivery formats, pro grading
suites), features that exist only for a public product (licensed content libraries, paid code
signing, accessibility/localisation for other audiences) and features other free tools already do
better (screen/webcam recording). Do not add such features back without the user asking.

**Canonical spec:** `docs/adr/` and `docs/design/` are the source of truth for intent; the code is the
source of truth for behaviour and `docs/architecture/` describes it. If the prompt or the code
disagrees with them, say so before changing anything.

**Language:** chat with the user in Polish. All repository content (code, comments, docs, ADRs, agent
prompts, commit messages, source UI strings) is in **English**. The UI also ships a Polish locale
(`ui/src/i18n/pl.ts`): every new UI string gets its Polish translation in the same change.

## Hard constraints (these shape every decision)

- Windows 10/11 x64 is the primary platform: shipping, development, primary CI and performance
  budgets. macOS 13+ on Apple Silicon (no Intel or universal build) is the
  second shipping platform (ADR-0010); its code lives behind `cfg(target_os = "macos")` and must
  never change Windows behaviour. No other platform: do not add Linux CI jobs, and do not spend
  effort keeping Linux builds working.
- FFmpeg is LGPL only and dynamically linked. No GPL components (`deny.toml` enforces the crate
  licence policy).
- No CapCut names, logos or assets anywhere in the product.
- The installer must not need admin rights (NSIS `currentUser`) and the app must update itself.
  On macOS the bundle is ad-hoc signed and not notarized (no Apple Developer Program; task 0480 is
  deferred); updates are verified by the updater's minisign signature on both platforms.
- "Cutframe" (`app.cutframe.editor`) is the product name (confirmed 2026-11-29). Never change the
  identifier: that breaks updates and app-data paths.
- Our own code is GPL-3.0-or-later (`LICENSE`, ADR-0007); dependencies stay permissive or LGPL-dynamic
  as above, so the licence choice never limits which libraries we may use.

## Stack (details and rationale: `docs/adr/0001-tech-stack.md`)

- **Engine + backend:** Rust (edition 2024), `wgpu` (WGSL shaders), FFmpeg 7.x via `rsmpeg`, `cpal`.
- **Shell:** Tauri 2. **UI:** React 19 + TypeScript + Vite + Tailwind v4 + shadcn/ui + Zustand, pnpm.
- **IPC:** typed via `tauri-specta`. Never hand-write TS types for Rust commands.
- **Packaging:** NSIS (`currentUser`), `tauri-plugin-updater`, release builds in GitHub Actions on `windows-latest`;
  macOS (ADR-0010): ad-hoc signed `.app` + `.dmg`, own LGPL FFmpeg dylibs in
  `Contents/Frameworks`, built on `macos-latest` (arm64).

## Architecture rules (do not break without a new ADR)

1. The project model lives in Rust. The UI only sends commands and receives events. Every model change
   is a command with undo/redo.
2. Video frames never go through JSON IPC. wgpu renders the preview natively. Thumbnails and waveforms
   go through the `media://` protocol.
3. Preview and export use the same render graph.
4. The audio thread is real-time: no allocations, locks or I/O.
5. Effects and transitions are data: `effect.json` + `shader.wgsl`.
6. Time in the model and in IPC is `i64` flicks (1/705,600,000 s), never `f64` seconds.
7. FFmpeg is LGPL only and dynamically linked. No GPL components.
8. No CapCut names, logos or assets anywhere in the product.

## Agent orchestration

The main session is the orchestrator. Specialist agents live in `.claude/agents/`; subagents cannot
spawn further subagents (one level only). Each starts with fresh context, so pass this file, the task
and the architect's design/ADR.

| Work | Agent |
|---|---|
| ADRs, feature designs, project model / IPC / render-graph / audio impact, project-file migrations, test plans, Mermaid diagrams (`docs/adr/`, `docs/design/`) | **architect** |
| Rust: `app-core` model + undo/redo, `engine` (FFmpeg, wgpu, cpal, export), `src-tauri` (commands, events, preview window, `media://`), `effects/`, regenerated `bindings.ts` | **backend** |
| React 19 UI in `ui/` (canvas timeline, media bin, inspector, effects library, export dialog) | **frontend** |
| GitHub Actions, NSIS build + signing, updater, toolchain pinning, cargo-deny, setup scripts, `bundle`/updater config | **devops** |

**Sequencing gate:** for a cross-cutting feature the architect's design/ADR exists first. For any IPC
change the backend defines the command/event, regenerates `ui/src/bindings.ts` and tells the frontend
what changed before the frontend builds against it. Small changes inside one area go straight to that
area's agent.

## Quality gates (no agent skips these)

- **Local checks on the Windows machine are the primary gate**: they are faster than waiting for CI,
  so run them before every commit instead of pushing to find out.
- `pnpm check` must pass. It runs the CI checks in the same order: `cargo fmt --all --check`, `ui`
  typecheck + lint + Prettier check + Vitest + production build, then
  `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`.
- Before committing, also run locally what CI checks beyond `pnpm check`:
  `cargo deny --all-features check` (when dependencies changed; install with
  `cargo install cargo-deny@0.22.0 --locked`, the version CI pins) and, after any IPC change,
  `pnpm bindings` with the result committed.
- CI (`.github/workflows/ci.yml`: Windows, plus a macOS arm64 job from task 0470) does
  **not** run automatically: no push or PR trigger, only manual `gh workflow run ci.yml`. The
  plain run (checks jobs only) is the pre-tag gate. `-f package=true` adds the release build, the
  installer/app-bundle checks and the smoke test: use it after packaging, installer or macOS-bundle
  changes. Releases do not need it: `release.yml` runs the same package checks
  (`scripts/check-windows-installer.ps1`, `scripts/check-macos-bundle.sh`) on the artifacts it
  ships, and a failed check keeps the release a draft. Do not wait for or check CI after an
  ordinary push.
- **macOS gate (ADR-0010):** no Mac is available, so the manual macOS CI job is the gate for
  macOS-specific changes (`cfg(target_os = "macos")` code, macOS packaging, the macOS FFmpeg
  build): run it (`gh workflow run ci.yml -f platforms=macos`, adding `-f package=true` for macOS
  packaging or bundle changes) and get it green before pushing such a change, and before every
  release tag.
  Manual tests on a real Mac (a friend's Mac) happen occasionally, before a release that
  changes macOS code; a task whose only open items are manual Mac tests may move to `done/` with
  them marked "not manually tested".
- `ui/src/bindings.ts` is generated by tauri-specta — never hand-edit it and never hand-write TS
  types for Rust commands.
- Rust is the source of truth: model changes are commands with undo/redo; no model logic in
  TypeScript.
- Time in the model and in IPC is `i64` flicks, never `f64` seconds.
- Secrets never enter the repository; signing keys and tokens live in GitHub Actions secrets.
- Tests: `cargo test` (including `insta` snapshots and golden-frame tests), Vitest for the UI.
  `cargo test -p app-core` is the fast model loop with no GPU.
- **End-to-end:** `pnpm e2e` (Playwright over CDP against the e2e build of the real app,
  `docs/testing-e2e.md`) is not part of `pnpm check`; run it on the Windows PC after changes to
  user-facing flows (home/project files, import, timeline editing, inspector, text, playback,
  export, preferences, dialogs) and before every release tag. Specs needing the owner's real media
  skip unless `CUTFRAME_TEST_MEDIA` is set. A change that renames or removes a `data-testid` or
  the `window.__cutframeE2E` hooks updates the specs in the same commit.
- **MCP while testing:** the app's own AI connector is a supported way to drive a running build by
  hand or from an AI client. Turn it on in Preferences → AI connector (or put `{"enabled": true}` in
  `mcp.json` in the app config folder) and use the client config the tab offers (`cutframe --mcp`);
  every tool call is an ordinary undoable edit, so it exercises the same path as the UI. It is a
  testing aid, not a gate: `pnpm check` and `pnpm e2e` still decide. For the e2e build, set
  `CUTFRAME_DATA_DIR` so `mcp.json` and `mcp-session.json` stay in the throwaway folder (the stdio
  server reads `CUTFRAME_DATA_DIR`/`CUTFRAME_MCP_SESSION` too); do not leave the bridge on in the
  owner's real profile.
- Media-facing tests (import, decode, scrub, preview, export, HDR, audio) must use the real test media
  from `%CUTFRAME_TEST_MEDIA%` (`D:\cutframe-testmedia\` on this PC, see "Test media" below); specs
  skip with a reason when it is unset. Never commit that folder.

## Task workflow

Work items live in `.claude/tasks/` as `<name>.task.md` files; the first file alphabetically is the
next item. Big features get one or more task files there.

1. Read the first task file.
2. Spawn the appropriate agent(s) per the table above.
3. Verify with `pnpm check` (and the installer/CI path for packaging changes).
4. Move the task file to `.claude/tasks/done/` (or delete it if history is not useful), and bump the
   patch version in `Cargo.toml` (plus `Cargo.lock`) — or bump the minor version when closing a
   whole topic / series of tasks (e.g. all `05xx`, or `10xxx`).
5. Every version bump ends in a release: once the bump is on `main` and the release checks pass
   (`pnpm e2e`, and the manual `ci.yml` checks run including the macOS job, without `package`, see
   "Quality gates"), push an annotated tag `v<version>` on that commit whose message is the in-app
   update notes (`git tag -a v0.7.6 -m "<notes>" && git push origin v0.7.6`). The tag starts
   `release.yml`, which builds and signs the release, runs the installer/bundle checks and the
   smoke test on the shipped artifacts, and publishes it (a failed check leaves it a draft). Creating this tag is pre-approved (see "Git").

Add tasks by dropping a `<name>.task.md` file into `.claude/tasks/`.

## Project structure

```
docs/adr/, docs/design/   decisions and feature designs           ── agent `architect`
docs/architecture/        how the system works today + diagrams   ── kept current by every agent
Cargo.toml                Rust workspace                          ─┐
crates/app-core/          model, commands, undo/redo               │
crates/engine/            FFmpeg, wgpu, audio, export              ├─ agent `backend`
src-tauri/                Tauri shell, IPC, preview window         │
effects/                  effect.json + shader.wgsl               ─┘
ui/                       React app (Vite)                        ── agent `frontend`
ui/src/bindings.ts        GENERATED by tauri-specta: the backend ↔ frontend contract
.github/, scripts/, package.json, rust-toolchain.toml, deny.toml,
src-tauri/tauri.conf.json `bundle` + updater sections              ── agent `devops`
```

Full picture of modules and data flow: `docs/architecture/README.md` (start here) and
`docs/adr/0001-tech-stack.md` (why the stack).

## Building and running

```bash
pnpm install
pnpm setup:ffmpeg              # once: pinned LGPL FFmpeg into .ffmpeg/ (needed by every Rust build)
pnpm check:toolchain           # CMake for whisper.cpp; prints the fix (e.g. winget install -e --id Kitware.CMake)
pnpm dev                       # tauri dev: Vite + Rust app with the native preview

pnpm check                     # cargo fmt, UI typecheck/lint/Prettier/test/build, clippy, cargo test
pnpm bindings                  # regenerate ui/src/bindings.ts after any IPC change
pnpm e2e                       # build the e2e app (target/e2e/) and run the Playwright suite (docs/testing-e2e.md)
pnpm e2e:app                   # start that build with CDP on 127.0.0.1:9222 for Playwright MCP
cargo test -p app-core         # fast model tests, no GPU needed
```

Windows installers (and, from task 0470, the macOS `.dmg` files) are built in CI; a `v*` tag triggers `.github/workflows/release.yml` (builds a draft GitHub
Release and publishes it once all assets are uploaded; the release jobs run the installer/bundle checks and smoke test on those artifacts before publishing), and the tag must match the workspace version in `Cargo.toml`.

## Test media (outside the repository, not committed)

Realistic-size media for manual and end-to-end tests lives outside the checkout, at
`%CUTFRAME_TEST_MEDIA%` (on this PC `D:\cutframe-testmedia\`), and is never committed: it is
~525 MB and two clips exceed GitHub's 100 MB file limit. Specs skip with a reason when the variable
is unset. `scripts/generate-testmedia.ps1` regenerates the folder (needs `pnpm setup:ffmpeg`,
Python 3 and NVENC):

| Files | Checks |
|---|---|
| `phone-iphone-4k-hevc-hlg-dv84-30s.mov`, `phone-android-4k60-hevc-30s.mp4`, `phone-android-4k-hevc-hdr10-pq-20s.mp4` | 4K HEVC SDR/HLG/DV/PQ: decode, tone mapping, playback load |
| `phone-portrait-rotation-30s.mp4`, `phone-slowmo-1080p120-10s.mp4` | rotation metadata, Shorts, high frame rate |
| `phone-1080p-h264-sdr-30s.mp4`, `long-1080p-h264-5min.mp4` | common SDR, scrubbing, thumbnails, waveforms, autosave |
| `photo-iphone-4032x3024.heic`, `photo-exif-rotation-6.jpg`, `photo-alpha-1920x1080.png` | HEIC grid, EXIF rotation, alpha |
| `sticker-animated-gif-3s.gif`, `sticker-animated-apng-3s.png`, `sticker-animated-webp-3s.webp` | animated stickers: looping, straight alpha, the three decoders |
| `audio-song-44k-stereo-2min.mp3`, `audio-voiceover-48k-mono-60s.wav`, `audio-voicememo-44k-stereo-60s.m4a` | music, voice-over, mixing, waveforms |
| `testy wideo\źdźbło ąę\źdźbło ąę.mp4`, `truncated-long-1080p-h264.mp4` | non-ASCII paths, damaged file handling |

**Rule:** tests that import, decode, scrub, preview or export media must use these files (manual
checks in `pnpm dev` and the Playwright specs, which read `CUTFRAME_TEST_MEDIA`). Do not commit them
or add generated media to the repository; the committed format fixtures stay tiny
(`crates/engine/tests/fixtures/media/`). The set is synthetic (`testsrc2`/`sine`), so also test with
real phone footage when touching HDR/Dolby Vision/VFR handling.

## Video bug reports (screen recordings from the user)

The user often reports a bug or a wish as a phone video of the screen, with no text. The spoken
commentary usually says what is wrong, so read the frames **and** transcribe the audio before
guessing. Work in the session's scratchpad, never in the repository:

1. Frames: `.ffmpeg\bin\ffmpeg.exe -i <video> -vf "fps=1,tile=4x4" -frames:v 1 sheet.png` (one
   contact sheet per 16 s; add `select='between(n,16,31)'` before `tile` for the next ones).
2. Audio as Whisper input (16 kHz mono f32):
   `.ffmpeg\bin\ffmpeg.exe -i <video> -vn -ac 1 -ar 16000 -f f32le audio.f32`.
3. Transcribe with our own `speech` crate: write a throwaway
   `crates/speech/examples/tmp_transcribe.rs` that reads `audio.f32` as little-endian `f32`,
   loads `speech::Transcriber::load(<model>, ModelKind::Fast)` and prints the words of
   `transcribe(&samples, Some("pl"), ...)`; run
   `cargo run --release -p speech --example tmp_transcribe -- <model> audio.f32`, then **delete
   the example** (never commit it). Model: any `ggml-*.bin` on the PC, e.g. the app's
   `<app data>\models\whisper\` once captions have been used, or another program's copy
   (on this PC `%APPDATA%\PotPlayerMini64\Model\ggml-medium.bin`, more accurate than `small`).

## Git

- Work happens on `main`; confirm no other agent is active before creating or switching branches.
- **No extra copies of the repository on the PC** (owner's rule, 2026-12-10). Never clone the repo
  again or copy the checkout to another folder: each copy grows its own 20-130 GB `target/` and
  fills the disk. Work in the main checkout `D:\cutframe`, or, when the work must not disturb it
  (another session is on `main`, a branch needs verifying), in a `git worktree` of it
  (`git -C D:\cutframe worktree add D:\cutframe-<task> <branch>`). Remove the worktree
  (`git worktree remove`, then `git worktree prune`) as soon as its work is on `main`.
- Use **Conventional Commits** (`feat:`, `fix:`, `chore:`, ...).
- **Committing and pushing to `main` is pre-approved**: no need to ask the user first. Commit
  finished work once the quality gates pass (`pnpm check`; for CI/packaging changes also the
  relevant installer/CI path), then `git push origin main`.
- Several sessions share this checkout: stage only the files your task changed (`git add <paths>`,
  never `git add -A` / `git add .`), and do not commit other sessions' uncommitted work.
- Before pushing, `git pull --rebase origin main`; if the rebase conflicts, stop and ask.
- Still ask first: force pushes, rewriting pushed history, deleting branches, and moving or
  deleting `v*` tags. Creating the `v<version>` tag for a version bump just pushed to `main` is
  pre-approved (Task workflow step 5); any other new `v*` tag still needs asking (a tag starts a
  release).
