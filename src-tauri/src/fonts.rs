//! The shell's font library (ADR-0009 §4, design `text.md` §4): loaded on a start-up thread in
//! two steps (bundled fonts first, so titles draw at once; then imported and system fonts), shared
//! with the preview and every export.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use engine::text::{FontFamily, FontLibrary, FontLibraryHandle, FontOrigin, FontSources};
use tauri::{AppHandle, Manager};

use crate::ipc::IpcError;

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

    /// The whole library, once the start-up load has finished. Waits on a blocking thread.
    pub async fn full(&self) -> Result<Arc<FontLibrary>, IpcError> {
        let fonts = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            fonts.wait_ready();
            fonts.handle.library()
        })
        .await
        .map_err(|err| IpcError::Internal(err.to_string()))
    }
}

/// Where a family comes from, as the MCP tools spell it.
pub fn origin_name(origin: FontOrigin) -> &'static str {
    match origin {
        FontOrigin::Bundled => "bundled",
        FontOrigin::Imported => "imported",
        FontOrigin::System => "system",
    }
}

/// How many near matches [`similar_families`] gives at most.
const MAX_SIMILAR: usize = 5;
/// The least similarity of a near match, 0..=1.
const MIN_SIMILARITY: f64 = 0.4;

/// The families whose names look like `name`, the best first and bundled ones first on a tie: a typo,
/// a part of the name, or the name with a style ("Montserrat Bold"). The measure is the Dice
/// coefficient of the letter pairs.
pub fn similar_families<'a>(families: &'a [FontFamily], name: &str) -> Vec<&'a FontFamily> {
    let wanted = letter_pairs(name);
    let mut found: Vec<(f64, &FontFamily)> = families
        .iter()
        .map(|family| (similarity(&wanted, &letter_pairs(&family.family)), family))
        .filter(|(score, _)| *score >= MIN_SIMILARITY)
        .collect();
    // Stable, so families that are equally close stay sorted by name.
    found.sort_by(|(a, x), (b, y)| b.total_cmp(a).then(x.origin.cmp(&y.origin)));
    found
        .into_iter()
        .take(MAX_SIMILAR)
        .map(|(_, family)| family)
        .collect()
}

/// Every two neighbouring letters of `name`, in lower case, without spaces and punctuation.
fn letter_pairs(name: &str) -> Vec<(char, char)> {
    let letters: Vec<char> = name
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    letters.windows(2).map(|pair| (pair[0], pair[1])).collect()
}

/// 2 x the shared pairs / all pairs.
fn similarity(a: &[(char, char)], b: &[(char, char)]) -> f64 {
    let mut left = b.to_vec();
    let shared = a
        .iter()
        .filter(|pair| {
            let at = left.iter().position(|other| other == *pair);
            at.map(|at| left.swap_remove(at)).is_some()
        })
        .count();
    2.0 * shared as f64 / (a.len() + b.len()).max(1) as f64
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The library of the repository's `fonts/`, as loaded at start-up.
    pub(crate) fn bundled() -> Fonts {
        Fonts {
            handle: FontLibraryHandle::load(&FontSources {
                bundled: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../fonts")),
                ..FontSources::default()
            }),
            ..Fonts::default()
        }
    }

    #[test]
    fn near_matches_find_typos_parts_and_style_names() {
        let library = bundled().handle.library();
        let similar = |name: &str| {
            similar_families(&library.families, name)
                .iter()
                .map(|family| family.family.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(similar("Monserrat"), ["Montserrat"]);
        assert_eq!(similar("montserat bold"), ["Montserrat"]);
        assert_eq!(similar("Bebas"), ["Bebas Neue"]);
        assert_eq!(similar("noto-sans")[0], "Noto Sans");
        assert!(similar("Comic Papyrus").is_empty());
        for nothing in ["", "x", "!?"] {
            assert!(similar(nothing).is_empty(), "{nothing}");
        }
    }

    #[test]
    fn bundled_families_win_a_tie_and_five_are_enough() {
        let family = |name: &str, origin| FontFamily {
            family: name.into(),
            origin,
            styles: Vec::new(),
        };
        let mut families = vec![
            family("Abcd X", FontOrigin::System),
            family("Abcd Y", FontOrigin::Bundled),
        ];
        let names = |families: &[FontFamily]| {
            similar_families(families, "abcd")
                .iter()
                .map(|family| family.family.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&families), ["Abcd Y", "Abcd X"]);
        families.extend((0..9).map(|i| family(&format!("Abcd {i}"), FontOrigin::System)));
        assert_eq!(names(&families).len(), MAX_SIMILAR);
    }

    #[test]
    fn every_bundled_style_uses_a_bundled_font() {
        let library = bundled().handle.library();
        let text = app_core::text::text_library();
        let styles = text.styles.iter().chain(&text.caption_styles);
        let styles = styles
            .map(|preset| &preset.style)
            .chain(text.templates.iter().map(|template| &template.style));
        for style in styles {
            let name = &style.font.family;
            assert_eq!(library.family(name), Some(name.as_str()));
        }
    }
}
