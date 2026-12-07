//! Imported `.cube` LUTs (F2.36; design `effects.md`, task 0540 §B): reading and parsing the
//! files off the main thread, and filling the session's [`LutStore`] that the preview and every
//! export read. The project names a LUT by id (`Project.luts`); a file that is missing or does
//! not parse is left out of the store, so the `adjust` instance renders without it and the view
//! reports the LUT as `missing`. Never a load error.

use std::path::Path;
use std::sync::Arc;

use app_core::lut::{CubeLut, parse_cube};
use app_core::{LutId, Project};
use engine::render::LutStore;

use crate::ipc::IpcError;

/// Largest `.cube` file read (a 65³ LUT is about 8 MB of text).
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Reads and parses the `.cube` file at `path`. Blocks: call it off the main thread.
///
/// Errors: `fileNotFound`, `io` (unreadable, too large, not UTF-8), `invalidLut` (the parser's
/// message names the line).
pub fn read(path: &Path) -> Result<CubeLut, IpcError> {
    let size = std::fs::metadata(path)
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => IpcError::FileNotFound(err.to_string()),
            _ => IpcError::io(&err),
        })?
        .len();
    if size > MAX_FILE_BYTES {
        return Err(IpcError::Io(format!(
            "{} is too large for a LUT",
            path.display()
        )));
    }
    let text = std::fs::read_to_string(path).map_err(|err| IpcError::io(&err))?;
    parse_cube(&text).map_err(|err| IpcError::InvalidLut(err.to_string()))
}

/// Every LUT of `project` that reads and parses (relative path already resolved by
/// `media_paths::resolve_paths`). Blocks: call it off the main thread.
pub fn read_all(project: &Project) -> Vec<(LutId, Arc<CubeLut>)> {
    project
        .luts
        .iter()
        .filter_map(|item| match read(Path::new(&item.path.absolute)) {
            Ok(lut) => Some((item.id, Arc::new(lut))),
            Err(err) => {
                tracing::warn!(%err, lut = %item.id.0, path = %item.path.absolute, "LUT left out");
                None
            }
        })
        .collect()
}

/// Replaces the store's contents with `luts` (a project opened, restored or created).
pub fn replace(store: &LutStore, luts: Vec<(LutId, Arc<CubeLut>)>) {
    store.clear();
    for (id, lut) in luts {
        store.insert(id, lut);
    }
}

/// The file stem of `path`, the name a newly imported LUT gets.
pub fn name_of(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().trim().to_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "LUT".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_cube_and_reports_errors_by_kind() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("Teal Look.cube");
        let mut text = String::from("TITLE \"t\"\nLUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    text.push_str(&format!("{r} {g} {b}\n"));
                }
            }
        }
        std::fs::write(&good, &text).unwrap();
        assert_eq!(read(&good).unwrap().size, 2);
        assert_eq!(name_of(&good), "Teal Look");

        let bad = dir.path().join("bad.cube");
        std::fs::write(&bad, "LUT_1D_SIZE 4\n").unwrap();
        assert!(matches!(read(&bad), Err(IpcError::InvalidLut(_))));
        assert!(matches!(
            read(&dir.path().join("gone.cube")),
            Err(IpcError::FileNotFound(_))
        ));
    }

    #[test]
    fn replace_drops_the_old_luts() {
        let store = LutStore::default();
        let old = LutId::new();
        store.insert(old, Arc::new(CubeLut::identity(2)));
        let new = LutId::new();
        replace(&store, vec![(new, Arc::new(CubeLut::identity(2)))]);
        assert!(!store.contains(old));
        assert!(store.contains(new));
    }
}
