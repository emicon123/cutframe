//! Local Named Pipe (Windows) / Unix Domain Socket (macOS) listener for the MCP bridge.

use std::fs;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::Arc;

use mcp::{BridgeRequest, BridgeResponse, SessionInfo};
use tauri::AppHandle;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::oneshot;

use super::handlers;

#[derive(Debug)]
pub(super) struct BridgeHandle {
    pub endpoint: String,
    shutdown: Option<oneshot::Sender<()>>,
    #[cfg(unix)]
    socket_path: PathBuf,
}

impl BridgeHandle {
    pub fn stop(mut self, session_path: &Path) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        let _ = fs::remove_file(session_path);
        #[cfg(unix)]
        {
            let _ = fs::remove_file(&self.socket_path);
        }
    }
}

pub(super) fn start(
    app: AppHandle,
    session_path: &Path,
    token: String,
) -> std::io::Result<BridgeHandle> {
    let endpoint = default_endpoint(session_path);

    let (tx, rx) = oneshot::channel();
    let token = Arc::new(token);

    // Both callers (app setup and the sync `set_mcp_enabled` command) run on the main thread,
    // outside any Tokio context, and creating a named pipe or Unix listener registers it with
    // the Tokio reactor: without a context that panics and takes the whole app down, at every
    // start once `mcp.json` says enabled.
    in_async_runtime(|| {
        #[cfg(windows)]
        spawn_windows_pipe_server(app, endpoint.clone(), Arc::clone(&token), rx)?;

        #[cfg(unix)]
        spawn_unix_socket_server(app, PathBuf::from(&endpoint), Arc::clone(&token), rx)?;

        std::io::Result::Ok(())
    })?;
    // Written only once the listener exists, so `cutframe --mcp` never finds a session file
    // pointing at an endpoint that failed to open.
    write_session_file(session_path, &endpoint, &token)?;

    tracing::info!(%endpoint, "MCP local bridge listening");
    Ok(BridgeHandle {
        endpoint,
        shutdown: Some(tx),
        #[cfg(unix)]
        socket_path: PathBuf::from(default_endpoint(session_path)),
    })
}

/// Runs `f` inside Tauri's Tokio runtime, so Tokio I/O objects can be created from any thread.
fn in_async_runtime<T>(f: impl FnOnce() -> T) -> T {
    let runtime = tauri::async_runtime::handle();
    let _guard = runtime.inner().enter();
    f()
}

fn default_endpoint(session_path: &Path) -> String {
    #[cfg(windows)]
    {
        let _ = session_path;
        format!(r"\\.\pipe\cutframe-mcp-{}", std::process::id())
    }
    #[cfg(unix)]
    {
        session_path
            .parent()
            .unwrap_or_else(|| Path::new("/tmp"))
            .join(format!("mcp-{}.sock", std::process::id()))
            .to_string_lossy()
            .into_owned()
    }
}

fn write_session_file(path: &Path, endpoint: &str, token: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let session = SessionInfo {
        endpoint: endpoint.to_owned(),
        token: token.to_owned(),
        pid: std::process::id(),
    };
    let json = serde_json::to_string_pretty(&session).map_err(std::io::Error::other)?;
    crate::project_file::write_project_file(path, &json, None)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Constant-time token comparison to avoid timing side-channels.
pub(crate) fn verify_token(expected: &str, provided: &str) -> bool {
    if expected.len() != provided.len() {
        return false;
    }
    expected
        .as_bytes()
        .iter()
        .zip(provided.as_bytes())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

async fn handle_connection<S>(stream: S, app: AppHandle, token: Arc<String>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    let response = match reader.read_line(&mut line).await {
        Ok(0) => return,
        Ok(_) => {
            let gone = async {
                // A client sends one line, so what follows is the end of the connection.
                let mut rest = [0; 64];
                while matches!(reader.read(&mut rest).await, Ok(n) if n > 0) {}
            };
            match process_line(&line, &app, &token, gone).await {
                Some(response) => response,
                None => return,
            }
        }
        Err(err) => BridgeResponse::failure(format!("read error: {err}")),
    };
    if let Ok(mut encoded) = serde_json::to_string(&response) {
        encoded.push('\n');
        let _ = write_half.write_all(encoded.as_bytes()).await;
        let _ = write_half.flush().await;
    }
}

/// Tools that only look: nobody needs them to finish once the client is gone. Everything else runs to its
/// end.
const ONLY_LOOKS: [&str; 2] = ["capture_frame_at", "capture_media_frames"];

/// The answer to one request; `None` when `gone` came first and the work was dropped.
async fn process_line(
    line: &str,
    app: &AppHandle,
    expected_token: &str,
    gone: impl Future<Output = ()>,
) -> Option<BridgeResponse> {
    let req: BridgeRequest = match serde_json::from_str(line) {
        Ok(req) => req,
        Err(err) => {
            return Some(BridgeResponse::failure(format!(
                "invalid bridge request: {err}"
            )));
        }
    };
    if !verify_token(expected_token, &req.token) {
        return Some(BridgeResponse::failure(
            "unauthorized: invalid MCP session token",
        ));
    }
    let stops = ONLY_LOOKS.contains(&req.tool.as_str());
    let outcome = tokio::select! {
        outcome = handlers::dispatch(app, &req.tool, req.arguments) => outcome,
        () = gone, if stops => return None,
    };
    Some(BridgeResponse::success(outcome))
}

#[cfg(windows)]
fn spawn_windows_pipe_server(
    app: AppHandle,
    endpoint: String,
    token: Arc<String>,
    mut shutdown: oneshot::Receiver<()>,
) -> std::io::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;

    let first = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(&endpoint)?;

    tauri::async_runtime::spawn(async move {
        let mut server = first;
        loop {
            tokio::select! {
                _ = &mut shutdown => break,
                res = server.connect() => {
                    if let Err(err) = res {
                        tracing::warn!(%err, "MCP named pipe accept failed");
                        break;
                    }
                    let connected = server;
                    match ServerOptions::new().reject_remote_clients(true).create(&endpoint) {
                        Ok(next) => server = next,
                        Err(err) => {
                            tracing::warn!(%err, "cannot recreate MCP named pipe instance");
                            let app_clone = app.clone();
                            let token_clone = Arc::clone(&token);
                            tauri::async_runtime::spawn(async move {
                                handle_connection(connected, app_clone, token_clone).await;
                            });
                            break;
                        }
                    }
                    let app_clone = app.clone();
                    let token_clone = Arc::clone(&token);
                    tauri::async_runtime::spawn(async move {
                        handle_connection(connected, app_clone, token_clone).await;
                    });
                }
            }
        }
    });
    Ok(())
}

#[cfg(unix)]
fn spawn_unix_socket_server(
    app: AppHandle,
    socket_path: PathBuf,
    token: Arc<String>,
    mut shutdown: oneshot::Receiver<()>,
) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    use tokio::net::UnixListener;

    let _ = fs::remove_file(&socket_path);
    let listener = UnixListener::bind(&socket_path)?;
    fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600))?;

    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown => break,
                res = listener.accept() => {
                    match res {
                        Ok((stream, _)) => {
                            let app_clone = app.clone();
                            let token_clone = Arc::clone(&token);
                            tauri::async_runtime::spawn(async move {
                                handle_connection(stream, app_clone, token_clone).await;
                            });
                        }
                        Err(err) => {
                            tracing::warn!(%err, "MCP unix socket accept failed");
                            break;
                        }
                    }
                }
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_verification_is_strict() {
        assert!(verify_token("abc123", "abc123"));
        assert!(!verify_token("abc123", "abc124"));
        assert!(!verify_token("abc123", "abc12"));
        assert!(!verify_token("abc123", ""));
    }

    /// Regression: enabling the connector from the main thread (no Tokio context) panicked with
    /// "there is no reactor running" and crashed the app at every later start.
    #[cfg(windows)]
    #[test]
    fn pipe_opens_from_a_thread_without_a_tokio_context() {
        use tokio::net::windows::named_pipe::ServerOptions;

        let endpoint = format!(
            r"\\.\pipe\cutframe-mcp-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        );
        std::thread::spawn(move || {
            assert!(tokio::runtime::Handle::try_current().is_err());
            in_async_runtime(|| {
                ServerOptions::new()
                    .first_pipe_instance(true)
                    .reject_remote_clients(true)
                    .create(&endpoint)
            })
            .expect("named pipe opens");
        })
        .join()
        .expect("no panic outside a Tokio context");
    }
}
