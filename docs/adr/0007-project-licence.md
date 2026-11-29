# ADR-0007: Project licence (GPL-3.0-or-later)

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

The repository `emicon123/cutframe` is public and its GitHub Releases feed the auto-updater
(`docs/updates.md`), but it had no licence, so legally nobody could reuse or contribute to it. The
user wants Cutframe to be an open-source, free alternative to consumer editors such as CapCut. The
licence must work with what the app ships: FFmpeg 7.1 as LGPL DLLs (dynamically linked, ADR-0001),
Rust crates and npm packages under the permissive allow-list in `deny.toml` (MIT, Apache-2.0, BSD,
ISC, Zlib, Unicode-3.0, MPL-2.0, ...) and the Inter font (OFL-1.1).

## Decision

Cutframe's own code is licensed under the **GNU General Public License v3.0 or later**
(SPDX `GPL-3.0-or-later`), full text in `LICENSE`. The name **Cutframe** and identifier
`app.cutframe.editor` are kept as the product name. Third-party components keep their own licences;
the dependency rules in `CLAUDE.md` and `deny.toml` (permissive crates, LGPL-only FFmpeg, no GPL
dependencies) are unchanged.

## Rationale

- **Compatibility:** GPL-3.0 can include MIT, BSD, ISC, Zlib, Apache-2.0 (GPL-3 only, not GPL-2),
  MPL-2.0 (section 3.3) and Unicode-3.0 code, and may use the LGPL-2.1+/LGPL-3 FFmpeg DLLs. A check
  on 2026-11-29 (`cargo metadata` for `x86_64-pc-windows-msvc`, `npm view` for the UI dependencies)
  found no dependency outside that set.
- **Goal fit:** a GPL editor stays free: anyone who ships a modified Cutframe must publish its
  source under the same terms, so a closed, paid or ad-filled fork cannot be built on it. The
  established open-source editors (Kdenlive, Shotcut, OpenShot) use the GPL for the same reason.
- **"or later"** lets the project move to a future GPL version without asking every contributor.
- **Rejected: MIT / MIT OR Apache-2.0.** Simplest and the Rust default, but it allows closed
  derivatives, which works against "a free alternative". Nothing in the stack forces a permissive
  licence, since Cutframe is an application, not a library others link.
- **Rejected: GPL-2.0-only.** Incompatible with the Apache-2.0-only crates in the tree.

## Consequences and risks

- Every contribution is accepted under GPL-3.0-or-later (inbound = outbound, `CONTRIBUTING.md`).
  Relicensing later would need every contributor's consent.
- The GPL does not loosen the dependency policy: `deny.toml` still rejects GPL crates and
  `scripts/fetch-ffmpeg.ps1` still rejects non-LGPL FFmpeg builds, which keeps the option to
  dual-license or relicense open and keeps the FFmpeg source offer simple.
- Releases must keep shipping third-party notices (About dialog, `pnpm gen:licenses`) and the
  FFmpeg source offer.
- Follow-up outside docs (done 2026-11-29): `license = "GPL-3.0-or-later"` in the workspace
  `Cargo.toml` and both `package.json` files, and the licence notice in the About dialog.
- The OpenH264 fallback note in `docs/feature-catalog.md` (F28: Cisco's patent licence covers only
  Cisco's binaries) applies now that releases are public; it is tracked there, not decided here
  (2026-11-29: OpenH264 is opt-in only, export.md F28).
