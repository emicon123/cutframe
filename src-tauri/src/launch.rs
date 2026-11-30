//! Single instance and the project file the app is asked to open (design
//! `platform-integration.md` §4). Explorer starts `cutframe.exe "<path>"` for a double-clicked
//! project file; macOS never passes it on the command line but sends it to the running process
//! (`RunEvent::Opened`, ADR-0010), at launch even before the app's setup runs.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// Debug builds use the single-instance plugin only with `CUTFRAME_SINGLE_INSTANCE=1`: `pnpm dev`
/// shares the identifier with an installed app and would otherwise forward to it and quit.
pub const SINGLE_INSTANCE_ENV: &str = "CUTFRAME_SINGLE_INSTANCE";

/// The project path in a process's arguments: skips `args[0]` (the executable) and every
/// `--flag`, takes the first remaining argument and joins a relative one onto `cwd` (the
/// launching process's working directory). No extension or existence check: `open_project`
/// decides by content and reports errors.
pub fn project_path_from_args(args: &[String], cwd: &Path) -> Option<PathBuf> {
    let arg = args.iter().skip(1).find(|arg| !arg.starts_with("--"))?;
    Some(cwd.join(arg))
}

/// Whether to register the single-instance plugin: never for `--smoke-test` (a CI run must not be
/// forwarded to a running app and exit 0), always in release builds, and in debug builds only
/// with [`SINGLE_INSTANCE_ENV`]` = 1`.
pub fn single_instance_enabled(smoke_test: bool, debug_build: bool, env: Option<&str>) -> bool {
    !smoke_test && (!debug_build || env == Some("1"))
}

/// This process's arguments, lossy for non-Unicode ones (as the plugin passes a second
/// instance's).
pub fn own_args() -> Vec<String> {
    std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

/// The project file the app was launched with, until the UI takes it (`take_launch_path`).
/// Managed before the app's setup, so a file macOS opens before setup is not lost.
#[derive(Debug, Default)]
pub struct LaunchFile(Mutex<LaunchState>);

#[derive(Debug, Default)]
struct LaunchState {
    path: Option<PathBuf>,
    /// The UI has asked (`take`): later files go to it as `OpenFileRequested` events.
    taken: bool,
}

impl LaunchFile {
    /// Records the command-line path at setup; a file already opened (macOS) is kept.
    pub fn set_from_args(&self, path: Option<PathBuf>) {
        let mut state = self.lock();
        if state.path.is_none() {
            state.path = path;
        }
    }

    /// The launch path, once; later calls return `None`.
    pub fn take(&self) -> Option<PathBuf> {
        let mut state = self.lock();
        state.taken = true;
        state.path.take()
    }

    /// A file the system asks the running app to open (macOS Finder, Dock or file association).
    /// Kept as the launch path while the UI has not asked for it yet (a later file replaces an
    /// earlier one); returned once the UI has, for an `OpenFileRequested` event. The UI listens
    /// for that event before it asks, so no file falls between the two.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn offer(&self, path: PathBuf) -> Option<PathBuf> {
        let mut state = self.lock();
        if state.taken {
            Some(path)
        } else {
            state.path = Some(path);
            None
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, LaunchState> {
        // Two plain fields, always consistent: a poisoned lock is harmless.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn cwd() -> PathBuf {
        std::env::temp_dir().join("launch-cwd")
    }

    #[test]
    fn no_arguments_or_flags_only_give_no_path() {
        assert_eq!(project_path_from_args(&[], &cwd()), None);
        assert_eq!(
            project_path_from_args(&args(&["cutframe.exe"]), &cwd()),
            None
        );
        assert_eq!(
            project_path_from_args(&args(&["cutframe.exe", "--smoke-test", "--x=1"]), &cwd()),
            None
        );
    }

    #[test]
    fn skips_flags_and_takes_the_first_path() {
        let absolute = cwd().join("a.cutframe");
        let absolute = absolute.to_str().unwrap();
        assert_eq!(
            project_path_from_args(
                &args(&["cutframe.exe", "--smoke-test", absolute, "second.cutframe"]),
                Path::new("/elsewhere"),
            ),
            Some(PathBuf::from(absolute))
        );
    }

    #[test]
    fn relative_paths_are_joined_onto_the_given_cwd() {
        assert_eq!(
            project_path_from_args(&args(&["cutframe.exe", "v/a.cutframe"]), &cwd()),
            Some(cwd().join("v/a.cutframe"))
        );
    }

    #[test]
    fn spaces_and_non_ascii_survive() {
        let name = "Café — 東京 trip 2026.cutframe";
        let path = cwd().join("My Projects").join(name);
        assert_eq!(
            project_path_from_args(
                &args(&["cutframe.exe", path.to_str().unwrap()]),
                Path::new("/elsewhere"),
            ),
            Some(path)
        );
    }

    #[test]
    fn the_launch_path_is_taken_once() {
        let path = PathBuf::from("/p/launched.cutframe");
        let launch = LaunchFile::default();
        launch.set_from_args(Some(path.clone()));
        assert_eq!(launch.take(), Some(path));
        assert_eq!(launch.take(), None);
        assert_eq!(LaunchFile::default().take(), None);
    }

    #[test]
    fn files_opened_before_the_ui_asks_become_the_launch_path() {
        let (first, second) = (
            PathBuf::from("/p/first.cutframe"),
            PathBuf::from("/p/second.cutframe"),
        );
        let launch = LaunchFile::default();
        // macOS: opened before setup, no path on the command line.
        assert_eq!(launch.offer(first), None);
        assert_eq!(launch.offer(second.clone()), None, "the later file wins");
        launch.set_from_args(None);
        assert_eq!(launch.take(), Some(second));
        // Once the UI has asked, files go to it as events.
        let third = PathBuf::from("/p/third.cutframe");
        assert_eq!(launch.offer(third.clone()), Some(third));
        assert_eq!(launch.take(), None);
    }

    #[test]
    fn single_instance_registration_rules() {
        // Release builds.
        assert!(single_instance_enabled(false, false, None));
        assert!(!single_instance_enabled(true, false, None), "smoke test");
        assert!(
            !single_instance_enabled(true, false, Some("1")),
            "smoke test"
        );
        // Debug builds.
        assert!(!single_instance_enabled(false, true, None));
        assert!(!single_instance_enabled(false, true, Some("0")));
        assert!(single_instance_enabled(false, true, Some("1")));
        assert!(!single_instance_enabled(true, true, Some("1")));
    }
}
