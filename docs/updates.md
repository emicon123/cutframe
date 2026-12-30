# Updates: release key, publishing and testing

Cutframe updates itself with `tauri-plugin-updater` (F0.12). An installed copy reads

```
https://github.com/emicon123/cutframe/releases/latest/download/latest.json
```

(`plugins.updater.endpoints` in `src-tauri/tauri.conf.json`). One file serves both platforms
(ADR-0010 decision 9): it names, per platform, the newest update file and its minisign signature.
The app downloads its file and checks the signature against `plugins.updater.pubkey`, then:

- **Windows:** runs the NSIS installer in `passive` mode. The install is per-user (NSIS
  `currentUser`), so there is no admin prompt. The installer and `.exe` are not Authenticode-signed
  (private use), so SmartScreen may still warn on the very first manual install.
- **macOS (Apple Silicon):** unpacks `Cutframe.app` from the `.app.tar.gz` and swaps it in place of
  the running bundle, then restarts. macOS asks for an administrator password only when the app's
  folder is not writable for the user. The app is ad-hoc signed and not notarized: the first manual
  install needs "Open Anyway" once (`docs/install-macos.md`); updates do not. An app started from
  the `.dmg` or Downloads runs translocated (read-only) and reports `updateNotWritable` instead of
  updating.

How the pieces fit:

| Piece | Where it lives |
|---|---|
| Public key | `plugins.updater.pubkey` in `src-tauri/tauri.conf.json` (committed, not secret) |
| Private key + password | GitHub Actions secrets `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (never in the repo) |
| Updater artifacts | turned on only in CI: `release.yml` passes `--config src-tauri/tauri.updater.conf.json` (`bundle.createUpdaterArtifacts: true`), so a local `pnpm tauri build` works without the private key |
| `latest.json` | written once by the `publish` job of `release.yml` (`scripts/latest-json.mjs`), after both build jobs, and validated before the release is published |

## One-time setup (the repository owner)

Do these steps in order. Steps 2 to 4 must be done before the first release that installed copies
should update from: a build made with the placeholder key never checks for updates.

1. **Make the repository public.** On GitHub go to *Settings → General → Danger Zone → Change
   visibility → Make public*. Release downloads from a private repository need a token, and the
   installed app has none.

2. **Generate the updater key pair, outside the repository**, on your Windows machine:

   In **cmd** (Command Prompt):

   ```bat
   mkdir "%USERPROFILE%\.tauri"
   pnpm tauri signer generate -w "%USERPROFILE%\.tauri\cutframe-updater.key"
   ```

   In **PowerShell** (if `pnpm` is blocked by the execution policy there, use cmd instead):

   ```powershell
   mkdir "$env:USERPROFILE\.tauri"
   pnpm tauri signer generate -w "$env:USERPROFILE\.tauri\cutframe-updater.key"
   ```

   Enter a password when asked (a non-empty one: the release workflow requires it). This writes
   the private key to `cutframe-updater.key` and the public key to `cutframe-updater.key.pub`.
   **Back up the private key file and the password somewhere outside GitHub** (e.g. a password
   manager). If they are lost, or the key is ever replaced, every installed copy stops accepting
   updates and has to be reinstalled by hand.

3. **Put the public key into the app config.** Open `cutframe-updater.key.pub`, copy its whole
   contents (one long base64 line) and paste it as the value of `plugins.updater.pubkey` in
   `src-tauri/tauri.conf.json`, replacing the `PLACEHOLDER: ...` text. Commit and push that change.

4. **Add the two Actions secrets.** On GitHub go to *Settings → Secrets and variables → Actions →
   New repository secret* and add:

   | Name | Value |
   |---|---|
   | `TAURI_SIGNING_PRIVATE_KEY` | the whole contents of `cutframe-updater.key` (not the path) |
   | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | the password from step 2 |

   Never paste the private key into a file in the repository, an issue, a chat or a commit.

The release workflow checks steps 3 and 4 before it builds. It stops with a clear error if a secret
is missing or the public key is still the placeholder.

## Release flow

1. Bump `version` in the workspace `Cargo.toml` (semver, e.g. `0.2.0`), run `pnpm check`, commit and
   push.
2. Tag the commit and push the tag. An annotated tag's message becomes the release notes that the
   app shows in its update prompt (a lightweight tag gets the default text "Cutframe vX.Y.Z"):

   ```powershell
   git tag -a v0.2.0 -m "Faster thumbnails, new crop handles"
   git push origin v0.2.0
   ```

   The tag must match the `Cargo.toml` version, or the workflow fails.
3. `.github/workflows/release.yml` creates a **draft** release "Cutframe v0.2.0" and builds both
   platforms into it, in parallel:

   | Job | Runner | Assets |
   |---|---|---|
   | `windows` | `windows-latest` | `Cutframe_0.2.0_x64-setup.exe`, `Cutframe_0.2.0_x64-setup.exe.sig`, `cutframe-0.2.0-windows-x64.mcpb`, `cutframe-0.2.0-windows-x64.mcpb.sha256` |
   | `macos` | `macos-latest` (arm64) | `Cutframe_0.2.0_aarch64.dmg`, `Cutframe_0.2.0_aarch64.app.tar.gz`, `Cutframe_0.2.0_aarch64.app.tar.gz.sig`, `cutframe-0.2.0-macos-arm64.mcpb`, `cutframe-0.2.0-macos-arm64.mcpb.sha256` |

   The `publish` job then writes `latest.json`, checks it and uploads it, and **publishes the
   release as the latest release** (not a pre-release). From that moment every installed copy is
   offered the update. Pushing the tag is therefore the rollout step: there is no manual publish.
   Before tagging, run the manual CI checks on both platforms (`gh workflow run ci.yml`): the macOS
   job is the only macOS gate (ADR-0010 decision 10).

   The package checks run on the artifacts that ship, not on a separate CI build: after uploading,
   the `windows` job runs `scripts/check-windows-installer.ps1` on the installer (silent install,
   `--smoke-test`, installed FFmpeg DLL licence, licence/font/effect files, per-user `.cutframe`
   association with an `asInvoker` manifest, silent uninstall), and the `macos` job runs
   `scripts/check-macos-bundle.sh` on `Cutframe.app` (FFmpeg via `@rpath`, macOS 13.0, ad-hoc
   signature, FFmpeg dylib licence, resources, `--smoke-test`) plus the updater-archive and `.dmg`
   checks. The assets are already in the draft then; a failed check fails the job, `publish` does
   not run, and the draft stays invisible to installed copies. `gh workflow run ci.yml -f
   package=true` runs the same scripts on a CI build, for packaging or installer changes before a
   release.

   GitHub's hosted macOS arm64 pool sometimes has no free machine: the `macos` job then waits
   about 15 min, runs no step and is cancelled with the annotation "The job was not acquired by
   Runner of type hosted even after multiple attempts" (seen on 2026-12-15 and 2026-12-17; other
   labels share the same pool, so pinning `macos-15` does not help). `rerun-unacquired.yml` reruns
   such a run's failed jobs on its own (`workflow_run` after `CI` or `Release`), at most twice, and
   only when every failed or cancelled job is an unacquired one with zero steps; the rerun of a
   Release also runs the skipped `publish` job, so the release finishes without a new tag.

   `latest.json` looks like this (the plugin looks up `{os}-{arch}-{installer}` first, then
   `{os}-{arch}`, so both spellings are listed):

   ```json
   {
     "version": "0.2.0",
     "notes": "Faster thumbnails, new crop handles",
     "pub_date": "2026-12-03T10:20:30Z",
     "platforms": {
       "windows-x86_64": { "signature": "<.sig contents>", "url": "https://github.com/emicon123/cutframe/releases/download/v0.2.0/Cutframe_0.2.0_x64-setup.exe" },
       "windows-x86_64-nsis": { "...": "same as windows-x86_64" },
       "darwin-aarch64": { "signature": "<.sig contents>", "url": "https://github.com/emicon123/cutframe/releases/download/v0.2.0/Cutframe_0.2.0_aarch64.app.tar.gz" },
       "darwin-aarch64-app": { "...": "same as darwin-aarch64" }
     }
   }
   ```

### Why the release is published only at the end

The installed app reads `releases/latest/download/latest.json`, and GitHub's `releases/latest`
ignores drafts. Building into a draft and publishing in the last step means a release never
becomes "latest" before the files of both platforms and `latest.json` are all uploaded. If any step
fails, the release stays a draft and installed copies see nothing; fix the cause and re-run the
workflow (it reuses the draft) or delete the draft.

Publishing cannot really be taken back: a bad update that is already installed has to be fixed by
a newer one. To try a build before it rolls out, install the `-setup.exe` from a local
`pnpm tauri build` (or the zipped `.app` artifact of a manual CI run with `-f package=true`), or temporarily remove the "Publish the release" step from `release.yml` and
publish the draft by hand (`gh release edit vX.Y.Z --draft=false --latest`).

`notes`, `version` and `pub_date` in `latest.json` are fixed at build time. Editing the release
text on GitHub afterwards changes the release page, not the text in the app's prompt.

## Testing an update end to end

Needs two releases that both carry the real public key (step 3). Builds from before step 3 never
check for updates.

1. Release `vA` (e.g. `v0.2.0`) as above.
2. On a Windows 10/11 machine, as a normal (non-admin) user, download `Cutframe_A_x64-setup.exe`
   from the release page and install it. It installs into `%LOCALAPPDATA%\Cutframe` with no UAC
   prompt. Start the app and check that it reports no update.
3. Bump the version, tag and release `vB` (e.g. `v0.2.1`).
4. Check that `https://github.com/emicon123/cutframe/releases/latest/download/latest.json` now shows
   `"version": "B"` and a `windows-x86_64` entry whose `url` downloads the B installer.
5. Start (or restart) the installed A. It offers version B with the tag notes. Accept: it downloads
   with progress, then restarts into the installer, which runs passively with **no admin prompt**
   and starts the app again.
6. Check that the app now reports version B and that projects, preferences and recent files are
   still there (they live in the app data folders, not next to the `.exe`).

### On a Mac

Same idea with two releases `vA` and `vB`, on an Apple Silicon Mac with macOS 13 or later:

1. Install `Cutframe_A_aarch64.dmg` as `docs/install-macos.md` describes (drag to Applications,
   "Open Anyway" once). Start it from Applications and check that it reports no update.
2. Release `vB`. Check that `latest.json` has a `darwin-aarch64` entry whose `url` downloads
   `Cutframe_B_aarch64.app.tar.gz`.
3. Restart A: it offers B. Accept, then **Restart to update**: the app closes and starts again as
   version B, without a Gatekeeper prompt. In `/Applications` as an admin user, or in
   `~/Applications`, there is no password prompt.
4. Start a copy from the mounted `.dmg` instead and try to update: it must say that Cutframe cannot
   replace itself and should be moved to Applications (`updateNotWritable`), and change nothing.

Things that can go wrong:

| Symptom | Likely cause |
|---|---|
| Workflow fails in "Updater preflight" | a secret is missing, or `pubkey` is still the placeholder |
| App never offers the update | the newer release is still a draft (the workflow failed before publishing) or a pre-release; the installed build has the placeholder key; or the version is not higher |
| App reports a signature error | the public key in the installed build does not match the private key in the secrets (key replaced) |
| Download fails with 404 | the repository is still private |
| Workflow fails in "Write latest.json" or "Check latest.json" | one platform's job did not upload its files (re-run the failed job; the draft is reused) |
| macOS: "Cutframe is damaged and can't be opened" | the bundle's signature broke (a file changed after signing); the release checks `codesign --verify` on the `.app`, the `.dmg` and the updater archive, so report it |
| macOS: "cannot replace itself" on update | the app runs from the `.dmg` or Downloads (translocated); move it to Applications |

## Developing against the updater

Debug builds (`pnpm dev`) check for updates only with `CUTFRAME_UPDATER=1` set (see
`src-tauri/src/updater.rs`), so a dev build never offers to replace the installed app.
