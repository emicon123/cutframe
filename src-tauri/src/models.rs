//! Model files on disk and their resumable download, shared by auto captions (ADR-0011 §4) and the
//! cutouts (ADR-0016 §4).
//!
//! A model is one or several files in one folder of the app data. A download writes `<file>.part`,
//! resumes it with an HTTP `Range` request, checks size and SHA-256 when complete and only then
//! renames it (a mismatch deletes the part file: `modelRejected`).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

use crate::ipc::IpcError;

/// A downloadable file with its pinned content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    /// File name in the model folder.
    pub file: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    /// Lower-case hex.
    pub sha256: &'static str,
}

/// A model: the files it needs, all in one folder.
pub trait Model {
    fn files(&self) -> Vec<ModelFile>;
}

/// Where the cutout models live, under the app data folder.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "for the cutout job, task 0930 step 7")
)]
pub const CUTOUT_DIR: &str = "models/cutout";

/// The cutout models (ADR-0016 §4).
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "for the cutout job, task 0930 step 7")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutoutModel {
    /// MODNet.
    People,
    /// SlimSAM-77-uniform: the encoder, then the decoder.
    Object,
}

impl Model for CutoutModel {
    fn files(&self) -> Vec<ModelFile> {
        /// A file of a Hugging Face repository at a fixed commit.
        macro_rules! at_commit {
            ($repo:literal, $commit:literal, $file:literal) => {
                concat!(
                    "https://huggingface.co/",
                    $repo,
                    "/resolve/",
                    $commit,
                    "/onnx/",
                    $file
                )
            };
        }
        match self {
            Self::People => vec![ModelFile {
                file: "modnet.onnx",
                url: at_commit!(
                    "Xenova/modnet",
                    "fa2fa546052fba4c08921230a26cc69a333fca12",
                    "model.onnx"
                ),
                bytes: 25_888_640,
                sha256: "07c308cf0fc7e6e8b2065a12ed7fc07e1de8febb7dc7839d7b7f15dd66584df9",
            }],
            Self::Object => vec![
                ModelFile {
                    file: "slimsam-encoder.onnx",
                    url: at_commit!(
                        "Xenova/slimsam-77-uniform",
                        "5850ab45f587c112167512ffef949107115e26a0",
                        "vision_encoder.onnx"
                    ),
                    bytes: 23_276_014,
                    sha256: "9f8433273a6750b587779baa0cf5508111001bf7e7acfcf585d370139fd366d0",
                },
                ModelFile {
                    file: "slimsam-decoder.onnx",
                    url: at_commit!(
                        "Xenova/slimsam-77-uniform",
                        "5850ab45f587c112167512ffef949107115e26a0",
                        "prompt_encoder_mask_decoder.onnx"
                    ),
                    bytes: 16_557_892,
                    sha256: "f4514391764fbd56e08e119060d874ecd7d52994bfb1968af159e12d4943b5bb",
                },
            ],
        }
    }
}

/// The model files in one folder.
#[derive(Debug, Clone)]
pub struct ModelStore {
    dir: PathBuf,
}

/// A model on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelState {
    /// All verified files are there.
    pub downloaded: bool,
    /// Bytes an interrupted download has so far, over all files.
    pub partial: Option<u64>,
}

impl ModelStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn path(&self, file: impl Into<ModelFile>) -> PathBuf {
        self.dir.join(file.into().file)
    }

    fn part_path(&self, file: impl Into<ModelFile>) -> PathBuf {
        part_of(&self.dir, &file.into())
    }

    /// Whether a file of the right size is there (the hash was checked when it was renamed into
    /// place).
    fn has(&self, file: ModelFile) -> bool {
        std::fs::metadata(self.path(file)).is_ok_and(|m| m.len() == file.bytes)
    }

    /// Whether `model` is downloaded and how much of an interrupted download is there.
    pub fn state(&self, model: &impl Model) -> ModelState {
        let files = model.files();
        let downloaded = files.iter().all(|&file| self.has(file));
        let partial = files.iter().map(|&file| {
            if !downloaded && self.has(file) {
                file.bytes
            } else {
                std::fs::metadata(self.part_path(file)).map_or(0, |m| m.len())
            }
        });
        ModelState {
            downloaded,
            partial: Some(partial.sum()).filter(|&n| n > 0),
        }
    }

    /// Deletes the files of `model` and their part files; missing files are fine.
    pub fn delete(&self, model: &impl Model) -> std::io::Result<()> {
        for file in model.files() {
            for path in [self.path(file), self.part_path(file)] {
                match std::fs::remove_file(path) {
                    Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Downloads the files of `model` that are not there yet, one after the other (resuming part
    /// files), and verifies them. `url` is [`ModelFile::url`] outside tests; `progress(done, total)`
    /// is in bytes over all files.
    pub fn download<'u>(
        &self,
        model: &impl Model,
        url: &dyn Fn(&ModelFile) -> &'u str,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), IpcError> {
        let files = model.files();
        let total = files.iter().map(|file| file.bytes).sum();
        let mut before = 0;
        for file in &files {
            if !self.has(*file) {
                download_file(&self.dir, file, url(file), cancel, &mut |done, _| {
                    progress(before + done, total);
                })?;
            }
            before += file.bytes;
        }
        Ok(())
    }
}

fn part_of(dir: &Path, file: &ModelFile) -> PathBuf {
    dir.join(format!("{}.part", file.file))
}

/// Downloads `file` from `url` into `dir` (resuming `<file>.part`), verifies it and renames it.
fn download_file(
    dir: &Path,
    file: &ModelFile,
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
    crypto_provider();
    let client = reqwest::Client::builder()
        .user_agent(concat!("Cutframe/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(network)?;
    let mut request = client.get(url);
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
fn verify(part: &Path, file: &ModelFile) -> Result<(), IpcError> {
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

#[cfg(test)]
mod tests;
