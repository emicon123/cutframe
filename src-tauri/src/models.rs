//! The cutout models on disk (ADR-0018 §4). A model is one or several files in one folder of the app
//! data, downloaded and verified by [`crate::model_files`].

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::ipc::IpcError;
use crate::ipc::types::CutoutModel;
use crate::model_files::{RemoteFile, download_file, part_of};

/// A model: the files it needs, all in one folder.
pub trait Model {
    fn files(&self) -> Vec<RemoteFile>;
}

/// Where the cutout models live, under the app data folder.
pub const CUTOUT_DIR: &str = "models/cutout";

impl Model for CutoutModel {
    fn files(&self) -> Vec<RemoteFile> {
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
            Self::People => vec![RemoteFile {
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
                RemoteFile {
                    file: "slimsam-encoder.onnx",
                    url: at_commit!(
                        "Xenova/slimsam-77-uniform",
                        "5850ab45f587c112167512ffef949107115e26a0",
                        "vision_encoder.onnx"
                    ),
                    bytes: 23_276_014,
                    sha256: "9f8433273a6750b587779baa0cf5508111001bf7e7acfcf585d370139fd366d0",
                },
                RemoteFile {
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

    pub fn path(&self, file: RemoteFile) -> PathBuf {
        self.dir.join(file.file)
    }

    fn part_path(&self, file: RemoteFile) -> PathBuf {
        part_of(&self.dir, &file)
    }

    /// Whether a file of the right size is there (the hash was checked when it was renamed into
    /// place).
    fn has(&self, file: RemoteFile) -> bool {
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

    /// Downloads the files of `model` that are not there yet, one after the other (resuming part
    /// files), and verifies them. `url` is [`RemoteFile::url`] outside tests; `progress(done, total)`
    /// is in bytes over all files.
    pub fn download<'u>(
        &self,
        model: &impl Model,
        url: &dyn Fn(&RemoteFile) -> &'u str,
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

#[cfg(test)]
mod tests;
