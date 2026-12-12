# Task 0900: MCP Server Architecture, Local Bridge & Core Timeline Tools

**Tier:** 3 · **Agents:** `architect`, `backend`, `devops` · **Depends on:** none
**Spec:** `docs/design/mcp-server.md` (to be written first), `docs/architecture/05-ipc-contract.md`, `AGENTS.md`

## Why

Allow users to control Cutframe directly from any MCP-compatible AI client — **Claude Desktop** (on a standard Claude Pro subscription, no extra API key), **Claude Code**, **OpenAI Codex**, **Antigravity**, or other MCP hosts — so the user can chat naturally and have the LLM inspect the project and perform edits live with full undo/redo.

## Scope

- **architect:** Write `docs/design/mcp-server.md` covering:
  - **Transport & process model:** standard **MCP over stdio** (`cutframe-mcp` binary or `cutframe --mcp` mode) as the universal baseline supported by Claude Desktop, Claude Code, Codex, and Antigravity; optional `127.0.0.1` Streamable HTTP transport if needed.
  - **App bridge:** how the stdio MCP process talks to the running Cutframe GUI instance (Windows named pipe / macOS Unix domain socket in the app runtime dir, authenticated with a per-session secret token, never exposed on `0.0.0.0`).
  - **LLM-friendly abstraction:** accept/return seconds (or `HH:MM:SS.mmm`) and convert to/from `i64` flicks inside Rust; concise `get_project_summary` instead of raw internal state dumps; stable readable IDs; clear actionable error messages.
  - **Undo/Redo semantics:** every mutating MCP tool executes through `app-core` commands so the UI updates live via `project-changed` and the user can `Ctrl+Z` any LLM action.
  - **Security & licence:** opt-in bridge toggle, path validation for media import/export, crate licence compatibility (`deny.toml`, no GPL-incompatible deps).
- **backend:**
  - Implement the local authenticated bridge server in `src-tauri` (started when enabled, cleans up on exit).
  - Implement the MCP stdio server (`crates/mcp` or `src-tauri` `--mcp` entrypoint) and `cargo deny` check for any new dependencies.
  - Implement core MCP tools:
    - Project & inspection: `get_project_summary`, `list_media`, `get_history`, `undo`, `redo`, `set_playhead`
    - Media & basic timeline editing: `import_media`, `add_clip`, `split_clip`, `trim_clip`, `move_clip`, `delete_clip` (with `ripple` option)
- **devops:**
  - Ensure `cutframe-mcp` (or the app binary) is packaged cleanly in the Windows NSIS installer and macOS `.app` bundle (`Contents/MacOS/`) so MCP clients can invoke it by a predictable path.

## Done when

- `docs/design/mcp-server.md` exists and is approved/consistent with `AGENTS.md` architecture rules
- `cutframe-mcp` (or `cutframe --mcp`) speaks valid MCP over stdio (`initialize`, `tools/list`, `tools/call`) and connects to a running Cutframe instance
- An MCP client (tested via automated MCP stdio integration test, plus manual smoke test with Claude Desktop / Antigravity / Codex) can import a clip, inspect the timeline, split/trim/move/delete clips, and see the Cutframe UI update live with working `Ctrl+Z` undo
- Unauthenticated or non-local connections to the bridge are rejected; `cargo deny --all-features check` passes
- `pnpm check` passes (including unit/integration tests for seconds↔flicks conversion and MCP tool handlers)
