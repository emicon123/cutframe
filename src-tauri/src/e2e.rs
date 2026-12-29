//! End-to-end test build (design `e2e-testing.md` §4, task 0490): the cargo feature `e2e`.
//!
//! With the feature, `CUTFRAME_DATA_DIR=<dir>` moves every per-user app folder under `<dir>`, so a
//! scripted or AI-driven test never touches the user's preferences, recent list, autosave files,
//! window position, WebView2 profile or logs, and the update check and the single-instance plugin
//! are off. Without the feature (every normal and release build) the variable is ignored and
//! nothing here changes behaviour. `release.yml` never enables the feature.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use tauri::utils::config::{AppDirectoriesOverride, AppDirectoryOverrides};

/// Whether this is the e2e build (`--features e2e`).
pub const ENABLED: bool = cfg!(feature = "e2e");

/// The folder that holds all app folders of an e2e run.
pub const DATA_DIR_ENV: &str = "CUTFRAME_DATA_DIR";

/// The data root from [`DATA_DIR_ENV`]'s value: `None` unless this is the e2e build and the value
/// is not empty. A relative path is taken relative to the working directory (not the executable,
/// as Tauri would).
pub fn data_dir(env: Option<&OsStr>) -> Option<PathBuf> {
    data_dir_if(ENABLED, env)
}

fn data_dir_if(enabled: bool, env: Option<&OsStr>) -> Option<PathBuf> {
    let value = env.filter(|value| enabled && !value.is_empty())?;
    std::path::absolute(value).ok()
}

/// The app folders under `root`. Tauri resolves `app_config_dir`, `app_data_dir`,
/// `app_local_data_dir` (also the WebView2 user data folder), `app_cache_dir` and `app_log_dir`
/// from this, and so does every plugin that uses them (window state).
pub fn directories(root: &Path) -> AppDirectoriesOverride {
    AppDirectoriesOverride::Directories(AppDirectoryOverrides {
        config: Some(root.join("config")),
        data: Some(root.join("data")),
        local_data: Some(root.join("local")),
        cache: Some(root.join("cache")),
        log: Some(log_dir(root)),
    })
}

/// The log folder under `root`; the logger opens it before Tauri resolves anything.
pub fn log_dir(root: &Path) -> PathBuf {
    root.join("logs")
}

/// In the e2e build, the subtitle file *Import subtitles* reads instead of opening its native
/// dialog, which a test cannot answer.
pub const SUBTITLES_ENV: &str = "CUTFRAME_E2E_SUBTITLES";

/// The file named by [`SUBTITLES_ENV`]'s value while it exists: a test creates it just before the
/// import, and without it the dialog opens as usual. `None` unless this is the e2e build.
pub fn subtitles(env: Option<&OsStr>) -> Option<PathBuf> {
    subtitles_if(ENABLED, env)
}

fn subtitles_if(enabled: bool, env: Option<&OsStr>) -> Option<PathBuf> {
    env.filter(|_| enabled)
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

/// In the e2e build, the folder with the downloaded cutout models, for a run with real footage. Unset:
/// made-up models that need no files.
#[cfg(feature = "e2e")]
pub const CUTOUT_MODELS_ENV: &str = "CUTFRAME_E2E_CUTOUT_MODELS";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitles_need_the_feature_and_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("import.ass");
        let value = Some(file.as_os_str());
        assert_eq!(subtitles_if(true, value), None, "no such file: the dialog");
        std::fs::write(&file, "").unwrap();
        assert_eq!(subtitles_if(true, value), Some(file.clone()));
        assert_eq!(subtitles_if(false, value), None);
        assert_eq!(subtitles_if(true, None), None);
    }

    #[test]
    fn data_dir_follows_the_feature() {
        let dir = std::env::temp_dir().join("cutframe-e2e");
        let value = Some(dir.as_os_str());
        assert_eq!(data_dir_if(false, value), None);
        assert_eq!(data_dir_if(true, value), Some(dir));
        assert_eq!(data_dir_if(true, None), None);
        assert_eq!(data_dir_if(true, Some(OsStr::new(""))), None);
        let relative = data_dir_if(true, Some(OsStr::new("e2e-data"))).unwrap();
        assert!(relative.is_absolute());
        assert!(relative.ends_with("e2e-data"));
    }

    /// The default (and release) build ignores `CUTFRAME_DATA_DIR`.
    #[cfg(not(feature = "e2e"))]
    #[test]
    fn default_build_ignores_the_data_dir() {
        let dir = std::env::temp_dir().join("cutframe-e2e");
        assert_eq!(data_dir(Some(dir.as_os_str())), None);
    }

    #[cfg(feature = "e2e")]
    #[test]
    fn e2e_build_honours_the_data_dir() {
        let dir = std::env::temp_dir().join("cutframe-e2e");
        assert_eq!(data_dir(Some(dir.as_os_str())), Some(dir));
    }

    #[test]
    fn every_app_folder_moves_under_the_root() {
        let root = std::env::temp_dir().join("cutframe-e2e");
        let AppDirectoriesOverride::Directories(dirs) = directories(&root) else {
            panic!("expected one folder per app directory");
        };
        let all = [
            dirs.config,
            dirs.data,
            dirs.local_data,
            dirs.cache,
            dirs.log.clone(),
        ];
        for dir in &all {
            assert!(dir.as_ref().is_some_and(|dir| dir.starts_with(&root)));
        }
        let distinct: std::collections::HashSet<_> = all.iter().collect();
        assert_eq!(distinct.len(), all.len(), "no two folders share a path");
        assert_eq!(dirs.log, Some(log_dir(&root)));
    }
}
