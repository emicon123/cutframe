# Contributing to Cutframe

Thanks for your interest! Cutframe is a hobby project developed in the open, so replies may take a
while, but bug reports, ideas and pull requests are all welcome.

## Reporting bugs and ideas

Open an [issue](https://github.com/emicon123/cutframe/issues). For a bug, include your Windows
version, the Cutframe version (About dialog), what you did, what you expected and what happened. A
short sample clip helps a lot with import or playback problems.

The feature scope is set by the project's goal (quickly cut, polish and export YouTube videos and
Shorts; see `CLAUDE.md`, "Purpose"), so some ideas may be declined even if they are good ones.

## Pull requests

1. Set up the development environment as described in [README.md](README.md#development)
   (Windows 10/11 x64 only).
2. Read `docs/architecture/README.md` and the architecture rules in `CLAUDE.md`. Changes that
   affect the project model, IPC, render graph, audio or the project-file format start with a design
   note or ADR in `docs/`.
3. Keep the pull request focused on one change and use
   [Conventional Commits](https://www.conventionalcommits.org) (`feat:`, `fix:`, `docs:`, ...).
4. Run `pnpm check` before you push, and `pnpm bindings` after changing any Tauri command or type
   (never edit `ui/src/bindings.ts` by hand).
5. Code, comments, docs and UI strings are in English.

## Licensing of contributions

Cutframe is licensed under the [GNU GPL v3.0 or later](LICENSE). By submitting a contribution you
agree that it is licensed under the same terms and that you have the right to submit it.

New dependencies must use a licence allowed by `deny.toml` (permissive licences such as MIT,
Apache-2.0, BSD or MPL-2.0). GPL dependencies, GPL FFmpeg components and any CapCut names, logos or
assets are not accepted.
