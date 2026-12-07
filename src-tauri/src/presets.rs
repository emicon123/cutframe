//! User presets of the `adjust` package (F2.35; design `effects.md`, task 0540 §F): the app-data
//! file `presets.json` next to the preferences, written atomically like them. A preset holds an
//! instance's static non-default parameters (no keyframes, no `mix`, no LUT: LUT ids are per
//! project). Not part of undo. An unreadable or invalid file starts the list empty and is kept as
//! `presets.json.bak`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use app_core::effects::{EffectRef, ParamValue};
use serde::{Deserialize, Serialize};

use crate::ipc::IpcError;

pub const FILE_NAME: &str = "presets.json";
pub const CURRENT_PRESETS_VERSION: u32 = 1;
/// Most presets kept.
pub const MAX_PRESETS: usize = 200;
/// Longest preset name, in characters.
pub const MAX_NAME_CHARS: usize = 64;

/// One saved preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UserPreset {
    /// A UUID, as text.
    pub id: String,
    /// The user's name for it, 1..=64 characters, trimmed.
    pub name: String,
    pub effect: EffectRef,
    /// Static values that differ from the package defaults.
    pub params: BTreeMap<String, ParamValue>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PresetsFile {
    version: u32,
    #[serde(default)]
    presets: Vec<UserPreset>,
}

/// The presets of this user, loaded on first use.
#[derive(Debug)]
pub struct PresetStore {
    path: PathBuf,
    presets: Mutex<Option<Vec<UserPreset>>>,
}

impl PresetStore {
    /// The store of `path` (`presets.json` in the app config folder); nothing is read yet.
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            presets: Mutex::new(None),
        }
    }

    /// Every preset, oldest first.
    pub fn list(&self) -> Vec<UserPreset> {
        let mut presets = self.presets.lock().unwrap_or_else(PoisonError::into_inner);
        presets.get_or_insert_with(|| read(&self.path)).clone()
    }

    /// Adds `preset` (its name trimmed) and writes the file. Errors: `invalidEdit` (a blank or
    /// too long name, already [`MAX_PRESETS`]), `io`.
    pub fn save(&self, mut preset: UserPreset) -> Result<Vec<UserPreset>, IpcError> {
        preset.name = preset.name.trim().to_owned();
        let chars = preset.name.chars().count();
        if chars == 0 || chars > MAX_NAME_CHARS {
            return Err(IpcError::InvalidEdit(format!(
                "a preset name has 1 to {MAX_NAME_CHARS} characters"
            )));
        }
        self.change(|presets| {
            if presets.len() >= MAX_PRESETS {
                return Err(IpcError::InvalidEdit(format!(
                    "at most {MAX_PRESETS} presets"
                )));
            }
            presets.push(preset);
            Ok(())
        })
    }

    /// Removes the preset `id` and writes the file. Errors: `invalidEdit` (unknown id), `io`.
    pub fn delete(&self, id: &str) -> Result<Vec<UserPreset>, IpcError> {
        self.change(|presets| {
            let before = presets.len();
            presets.retain(|p| p.id != id);
            if presets.len() == before {
                return Err(IpcError::InvalidEdit(format!("unknown preset {id}")));
            }
            Ok(())
        })
    }

    /// The preset `id`.
    pub fn get(&self, id: &str) -> Option<UserPreset> {
        self.list().into_iter().find(|p| p.id == id)
    }

    fn change(
        &self,
        edit: impl FnOnce(&mut Vec<UserPreset>) -> Result<(), IpcError>,
    ) -> Result<Vec<UserPreset>, IpcError> {
        let mut guard = self.presets.lock().unwrap_or_else(PoisonError::into_inner);
        let mut presets = guard.get_or_insert_with(|| read(&self.path)).clone();
        edit(&mut presets)?;
        write(&self.path, &presets).map_err(|err| IpcError::io(&err))?;
        *guard = Some(presets.clone());
        Ok(presets)
    }
}

/// The presets in `path`; empty when it is missing. An unreadable, invalid or newer file is kept
/// as `presets.json.bak` and the list starts empty.
fn read(path: &Path) -> Vec<UserPreset> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(err) => {
            tracing::warn!(%err, path = %path.display(), "cannot read the presets");
            backup(path);
            return Vec::new();
        }
    };
    match serde_json::from_str::<PresetsFile>(&text) {
        Ok(file) if file.version == CURRENT_PRESETS_VERSION => file.presets,
        Ok(file) => {
            tracing::warn!(
                version = file.version,
                "presets of another version; starting empty"
            );
            backup(path);
            Vec::new()
        }
        Err(err) => {
            tracing::warn!(%err, "invalid presets file; starting empty");
            backup(path);
            Vec::new()
        }
    }
}

fn backup(path: &Path) {
    let mut name = path.as_os_str().to_owned();
    name.push(".bak");
    if let Err(err) = std::fs::copy(path, PathBuf::from(name)) {
        tracing::warn!(%err, "cannot keep the presets file as a backup");
    }
}

fn write(path: &Path, presets: &[UserPreset]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = PresetsFile {
        version: CURRENT_PRESETS_VERSION,
        presets: presets.to_vec(),
    };
    let json = serde_json::to_string_pretty(&file).expect("presets always serialize");
    crate::project_file::write_project_file(path, &json, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset(name: &str) -> UserPreset {
        UserPreset {
            id: uuid::Uuid::now_v7().to_string(),
            name: name.into(),
            effect: EffectRef {
                id: "adjust".parse().unwrap(),
                version: 1,
            },
            params: BTreeMap::from([("exposure".to_owned(), ParamValue::Number(0.2))]),
        }
    }

    #[test]
    fn saves_lists_and_deletes_across_instances() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let store = PresetStore::new(path.clone());
        assert!(store.list().is_empty());
        let saved = store.save(preset("  My vlog look ")).unwrap();
        assert_eq!(saved[0].name, "My vlog look");
        let id = saved[0].id.clone();

        let again = PresetStore::new(path.clone());
        assert_eq!(again.list(), saved);
        assert!(again.get(&id).is_some());
        assert!(again.delete(&id).unwrap().is_empty());
        assert!(matches!(again.delete(&id), Err(IpcError::InvalidEdit(_))));
        assert!(PresetStore::new(path).list().is_empty());
    }

    #[test]
    fn names_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let store = PresetStore::new(dir.path().join(FILE_NAME));
        assert!(store.save(preset("   ")).is_err());
        assert!(store.save(preset(&"x".repeat(65))).is_err());
        assert!(store.save(preset(&"x".repeat(64))).is_ok());
    }

    #[test]
    fn a_broken_file_starts_empty_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "{ not json").unwrap();
        let store = PresetStore::new(path.clone());
        assert!(store.list().is_empty());
        assert!(dir.path().join("presets.json.bak").is_file());
        store.save(preset("New")).unwrap();
        assert_eq!(PresetStore::new(path).list().len(), 1);
    }
}
