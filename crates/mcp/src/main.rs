//! Entrypoint for the `cutframe-mcp` stdio server.

use std::io::{BufReader, BufWriter};
use std::path::PathBuf;

use mcp::protocol::serve_stdio;
use mcp::{LocalBridgeClient, default_session_path};

fn parse_session_arg() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--session-file" {
            return args.next().map(PathBuf::from);
        }
    }
    None
}

fn main() {
    // Log to stderr so stdout remains strictly reserved for MCP JSON-RPC frames.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let Some(session_path) = parse_session_arg().or_else(default_session_path) else {
        eprintln!("cutframe-mcp: could not resolve Cutframe app data directory");
        std::process::exit(1);
    };

    let client = LocalBridgeClient::new(session_path);
    let stdin = BufReader::new(std::io::stdin().lock());
    let stdout = BufWriter::new(std::io::stdout().lock());
    if let Err(err) = serve_stdio(stdin, stdout, &client) {
        tracing::error!(%err, "cutframe-mcp exited with I/O error");
        std::process::exit(1);
    }
}
