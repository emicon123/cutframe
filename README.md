# Cutframe

**A free, open-source video editor for Windows.** Cutframe aims to be a free alternative to
consumer editors such as CapCut, Clipchamp or Filmora: cut, polish and export YouTube videos and
Shorts quickly, with no subscription, no watermark, no account and no telemetry. It is built with
Rust, Tauri 2, React 19 and wgpu, and is licensed under the [GNU GPL v3.0 or later](LICENSE).

Cutframe is an independent project. It is not affiliated with, endorsed by or sponsored by
ByteDance, Microsoft, Wondershare or any other maker of the products named above, and it contains no
code, assets or other material from them. Their names are used only to describe what Cutframe is
for (see [Trademarks](#trademarks)).

## Goals

- Free and open source, forever: the GPL keeps every distributed version, including forks, open.
- Made for everyday creators: phone footage (4K, HEVC, HDR), vertical Shorts and quick YouTube cuts.
- Fast and native: GPU-rendered preview (wgpu), the same render graph for preview and export.
- Easy to install and keep current: a per-user Windows installer (no admin rights) that updates
  itself, and a `.dmg` for Apple Silicon Macs (macOS 13 or later) that updates itself too.

## Status

Early development: not yet ready for real projects. The project model with undo/redo, typed IPC,
the editor layout and a GPU-rendered preview exist; media import, timeline editing, playback and
export are being built. See
[`docs/feature-catalog.md`](docs/feature-catalog.md) for what works today. Installers are published
on the [Releases](https://github.com/emicon123/cutframe/releases) page: the Windows
`*_x64-setup.exe` and, for Apple Silicon Macs, the `*_aarch64.dmg` (first install on a Mac:
[`docs/install-macos.md`](docs/install-macos.md), because the app is not notarized by Apple).

## Development

Windows 10/11 x64 is the only supported development platform. Prerequisites:

- **MSVC Build Tools** (Visual Studio Build Tools, workload "Desktop development with C++")
- **Rust** via [rustup](https://rustup.rs); the pinned toolchain in `rust-toolchain.toml` (with
  rustfmt and clippy) is installed automatically on the first `cargo` call
- **Node.js 26** and **pnpm 12** (Node 26 no longer ships corepack: `npm install -g pnpm@12.25.1`, the version in `package.json`; make sure `%APPDATA%\npm` comes before `C:\Program Files\nodejs` in PATH so an old corepack shim does not shadow it)
- **WebView2 Runtime** (preinstalled on Windows 11 and current Windows 10)
- **LLVM 20** (`winget install -e --id LLVM.LLVM --version 20.1.8`): `libclang` for the FFmpeg
  bindings. Not 21 or newer: the bindgen 0.71 that `rusty_ffmpeg` 0.16 (FFmpeg 7.1) uses turns
  forward-declared structs such as `AVFormatContext` into opaque types with libclang 21+, and
  `rsmpeg` then fails to compile
- **CMake** for whisper.cpp (crate `speech`, built from source on every Rust build):
  `winget install -e --id Kitware.CMake`. Not needed when the full Visual Studio IDE is installed
  and no `cmake.exe` is on `PATH`: the build then uses the IDE's bundled CMake (the Build Tools
  alone are not found that way). Visual Studio 2026 (18) needs CMake 4.2 or newer; the CMake 3.31 of
  the VS 2022 Build Tools fails with "Visual Studio 18 2026" as an unknown generator.
  `pnpm check:toolchain` (also run at the end of `pnpm setup:ffmpeg`) shows which CMake and
  generator the build will use and prints the fix when they do not fit. Keep a machine-specific
  `CMAKE` path in your user environment, never in `.cargo/config.toml`.

```bash
pnpm install
pnpm setup:ffmpeg # pinned LGPL FFmpeg 7.1 into .ffmpeg/ (SHA-256 + licence checked), sets FFMPEG_* env
pnpm dev          # = tauri dev: Vite + the Rust app with hot reload
```

Debug builds do not check for updates. To try the update prompt in `pnpm dev`, set
`CUTFRAME_UPDATER=1` first (PowerShell: `$env:CUTFRAME_UPDATER = "1"; pnpm dev`); it then needs a
real updater key and a published release newer than the running version (see `docs/updates.md`).

`pnpm setup:ffmpeg` (`scripts/setup-ffmpeg.mjs`, which runs `scripts/fetch-ffmpeg.ps1` on Windows) is idempotent and needs no admin rights. It
downloads the build pinned in `scripts/ffmpeg.json`, refuses it on a hash mismatch or if any DLL is
not LGPL, and sets `FFMPEG_DIR`, `FFMPEG_INCLUDE_DIR`, `FFMPEG_LIBS_DIR`, `FFMPEG_LINK_MODE` (and
`LIBCLANG_PATH` if LLVM is in Program Files) as user variables, with `.ffmpeg\bin` on the user
`PATH`. Open a new terminal afterwards. The Rust build needs it: the installer bundles
`.ffmpeg/bin/*.dll` next to the `.exe`.

On a Mac (Apple Silicon, ADR-0010) the same `pnpm setup:ffmpeg` runs `scripts/setup-ffmpeg.mjs`
instead: it fetches the `macos-arm64` build that `.github/workflows/ffmpeg-macos.yml` makes from the
same FFmpeg commit, checks its SHA-256 and licence (`scripts/check-ffmpeg-license.mjs`), and writes
the same `FFMPEG_*` variables to `.ffmpeg/env.sh`; run `source .ffmpeg/env.sh` (or add it to
`~/.zshrc`). The app bundle carries the dylibs in `Contents/Frameworks`.

Useful commands:

```bash
pnpm check        # all local checks (cargo fmt, UI checks + build, clippy, tests)
pnpm bindings     # regenerate ui/src/bindings.ts after changing IPC commands or types
cargo test -p app-core
pnpm gen:licenses # regenerate ui/src/generated/licenses.json (About dialog licence notices)
pnpm check:toolchain # which CMake / VS generator builds whisper.cpp, and the fix if they do not fit
```

`pnpm gen:licenses` (`scripts/gen-licenses.mjs`, plain Node, no extra tool) collects the licences of
the Rust crates linked into the app (`cargo metadata`, normal dependencies of `src-tauri` without
proc-macros), the npm packages bundled into the UI (`pnpm licenses list --prod`), the Rust standard
library and the FFmpeg LGPL notice and source offer (`scripts/ffmpeg.json`, `.ffmpeg/NOTICE.txt`),
plus whisper.cpp and ggml (C++ that `whisper-rs-sys` vendors and links statically, so `cargo
metadata` does not list them) and a credit for the OpenAI Whisper model weights, which the app
downloads on first use rather than ships.
Licence texts come from each package; packages that ship none fall back to the SPDX texts in
`scripts/licenses/spdx/`. The output is gitignored; `pnpm dev`, `pnpm build` and `pnpm check` run
it first, and it fails on a package without a licence and on copyleft npm packages.

## Documentation

- `CLAUDE.md`: architecture rules, repository layout, agent responsibilities
- `docs/architecture/`: how the system works today (start with `README.md`), plus `diagrams/`
- `docs/adr/`: architecture decisions (start with `0001-tech-stack.md`)
- `docs/design/`: designs for features that are not built yet

## Contributing

Bug reports, ideas and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

Cutframe is free software: you can redistribute it and/or modify it under the terms of the
[GNU General Public License](LICENSE) as published by the Free Software Foundation, either version 3
of the License, or (at your option) any later version. It is distributed in the hope that it will be
useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR
A PARTICULAR PURPOSE.

Third-party components keep their own licences. FFmpeg is used under the LGPL as separate,
dynamically linked DLLs (`scripts/ffmpeg.json` pins the build and its source); all Rust crates and
npm packages are under permissive licences (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0, MPL-2.0,
OFL-1.1 for the Inter font), enforced by `deny.toml` and `scripts/gen-licenses.mjs`. The full list
of notices is shown in the app's About dialog. The Claude Code skills in `.claude/skills/` are
development tooling, not part of the app; some are third-party files under their own licences
(`.claude/skills/THIRD-PARTY.md`).

## Trademarks

CapCut, Clipchamp, Filmora, YouTube, Windows and other product names mentioned in this repository
are trademarks or registered trademarks of their respective owners. They are used only to identify
those products, and their use does not imply any affiliation with or endorsement by those owners.
Cutframe's own name, logo and icons were made for this project.
