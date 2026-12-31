# Task 1020: MCP — Claude Desktop extension (.mcpb bundle)

**Tier:** 3 · **Agents:** `devops`, `backend` · **Depends on:** `0900`, `0920`, `1000`, `1005`, `1010` (final tool set)
**Spec:** `docs/design/mcp-server.md`, `docs/design/mcp-recipes.md`, `.github/workflows/release.yml`, Anthropic MCPB docs/`mcpb` CLI, `AGENTS.md`

## Why

Today the user copies the MCP config JSON from Preferences into `claude_desktop_config.json`
and restarts Claude Desktop. A Desktop Extension (MCP Bundle, `.mcpb`) installed from a
double-click does the same local stdio bridge without the manual step. No new capability, no
cloud, no account — packaging only. Build it after the tool set of `1000`, `1005` and `1010` is
complete, so the bundle and its tool list match the release.

## Scope

- **devops/backend:** build the MCPB layout + `manifest.json` (MCPB schema from
  `github.com/anthropics/mcpb`; validate and pack with the `mcpb` CLI, Node is needed in CI only):
  name "Cutframe", version synced to the workspace version at build time, description, icon,
  author, server entry. Decide whether the bundle carries `cutframe-mcp.exe` (self-contained,
  version-locked) or launches the installed `cutframe.exe --mcp` (path via `user_config`).
  Windows x64 first; macOS when the mac port has a release artifact (`0470`).
- **backend:** the bundled server still talks to the running Cutframe over the existing local
  session/pipe. It must return a clear, actionable message when Cutframe is not running or the
  connector is off in Preferences ("Open Cutframe → Preferences → AI/MCP Connector → Enable"),
  and never hang Claude.
- **devops:** packaging script in `scripts/` producing
  `cutframe-<version>-windows-x64.mcpb`; attach it to the GitHub release in `release.yml`
  (checksum like other assets) and add a version-sync check (tag/bundle version = Cargo version).
  Add manifest validation to CI. Document both install paths (`.mcpb` vs copy-config) and add a
  hint in the Preferences AI/MCP section.

## Done when

- on a clean Windows profile, double-clicking the `.mcpb` in Claude Desktop installs the
  extension, lists the full Cutframe tool set (including `1000`, `1005`, `1010`), and a prompt edits
  the open project while Cutframe runs
- with Cutframe closed or the connector off, the extension reports the actionable error and
  Claude does not hang; a missing model (content search / cutout) also returns the actionable UI
  message from `1005`, not a hang
- the `.mcpb` version matches the tag and the artifact is attached to the release
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no cloud calls, tool behaviour unchanged

## Result (2026-12-31)

Done, version 1.0.0, before `1000`, `1005` and `1010` at the owner's request: the bundle has the 54 tools of today and gets
theirs with the release that adds them. The server unpacked from a built `.mcpb` made a whole video in the running app
(e2e `36-mcp-edit` with `CUTFRAME_E2E_MCP_EXE`), and says what to turn on when Cutframe is closed or the connector is off.
**Not manually tested**: the double-click installation in Claude Desktop on a clean Windows profile.
