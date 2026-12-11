//! User presets (F2.35, F2.17; designs `effects.md` task 0540 §F and `text-advanced.md` §4): the
//! app-data file `presets.json` next to the preferences, written atomically like them. It holds
//! two lists: `adjust` presets (an instance's static non-default parameters: no keyframes, no
//! `mix`, no LUT, since LUT ids are per project) and text style presets (a whole `TextStyle`).
//! Not part of undo. An unreadable or invalid file starts both lists empty and is kept as
//! `presets.json.bak`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use app_core::effects::{EffectRef, ParamValue};
use app_core::text::TextStyle;
use serde::{Deserialize, Serialize};

use crate::ipc::IpcError;

pub const FILE_NAME: &str = "presets.json";
/// The file version. Text presets were added without a bump (an optional list).
pub const CURRENT_PRESETS_VERSION: u32 = 1;
/// Most presets kept, per list.
pub const MAX_PRESETS: usize = 200;
/// Longest preset name, in characters.
pub const MAX_NAME_CHARS: usize = 64;

/// One saved `adjust` preset.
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

/// One saved text style (F2.17). Applied like a bundled style preset: every field except the
/// karaoke `highlight` (`setTextStyle` with `preset`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TextPreset {
    /// A UUID v7, as text.
    pub id: String,
    /// The user's name for it, 1..=64 characters, trimmed.
    pub name: String,
    pub style: TextStyle,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PresetsFile {
    version: u32,
    #[serde(default)]
    presets: Vec<UserPreset>,
    #[serde(default)]
    text_presets: Vec<TextPreset>,
}

/// Both lists of the file.
#[derive(Debug, Clone, Default)]
struct Presets {
    adjust: Vec<UserPreset>,
    text: Vec<TextPreset>,
}

/// The presets of this user, loaded on first use.
#[derive(Debug)]
pub struct PresetStore {
    path: PathBuf,
    presets: Mutex<Option<Presets>>,
}

/// `name` trimmed, if it has 1..=[`MAX_NAME_CHARS`] characters.
fn checked_name(name: &str) -> Result<String, IpcError> {
    let name = name.trim();
    let chars = name.chars().count();
    if chars == 0 || chars > MAX_NAME_CHARS {
        return Err(IpcError::InvalidEdit(format!(
            "a preset name has 1 to {MAX_NAME_CHARS} characters"
        )));
    }
    Ok(name.to_owned())
}

impl PresetStore {
    /// The store of `path` (`presets.json` in the app config folder); nothing is read yet.
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            presets: Mutex::new(None),
        }
    }

    fn all(&self) -> Presets {
        let mut presets = self.presets.lock().unwrap_or_else(PoisonError::into_inner);
        presets.get_or_insert_with(|| read(&self.path)).clone()
    }

    /// Every `adjust` preset, oldest first.
    pub fn list(&self) -> Vec<UserPreset> {
        self.all().adjust
    }

    /// Adds `preset` (its name trimmed) and writes the file. Errors: `invalidEdit` (a blank or
    /// too long name, already [`MAX_PRESETS`]), `io`.
    pub fn save(&self, mut preset: UserPreset) -> Result<Vec<UserPreset>, IpcError> {
        preset.name = checked_name(&preset.name)?;
        self.change(|presets| {
            if presets.adjust.len() >= MAX_PRESETS {
                return Err(IpcError::InvalidEdit(format!(
                    "at most {MAX_PRESETS} presets"
                )));
            }
            presets.adjust.push(preset);
            Ok(())
        })
        .map(|p| p.adjust)
    }

    /// Removes the preset `id` and writes the file. Errors: `invalidEdit` (unknown id), `io`.
    pub fn delete(&self, id: &str) -> Result<Vec<UserPreset>, IpcError> {
        self.change(|presets| {
            let before = presets.adjust.len();
            presets.adjust.retain(|p| p.id != id);
            if presets.adjust.len() == before {
                return Err(IpcError::InvalidEdit(format!("unknown preset {id}")));
            }
            Ok(())
        })
        .map(|p| p.adjust)
    }

    /// The `adjust` preset `id`.
    pub fn get(&self, id: &str) -> Option<UserPreset> {
        self.list().into_iter().find(|p| p.id == id)
    }

    /// Every text style preset, oldest first.
    pub fn list_text(&self) -> Vec<TextPreset> {
        self.all().text
    }

    /// Adds the text style `style` named `name` (trimmed) with a new id and writes the file.
    /// Errors: `invalidEdit` (a blank or too long name, a style out of range, already
    /// [`MAX_PRESETS`] text presets), `io`.
    pub fn save_text(&self, name: &str, style: TextStyle) -> Result<Vec<TextPreset>, IpcError> {
        let name = checked_name(name)?;
        if let Err(field) = style.check() {
            return Err(IpcError::InvalidEdit(format!(
                "text style field {field} out of range"
            )));
        }
        let preset = TextPreset {
            id: uuid::Uuid::now_v7().to_string(),
            name,
            style,
        };
        self.change(|presets| {
            if presets.text.len() >= MAX_PRESETS {
                return Err(IpcError::InvalidEdit(format!(
                    "at most {MAX_PRESETS} text presets"
                )));
            }
            presets.text.push(preset);
            Ok(())
        })
        .map(|p| p.text)
    }

    /// Removes the text preset `id` and writes the file. Errors: `invalidEdit` (unknown id),
    /// `io`.
    pub fn delete_text(&self, id: &str) -> Result<Vec<TextPreset>, IpcError> {
        self.change(|presets| {
            let before = presets.text.len();
            presets.text.retain(|p| p.id != id);
            if presets.text.len() == before {
                return Err(IpcError::InvalidEdit(format!("unknown text preset {id}")));
            }
            Ok(())
        })
        .map(|p| p.text)
    }

    /// Edits both lists and writes the whole file.
    fn change(
        &self,
        edit: impl FnOnce(&mut Presets) -> Result<(), IpcError>,
    ) -> Result<Presets, IpcError> {
        let mut guard = self.presets.lock().unwrap_or_else(PoisonError::into_inner);
        let mut presets = guard.get_or_insert_with(|| read(&self.path)).clone();
        edit(&mut presets)?;
        write(&self.path, &presets).map_err(|err| IpcError::io(&err))?;
        *guard = Some(presets.clone());
        Ok(presets)
    }
}

/// The presets in `path`; empty when it is missing. An unreadable, invalid or newer file is kept
/// as `presets.json.bak` and the lists start empty. A text preset whose style is out of range is
/// dropped with a warning.
fn read(path: &Path) -> Presets {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Presets::default(),
        Err(err) => {
            tracing::warn!(%err, path = %path.display(), "cannot read the presets");
            backup(path);
            return Presets::default();
        }
    };
    match serde_json::from_str::<PresetsFile>(&text) {
        Ok(file) if file.version == CURRENT_PRESETS_VERSION => {
            let mut text = file.text_presets;
            text.retain(|preset| match preset.style.check() {
                Ok(()) => true,
                Err(field) => {
                    tracing::warn!(id = %preset.id, field, "dropping an invalid text preset");
                    false
                }
            });
            Presets {
                adjust: file.presets,
                text,
            }
        }
        Ok(file) => {
            tracing::warn!(
                version = file.version,
                "presets of another version; starting empty"
            );
            backup(path);
            Presets::default()
        }
        Err(err) => {
            tracing::warn!(%err, "invalid presets file; starting empty");
            backup(path);
            Presets::default()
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

fn write(path: &Path, presets: &Presets) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = PresetsFile {
        version: CURRENT_PRESETS_VERSION,
        presets: presets.adjust.clone(),
        text_presets: presets.text.clone(),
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

    #[test]
    fn text_presets_save_list_and_delete_across_instances() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let store = PresetStore::new(path.clone());
        assert!(store.list_text().is_empty());
        let style = TextStyle {
            size: 0.12,
            curve: 0.3,
            ..TextStyle::default()
        };
        let saved = store.save_text(" Title look ", style.clone()).unwrap();
        assert_eq!(saved[0].name, "Title look");
        assert_eq!(saved[0].style, style);
        let id = saved[0].id.clone();
        assert!(uuid::Uuid::parse_str(&id).is_ok());

        let again = PresetStore::new(path.clone());
        assert_eq!(again.list_text(), saved);
        assert!(again.delete_text(&id).unwrap().is_empty());
        assert!(matches!(
            again.delete_text(&id),
            Err(IpcError::InvalidEdit(_))
        ));
        assert!(PresetStore::new(path).list_text().is_empty());
    }

    #[test]
    fn text_presets_check_names_and_styles() {
        let dir = tempfile::tempdir().unwrap();
        let store = PresetStore::new(dir.path().join(FILE_NAME));
        assert!(store.save_text("  ", TextStyle::default()).is_err());
        assert!(
            store
                .save_text(&"x".repeat(65), TextStyle::default())
                .is_err()
        );
        let bad = TextStyle {
            curve: 2.0,
            ..TextStyle::default()
        };
        assert!(matches!(
            store.save_text("Bad", bad),
            Err(IpcError::InvalidEdit(_))
        ));
        assert!(store.list_text().is_empty());
    }

    #[test]
    fn adjust_and_text_presets_survive_each_others_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let store = PresetStore::new(path.clone());
        store.save(preset("Look")).unwrap();
        store.save_text("Style", TextStyle::default()).unwrap();
        let id = store.list()[0].id.clone();
        store.delete(&id).unwrap();
        store.save(preset("Look 2")).unwrap();
        let again = PresetStore::new(path);
        assert_eq!(again.list().len(), 1);
        assert_eq!(again.list_text().len(), 1);
        assert_eq!(again.list_text()[0].name, "Style");
    }

    #[test]
    fn a_v1_file_without_text_presets_loads_and_invalid_styles_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(
            &path,
            r#"{ "version": 1, "presets": [{ "id": "a", "name": "Look",
                "effect": { "id": "adjust", "version": 1 }, "params": {} }] }"#,
        )
        .unwrap();
        let store = PresetStore::new(path.clone());
        assert_eq!(store.list().len(), 1);
        assert!(store.list_text().is_empty());

        let good = serde_json::to_value(TextStyle::default()).unwrap();
        let mut bad = good.clone();
        bad["size"] = serde_json::json!(9.0);
        let file = serde_json::json!({
            "version": 1,
            "presets": [],
            "textPresets": [
                { "id": "g", "name": "Good", "style": good },
                { "id": "b", "name": "Bad", "style": bad }
            ]
        });
        std::fs::write(&path, file.to_string()).unwrap();
        let store = PresetStore::new(path);
        let text = store.list_text();
        assert_eq!(text.len(), 1);
        assert_eq!(text[0].id, "g");
    }
}
