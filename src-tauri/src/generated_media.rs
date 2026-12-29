//! Where the editor writes media it generates: extracted audio and voiceover takes (design
//! `audio-basics.md` §5.6).
//!
//! Next to the project (`<project folder>/<project file stem> audio/`) when it has a file and
//! that folder can be written; else `<Music>/Cutframe/`; else `<app data>/media/`. Never the
//! cache folder (the user may clear it). Names never overwrite: ` (2)`, ` (3)` are added.

use std::path::{Path, PathBuf};

/// The inputs of [`generated_dir`], taken on the main thread; the folder is resolved (and
/// created) on the job that writes into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locations {
    /// The open project's file, `None` for a project never saved.
    pub project_file: Option<PathBuf>,
    /// The user's Music folder (in the e2e build: `<CUTFRAME_DATA_DIR>/music`).
    pub music: Option<PathBuf>,
    /// `<app data>/media`.
    pub fallback: PathBuf,
}

impl Locations {
    /// The locations for the open project of `app`.
    pub fn of(app: &tauri::AppHandle) -> Result<Self, crate::ipc::IpcError> {
        use tauri::Manager;
        let state = app.state::<crate::state::AppState>();
        let e2e_root = crate::e2e::data_dir(std::env::var_os(crate::e2e::DATA_DIR_ENV).as_deref());
        let music = match e2e_root {
            Some(root) => Some(root.join("music")),
            None => app.path().audio_dir().ok(),
        };
        Ok(Self {
            project_file: state.open_file(),
            music,
            fallback: app.path().app_data_dir()?.join("media"),
        })
    }

    /// Where the pictures made for removed objects go (design `object-removal.md` §5): `<project file
    /// stem> patches` next to the project, else the fallback. The user has no use for them elsewhere.
    pub fn patches_dir(&self) -> PathBuf {
        let beside = beside_project(self.project_file.as_deref(), "patches");
        first_writable(beside.into_iter(), &self.fallback)
    }

    /// See [`generated_dir`].
    pub fn dir(&self) -> PathBuf {
        generated_dir(
            self.project_file.as_deref(),
            self.music.as_deref(),
            &self.fallback,
        )
    }
}

/// The folder for generated media of a project saved at `file_path` (`None`: never saved).
/// `music` is the user's Music folder (`None` when unknown), `fallback` the last resort. The
/// chosen folder exists when this returns (unless even the fallback cannot be created; writing
/// the file then fails with a clear I/O error).
pub fn generated_dir(file_path: Option<&Path>, music: Option<&Path>, fallback: &Path) -> PathBuf {
    let music = music.map(|music| music.join("Cutframe"));
    let beside = beside_project(file_path, "audio");
    first_writable(beside.into_iter().chain(music), fallback)
}

/// `<project folder>/<project file stem> <what>`.
fn beside_project(file_path: Option<&Path>, what: &str) -> Option<PathBuf> {
    let file = file_path?;
    let folder = file.parent()?;
    let stem = file.file_stem()?.to_string_lossy();
    Some(folder.join(format!("{} {what}", sanitise(&stem))))
}

fn first_writable(dirs: impl Iterator<Item = PathBuf>, fallback: &Path) -> PathBuf {
    for dir in dirs {
        if writable(&dir) {
            return dir;
        }
        tracing::debug!(dir = %dir.display(), "cannot write generated media here");
    }
    let _ = std::fs::create_dir_all(fallback);
    fallback.to_owned()
}

/// Creates `dir` if needed and checks that a file can be created in it.
fn writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".cutframe-write-test-{}", uuid::Uuid::now_v7()));
    let ok = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// `name` usable as a Windows file name: reserved characters and control characters become
/// `_`, trailing dots and spaces go; an empty result is `audio`.
pub fn sanitise(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_end_matches(['.', ' ']).trim_start();
    if trimmed.is_empty() {
        "audio".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Reserves a new file `<dir>/<stem>.<extension>` (the stem sanitised), adding ` (2)`, ` (3)` ...
/// while the name is taken. The file is created empty, so a parallel job cannot pick the same
/// name; the caller overwrites it.
pub fn reserve_path(dir: &Path, stem: &str, extension: &str) -> std::io::Result<PathBuf> {
    let stem = sanitise(stem);
    for n in 1u32.. {
        let name = if n == 1 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem} ({n}).{extension}")
        };
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok(path),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists && n < 10_000 => {}
            Err(err) => return Err(err),
        }
    }
    unreachable!("the loop returns")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cutframe-generated-{name}-{}",
            uuid::Uuid::now_v7()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_saved_project_gets_a_folder_beside_it() {
        let root = temp_dir("saved");
        let file = root.join("Holiday.cutframe");
        let dir = generated_dir(Some(&file), Some(&root.join("Music")), &root.join("data"));
        assert_eq!(dir, root.join("Holiday audio"));
        assert!(dir.is_dir());
    }

    #[test]
    fn an_unsaved_project_uses_the_music_folder_then_the_fallback() {
        let root = temp_dir("unsaved");
        let music = root.join("Music");
        assert_eq!(
            generated_dir(None, Some(&music), &root.join("data")),
            music.join("Cutframe")
        );
        assert_eq!(
            generated_dir(None, None, &root.join("data")),
            root.join("data")
        );
    }

    #[test]
    fn an_unwritable_project_folder_falls_back() {
        let root = temp_dir("unwritable");
        // A file where the folder would go: the folder cannot be created.
        std::fs::write(root.join("Film audio"), b"x").unwrap();
        let file = root.join("Film.cutframe");
        let music = root.join("Music");
        assert_eq!(
            generated_dir(Some(&file), Some(&music), &root.join("data")),
            music.join("Cutframe")
        );
    }

    #[test]
    fn names_are_sanitised_and_never_collide() {
        assert_eq!(sanitise("a:b?c*<d>|\"e\"/f\\g"), "a_b_c__d___e__f_g");
        assert_eq!(sanitise("clip. . "), "clip");
        assert_eq!(sanitise("  "), "audio");
        let dir = temp_dir("names");
        let first = reserve_path(&dir, "Clip: 1 audio", "wav").unwrap();
        let second = reserve_path(&dir, "Clip: 1 audio", "wav").unwrap();
        let third = reserve_path(&dir, "Clip: 1 audio", "wav").unwrap();
        assert_eq!(first, dir.join("Clip_ 1 audio.wav"));
        assert_eq!(second, dir.join("Clip_ 1 audio (2).wav"));
        assert_eq!(third, dir.join("Clip_ 1 audio (3).wav"));
    }
}
