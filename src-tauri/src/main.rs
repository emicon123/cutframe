// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

fn main() {
    // `cutframe --mcp`: the MCP stdio server the AI clients launch (design `mcp-server.md` §4.1).
    // It talks to the running GUI over the local bridge and never starts Tauri.
    if let Some(session_path) = parse_mcp_args() {
        // Logs go to stderr: stdout is reserved for MCP JSON-RPC frames.
        tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_ansi(false)
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
            )
            .init();
        if let Err(err) = mcp::serve_stdio_server(session_path) {
            eprintln!("cutframe --mcp: {err}");
            std::process::exit(1);
        }
        return;
    }
    cutframe_lib::run();
}

/// `Some(path)` when this launch is the MCP server: `Some(None)` means the default session file.
fn parse_mcp_args() -> Option<Option<PathBuf>> {
    let mut args = std::env::args_os().skip(1);
    let mut mcp = false;
    let mut session_path = None;
    while let Some(arg) = args.next() {
        if arg == "--mcp" {
            mcp = true;
        } else if arg == "--session-file" {
            session_path = args.next().map(PathBuf::from);
        }
    }
    mcp.then_some(session_path)
}
