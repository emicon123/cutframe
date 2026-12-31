<p align="center">
  <img src="ui/public/logo.svg" alt="Cutframe logo" width="112" height="112">
</p>

# Cutframe: free, open-source video editor for Windows and Mac

**Cutframe is a free desktop video editor for YouTube videos, Shorts and phone footage.** Cut,
caption, polish and export on your own computer, with **no watermark, no subscription, no account
and no telemetry**. Automatic captions, background removal, object removal and upscaling run
locally, so your videos are not uploaded to a cloud service.

It is an open-source alternative to consumer editors such as CapCut, Clipchamp and Filmora, built
with Rust, Tauri 2, React 19 and wgpu, and licensed under the [GNU GPL v3.0 or later](LICENSE).

**[Download the latest version](https://github.com/emicon123/cutframe/releases/latest)** ·
[Features](#features) · [Edit with Claude and other AI](#edit-video-with-claude-and-other-ai-assistants-mcp) ·
[FAQ](#frequently-asked-questions) · [Build from source](#development)

## Download and install

| System | File on the [Releases](https://github.com/emicon123/cutframe/releases/latest) page | Notes |
|---|---|---|
| **Windows 10 / 11** (x64) | `Cutframe_<version>_x64-setup.exe` | Installs for your user only, no admin rights needed. The installer is not code-signed, so Windows SmartScreen may warn the first time. |
| **macOS 13 or later** (Apple Silicon: M1 and newer) | `Cutframe_<version>_aarch64.dmg` | Not notarized by Apple, so you allow it once on first launch: [how to install on a Mac](docs/install-macos.md). Intel Macs are not supported. |

Cutframe checks for new versions when it starts and can update itself. The interface is available in
English and Polish.

## Features

### Video editing

- Multi-track timeline with a magnetic main track: split, trim, ripple edit, group, compound clips,
  markers, snapping, and undo for every edit
- Phone footage as it comes: 4K, HEVC (H.265), H.264, AV1, portrait video, variable frame rate, HEIC
  photos, and HDR (HLG, HDR10, Dolby Vision 8.x) converted to natural-looking SDR
- Any format: 16:9, vertical 9:16 for Shorts, Reels and TikTok, 1:1, 4:5, 21:9 or a custom size, with
  auto reframe that keeps a face or a tracked object in view
- Speed changes, speed curves, reverse, smooth slow motion, motion blur, stabilisation and denoise
- Keyframes with easing curves, masks, blend modes, chroma key (green screen), picture-in-picture and
  split screen
- Hardware-accelerated decoding, proxies and a render cache for heavy projects

### Automatic captions and text

- Automatic subtitles made on your computer with Whisper speech recognition, in many languages
- Word-by-word (karaoke) caption highlighting, caption styles, SRT / ASS / LRC import and SRT / TXT
  export
- Edit video by editing text: delete words in the transcript to cut them from the video, and remove
  silences and filler words
- Titles with outlines, shadows, gradients, curved text, animations and templates; text-to-speech with
  the voices installed in your system

### Effects, transitions and colour

- 23 transitions, 12 filters and a library of effects such as glitch, VHS, film grain, glow and shake
- Colour adjustments, curves, HSL, `.cube` LUT import, adjustment layers and one-click auto enhance

### AI tools that run on your computer

- Remove the background without a green screen, or cut out an object you choose
- Remove an unwanted object from a video
- Blur faces automatically, all of them or only the ones you pick, and track moving objects
- Upscale low-resolution clips to twice their size
- Retouch faces: smooth skin, white teeth, bright eyes, makeup and face shape, plus a body shape tool
- Search your media by describing what it shows
- Find highlights in a long video, or build a first cut to the beat of a song

### Audio

- Voiceover recording, noise reduction, voice enhancement, equaliser, compressor and voice effects
- Mixer with automatic ducking of music under speech, and loudness normalisation (LUFS)
- Beat detection, cut to the beat, and syncing clips by their sound

### Export

- MP4 in H.264 or HEVC, up to 4K and 60 fps, with hardware encoding (NVENC, Quick Sync, AMF,
  Media Foundation, VideoToolbox) where your computer has it
- Presets for YouTube 1080p, YouTube 4K, Shorts and square video, or your own
- Audio only (WAV, MP3, AAC), single frames (PNG, JPG), and a video cover with suggested frames

The full list, with the state of each feature, is in the
[feature catalog](docs/feature-catalog.md).

## Edit video with Claude and other AI assistants (MCP)

Cutframe has a built-in [Model Context Protocol](https://modelcontextprotocol.io) (MCP) server with
more than 50 tools. An AI assistant such as Claude, ChatGPT/Codex, Cursor, Antigravity, Gemini CLI or
Grok Build can work in the project you have open: import media, cut the timeline, add captions, text,
transitions and effects, write the YouTube title, description, hashtags and chapters, and export the
video. You see each edit live and can undo it.

1. Claude Desktop: choose **AI → Connect Claude, ChatGPT, Gemini, Grok…** and click **Install in Claude Desktop**,
   then confirm in Claude. This also turns the connector on (it is off by default).
   In version 1.0.0, turn on **Preferences → AI connector** and install the `.mcpb` file from the
   [Releases](https://github.com/emicon123/cutframe/releases) page in Claude Desktop under
   Settings → Extensions → Advanced settings → Install Extension.
2. ChatGPT desktop app and Codex, Cursor, Antigravity, Gemini CLI or Grok Build (in versions after
   1.0.3): choose the same menu entry, click **Connect** next to the program and restart it.
   ChatGPT, Gemini and Grok in a web browser cannot connect, because Cutframe is only reachable from
   your own computer.
3. Any other MCP client: turn the connector on in the **AI** menu and copy the configuration from
   **Preferences → AI connector**.
4. Ask for an edit, for example: *"Import intro.mp4, cut the silence at the start, add captions and
   export it as a vertical Short."*

Cutframe needs no API key; you use the AI client you already have. The connector itself is local, but
what the assistant reads, such as a transcript or a preview frame, goes to that assistant's provider.
See the [ready-made prompts](docs/design/mcp-recipes.md) and the
[connector design](docs/design/mcp-server.md).

## Frequently asked questions

### Is Cutframe really free? Does it add a watermark?

Yes, it is free, and there is no watermark. There is no paid tier, trial or account. The GPL licence
also keeps every distributed version, including forks, open.

### Is there an open-source alternative to CapCut for PC?

Cutframe is one. It covers the same kind of work: quick cuts, automatic captions, effects, vertical
video and background removal, in a desktop app whose source code you can read and change. It has no
stock music, sticker or template marketplace, no cloud sync and no mobile app.

### Does it work offline?

Yes. The internet is used to check for updates and to download the AI models for captions,
background removal, object cutout and content search. Each model is downloaded once, after you agree.

### Can it edit HDR and 4K HEVC video from a phone?

Yes. HDR is tone-mapped to SDR for the preview and the export; HDR export is not supported.

### Does it run on Linux or Intel Macs?

No. Cutframe supports Windows 10/11 x64 and Macs with Apple Silicon.

## Project status

Cutframe is usable for complete edits and is under active development. It is a hobby project, made
first for its author's own YouTube videos and developed in the open. Most features are covered by
automated tests, but not all have been tried by hand on real footage yet, and the macOS version is
tested only by automated builds. Keep your original files, and please
[report what does not work](https://github.com/emicon123/cutframe/issues).

## Development

Windows 10/11 x64 is the only supported development platform. Prerequisites:

- **MSVC Build Tools** (Visual Studio Build Tools, workload "Desktop development with C++")
- **Rust** via [rustup](https://rustup.rs); the pinned toolchain in `rust-toolchain.toml` (with
  rustfmt and clippy) is installed automatically on the first `cargo` call
- **Node.js 26** and **pnpm 12** (Node 26 no longer ships corepack: `npm install -g pnpm@12.25.1`, the version in `package.json`; make sure `%APPDATA%\npm` comes before `C:\Program Files\nodejs` in PATH so an old corepack shim does not shadow it)
- **WebView2 Runtime** (preinstalled on Windows 11 and current Windows 10)
- **LLVM 20** (`winget install -e --id LLVM.LLVM --version 20.1.8`): `libclang` for the FFmpeg
  bindings. Not 21 or newer: the bindgen 0.71 that `rusty_ffmpeg` 0.16 uses turns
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
pnpm setup:ffmpeg # pinned LGPL FFmpeg 8.1 into .ffmpeg/ (SHA-256 + licence checked), sets FFMPEG_* env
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
pnpm e2e          # end-to-end tests of the real app, Windows only (docs/testing-e2e.md)
pnpm check:toolchain # which CMake / VS generator builds whisper.cpp, and the fix if they do not fit
```

`pnpm gen:licenses` (`scripts/gen-licenses.mjs`, plain Node, no extra tool) collects the licences of
the Rust crates linked into the app (`cargo metadata`, normal dependencies of `src-tauri` without
proc-macros), the npm packages bundled into the UI (`pnpm licenses list --prod`), the Rust standard
library and the FFmpeg LGPL notice and source offer (`scripts/ffmpeg.json`, `.ffmpeg/NOTICE.txt`),
plus whisper.cpp and ggml (C++ that `whisper-rs-sys` vendors and links statically, so `cargo
metadata` does not list them) and credits for the AI models: Whisper, SigLIP 2, MODNet
and SlimSAM, which the app downloads on first use, and the face detection and upscaling models built
into it.
Licence texts come from each package; packages that ship none fall back to the SPDX texts in
`scripts/licenses/spdx/`. The output is gitignored; `pnpm dev`, `pnpm build` and `pnpm check` run
it first, and it fails on a package without a licence and on copyleft npm packages.

## Documentation

- `AGENTS.md`: architecture rules, repository layout, agent responsibilities
- `docs/architecture/`: how the system works today (start with `README.md`), plus `diagrams/`
- `docs/adr/`: architecture decisions (start with `0001-tech-stack.md`)
- `docs/design/`: feature designs
- `docs/feature-catalog.md`: every feature and its state
- `docs/install-macos.md`, `docs/updates.md`: installing on a Mac, updates and releases

## Contributing

Bug reports, ideas and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

Cutframe is free software: you can redistribute it and/or modify it under the terms of the
[GNU General Public License](LICENSE) as published by the Free Software Foundation, either version 3
of the License, or (at your option) any later version. It is distributed in the hope that it will be
useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR
A PARTICULAR PURPOSE.

Third-party components keep their own licences. FFmpeg is used under the LGPL as separate,
dynamically linked libraries (`scripts/ffmpeg.json` pins the build and its source); all Rust crates and
npm packages are under permissive licences (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0, MPL-2.0,
OFL-1.1 for fonts), enforced by `deny.toml` and `scripts/gen-licenses.mjs`. The AI models are under
MIT, Apache-2.0 or CC BY 4.0. The full list
of notices is shown in the app's About dialog. The Claude Code skills in `.claude/skills/` are
development tooling, not part of the app; some are third-party files under their own licences
(`.claude/skills/THIRD-PARTY.md`).

## Trademarks

Cutframe is an independent project. It is not affiliated with, endorsed by or sponsored by
ByteDance, Microsoft, Wondershare, Anthropic, OpenAI or any other maker of the products named here,
and it contains no code, assets or other material from CapCut, Clipchamp or Filmora.

CapCut, Clipchamp, Filmora, YouTube, TikTok, Claude, Windows and other product names mentioned in this repository
are trademarks or registered trademarks of their respective owners. They are used only to identify
those products, and their use does not imply any affiliation with or endorsement by those owners.
Cutframe's own name, logo and icons were made for this project.
