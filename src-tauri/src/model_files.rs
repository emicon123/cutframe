//! Model files the app downloads once and then uses offline (ADR-0011 §4): speech recognition and
//! the search by content. A download writes `<file>.part`, resumes it with an HTTP `Range` request,
//! checks size and SHA-256 when complete and only then renames it (a mismatch deletes the part
//! file: `modelRejected`).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

use crate::ipc::IpcError;

/// A file to download, pinned by size and hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteFile {
    /// The name on disk.
    pub file: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    /// Lower-case hex.
    pub sha256: &'static str,
}

/// Where the unfinished download of `file` is kept.
pub fn part_of(dir: &Path, file: &RemoteFile) -> PathBuf {
    dir.join(format!("{}.part", file.file))
}

/// Downloads `file` from `url` into `dir` (resuming `<file>.part`), verifies it and renames it.
pub fn download_file(
    dir: &Path,
    file: &RemoteFile,
    url: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), IpcError> {
    std::fs::create_dir_all(dir).map_err(|err| IpcError::io(&err))?;
    let part = part_of(dir, file);
    tauri::async_runtime::block_on(fetch(url, &part, file.bytes, cancel, progress))?;
    verify(&part, file)?;
    std::fs::rename(&part, dir.join(file.file)).map_err(|err| IpcError::io(&err))
}

/// The TLS crypto provider reqwest uses (the updater installs the same one).
fn crypto_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        // Another thread may have installed it meanwhile: either way one is installed.
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}

fn network(err: impl std::fmt::Display) -> IpcError {
    IpcError::Network(err.to_string())
}

/// The client of every download the app makes itself.
pub fn http_client() -> Result<reqwest::Client, IpcError> {
    crypto_provider();
    reqwest::Client::builder()
        .user_agent(concat!("Cutframe/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(network)
}

/// Appends the rest of `url` to `part` (`Range: bytes=<len>-`; a `200` starts over), checking
/// `cancel` per chunk.
async fn fetch(
    url: &str,
    part: &Path,
    total: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), IpcError> {
    let mut have = std::fs::metadata(part).map_or(0, |m| m.len());
    if have > total {
        std::fs::remove_file(part).map_err(|err| IpcError::io(&err))?;
        have = 0;
    }
    if have == total {
        return Ok(());
    }
    let mut request = http_client()?.get(url);
    if have > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let mut response = request.send().await.map_err(network)?;
    let status = response.status();
    let append = match status.as_u16() {
        206 => true,
        200 => false,
        _ => return Err(network(format!("HTTP {status}"))),
    };
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(part)
        .map_err(|err| IpcError::io(&err))?;
    if !append {
        have = 0;
    }
    progress(have, total);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(IpcError::Cancelled("download cancelled".into()));
        }
        let Some(chunk) = response.chunk().await.map_err(network)? else {
            break;
        };
        out.write_all(&chunk).map_err(|err| IpcError::io(&err))?;
        have += chunk.len() as u64;
        progress(have.min(total), total);
        if have > total {
            break;
        }
    }
    out.flush().map_err(|err| IpcError::io(&err))?;
    Ok(())
}

/// Size and SHA-256 of a complete part file; a mismatch deletes it (`modelRejected`). A short
/// file is a broken connection (`network`, resumable).
fn verify(part: &Path, file: &RemoteFile) -> Result<(), IpcError> {
    let size = std::fs::metadata(part)
        .map_err(|err| IpcError::io(&err))?
        .len();
    if size < file.bytes {
        return Err(network(format!(
            "the download stopped at {size} of {} bytes",
            file.bytes
        )));
    }
    let mut hasher = Sha256::new();
    let mut reader = std::fs::File::open(part).map_err(|err| IpcError::io(&err))?;
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buffer).map_err(|err| IpcError::io(&err))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    drop(reader);
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if size != file.bytes || hex != file.sha256 {
        let _ = std::fs::remove_file(part);
        return Err(IpcError::ModelRejected(format!(
            "{}: {size} bytes, SHA-256 {hex}",
            file.file
        )));
    }
    Ok(())
}

/// Bytes in KiB for the job's `usize` progress counters.
pub fn kib(bytes: u64) -> usize {
    usize::try_from(bytes / 1024).unwrap_or(usize::MAX)
}

#[cfg(test)]
pub(crate) mod tests;
