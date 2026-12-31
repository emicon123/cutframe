//! Local MCP bridge lifecycle, configuration persistence, and client snippet generation.

mod bridge;
pub mod clients;
pub mod extension;
mod handlers;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

use crate::ipc::IpcError;
use crate::ipc::events::McpStatusChanged;
use crate::ipc::types::{AiClient, AiClientState, McpClientConfigs, McpStatus};

const CONFIG_FILE_NAME: &str = "mcp.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct McpConfig {
    enabled: bool,
}

#[derive(Debug)]
struct Inner {
    config_path: PathBuf,
    session_path: PathBuf,
    status: McpStatus,
    running: Option<bridge::BridgeHandle>,
}

/// Managed Tauri state for the local MCP server bridge.
#[derive(Debug, Clone)]
pub struct McpState {
    inner: Arc<Mutex<Inner>>,
}

impl McpState {
    /// Loads `mcp.json` (defaults to disabled) without starting the listener yet.
    pub fn load(config_dir: &Path, data_dir: &Path) -> Self {
        let config_path = config_dir.join(CONFIG_FILE_NAME);
        let session_path = data_dir.join(mcp::SESSION_FILE_NAME);
        let enabled = read_config(&config_path).enabled;
        Self {
            inner: Arc::new(Mutex::new(Inner {
                config_path,
                session_path,
                status: McpStatus {
                    enabled,
                    listening: false,
                    endpoint: None,
                    error: None,
                },
                running: None,
            })),
        }
    }

    /// Starts the bridge at app startup if `mcp.json` has `enabled: true`.
    pub fn start_if_enabled(&self, app: &AppHandle) {
        let enabled = self.status().enabled;
        if enabled && let Err(err) = self.start_listener(app) {
            tracing::warn!(%err, "failed to start MCP bridge at startup");
        }
    }

    pub fn status(&self) -> McpStatus {
        self.lock().status.clone()
    }

    /// Enables or disables the MCP bridge, persists `mcp.json`, and emits `mcp-status-changed`.
    pub fn set_enabled(&self, app: &AppHandle, enabled: bool) -> Result<McpStatus, IpcError> {
        let config_path = self.lock().config_path.clone();
        write_config(&config_path, McpConfig { enabled }).map_err(|err| IpcError::io(&err))?;

        if enabled {
            self.start_listener(app)?;
        } else {
            self.stop_listener();
        }
        let status = self.status();
        let _ = app.emit(
            <McpStatusChanged as tauri_specta::Event>::NAME,
            McpStatusChanged(status.clone()),
        );
        Ok(status)
    }

    /// Stops the bridge and deletes `mcp-session.json` on app shutdown.
    pub fn shutdown(&self) {
        self.stop_listener();
    }

    /// Generates ready-to-paste client configs for Claude Desktop, Claude Code, Codex, and Antigravity.
    pub fn client_configs(&self) -> McpClientConfigs {
        let exe = resolve_mcp_executable();
        let exe_str = exe.to_string_lossy().into_owned();
        let escaped = serde_json::to_string(&exe_str).unwrap_or_else(|_| "\"cutframe\"".into());

        let mcp_servers_json = format!(
            "{{\n  \"mcpServers\": {{\n    \"cutframe\": {{\n      \"command\": {escaped},\n      \"args\": [\"--mcp\"]\n    }}\n  }}\n}}"
        );
        let claude_code_command = format!("claude mcp add cutframe -- \"{exe_str}\" --mcp");
        let toml_escaped = exe_str.replace('\\', "\\\\").replace('"', "\\\"");
        let codex_toml =
            format!("[mcp_servers.cutframe]\ncommand = \"{toml_escaped}\"\nargs = [\"--mcp\"]\n");

        McpClientConfigs {
            executable_path: exe_str,
            claude_desktop_json: mcp_servers_json.clone(),
            claude_code_command,
            codex_toml,
            antigravity_json: mcp_servers_json,
        }
    }

    fn start_listener(&self, app: &AppHandle) -> Result<(), IpcError> {
        let mut inner = self.lock();
        if inner.running.is_some() {
            inner.status.enabled = true;
            return Ok(());
        }
        let session_path = inner.session_path.clone();
        let token = generate_token();
        match bridge::start(app.clone(), &session_path, token) {
            Ok(handle) => {
                let endpoint = handle.endpoint.clone();
                inner.running = Some(handle);
                inner.status = McpStatus {
                    enabled: true,
                    listening: true,
                    endpoint: Some(endpoint),
                    error: None,
                };
                Ok(())
            }
            Err(err) => {
                inner.status = McpStatus {
                    enabled: true,
                    listening: false,
                    endpoint: None,
                    error: Some(err.to_string()),
                };
                Err(IpcError::Unavailable(format!(
                    "cannot start MCP bridge: {err}"
                )))
            }
        }
    }

    fn stop_listener(&self) {
        let mut inner = self.lock();
        if let Some(handle) = inner.running.take() {
            handle.stop(&inner.session_path);
        } else {
            let _ = fs::remove_file(&inner.session_path);
        }
        inner.status.enabled = false;
        inner.status.listening = false;
        inner.status.endpoint = None;
        inner.status.error = None;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The clients that connect with one click, and whether they start this installation.
pub fn ai_clients() -> Result<Vec<AiClientState>, IpcError> {
    let exe = resolve_mcp_executable();
    Ok(clients::ClientHome::resolve()?.states(&exe.to_string_lossy()))
}

/// Adds this installation to the client's own configuration.
pub fn connect_ai_client(client: AiClient) -> Result<AiClientState, IpcError> {
    let exe = resolve_mcp_executable();
    clients::ClientHome::resolve()?.connect(client, &exe.to_string_lossy())
}

fn generate_token() -> String {
    format!(
        "{:032x}{:032x}",
        Uuid::new_v4().as_u128(),
        Uuid::new_v4().as_u128()
    )
}

fn read_config(path: &Path) -> McpConfig {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_config(path: &Path, config: McpConfig) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(&config).map_err(std::io::Error::other)?;
    crate::project_file::write_project_file(path, &json, None)
}

/// The app binary serves MCP with `--mcp` (design `mcp-server.md` §4.1): no second executable has
/// to be packaged, and the path always matches this installation.
fn resolve_mcp_executable() -> PathBuf {
    if let Ok(current) = std::env::current_exe() {
        return current;
    }
    PathBuf::from(if cfg!(windows) {
        "cutframe.exe"
    } else {
        "cutframe"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trip_and_token_uniqueness() {
        let dir = tempfile::tempdir().unwrap();
        let state = McpState::load(dir.path(), dir.path());
        assert!(!state.status().enabled);
        assert!(!state.status().listening);

        let cfg = dir.path().join(CONFIG_FILE_NAME);
        write_config(&cfg, McpConfig { enabled: true }).unwrap();
        assert!(read_config(&cfg).enabled);

        assert_ne!(generate_token(), generate_token());
        assert_eq!(generate_token().len(), 64);
    }

    #[test]
    fn client_configs_contain_cutframe_entry() {
        let dir = tempfile::tempdir().unwrap();
        let state = McpState::load(dir.path(), dir.path());
        let configs = state.client_configs();
        assert!(configs.claude_desktop_json.contains("\"cutframe\""));
        assert!(configs.antigravity_json.contains("\"cutframe\""));
        assert!(configs.codex_toml.contains("[mcp_servers.cutframe]"));
        assert!(
            configs
                .claude_code_command
                .contains("claude mcp add cutframe")
        );
    }
}
