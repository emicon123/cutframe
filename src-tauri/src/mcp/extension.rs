//! One-click install of the Claude Desktop extension (design `mcp-server.md` §10): downloads the
//! `.mcpb` of this version from the GitHub release, checks it against the published SHA-256 and
//! hands it to Claude Desktop, which asks the user before it installs anything.

use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::ipc::IpcError;
use crate::ipc::types::ClaudeExtension;
use crate::model_files::http_client;

const RELEASES: &str = "https://github.com/emicon123/cutframe/releases/download";
const PLATFORM: &str = if cfg!(target_os = "macos") {
    "macos-arm64"
} else {
    "windows-x64"
};
/// The bundle is under 1 MB; anything near this is not our file.
const MAX_BYTES: usize = 32 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);

/// The release asset of this version and platform (`scripts/mcpb.mjs` names it the same way).
fn asset_name() -> String {
    format!("cutframe-{}-{PLATFORM}.mcpb", env!("CARGO_PKG_VERSION"))
}

/// Downloads the extension into `downloads` and opens it in Claude Desktop. When Claude Desktop is
/// not found, the file is shown in the file manager instead (`opened: false`).
pub async fn install(downloads: &Path) -> Result<ClaudeExtension, IpcError> {
    let name = asset_name();
    let base = format!("{RELEASES}/v{}", env!("CARGO_PKG_VERSION"));
    let path = download(&base, &name, downloads).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let opened = open_in_claude(&path);
        if !opened && let Err(err) = tauri_plugin_opener::reveal_item_in_dir(&path) {
            tracing::warn!(%err, "cannot show the Claude Desktop extension");
        }
        ClaudeExtension {
            path: path.to_string_lossy().into_owned(),
            opened,
        }
    })
    .await
    .map_err(|err| IpcError::Internal(err.to_string()))
}

/// Fetches `<base>/<name>` into `dir`, verified against `<base>/<name>.sha256`. A verified copy
/// from an earlier click is used again.
async fn download(base: &str, name: &str, dir: &Path) -> Result<PathBuf, IpcError> {
    let sums = fetch(&format!("{base}/{name}.sha256")).await?;
    let expected = String::from_utf8_lossy(&sums)
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let path = dir.join(name);
    if std::fs::read(&path).is_ok_and(|bytes| sha256_hex(&bytes) == expected) {
        return Ok(path);
    }
    let bytes = fetch(&format!("{base}/{name}")).await?;
    let actual = sha256_hex(&bytes);
    if actual != expected {
        return Err(IpcError::Network(format!(
            "{name}: SHA-256 {actual} does not match the published {expected}"
        )));
    }
    let part = dir.join(format!("{name}.part"));
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&part, &bytes))
        .and_then(|()| std::fs::rename(&part, &path))
        .map_err(|err| IpcError::io(&err))?;
    Ok(path)
}

async fn fetch(url: &str) -> Result<Vec<u8>, IpcError> {
    let network = |err: reqwest::Error| IpcError::Network(err.to_string());
    let mut response = http_client()?
        .get(url)
        .timeout(TIMEOUT)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(network)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network)? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_BYTES {
            return Err(IpcError::Network(format!("{url} is too large")));
        }
    }
    Ok(bytes)
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Starts Claude Desktop with the file. Not through the file association: the Microsoft Store
/// build of Claude Desktop registers none for `.mcpb`, but takes the file as an argument.
#[cfg(windows)]
fn open_in_claude(path: &Path) -> bool {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return false;
    };
    [
        // The execution alias of the Store (MSIX) build, then the classic installer's program.
        local.join(r"Microsoft\WindowsApps\claude-desktop.exe"),
        local.join(r"AnthropicClaude\claude.exe"),
    ]
    .iter()
    // An alias is a reparse point that `exists()` cannot follow.
    .filter(|exe| exe.symlink_metadata().is_ok())
    .any(|exe| start(std::process::Command::new(exe).arg(path)))
}

#[cfg(windows)]
fn start(command: &mut std::process::Command) -> bool {
    use std::process::Stdio;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .inspect_err(|err| tracing::warn!(%err, "cannot start Claude Desktop"))
        .is_ok()
}

#[cfg(not(windows))]
fn open_in_claude(path: &Path) -> bool {
    std::process::Command::new("open")
        .args(["-a", "Claude"])
        .arg(path)
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;

    /// Serves `files` by path until the test ends; anything else is a 404.
    fn serve(files: Vec<(String, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let request = lines.next().unwrap().unwrap();
                while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
                let wanted = request.split(' ').nth(1).unwrap();
                let found = files.iter().find(|(path, _)| path == wanted);
                let (status, body) =
                    found.map_or(("404 Not Found", &[][..]), |(_, body)| ("200 OK", body));
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        base
    }

    fn get(base: &str, dir: &Path) -> Result<PathBuf, IpcError> {
        tauri::async_runtime::block_on(download(base, "a.mcpb", dir))
    }

    #[test]
    fn a_download_is_verified_and_reused() {
        let dir = tempfile::tempdir().unwrap();
        let data = b"bundle".to_vec();
        let sums = format!("{}  a.mcpb\n", sha256_hex(&data)).into_bytes();
        let base = serve(vec![
            ("/a.mcpb.sha256".into(), sums.clone()),
            ("/a.mcpb".into(), data.clone()),
        ]);
        let path = get(&base, dir.path()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), data);
        assert!(!dir.path().join("a.mcpb.part").exists());

        // Only the checksum is served now: the verified copy is used again.
        let base = serve(vec![("/a.mcpb.sha256".into(), sums)]);
        assert_eq!(get(&base, dir.path()).unwrap(), path);
    }

    #[test]
    fn a_wrong_or_missing_file_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let base = serve(vec![
            ("/a.mcpb.sha256".into(), b"00ff  a.mcpb".to_vec()),
            ("/a.mcpb".into(), b"tampered".to_vec()),
        ]);
        assert!(matches!(
            get(&base, dir.path()),
            Err(IpcError::Network(message)) if message.contains("SHA-256")
        ));
        assert!(matches!(
            get(&serve(vec![]), dir.path()),
            Err(IpcError::Network(message)) if message.contains("404")
        ));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn the_asset_is_named_like_the_release_file() {
        let name = asset_name();
        assert!(name.starts_with(concat!("cutframe-", env!("CARGO_PKG_VERSION"), "-")));
        assert!(name.ends_with(".mcpb"));
    }
}
