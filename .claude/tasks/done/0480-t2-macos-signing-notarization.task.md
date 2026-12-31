# Task 0480: Apple Developer ID signing and notarization (optional)

**Tier:** 2 · **Agents:** **user**, `devops` · **Depends on:** `0470`
**Spec:** ADR-0010 (task 0410), ADR-0001 amendment "private use" (no code signing on Windows)

**Status (2026-12-31): dropped, not implemented.** The user decided not to pay for an Apple Developer
account, so nothing below was built. The macOS build stays ad-hoc signed and not notarized (task
0470), and users allow it once with "Open Anyway" (`docs/install-macos.md`). The scope is kept only
as a record, in case that decision ever changes.

## Why

Without notarization, macOS shows "Apple could not verify Cutframe" and every new user has to allow
it once in System Settings. Signing needs the Apple Developer Program (99 USD/year). This task waits
for the user's decision and is skipped if the unsigned build from 0470 is good enough.

## Scope

- **user:** join the Apple Developer Program; create a "Developer ID Application" certificate and an
  app-specific password (or an App Store Connect API key); put them in Actions secrets
  (`APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`,
  `APPLE_PASSWORD`, `APPLE_TEAM_ID`, or `APPLE_API_*`). Never in the repository.
- **devops:** `release.yml` macOS job signs with the Developer ID, hardened runtime, the minimal
  entitlements the app needs (check WKWebView, audio output, user-selected file access; no
  sandbox), signs every FFmpeg dylib in `Contents/Frameworks`, notarizes and staples the `.app` and
  the `.dmg`; falls back to the ad-hoc build when the secrets are missing.
- **devops:** `docs/install-macos.md` drops the "Open Anyway" steps for signed releases.

## Done when

- `spctl -a -vv` accepts the downloaded app and `xcrun stapler validate` passes on the `.dmg`
- a fresh Mac opens the downloaded release without a Gatekeeper prompt (manual)
- updates from an unsigned to a signed build work, or the break is documented
