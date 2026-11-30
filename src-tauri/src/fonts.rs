//! The shell's font library (ADR-0009 §4, design `text.md` §4): loaded on a start-up thread in
//! two steps (bundled fonts first, so titles draw at once; then imported and system fonts), shared
//! with the preview and every export.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use engine::text::{FontLibraryHandle, FontSources};
use tauri::{AppHandle, Manager};

/// Folder of the imported fonts inside the app data folder.
pub const IMPORTED_FONTS_DIR: &str = "fonts";

/// The library and whether its start-up load has finished.
#[derive(Debug, Clone)]
pub struct Fonts {
    pub handle: FontLibraryHandle,
    /// `true` once the full library (with system fonts) is published.
    ready: Arc<(Mutex<bool>, Condvar)>,
}

impl Default for Fonts {
    /// An empty library that counts as loaded (tests, no `setup`).
    fn default() -> Self {
        Self {
            handle: FontLibraryHandle::empty(),
            ready: Arc::new((Mutex::new(true), Condvar::new())),
        }
    }
}

impl Fonts {
    /// Starts loading on a thread: `bundled` alone (generation 1), then `bundled`, `imported`
    /// and the system fonts. `published` runs after each step (the shell redraws the preview).
    pub fn start(
        bundled: Option<PathBuf>,
        imported: PathBuf,
        published: impl Fn() + Send + 'static,
    ) -> Self {
        let fonts = Self {
            handle: FontLibraryHandle::empty(),
            ready: Arc::new((Mutex::new(false), Condvar::new())),
        };
        let handle = fonts.handle.clone();
        let ready = Arc::clone(&fonts.ready);
        let spawned = std::thread::Builder::new()
            .name("fonts".into())
            .spawn(move || {
                let first = FontSources {
                    bundled: bundled.clone(),
                    ..FontSources::default()
                };
                handle.reload(&first);
                published();
                handle.reload(&FontSources {
                    imported: Some(imported),
                    system: true,
                    ..first
                });
                published();
                let (done, wake) = &*ready;
                *done.lock().unwrap_or_else(PoisonError::into_inner) = true;
                wake.notify_all();
            });
        if let Err(err) = spawned {
            tracing::error!(%err, "cannot start the font thread; titles draw without fonts");
            let (done, _) = &*fonts.ready;
            *done.lock().unwrap_or_else(PoisonError::into_inner) = true;
        }
        fonts
    }

    /// Blocks until the start-up load has finished.
    pub fn wait_ready(&self) {
        let (done, wake) = &*self.ready;
        let mut done = done.lock().unwrap_or_else(PoisonError::into_inner);
        while !*done {
            done = wake.wait(done).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// The bundled `fonts/` folder: the Tauri resource folder of an installed build; in a debug build
/// without it (`tauri dev` before the resources are copied), the repository's `fonts/`.
pub fn bundled_dir(app: &AppHandle) -> Option<PathBuf> {
    let installed = app
        .path()
        .resource_dir()
        .ok()
        .map(|dir| dir.join("fonts"))
        .filter(|dir| dir.is_dir());
    if installed.is_some() {
        return installed;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fonts");
    if cfg!(debug_assertions) && repo.is_dir() {
        return Some(repo);
    }
    tracing::warn!("no bundled fonts folder; titles use the system fonts only");
    None
}
