# 00 — Repository and stack

> **Audience:** every agent. What the workspace contains, which crate owns what, which versions are
> pinned, and which checks have to pass before a commit.

---

## 1. What the product is

Cutframe is a Windows desktop video editor for one person's YouTube and Shorts work. The engine and
the project model are Rust; the UI is a web frontend in WebView2 driven by typed IPC, and the preview
is a native wgpu surface. Windows 10/11 x64 is the only platform the code supports today, and it
stays the development and primary CI platform (ADR-0001 amendment of 2026-11-22). **Target.**
macOS 13+ on Apple Silicon as a second shipping platform, ADR-0010, tasks
0420–0470.

The repository is a Cargo workspace plus a pnpm workspace:

```
cutframe/
├─ Cargo.toml                 workspace: members, pinned shared dependencies, lint levels, profiles
├─ rust-toolchain.toml        Rust 1.100 + rustfmt + clippy
├─ deny.toml                  cargo-deny: licence allowlist, advisories, source policy
├─ crates/app-core/           project model, edit commands, undo/redo, serialization   (no GPU, no I/O)
├─ crates/engine/             FFmpeg media pipeline, wgpu preview and rendering, audio,
│                             export (`engine::export`: plan, encoders, NV12, AAC, MP4, run)
│                                                                                       (no Tauri)
├─ crates/speech/             speech-to-text: whisper.cpp via `whisper-rs`, CPU only (ADR-0011)
├─ crates/vision/             face detection (embedded YuNet ONNX via `tract-onnx`, CPU) and the face tracker (ADR-0013)
├─ crates/mcp/                MCP wire protocol, tool catalog, stdio server, local bridge client (no Tauri)
├─ .cargo/config.toml         `GGML_*` (portable AVX2 + FMA build) and the `CMAKE_*_FLAGS_*` fix
├─ src-tauri/                 `cutframe` crate: Tauri shell, IPC, preview window, media://
├─ ui/                        React 19 application (`@cutframe/ui`)
├─ e2e/                       Playwright end-to-end suite over CDP (`@cutframe/e2e`, `pnpm e2e`, docs/testing-e2e.md)
├─ effects/                   data-only effect packages, `effect.json` + `shader.wgsl` (ADR-0008, design `effects.md`); read at start-up (0530), the effect passes themselves are task 0540/0570
├─ scripts/                   `fetch-ffmpeg.ps1` + the FFmpeg pin
└─ .github/workflows/         `ci.yml` (manual), `release.yml` (v* tag)
```

```mermaid
flowchart LR
  subgraph ui["ui — React 19 in WebView2"]
    app["screens, stores, features"]
    bind["bindings.ts — generated"]
  end
  subgraph shell["src-tauri — crate cutframe"]
    ipc["IPC commands and events"]
    state["AppState + Document"]
    pv["preview host — Win32 child window"]
    proto["media:// handler"]
    jobs["job manager"]
    files["project, preferences, recent, recovery"]
  end
  core["crates/app-core"]
  eng["crates/engine — FFmpeg + wgpu"]
  app --> bind
  bind -- "invoke / listen" --> ipc
  app -- "fetch media://" --> proto
  ipc --> state
  state --> core
  ipc --> jobs
  jobs --> eng
  pv --> eng
  proto --> eng
  files --> core
  eng --> core
```

| Crate | May depend on | Must not |
|---|---|---|
| `app-core` | `serde`, `serde_json`, `uuid`, `thiserror`, optional `specta` | GPU, FFmpeg, Tauri, file I/O, clocks, threads |
| `engine` | `app-core`, `rsmpeg`/FFmpeg, `wgpu`, `blake3`, `crossbeam-channel` | Tauri types |
| `speech` | `app-core`, `whisper-rs` (whisper.cpp built from source by CMake, statically linked) | Tauri, `engine` (dev-dependency only, for its ignored model tests) |
| `vision` | `app-core`, `tract-onnx` + `tract-linalg` (pure Rust, 2-thread matrix pool), `serde`; the model is embedded with `include_bytes!` | Tauri, `engine` (dev-dependency only, to decode its test photo) |
| `mcp` | `serde`, `serde_json`, `tokio` (net), `tracing` for the stdio server and the bridge client | `app-core`, `engine`, Tauri (the tools live in the shell, not here) |
| `cutframe` (`src-tauri`) | `app-core`, `engine`, `speech`, `vision`, Tauri plugins, `reqwest` + `rustls` (model download, the updater's TLS stack), `sha2`, `windows` (Win32 only) | model logic that belongs in `app-core` |
| `@cutframe/ui` | `bindings.ts`, Tauri JS APIs, React, Zustand, Radix | any project/model mutation outside a command |

`app-core` is the seat of rule 1: the model lives in Rust and every change is a `Command`. `engine`
never knows what a project is beyond the `app-core` types it reads. The shell is the only place that
combines Tauri, disk, jobs and the engine.

## 2. Pinned versions

The workspace pins what is shared; update a pin together with the FFmpeg build when the two are
coupled (`rsmpeg`, `rusty_ffmpeg`).

| Layer | What | Version / note |
|---|---|---|
| Toolchain | Rust | `1.100`, edition 2024, `rust-version = 1.100` |
| GPU | `wgpu` | 30; Windows uses D3D12 only, WARP as the software fallback |
| Media | `rsmpeg` / `rusty_ffmpeg` | `rsmpeg =0.18.0` with the `ffmpeg8` feature, `rusty_ffmpeg =0.16.7`; FFI generated from the pinned FFmpeg 8.1 headers (ADR-0015) |
| Shell | `tauri` | 2.13, `tauri-build` 2.8 |
| IPC | `tauri-specta` / `specta` | `=2.0.0-rc.29` / `=2.0.0-rc.28`, `specta-typescript =0.0.15` |
| UI | React / Vite / TypeScript | React 19.3, Vite 8, TypeScript 6 (with a TypeScript 7 alias for checks) |
| UI | Tailwind / Radix / Zustand | Tailwind v4 via `@tailwindcss/vite`, `radix-ui` 1.8, Zustand 5 |
| UI | Panels / icons / fonts | `react-resizable-panels` 4, `lucide-react`, `@fontsource-variable/geist` + `@fontsource-variable/geist-mono` |
| Tooling | Node / pnpm | Node ≥ 26, `pnpm@12.25.1` (Node 26 ships no corepack) |
| Tests | Rust: `insta`, `proptest`, `tempfile`; UI: Vitest, Testing Library (`user-event`, `jest-dom`), jsdom | `cargo test`, `vitest run`; `pnpm --dir ui test:coverage` (v8). `cargo-nextest` is an optional faster local runner, not part of CI |
| Speech | `whisper-rs` | 0.16 (`raw-api`, `tracing_backend`); builds whisper.cpp with CMake through the `cmake` crate: `CMAKE`, else the first `cmake.exe` on `PATH`, else the Visual Studio IDE's bundled CMake; generator = newest Visual Studio (VS 18 needs CMake ≥ 4.2, VS 2022 Build Tools' 3.31 lacks it). `pnpm check:toolchain` (`scripts/check-toolchain.ps1`) checks the pair; CI runs it as a step |

`insta` (1.49) keeps the debug snapshot of the render plan (`engine/src/render/plan.rs`). Project-file
stability is pinned by explicit fixture tests instead: `serialization.rs` keeps a v1, v2 and v3 project
fixture, `preferences.rs` and `recent.rs` keep one fixture per schema version, and `bindings.ts` itself
is the committed contract.

## 3. Profiles and lints

`Cargo.toml` keeps development builds usable for real-time work: `profile.dev` uses `opt-level = 1`
and compiles dependencies at `opt-level = 3`, so decoding and rendering are not 10× slower than
release. `profile.release` uses thin LTO, one codegen unit and strips symbols.

Workspace lint levels:

- `unsafe_op_in_unsafe_fn = "deny"` — the FFmpeg and Win32 bindings are full of `unsafe`; each
  operation stays explicit.
- `missing_debug_implementations = "warn"`, clippy `all = "warn"`, `undocumented_unsafe_blocks =
  "warn"`. CI turns clippy warnings into errors (`-D warnings`).

## 4. FFmpeg: one pinned LGPL build

FFmpeg is LGPL, shared (DLLs) and never vendored as source. The pin is a single file:

- `scripts/ffmpeg.json` holds the version (`8.1.3-1018-g945159fc5b`, branch `8.1`), the archive name, URL, SHA-256,
  licence (`LGPL-3.0-or-later`), source and build-script links, and the list of DLLs. The build is
  `win64-lgpl-shared` from BtbN's dated autobuild; a `gpl` or `nonfree` variant is never allowed.
- `pnpm setup:ffmpeg` runs `scripts/setup-ffmpeg.mjs`, which on Windows runs `scripts/fetch-ffmpeg.ps1`; that downloads the archive, refuses it on a
  hash mismatch or if any DLL reports a non-LGPL licence, unpacks it into `.ffmpeg/`, and sets the
  user variables `FFMPEG_DIR`, `FFMPEG_INCLUDE_DIR`, `FFMPEG_LIBS_DIR`, `FFMPEG_LINK_MODE` (and
  `LIBCLANG_PATH` when LLVM lives in Program Files). `.ffmpeg/bin` is added to the user `PATH`.
- macOS (Apple Silicon, ADR-0010) has its own entry, `macos-arm64`: no prebuilt LGPL build exists,
  so `.github/workflows/ffmpeg-macos.yml` (manual) builds the `windows-x64` source commit (shared,
  `--enable-version3`, `--disable-autodetect` plus VideoToolbox, AudioToolbox, system zlib/bzip2/
  iconv; dav1d, LAME and OpenH264 linked statically into libavcodec), checks that every dylib
  depends only on `@rpath` FFmpeg dylibs and system libraries with a minimum macOS of 13.0, and
  uploads a `.tar.xz` to a prerelease `ffmpeg-macos-8.1-<date>` of this repository (never
  "latest", so the updater feed is untouched). On a Mac `pnpm setup:ffmpeg` runs
  `scripts/setup-ffmpeg.mjs`, which unpacks it into `.ffmpeg/` (`bin/`, `lib/*.dylib`, `include/`,
  `LICENSE.txt`, `NOTICE.txt`), runs `scripts/check-ffmpeg-license.mjs` (the port of the PowerShell
  licence check) and writes the same `FFMPEG_*` variables to `.ffmpeg/env.sh`.
  `src-tauri/tauri.macos.conf.json` copies the dylibs into `Cutframe.app/Contents/Frameworks`;
  `src-tauri/build.rs` gives the app the `@executable_path/../Frameworks` rpath, and it and
  `crates/engine/build.rs` give debug builds and tests an rpath to `.ffmpeg/lib`.
- A build needs LLVM 20.1.8 for `bindgen` (`libclang`). LLVM 21+ makes `rsmpeg` fail to compile
  because `rusty_ffmpeg` 0.16 turns forward-declared structs such as `AVFormatContext` into opaque
  types.
- At run time `src-tauri/src/ffmpeg_check.rs` reads the licence and configure line of every loaded
  library. A release build exits with code `6` when a library is not LGPL or carries
  `--enable-gpl` / `--enable-nonfree`. `engine::media::ffmpeg` exposes the same check to tests, and
  `linked_ffmpeg_is_lgpl` asserts the loaded build in `cargo test`.
- The installer bundles `.ffmpeg/bin/*.dll` next to the executable plus `LICENSE.txt` and
  `NOTICE.txt` under `licenses/ffmpeg/` (`bundle.resources` in `src-tauri/tauri.conf.json`).

Encoder policy is a second, independent guard: export only ever opens the encoders named in the
closed candidate table of `engine::export::encoders` (Windows: NVENC, Quick Sync, AMF, Media
Foundation; macOS: VideoToolbox; both: OpenH264 for H.264 only when `CUTFRAME_ENCODERS` names it, export.md decision F28), so a GPL encoder (`libx264`,
`libx265`, ...) is never used even if a linked FFmpeg offered it. Tests assert that the linked
build has none of them and has every encoder and muxer export needs
(`required_encoders_present`, also logged at startup by `ffmpeg_check.rs`).

## 5. Licence policy for Rust crates

`deny.toml` allows permissive licences only (`MIT`, `Apache-2.0`, `BSD-*`, `ISC`, `MPL-2.0`,
`Unicode-3.0`, `Zlib`, `CC0-1.0`, `Unlicense`, `0BSD`). GPL, AGPL and LGPL crates are rejected;
FFmpeg is linked separately as LGPL DLLs, not as a crate. Wildcard dependency versions are denied,
unknown registries and git sources are denied, and yanked advisories are warnings. Only the
`x86_64-pc-windows-msvc` dependency graph is checked (`[graph] targets`), so crates that exist only
for other targets (e.g. wasm32-only `webpki-root-certs`) do not need exceptions. Run it when
dependencies change:

```bash
cargo install cargo-deny@0.22.0 --locked   # once; CI pins this version
cargo deny --all-features check
```

**Third-party notices.** `scripts/gen-licenses.mjs` (`pnpm gen:licenses`) writes
`ui/src/generated/licenses.json` (gitignored) for the About dialog: the Rust crates linked into
the app (normal dependencies of `src-tauri` for `x86_64-pc-windows-msvc`, without dev/build
dependencies and proc-macros), the Rust standard library, the npm packages bundled into the UI
(`pnpm licenses list --prod`) and the FFmpeg notice and source offer from `scripts/ffmpeg.json` and
`.ffmpeg/NOTICE.txt`, the bundled fonts, whisper.cpp and ggml (ecosystem `native`: C++ vendored by
`whisper-rs-sys` and linked statically, version and MIT text read from its sources in the cargo
registry) and the OpenAI Whisper weights (ecosystem `model`: MIT, downloaded at run time, not
shipped; version = the pinned `speech::MODEL_REPO_COMMIT`, text in
`scripts/licenses/openai-whisper-LICENSE.txt`). Licence texts are taken from each package and deduplicated; a package
without licence files falls back to the SPDX texts in `scripts/licenses/spdx/`. It fails on a
package without a licence expression or text, and on GPL/AGPL/LGPL-only npm packages. `pnpm dev`,
`pnpm build`, `pnpm check` and both workflows run it before the UI is built.

## 6. Quality gates

Local checks on the Windows development machine are the primary gate. `pnpm check` runs the same
steps as CI, in this order:

1. `cargo fmt --all --check`
2. `pnpm --dir ui typecheck` (`tsc --noEmit`)
3. `pnpm --dir ui lint` (ESLint)
4. `pnpm --dir ui exec prettier --check .`
5. `pnpm --dir ui test` (Vitest, jsdom)
6. `pnpm --dir ui build` (`tsc --noEmit && vite build`)
7. `cargo clippy --workspace --all-targets -- -D warnings`
8. `cargo test --workspace` (GPU tests use WARP when no adapter is available)

Extra gates before committing:

| Change | Extra check |
|---|---|
| Any IPC command, event or view type | `pnpm bindings`, then commit `ui/src/bindings.ts` |
| Dependencies | `cargo deny --all-features check` |
| Packaging, installer, CI | the manual CI run below |

`pnpm --dir e2e typecheck` (the e2e package, `tsc --noEmit`) runs right after the UI build.

**End-to-end suite** (task 0490, design `e2e-testing.md`, guide `docs/testing-e2e.md`): `pnpm e2e`
builds the e2e app (UI with `VITE_E2E=1` into `target/e2e/ui/`, then `tauri build --debug
--no-bundle --features e2e` with `CARGO_TARGET_DIR=target/e2e`, so normal build outputs are never
replaced), starts it with `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`
(127.0.0.1) and a temporary `CUTFRAME_DATA_DIR`, and runs `e2e/specs/` with Playwright Test
attached through `chromium.connectOverCDP`; `pnpm e2e:app` starts the same build for Playwright
MCP. It is not part of `pnpm check`; run it for user-facing flow changes and before a release tag.

`pnpm bindings` is `cargo test -p cutframe export_typescript_bindings`: the test writes
`ui/src/bindings.ts` from `ipc_builder()`. Debug builds also write it at start-up, so `pnpm dev`
never drifts. CI fails when the committed file differs from the generated one.

## 7. CI and release

CI (`.github/workflows/ci.yml`) does **not** run on push or pull request; it is started by hand
(`gh workflow run ci.yml`) when a clean-checkout run is worth the wait. Its inputs: `platforms`
(`both` by default, `windows`, `macos`), `package` (default off) and `e2e` (default off).

Each platform has a checks job (`windows`, `macos`), which always runs: on `windows-latest` it
caches LLVM 20.1.8, provisions the pinned FFmpeg, runs the `pnpm check` steps, asserts the bindings
are current and runs `cargo deny`; on `macos-latest` (arm64, ADR-0010, the macOS gate) it does the
same with `MACOSX_DEPLOYMENT_TARGET=13.0` and the pinned macOS FFmpeg (`pnpm setup:ffmpeg`), without
`cargo deny`. Unlike the Windows job, the macOS job keeps running after a failed check, so one run
shows everything still broken. This checks-only run is the pre-tag gate.

With `-f package=true` each platform also runs a package job in parallel (`windows-installer`,
`macos-bundle`): the release build and the same package-check scripts that `release.yml` runs on the
shipped artifacts. `windows-installer` builds the NSIS installer and runs
`scripts/check-windows-installer.ps1`: silent install, `--smoke-test` (Native, Dx12 on WARP, 30
frames presented), installed DLLs are the pinned LGPL build with licence and notice files, fonts and
effect packages present, the installer manifest requests `asInvoker` and the `.cutframe`
association is per-user (`HKCU`, nothing in `HKLM`), then a silent uninstall removes the association
and the exe. `macos-bundle` builds `Cutframe.app` (`tauri build --bundles app`, ad-hoc signed through
`tauri.macos.conf.json`, no updater artifacts) and runs `scripts/check-macos-bundle.sh`: FFmpeg
linked only via `@rpath` with the dylibs in `Contents/Frameworks`, only `@executable_path`/
`@loader_path` rpaths, minimum OS 13.0 everywhere, `codesign --verify --deep --strict`, the LGPL
check on the bundled dylibs, licence/font/effect resources, and `--smoke-test` (Native, Metal, 30
frames presented); it reports every failed check, not only the first. The installer and the zipped
`.app` are uploaded as artifacts. The package job does not wait for the checks job, because the
release profile shares no build output with the debug/test build. Each job has its own rust-cache
entry (keyed by job id). With `-f e2e=true`, `windows-installer` runs (with or without `package`)
and also runs `pnpm e2e` (on WARP) and uploads `e2e/results/`.

Release (`.github/workflows/release.yml`) runs on a `v*` tag in four jobs. `prepare`
(`windows-latest`) refuses a tag that does not match the workspace version in `Cargo.toml`, checks the
updater prerequisites (signing-key secrets present, `plugins.updater.pubkey` a real minisign key),
takes the notes from the annotated tag and creates (or, on a re-run, reuses) one **draft** release.
`windows` and `macos` then build in parallel and upload into that draft by id (`tauri-action`
`releaseId`), both with `--config src-tauri/tauri.updater.conf.json` (`bundle.createUpdaterArtifacts:
true`, CI only, so a local `tauri build` needs no private key) and the same
`TAURI_SIGNING_PRIVATE_KEY`, and each checks that the version it built equals the tag. Each then
runs the package checks on exactly the artifacts it uploaded (the only package checks a release
gets; nothing is built twice):

- `windows`: `Cutframe_<v>_x64-setup.exe` + `.sig` (NSIS, no Authenticode signing), then
  `scripts/check-windows-installer.ps1` on that installer (install, smoke test, licences,
  resources, per-user association, uninstall; see CI above).
- `macos` (`macos-latest`, arm64, ADR-0010; the environment of the CI macOS jobs): `Cutframe_<v>_aarch64.dmg`,
  `Cutframe_<v>_aarch64.app.tar.gz` + `.sig` (`bundle.targets` `app` + `dmg` from
  `tauri.macos.conf.json`, ad-hoc signed), then `scripts/check-macos-bundle.sh` on the bundle
  (linkage, minimum OS, signature, FFmpeg licence, resources, smoke test; see CI above) and the
  release-only checks: `codesign --verify --deep --strict` on the `Cutframe.app` inside the updater
  archive and inside the mounted `.dmg` (which must also hold the `Applications` link).

The assets are in the draft before these checks run; a failed check fails the job, so `publish`
does not run and the release stays a draft, which installed copies never see.

`publish` (`windows-latest`, after both) writes `latest.json` once with `scripts/latest-json.mjs`
from the draft's assets and signatures (`windows-x86_64`, `windows-x86_64-nsis`, `darwin-aarch64`,
`darwin-aarch64-app`, all `github.com/.../releases/download/<tag>/` URLs), validates it (both
platforms, this tag's assets, minisign signatures; tests in `scripts/latest-json.test.mjs`, run by
`pnpm test:scripts`), uploads it and only then publishes the release as the latest one; installed
copies see the update from then on. A failure anywhere leaves the draft unpublished.
User steps and the end-to-end test: `docs/updates.md`.

## 8. Packaging facts that constrain code

From `src-tauri/tauri.conf.json`:

- `identifier` is `app.cutframe.editor`. It is a working codename; changing it later breaks updates
  and app-data paths, so it is frozen until the final name is chosen.
- One window, label `main`, 1600×960, minimum 1100×680, `dragDropEnabled: true` (native file
  drag-and-drop is on, which is why internal drags use pointer events — see
  [08](08-ui-architecture.md)).
- CSP allows `media:` and `http://media.localhost` for images and fetches; the `media://` scheme is
  the only way binary data reaches the UI.
- Bundle target is NSIS with `installMode: currentUser` (no admin rights); on macOS
  `tauri.macos.conf.json` replaces it with `app` + `dmg` (ad-hoc signed, minimum macOS 13.0, the
  FFmpeg dylibs in `Contents/Frameworks`). One file association
  for `.cutframe`. A test in `src-tauri/src/lib.rs:339` ties the association to
  `app_core::PROJECT_FILE_EXTENSION`, so the two can never drift.

## Links

- [ADR-0001 — Tech stack](../adr/0001-tech-stack.md), with its 2026-11-22 Windows-only amendment and its
  2026-11-30 macOS amendment
- [ADR-0010 — macOS as a second platform](../adr/0010-macos-second-platform.md)
- [ADR-0002 — Project file format](../adr/0002-project-file-format.md)
- [CLAUDE.md](../../CLAUDE.md): rules, agent table, task workflow
- [05 — IPC contract](05-ipc-contract.md): how `bindings.ts` is generated
- [Feature catalog](../feature-catalog.md) - product coverage, not architecture
