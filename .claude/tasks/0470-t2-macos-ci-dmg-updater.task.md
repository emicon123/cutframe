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
