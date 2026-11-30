# Task 0430: Build, test and run Cutframe on macOS

**Tier:** 2 · **Agents:** `backend`, `frontend` · **Depends on:** `0420`
**Spec:** ADR-0010 (task 0410), `docs/architecture/README.md`, `CLAUDE.md`

## Why

With FFmpeg available, the workspace has to compile, pass its tests and run on macOS with the
existing CPU decode path, before the native preview (0440) and VideoToolbox (0450, 0460).

## Scope

- **backend:** audit every `cfg(windows)` / `cfg(not(windows))` site (list in task 0410) and decide
  per site: shared code, a `target_os = "macos"` branch, or Windows-only. The legacy Linux branches
  may be reused for macOS only where they are correct there.
- **backend:** `render/gpu.rs`: Metal backend only on macOS (`Backends::METAL`), no WARP; the
  `unavailable` path still works without an adapter. Golden-frame tests: decide whether Metal output
  gets its own tolerance or snapshots.
- **backend:** `audio/feeder.rs`: raise the feeder thread priority on macOS
  (`pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE)` or a time-constraint policy); check
  cpal's CoreAudio default device, sample rate and buffer size against playback.md.
- **backend:** `media_paths.rs`: case sensitivity and no drive letters on macOS; relink tests run on
  both platforms. Open files from Finder / file associations through `RunEvent::Opened` (macOS)
  in addition to argv and `tauri-plugin-single-instance`.
- **backend:** `smoke_test.rs` works on macOS (offscreen or `frames` mode until 0440 lands).
- **frontend:** platform-aware shortcuts: `Mod` = ⌘ on macOS, Ctrl elsewhere, in the registry
  (`features/editor/shortcuts.ts`, `actions.ts`), labels (⌘ ⇧ ⌥ glyphs) and the shortcuts dialog;
  macOS standard ones (⌘Q quit, ⌘, Preferences, ⌘⇧Z redo). Vitest for both platforms.
- **frontend / backend:** a native macOS app menu (Cutframe, File, Edit, View, Window, Help) built
  from the same action registry, or a documented reason to keep the in-window `MainMenu`. Either
  way macOS needs native Edit items (Undo, Redo, Cut, Copy, Paste, Select All), or ⌘Z/⌘C/⌘V do not
  reach text fields in the WKWebView (ADR-0010 risks).
- **frontend:** check the UI in WKWebView (Safari engine; floor Safari 16.4, the Tailwind v4
  minimum, ADR-0010 decision 2): CSS, canvas timeline, drag and drop of
  files, `media://` URLs (`convertFileSrc` already picks `media://localhost/`), fonts, scrollbars.
  New UI strings get their Polish translations.

## Done when

- `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass on a
  macOS arm64 runner (GPU-dependent tests may be skipped there only if the runner has no
  Metal device, with a logged reason); `pnpm check` still passes on Windows
- `pnpm dev` on a Mac opens the app: import, timeline editing, playback (CPU decode, `frames`
  preview if 0440 is not done), audio and export with a software encoder work (manual test on the
  friend's Mac; mark "not manually tested" if it is not available)
- no Windows behaviour changes; architecture rules in `CLAUDE.md` hold

## Status (2026-11-30)

Done, **not manually tested** (no Mac available; the user tests on Windows only).

- [x] `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass on
  the macOS arm64 CI job (ci.yml run 46451290199, the runner's paravirtual Metal device; GPU tests
  ran, none skipped). The hidden-playback tick floor is relaxed on macOS (17 ticks/s on the VM).
- [x] `tauri build` makes an ad-hoc signed `.app`; the smoke test passes with `backend=Metal`,
  `mode=Frames` (native preview is task 0440)
- [x] `pnpm check` passes on Windows; bindings unchanged
- [ ] manual test on a real Mac (import, editing, playback, audio, export with
  `CUTFRAME_ENCODERS=openH264`, Finder open, ⌘ shortcuts, ⌘Q prompt, text field copy/paste):
  not manually tested
- Follow-ups: "Show in Explorer" should read "Show in Finder" on macOS; trackpad pinch does not
  zoom (Safari sends gesture events); `ffmpeg_check.rs` debug text mentions `.ffmpeg\bin`.
