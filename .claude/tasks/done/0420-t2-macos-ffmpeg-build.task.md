# Task 0420: LGPL FFmpeg build for macOS

**Tier:** 2 · **Agents:** `devops` · **Depends on:** `0410`
**Spec:** ADR-0010 (task 0410), `scripts/ffmpeg.json`, `docs/adr/0001-tech-stack.md`, `CLAUDE.md`

## Why

Every Rust build needs FFmpeg 7.1 (rsmpeg, FFI pinned to 7.1). The Windows pin is a BtbN LGPL zip;
there is no equivalent prebuilt LGPL macOS build, and Homebrew's FFmpeg includes GPL parts.

## Scope

- **devops:** a workflow (`workflow_dispatch`, `macos-latest` arm64; ADR-0010: Apple Silicon
  only, no Intel or universal build) that builds the FFmpeg 7.1 branch at the same commit as the
  Windows pin, shared, **LGPL only** (no `--enable-gpl`, no `--enable-nonfree`), with `--enable-videotoolbox
  --enable-audiotoolbox`, deployment target `-mmacosx-version-min=13.0`, and the same external
  libraries the Windows build relies on where they are LGPL-compatible (check what the engine uses:
  e.g. dav1d, libvpx/opus decoders, OpenH264 stays opt-in). Install names `@rpath/lib*.dylib`.
  Upload the archive as a release asset of this repository (e.g. tag `ffmpeg-macos-7.1-<date>`,
  never `v*`), together with the exact configure line and source commit for the LGPL source offer.
- **devops:** `scripts/ffmpeg.json` gets per-platform entries (`windows-x64`, `macos-arm64`) with
  url, sha256 and library list; the existing Windows entry and its comments stay valid.
- **devops:** a cross-platform setup (`pnpm setup:ffmpeg` runs the PowerShell script on Windows and
  a POSIX/Node script on macOS) that fetches, verifies the sha256 and unpacks into `.ffmpeg/`, and a
  macOS port of `check-ffmpeg-license.ps1` (fails on `--enable-gpl`/`nonfree` in the configure line).
- **devops:** bundling: `bundle.macOS.frameworks` (or a platform-specific `tauri.macos.conf.json`)
  copies the dylibs into `Cutframe.app/Contents/Frameworks`; the app binary has the matching
  `@executable_path/../Frameworks` rpath; `bundle.macOS.minimumSystemVersion: "13.0"` and
  `MACOSX_DEPLOYMENT_TARGET=13.0` for the Rust build. Windows `resources` (`*.dll`) unchanged.
- **devops:** `scripts/gen-licenses.mjs` and the About dialog's FFmpeg notice report the macOS build
  (version, configure line, source URL).

## Done when

- on a macOS arm64 runner `pnpm setup:ffmpeg` and `cargo build -p engine` succeed against the pinned
  build, `otool -L` on the built app shows only `@rpath` FFmpeg dylibs and system libraries, and
  `otool -l` reports a minimum OS of 13.0 (`LC_BUILD_VERSION`)
- the licence check passes on macOS and fails on a GPL configure line (test)
- `pnpm setup:ffmpeg` on Windows still produces the same `.ffmpeg/` as before
- `cargo deny --all-features check` and `pnpm check` (on Windows) pass

## Status (2026-11-30)

Done. `.github/workflows/ffmpeg-macos.yml` built FFmpeg 7.1 (commit 1fdbca85aa, LGPL, shared,
VideoToolbox/AudioToolbox, dav1d/LAME/OpenH264 static in libavcodec) on run 46399583983; prerelease
`ffmpeg-macos-7.1-20261130` (not "latest"), pinned as `macos-arm64` in `scripts/ffmpeg.json`
(sha256 a13d3ab8…60cf). The first run failed on a missing `-liconv`, fixed in the workflow.

- [x] `pnpm setup:ffmpeg`, `cargo build`, `otool -L` (only `@rpath` FFmpeg + system libs) and the
  licence check pass on the macOS CI job (ci.yml run 46451290199)
- [x] licence check tests (`pnpm test:scripts`, pass and GPL/nonfree fail cases)
- [x] Windows: `pnpm setup:ffmpeg` produces a byte-identical `.ffmpeg/` (179 files, same hashes);
  `pnpm check` passes on Windows
- Note: like the old PowerShell script, setup sets the user's FFMPEG_* variables to the folder it
  runs in, so running it in a second worktree repoints them.
