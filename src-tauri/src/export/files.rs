//! The files this session's exports produced (task 0400, F1.98): `reveal_exported_file` and
//! `open_exported_file` accept only these, so the webview cannot make the shell open or reveal
//! an arbitrary path.
//!
//! A finished export registers its final path (and its canonical form) before its
//! `export-report`. A request matches when it names the same file: equal after
//! `std::path::absolute` ignoring case, or equal after `std::fs::canonicalize` (8.3 names,
//! symlinks, junctions). Anything else is `invalidEdit`; a registered file that is gone is
//! `fileNotFound`. The registry lives for the app session (not persisted) and only grows (one
//! entry per export, a few per session).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use engine::export::output::is_same_file_path;

use crate::ipc::IpcError;

/// Shows or opens one file in the shell; `tauri_plugin_opener` outside tests.
pub type Opener = dyn Fn(&Path) -> Result<(), String> + Send + Sync;

/// One exported file.
#[derive(Debug, Clone)]
struct Exported {
    /// The path the export wrote, as reported in `export-report`.
    path: PathBuf,
    /// Its canonical form at registration; `None` if it could not be resolved.
    canonical: Option<PathBuf>,
}

/// The session's exported files.
#[derive(Debug, Default)]
pub struct ExportedFiles {
    files: Mutex<Vec<Exported>>,
}

impl ExportedFiles {
    /// Registers a finished export's file. Touches the file system (`canonicalize`): call it on
    /// the export's worker.
    pub fn add(&self, path: &Path) {
        let canonical = std::fs::canonicalize(path).ok();
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        if !files.iter().any(|f| is_same_file_path(&f.path, path)) {
            files.push(Exported {
                path: path.to_path_buf(),
                canonical,
            });
        }
    }

    /// The registered file `raw` names. Errors: `invalidEdit` when no export of this session
    /// produced it (or `raw` is not absolute), `fileNotFound` when it was exported but is gone.
    /// Touches the file system: call it off the main thread.
    pub fn resolve(&self, raw: &str) -> Result<PathBuf, IpcError> {
        let requested = Path::new(raw);
        if !requested.is_absolute() {
            return Err(IpcError::InvalidEdit(format!("{raw} is not absolute")));
        }
        let canonical = std::fs::canonicalize(requested).ok();
        let files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        let found = files.iter().find(|f| {
            is_same_file_path(&f.path, requested)
                || matches!(
                    (&f.canonical, &canonical),
                    (Some(a), Some(b)) if is_same_file_path(a, b)
                )
        });
        let Some(file) = found else {
            return Err(IpcError::InvalidEdit(format!(
                "{raw} was not produced by an export of this session"
            )));
        };
        let path = file.path.clone();
        drop(files);
        if !path.is_file() {
            return Err(IpcError::FileNotFound(format!(
                "{} does not exist",
                path.display()
            )));
        }
        Ok(path)
    }

    /// Resolves `raw` and hands the file to `opener`; a shell failure is `unavailable`.
    pub fn open_with(&self, raw: &str, opener: &Opener) -> Result<(), IpcError> {
        let path = self.resolve(raw)?;
        opener(&path)
            .map_err(|err| IpcError::Unavailable(format!("cannot open {}: {err}", path.display())))
    }
}

/// Shows `path` selected in Explorer (the helper behind `reveal_media`).
pub fn reveal_in_folder(path: &Path) -> Result<(), String> {
    tauri_plugin_opener::reveal_item_in_dir(path).map_err(|err| err.to_string())
}

/// Opens `path` with the default app for its type (the Rust API of the opener plugin, which is
/// not registered for the webview).
pub fn open_with_default_app(path: &Path) -> Result<(), String> {
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// An opener that records the paths it was given.
    fn recorder() -> (Arc<Mutex<Vec<PathBuf>>>, Box<Opener>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let opener = Box::new(move |path: &Path| {
            sink.lock().unwrap().push(path.to_path_buf());
            Ok(())
        });
        (seen, opener)
    }

    #[test]
    fn only_exported_files_are_opened() {
        let dir = tempfile::tempdir().unwrap();
        let exported = dir.path().join("Vlog.mp4");
        let other = dir.path().join("Other.mp4");
        std::fs::write(&exported, b"video").unwrap();
        std::fs::write(&other, b"video").unwrap();
        let files = ExportedFiles::default();
        let (seen, opener) = recorder();

        // Nothing exported yet.
        let raw = exported.to_string_lossy().into_owned();
        assert!(matches!(
            files.open_with(&raw, &opener),
            Err(IpcError::InvalidEdit(_))
        ));
        files.add(&exported);
        files.open_with(&raw, &opener).unwrap();
        // Another spelling of the same file: case, separators, `..`.
        let spelled = format!(
            "{}/sub/../VLOG.MP4",
            dir.path().to_string_lossy().replace('\\', "/")
        );
        files.open_with(&spelled, &opener).unwrap();
        // The 8.3 short name or any other alias resolves through `canonicalize`.
        let canonical = std::fs::canonicalize(&exported).unwrap();
        files
            .open_with(&canonical.to_string_lossy(), &opener)
            .unwrap();
        assert_eq!(seen.lock().unwrap().len(), 3);
        assert!(seen.lock().unwrap().iter().all(|p| p == &exported));

        // Not exported, relative, or a folder: refused, and the opener is not called.
        for bad in [
            other.to_string_lossy().into_owned(),
            "Vlog.mp4".to_owned(),
            dir.path().to_string_lossy().into_owned(),
            r"C:\Windows\System32\cmd.exe".to_owned(),
        ] {
            assert!(
                matches!(
                    files.open_with(&bad, &opener),
                    Err(IpcError::InvalidEdit(_))
                ),
                "{bad}"
            );
        }
        assert_eq!(seen.lock().unwrap().len(), 3);

        // Exported, then deleted.
        std::fs::remove_file(&exported).unwrap();
        assert!(matches!(
            files.open_with(&raw, &opener),
            Err(IpcError::FileNotFound(_))
        ));
    }

    #[test]
    fn a_shell_failure_is_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let exported = dir.path().join("frame.png");
        std::fs::write(&exported, b"png").unwrap();
        let files = ExportedFiles::default();
        files.add(&exported);
        let failing: Box<Opener> = Box::new(|_| Err("no shell".into()));
        assert!(matches!(
            files.open_with(&exported.to_string_lossy(), &failing),
            Err(IpcError::Unavailable(_))
        ));
    }
}
