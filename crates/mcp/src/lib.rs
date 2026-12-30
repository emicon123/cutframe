//! Local Model Context Protocol (MCP) server and bridge wire types for Cutframe.
//!
//! `cutframe-mcp` speaks standard MCP JSON-RPC 2.0 over `stdin`/`stdout` and forwards tool calls
//! to a running Cutframe GUI instance over an authenticated local Named Pipe (Windows) or Unix
//! Domain Socket (macOS).

pub mod protocol;
pub mod tools;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Cutframe bundle identifier (matches `tauri.conf.json`).
pub const APP_IDENTIFIER: &str = "app.cutframe.editor";

/// File inside Cutframe's `app_data_dir` describing the active bridge session.
pub const SESSION_FILE_NAME: &str = "mcp-session.json";

/// Optional environment variable pointing directly to a session file.
pub const SESSION_ENV: &str = "CUTFRAME_MCP_SESSION";

/// Optional environment variable used by e2e builds to isolate app directories.
pub const DATA_DIR_ENV: &str = "CUTFRAME_DATA_DIR";

/// Connection details written by `src-tauri` when the MCP bridge starts listening.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub endpoint: String,
    pub token: String,
    pub pid: u32,
}

/// Request sent from `cutframe-mcp` to the running Cutframe GUI bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeRequest {
    pub token: String,
    pub tool: String,
    #[serde(default)]
    pub arguments: Value,
}

/// One content item returned by an MCP tool call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ToolContent {
    Text {
        text: String,
    },
    Image {
        data: String,
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
}

/// Result payload inside [`BridgeResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolOutcome {
    pub content: Vec<ToolContent>,
    #[serde(default)]
    pub is_error: bool,
}

impl ToolOutcome {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![ToolContent::Text { text: text.into() }],
            is_error: false,
        }
    }

    pub fn json(value: &impl Serialize) -> Self {
        let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".into());
        Self::text(text)
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            content: vec![ToolContent::Text {
                text: message.into(),
            }],
            is_error: true,
        }
    }
}

/// Response returned by the Cutframe GUI bridge to `cutframe-mcp`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeResponse {
    pub ok: bool,
    pub outcome: Option<ToolOutcome>,
    pub error: Option<String>,
}

impl BridgeResponse {
    pub fn success(outcome: ToolOutcome) -> Self {
        Self {
            ok: true,
            outcome: Some(outcome),
            error: None,
        }
    }

    pub fn failure(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            outcome: None,
            error: Some(error.into()),
        }
    }
}

/// Errors produced when reading the session file or talking to the Cutframe bridge.
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    #[error(
        "Cutframe is not running, or the local MCP connector is off ({0}). Open Cutframe and turn on Preferences -> AI connector -> Enable the local MCP connector."
    )]
    NotRunning(String),
    #[error("failed to read MCP session file: {0}")]
    InvalidSession(String),
    #[error("bridge I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("bridge protocol error: {0}")]
    Protocol(String),
}

/// Abstraction over the local transport so MCP server logic is unit-testable without a GUI.
pub trait BridgeClient: Send + Sync {
    fn call_tool(&self, tool: &str, arguments: Value) -> Result<ToolOutcome, BridgeError>;
}

/// Resolves the default `mcp-session.json` path matching Tauri's `app_data_dir`.
pub fn default_session_path() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os(SESSION_ENV).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(explicit));
    }
    if let Some(data_dir) = std::env::var_os(DATA_DIR_ENV).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(data_dir).join("data").join(SESSION_FILE_NAME));
    }
    dirs::data_dir().map(|dir| dir.join(APP_IDENTIFIER).join(SESSION_FILE_NAME))
}

/// Runs the MCP stdio server against the running Cutframe GUI (`cutframe --mcp`).
///
/// Logs must go to stderr: stdout carries only JSON-RPC frames.
pub fn serve_stdio_server(session_path: Option<PathBuf>) -> std::io::Result<()> {
    let path = session_path.or_else(default_session_path).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "could not resolve the Cutframe app data directory",
        )
    })?;
    let client = LocalBridgeClient::new(path);
    let stdin = std::io::BufReader::new(std::io::stdin());
    let stdout = std::io::BufWriter::new(std::io::stdout());
    protocol::serve_stdio(stdin, stdout, &client)
}

/// Reads and parses [`SessionInfo`] from `path`.
pub fn read_session(path: &Path) -> Result<SessionInfo, BridgeError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(BridgeError::NotRunning(format!(
                "missing session file {}",
                path.display()
            )));
        }
        Err(err) => return Err(BridgeError::InvalidSession(err.to_string())),
    };
    serde_json::from_str(&text).map_err(|err| BridgeError::InvalidSession(err.to_string()))
}

/// Connects to the running Cutframe GUI over the session endpoint (Named Pipe / Unix Socket).
#[derive(Debug, Clone)]
pub struct LocalBridgeClient {
    session_path: PathBuf,
}

impl LocalBridgeClient {
    pub fn new(session_path: PathBuf) -> Self {
        Self { session_path }
    }
}

impl BridgeClient for LocalBridgeClient {
    fn call_tool(&self, tool: &str, arguments: Value) -> Result<ToolOutcome, BridgeError> {
        let session = read_session(&self.session_path)?;
        let request = BridgeRequest {
            token: session.token,
            tool: tool.to_owned(),
            arguments,
        };
        send_request(&session.endpoint, &request)
    }
}

fn send_request(endpoint: &str, request: &BridgeRequest) -> Result<ToolOutcome, BridgeError> {
    let mut stream = connect_endpoint(endpoint)?;
    let mut line =
        serde_json::to_string(request).map_err(|err| BridgeError::Protocol(err.to_string()))?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut response_line = String::new();
    let bytes = reader.read_line(&mut response_line)?;
    if bytes == 0 {
        return Err(BridgeError::Protocol(
            "Cutframe closed the bridge connection before replying".into(),
        ));
    }
    let response: BridgeResponse = serde_json::from_str(&response_line)
        .map_err(|err| BridgeError::Protocol(err.to_string()))?;
    if !response.ok {
        return Err(BridgeError::Protocol(
            response
                .error
                .unwrap_or_else(|| "bridge rejected the request".into()),
        ));
    }
    response
        .outcome
        .ok_or_else(|| BridgeError::Protocol("bridge returned ok without outcome".into()))
}

#[cfg(windows)]
fn connect_endpoint(endpoint: &str) -> Result<std::fs::File, BridgeError> {
    use std::fs::OpenOptions;
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(endpoint)
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => BridgeError::NotRunning(err.to_string()),
            _ => BridgeError::Io(err),
        })
}

#[cfg(unix)]
fn connect_endpoint(endpoint: &str) -> Result<std::os::unix::net::UnixStream, BridgeError> {
    std::os::unix::net::UnixStream::connect(endpoint).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
            BridgeError::NotRunning(err.to_string())
        }
        _ => BridgeError::Io(err),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_session_file_points_at_the_connector_setting() {
        let session = std::env::temp_dir().join("cutframe-mcp-test-missing-session.json");
        let _ = std::fs::remove_file(&session);
        let client = LocalBridgeClient::new(session);
        let message = client
            .call_tool("get_project_summary", serde_json::json!({}))
            .expect_err("no session file means Cutframe is not running")
            .to_string();
        // Both causes (Cutframe closed, connector switched off) get the same actionable hint.
        assert!(message.contains("Cutframe is not running"), "{message}");
        assert!(message.contains("Preferences -> AI connector"), "{message}");
        assert!(
            message.contains("Enable the local MCP connector"),
            "{message}"
        );
    }

    #[test]
    fn stale_session_file_pointing_at_dead_endpoint_reports_not_running() {
        let dir =
            std::env::temp_dir().join(format!("cutframe-mcp-test-stale-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let session_path = dir.join("mcp-session.json");
        let dead_endpoint = if cfg!(windows) {
            format!(r"\\.\pipe\cutframe-mcp-nonexistent-{}", std::process::id())
        } else {
            dir.join("missing.sock").to_string_lossy().into_owned()
        };
        let session = SessionInfo {
            endpoint: dead_endpoint,
            token: "0".repeat(64),
            pid: 999_999,
        };
        std::fs::write(&session_path, serde_json::to_string(&session).unwrap()).unwrap();

        let client = LocalBridgeClient::new(session_path.clone());
        let err = client
            .call_tool("get_project_summary", serde_json::json!({}))
            .expect_err("dead endpoint must return NotRunning without hanging");
        let message = err.to_string();
        let _ = std::fs::remove_dir_all(&dir);

        assert!(matches!(err, BridgeError::NotRunning(_)), "{message}");
        assert!(message.contains("Cutframe is not running"), "{message}");
        assert!(message.contains("Preferences -> AI connector"), "{message}");
    }

    #[test]
    fn stdio_server_returns_actionable_tool_error_when_cutframe_is_closed() {
        let session = std::env::temp_dir().join("cutframe-mcp-test-stdio-closed.json");
        let _ = std::fs::remove_file(&session);
        let client = LocalBridgeClient::new(session);
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_project_summary","arguments":{}}}"#,
            "\n"
        );
        let mut out = Vec::new();
        protocol::serve_stdio(std::io::Cursor::new(input), &mut out, &client).unwrap();

        let replies: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[1]["id"], 2);
        assert_eq!(replies[1]["result"]["isError"], true);
        let text = replies[1]["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("Preferences -> AI connector"), "{text}");
    }
}
