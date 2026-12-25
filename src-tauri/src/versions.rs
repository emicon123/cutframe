//! Saved versions of a project (F3.59, design `versions-archive.md` §3): states the user can go
//! back to, kept in `<app data>/versions/<project id>/<version id>.json`.
//!
//! - The user keeps a **manual** version under a name; it stays until deleted.
//! - A save keeps an **automatic** one when the newest version is at least [`AUTO_INTERVAL`] old
//!   and the project differs from it. A restore keeps the replaced state (**before restore**), so
//!   it is there even after the undo history is gone. Of these two kinds only the newest
//!   [`AUTO_CAP`] stay.
//! - Versions belong to the project id, not to a file: they survive renaming and moving it, and
//!   copies made with Save As share them. They never leave this computer.
//!
//! Plain blocking functions without Tauri: callers run them off the main thread. Every file is
//! written atomically and belongs to one version, so no lock is needed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use app_core::serialization::{self, Loaded};
use app_core::{Project, ProjectId, Time};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::ipc::IpcError;
use crate::project_file::{self, ReadError};
use crate::recovery::unix_ms;

/// Folder inside the app data directory.
pub const VERSIONS_DIR: &str = "versions";

/// Least time between the newest version and the next automatic one.
pub const AUTO_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// How many versions the user did not name are kept per project.
pub const AUTO_CAP: usize = 20;

/// Longest version name, in characters.
pub const MAX_NAME_CHARS: usize = 100;

/// Format of the envelope around the project (which has its own `schemaVersion`).
const ENVELOPE_VERSION: u32 = 1;

/// Why a version was kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum VersionKind {
    /// The user asked for it and named it.
    Manual,
    /// Kept by a save.
    Auto,
    /// The state another version replaced.
    BeforeRestore,
}

/// One saved version, without its project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectVersion {
    pub id: Uuid,
    pub kind: VersionKind,
    /// The user's name for it; empty for the other kinds. Data, not UI text.
    pub name: String,
    /// Unix milliseconds.
    pub created_at_ms: i64,
    /// Length of the timeline, flicks.
    pub duration: Time,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersionFile {
    envelope_version: u32,
    version: ProjectVersion,
    /// Exactly `serialization::to_json`.
    project: Box<RawValue>,
}

/// The versions of one project.
#[derive(Debug, Clone)]
pub struct VersionStore {
    dir: PathBuf,
}

impl VersionStore {
    /// The versions of `project`, in `app_data_dir`.
    pub fn new(app_data_dir: &Path, project: ProjectId) -> Self {
        Self {
            dir: app_data_dir.join(VERSIONS_DIR).join(project.0.to_string()),
        }
    }

    /// Newest first. A project without versions has an empty list. A file that is not a version
    /// is left out and kept.
    pub fn list(&self) -> io::Result<Vec<ProjectVersion>> {
        let files = match fs::read_dir(&self.dir) {
            Ok(files) => files,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err),
        };
        let mut versions = Vec::new();
        for file in files.flatten() {
            let name = file.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|stem| Uuid::parse_str(stem).ok())
            else {
                continue;
            };
            match self.read(id) {
                Ok(read) => versions.push(read.version),
                Err(err) => tracing::warn!(%id, %err, "leaving out an unreadable version"),
            }
        }
        // UUID v7 orders versions of the same millisecond.
        versions.sort_by_key(|v| std::cmp::Reverse((v.created_at_ms, v.id)));
        Ok(versions)
    }

    /// Keeps `project` (as it would be saved to `file`) under `name`. Errors: `invalidEdit` (a
    /// blank or too long name), `io`.
    pub fn create(
        &self,
        project: &Project,
        file: Option<&Path>,
        name: &str,
        now: SystemTime,
    ) -> Result<ProjectVersion, IpcError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
            return Err(IpcError::InvalidEdit(format!(
                "a version name has 1 to {MAX_NAME_CHARS} characters"
            )));
        }
        self.write(project, json(project, file), VersionKind::Manual, name, now)
            .map_err(|err| IpcError::io(&err))
    }

    /// After a save of `project` to `file`: keeps an automatic version when one is due (module
    /// docs). Returns whether it did.
    pub fn record_save(&self, project: &Project, file: &Path, now: SystemTime) -> io::Result<bool> {
        let json = json(project, Some(file));
        if let Some(newest) = self.list()?.first() {
            let age = unix_ms(now).saturating_sub(newest.created_at_ms);
            // A negative age (the clock was set back) must not stop the versions for good.
            let recent = (0..AUTO_INTERVAL.as_millis() as i64).contains(&age);
            if recent || self.read(newest.id)?.project.get() == json {
                return Ok(false);
            }
        }
        self.write(project, json, VersionKind::Auto, "", now)?;
        self.prune()?;
        Ok(true)
    }

    /// Keeps the state a restore is about to replace, unless a version is that state already.
    pub fn record_before_restore(
        &self,
        project: &Project,
        file: Option<&Path>,
        now: SystemTime,
    ) -> io::Result<()> {
        let json = json(project, file);
        for version in self.list()? {
            if self.read(version.id)?.project.get() == json {
                return Ok(());
            }
        }
        self.write(project, json, VersionKind::BeforeRestore, "", now)?;
        self.prune()
    }

    /// Loads version `id` like a project file (migrated and validated). Errors: `fileNotFound`
    /// and those of opening a project.
    pub fn load(&self, id: Uuid) -> Result<Loaded, IpcError> {
        let file = self.read(id).map_err(ReadError::Io)?;
        Ok(serialization::load(file.project.get()).map_err(ReadError::Load)?)
    }

    /// Deletes version `id`; one that is gone already is fine.
    pub fn delete(&self, id: Uuid) -> io::Result<()> {
        match fs::remove_file(self.path(id)) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }

    fn path(&self, id: Uuid) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// `InvalidData` when the file is not a version this app knows.
    fn read(&self, id: Uuid) -> io::Result<VersionFile> {
        let invalid = |what: String| io::Error::new(io::ErrorKind::InvalidData, what);
        let text = fs::read_to_string(self.path(id))?;
        let file: VersionFile =
            serde_json::from_str(&text).map_err(|err| invalid(err.to_string()))?;
        if file.envelope_version != ENVELOPE_VERSION || file.version.id != id {
            return Err(invalid(format!(
                "not a version file of format {ENVELOPE_VERSION}"
            )));
        }
        Ok(file)
    }

    fn write(
        &self,
        project: &Project,
        json: String,
        kind: VersionKind,
        name: &str,
        now: SystemTime,
    ) -> io::Result<ProjectVersion> {
        let version = ProjectVersion {
            id: Uuid::now_v7(),
            kind,
            name: name.to_owned(),
            created_at_ms: unix_ms(now),
            duration: project.duration(),
        };
        let file = VersionFile {
            envelope_version: ENVELOPE_VERSION,
            version: version.clone(),
            project: RawValue::from_string(json).map_err(io::Error::other)?,
        };
        let text = serde_json::to_string(&file).map_err(io::Error::other)?;
        fs::create_dir_all(&self.dir)?;
        project_file::write_project_file(&self.path(version.id), &text, None)?;
        Ok(version)
    }

    /// Deletes the oldest versions the user did not name, down to [`AUTO_CAP`].
    fn prune(&self) -> io::Result<()> {
        let versions = self.list()?;
        let unnamed = versions.iter().filter(|v| v.kind != VersionKind::Manual);
        for old in unnamed.skip(AUTO_CAP) {
            self.delete(old.id)?;
        }
        Ok(())
    }
}

/// `project` as a save to `file` writes it, so its media is found by relative path too.
fn json(project: &Project, file: Option<&Path>) -> String {
    serialization::to_json(&crate::media_paths::with_relative_paths(project, file))
}

#[cfg(test)]
mod tests {
    use std::time::UNIX_EPOCH;

    use super::*;

    fn at(minutes: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000 + minutes * 60)
    }

    struct Fixture {
        dir: tempfile::TempDir,
        project: Project,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                dir: tempfile::tempdir().unwrap(),
                project: Project::new("Trip"),
            }
        }

        fn store(&self) -> VersionStore {
            VersionStore::new(self.dir.path(), self.project.id)
        }

        fn save(&mut self, name: &str, minutes: u64) -> bool {
            self.project.name = name.to_owned();
            let file = self.dir.path().join("trip.cutframe");
            self.store()
                .record_save(&self.project, &file, at(minutes))
                .unwrap()
        }

        fn kinds(&self) -> Vec<VersionKind> {
            let versions = self.store().list().unwrap();
            versions.into_iter().map(|v| v.kind).collect()
        }
    }

    #[test]
    fn a_named_version_loads_back_as_it_was() {
        let f = Fixture::new();
        assert_eq!(f.store().list().unwrap(), []);
        let made = f
            .store()
            .create(&f.project, None, "  Before the intro ", at(0))
            .unwrap();
        assert_eq!(made.name, "Before the intro");
        assert_eq!(f.store().list().unwrap(), std::slice::from_ref(&made));
        assert_eq!(f.store().load(made.id).unwrap().project, f.project);

        let other = VersionStore::new(f.dir.path(), ProjectId::new());
        assert_eq!(other.list().unwrap(), [], "another project's list");

        f.store().delete(made.id).unwrap();
        f.store().delete(made.id).unwrap();
        assert!(matches!(
            f.store().load(made.id),
            Err(IpcError::FileNotFound(_))
        ));
    }

    #[test]
    fn a_name_must_have_text_and_an_end() {
        let f = Fixture::new();
        for name in ["", "  ", &"x".repeat(MAX_NAME_CHARS + 1)] {
            assert!(matches!(
                f.store().create(&f.project, None, name, at(0)),
                Err(IpcError::InvalidEdit(_))
            ));
        }
        let longest = "ż".repeat(MAX_NAME_CHARS);
        assert!(f.store().create(&f.project, None, &longest, at(0)).is_ok());
    }

    #[test]
    fn saves_keep_a_version_every_ten_minutes_when_something_changed() {
        let mut f = Fixture::new();
        assert!(f.save("A", 0), "the first save");
        assert!(!f.save("B", 9), "too soon");
        assert!(f.save("B", 10));
        assert!(!f.save("B", 60), "nothing changed");
        assert!(f.save("C", 61));
        assert!(f.save("D", 5), "the clock was set back");
        assert_eq!(f.kinds(), [VersionKind::Auto; 4]);
    }

    #[test]
    fn only_versions_without_a_name_are_capped() {
        let mut f = Fixture::new();
        let named = f.store().create(&f.project, None, "Keep", at(0)).unwrap();
        for i in 1..=AUTO_CAP as u64 + 5 {
            assert!(f.save(&format!("N{i}"), i * 10));
        }
        let versions = f.store().list().unwrap();
        assert_eq!(versions.len(), AUTO_CAP + 1);
        assert_eq!(versions.last(), Some(&named), "oldest, and still there");
        assert_eq!(versions[0].created_at_ms, unix_ms(at(250)), "newest first");
    }

    #[test]
    fn the_replaced_state_is_kept_once() {
        let mut f = Fixture::new();
        let store = f.store();
        store
            .record_before_restore(&f.project, None, at(0))
            .unwrap();
        store
            .record_before_restore(&f.project, None, at(1))
            .unwrap();
        assert_eq!(f.kinds(), [VersionKind::BeforeRestore]);
        f.project.name = "Edited".to_owned();
        store
            .record_before_restore(&f.project, None, at(2))
            .unwrap();
        assert_eq!(f.kinds().len(), 2);
    }

    #[test]
    fn broken_and_foreign_files_do_not_hide_the_others() {
        let mut f = Fixture::new();
        f.save("A", 0);
        let dir = f.store().dir;
        let broken = dir.join(format!("{}.json", Uuid::now_v7()));
        fs::write(&broken, "{").unwrap();
        fs::write(dir.join("notes.txt"), "mine").unwrap();
        assert_eq!(f.kinds(), [VersionKind::Auto]);
        assert!(f.save("B", 10));
        assert!(broken.exists());
    }
}
