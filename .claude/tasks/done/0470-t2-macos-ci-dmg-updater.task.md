# Task 0470: macOS CI job, .dmg release and auto-update

**Tier:** 2 · **Agents:** `devops`, `backend`, `frontend` · **Depends on:** `0420`, `0430`, `0440`
**Spec:** ADR-0010 (task 0410), `docs/updates.md`, `.github/workflows/{ci,release}.yml`, task 0170

## Why

The friend has to download, install and update Cutframe on a Mac. Without an Apple Developer ID
the build is unsigned (ad-hoc), so macOS Gatekeeper blocks the first launch until the user allows
it once.

## Scope

- **devops:** `ci.yml`: a manual `macos-latest` (arm64) job next to the Windows one: setup FFmpeg, the `pnpm check` steps,
  `tauri build`, `codesign --verify --deep --strict` and the macOS smoke test. Still
  `workflow_dispatch` only. This job is the macOS gate (ADR-0010 decision 10).
- **devops:** `release.yml`: a macOS arm64 job in the same tagged run (ADR-0010: Apple Silicon
  only):
  `bundle.targets` gains `app` and `dmg` for macOS only (platform config file), ad-hoc signing
  (`signingIdentity: "-"`, dylibs signed before the bundle), the `.dmg` and the updater bundle
  (`.app.tar.gz` + `.sig`, signed with the existing `TAURI_SIGNING_PRIVATE_KEY`).
  `latest.json` is written once, after both jobs, with `windows-x86_64`, `windows-x86_64-nsis` and
  `darwin-aarch64`. The release stays draft until every
  asset, including `latest.json`, is uploaded (same rule as today).
- **backend:** `updater.rs`: `install_ready` installs on macOS too (replace the bundle, then
  restart); keep the Windows path unchanged. The app must update without admin rights: document
  that the friend installs to `~/Applications` or `/Applications` as an admin user, and handle the
  "cannot write to the app folder" error with a readable message.
- **frontend:** update prompt text fits macOS (no "installer" wording where it is a bundle swap);
  Polish strings.
- **devops:** `docs/install-macos.md`: requirements (an Apple Silicon Mac, macOS 13 or later
  with updates installed; Intel Macs are not supported), download the
  `.dmg`, drag to Applications (never run it from the `.dmg` or Downloads: a translocated app cannot
  update itself), first launch:
  System Settings → Privacy & Security → "Open Anyway" (macOS 15 removed the Control-click bypass),
  or `xattr -dr com.apple.quarantine /Applications/Cutframe.app`; what to expect from updates.
  Link it from the README and the release notes.

## Done when

- a tagged release publishes the Windows installer and the macOS `.dmg` + updater bundle, with one
  `latest.json` that both platforms' installed apps accept (check the JSON in a test or script)
- an installed older macOS build updates itself to a newer release on the friend's Mac
  (manual; mark "not manually tested" if it is not available), and Windows updating still works
- no key or token in the repository; the CI run on both runners is green

## Status (2026-12-03)

- **ci.yml macOS job: done** (earlier; green). It stays the macOS gate before every tag.
- **release.yml: done, not yet run.** Four jobs: `prepare` (tag = `Cargo.toml` version, updater
  secrets + public key, notes from the tag, one draft release created or reused), `windows` (NSIS
  `Cutframe_<v>_x64-setup.exe` + `.sig`, names unchanged) and `macos` (`macos-latest` arm64, same env
  as the CI macOS job; `Cutframe_<v>_aarch64.dmg`, `Cutframe_<v>_aarch64.app.tar.gz` + `.sig`), both
  uploading into the draft by id and checking the built version against the tag, then `publish`
  (writes `latest.json` once with `windows-x86_64`, `windows-x86_64-nsis`, `darwin-aarch64`,
  `darwin-aarch64-app`, validates it, uploads it, publishes). The macOS job verifies
  `codesign --verify --deep --strict` on the `.app`, on the app inside the updater archive and
  inside the mounted `.dmg`, and the LGPL check on the bundled dylibs. `tauri.macos.conf.json`:
  `bundle.targets` `app` + `dmg`. The release body links `docs/install-macos.md`.
- **latest.json check:** `scripts/latest-json.mjs` (write + validate), tests in
  `scripts/latest-json.test.mjs`, part of `pnpm test:scripts`.
- **Updater (backend):** `install_ready` on macOS: refuses a translocated app
  (`updateNotWritable`), otherwise `Update::install` (bundle swap, admin prompt only where needed),
  then restart; unwritable-folder errors map to the new IPC error kind `updateNotWritable`. Windows
  path unchanged.
- **UI:** macOS wording of the ready hint (`readyHintMac`), `updateNotWritable` message, Polish
  strings, tests.
- **Docs:** `docs/install-macos.md` (linked from README and the release notes), `docs/updates.md`,
  `docs/architecture/{00,01,05}`.
- **Verified in the Linux container only:** UI typecheck, lint, Prettier, Vitest; `pnpm test:scripts`;
  `cargo fmt --check`; clippy `-D warnings` for `aarch64-apple-darwin` and the host. Still to run on
  Windows: `pnpm check` and the bindings drift check (`ui/src/bindings.ts` was edited by hand to
  match tauri-specta's output).
- **Not manually tested:** first install from the `.dmg` on a real Mac ("Open Anyway"), and an
  installed older macOS build updating itself to a newer release. The first real run of the
  release workflow needs a `v*` tag, which only the user pushes.
