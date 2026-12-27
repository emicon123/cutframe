# Task 0860: FFmpeg 8 migration (unblocks FFmpeg updates)

**Tier:** t3 · **Agents:** `architect` (design), `backend`, `devops` · **Depends on:** task 0850
**Spec:** `docs/adr/0001-tech-stack.md`, `docs/architecture/06-media-pipeline.md`, ADR-0010

## Why

The Windows pin is FFmpeg `7.1.5-12-g1fdbca85aa` (BtbN `autobuild-2026-07-31-14-10`). BtbN's
month-end releases **stopped including the 7.1 branch after 2026-07-31**: the newest release with
`win64-lgpl-shared-7.1.zip` is exactly our pin (verified 2026-12-02 by scanning the releases). FFmpeg
published 7.1.6 on 2026-12-01, so the current pin cannot receive 7.1 branch fixes from the only
LGPL shared Windows source we use. The newest lines are 8.0.4/8.1.4 and 9.1; `rsmpeg` 0.18 targets
FFmpeg 8.0 (`avcodec-62`), and `rusty_ffmpeg` 0.17 exists for 8.1, but `rsmpeg` has no 9.x release.

## Scope

1. Design: pick 8.0 (rsmpeg 0.18, the only supported FFI line) vs. waiting for an `rsmpeg` 9.x;
   list the API breaks (`AVCodecContext`, `AVFrame`, `ch_layout`, filter/encoder changes) and the
   DLL/SONAME changes (`avcodec-62`, `avformat-62`, ...).
2. Backend: bump `rsmpeg`/`rusty_ffmpeg` together, fix `crates/engine` compile errors, run
   `cargo test -p engine`, the golden-frame tests and a manual export of an H.264/HEVC/AAC project.
3. Devops: move the Windows pin to a BtbN `8.0`/`8.1` month-end build, rebuild the macOS archive
   from the same source commit (`ffmpeg-macos.yml`), update `scripts/ffmpeg.json` (version, branch,
   archive, sha256, dlls/libs) and the licence checks.
4. Keep the LGPL-only rule: BtbN `*-lgpl-shared`, never `gpl`/`nonfree`; macOS keeps the same
   configure line.

## Done when

- `scripts/ffmpeg.json` has the same newer branch/commit for `windows-x64` and `macos-arm64`.
- `pnpm check` passes; export smoke test produces a playable file; the installer smoke test passes.
- `docs/adr/0001-tech-stack.md` and `docs/architecture/00-repository-and-stack.md` name the new
  FFmpeg/rsmpeg versions.

**Closed 2026-12-27.** FFmpeg 8.1.3 (`945159fc5b`) on both platforms with `rsmpeg` 0.18 and
`rusty_ffmpeg` 0.16.7: BtbN no longer builds 8.0, `rsmpeg` has no 9.x. Decision, behaviour changes
(D3D12VA structs, EXIF orientation) and the new NVIDIA driver minimum: ADR-0015. Not manually
tested: AMD encoders and a real Mac.
