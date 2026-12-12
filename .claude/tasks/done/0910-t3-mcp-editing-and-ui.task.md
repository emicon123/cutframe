# Task 0910: MCP Multimodal Inspection, High-Level Editing & Client Setup UI

**Tier:** 3 · **Agents:** `backend`, `frontend` · **Depends on:** `0900`
**Spec:** `docs/design/mcp-server.md`, `AGENTS.md`

## Why

Basic clip cutting alone is not enough for an LLM to edit a whole video autonomously. To "do everything for the user", the LLM needs to read transcripts, see preview frames, add text/captions, adjust audio/speed/effects, and export — and the user needs a one-click way in Cutframe's UI to enable the connector and copy the config for Claude Desktop, Claude Code, Codex, or Antigravity.

## Scope

- **backend:** Extend the MCP toolset on top of `0900`:
  - **Multimodal & transcript context:**
    - `capture_frame_at` (returns a downscaled PNG/JPEG frame as MCP image content so vision-capable LLMs can verify framing, cuts, and text placement without sending frames over Tauri JSON IPC)
    - `get_transcript` (returns existing STT/caption segments with timestamps in seconds so the LLM can edit by spoken content)
  - **High-level editing & export:**
    - `add_text`, `update_text`, `generate_captions`
    - `set_clip_volume`, `set_clip_speed`, `apply_effect`, `set_project_format` (e.g. `16:9`, `9:16`, `1:1`)
    - `export_video` (presets + output path, non-blocking status or completion summary, safe overwrite guard)
  - Expose Tauri IPC commands (`get_mcp_status`, `set_mcp_enabled`, `get_mcp_client_config`) and regenerate `ui/src/bindings.ts` via `pnpm bindings`.
- **frontend:**
  - Add an **AI / MCP Connector** section in Preferences (with both English and Polish strings in `ui/src/i18n/pl.ts`):
    - Enable/disable toggle for the local MCP bridge + live status badge (Listening / Disabled)
    - One-click **"Copy MCP config"** buttons / tabs for **Claude Desktop** (`claude_desktop_config.json`), **Claude Code** (`claude mcp add ...`), **Codex**, and **Antigravity** using the resolved executable path.
- **all:**
  - Update `docs/architecture/` to document the MCP bridge and binary/entrypoint.

## Done when

- Vision-capable MCP clients receive valid image content from `capture_frame_at` and timestamped text from `get_transcript`
- Text, captions, speed, volume, effects, aspect ratio, and export all work end-to-end via MCP tool calls with live UI updates and undo/redo
- Preferences shows the MCP connector toggle, status, and copyable configs for Claude Desktop, Claude Code, Codex, and Antigravity; all new UI strings exist in both EN and `ui/src/i18n/pl.ts`
- `pnpm bindings` is up to date and `pnpm check` passes
