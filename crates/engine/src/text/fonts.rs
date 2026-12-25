//! The font library (ADR-0009 §4, §6): one `fontdb` database built from the bundled fonts, the
//! imported fonts in app data and the system fonts, published as a snapshot with a generation
//! number. Every renderer builds its own `cosmic_text::FontSystem` from the snapshot.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use arc_swap::ArcSwap;
use cosmic_text::fontdb;

/// Where a family's faces come from. A family in several places reports the first in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FontOrigin {
    Bundled,
    Imported,
    System,
}

/// One face of a family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FontStyle {
    pub weight: u16,
    pub italic: bool,
}

/// A family of the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFamily {
    /// As the font reports it (typographic family, else family).
    pub family: String,
    pub origin: FontOrigin,
    /// Sorted by (italic, weight), without duplicates.
    pub styles: Vec<FontStyle>,
}

/// What a library is built from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FontSources {
    /// The bundled `fonts/` folder (searched recursively).
    pub bundled: Option<PathBuf>,
    /// `<app_data>/fonts/`, the imported fonts.
    pub imported: Option<PathBuf>,
    /// The system font folders (Windows: `%WINDIR%\Fonts` and the per-user font folders; macOS:
    /// `/System/Library/Fonts`, `/Library/Fonts`, `~/Library/Fonts`).
    pub system: bool,
    /// More font files or folders, as bundled fonts (test fixtures).
    pub extra: Vec<PathBuf>,
}

/// A snapshot of the fonts every renderer uses.
#[derive(Debug)]
pub struct FontLibrary {
    /// Increases with every new snapshot of one [`FontLibraryHandle`]; renderers rebuild their
    /// font system when it changes. 0 is the empty library.
    pub generation: u64,
    pub db: Arc<fontdb::Database>,
    /// Sorted case-insensitively by family name.
    pub families: Vec<FontFamily>,
    /// Lower-case family name to the name as reported, for lookups.
    names: BTreeMap<String, String>,
}

impl FontLibrary {
    fn build(
        generation: u64,
        db: fontdb::Database,
        origins: &[(FontOrigin, HashSet<fontdb::ID>)],
    ) -> Self {
        let mut by_name: BTreeMap<String, FontFamily> = BTreeMap::new();
        for face in db.faces() {
            let Some((family, _)) = face.families.first() else {
                continue;
            };
            let origin = origins
                .iter()
                .find(|(_, ids)| ids.contains(&face.id))
                .map_or(FontOrigin::System, |(origin, _)| *origin);
            let entry = by_name
                .entry(family.to_lowercase())
                .or_insert_with(|| FontFamily {
                    family: family.clone(),
                    origin,
                    styles: Vec::new(),
                });
            entry.origin = entry.origin.min(origin);
            entry.styles.push(FontStyle {
                weight: face.weight.0,
                italic: face.style != fontdb::Style::Normal,
            });
        }
        let mut families: Vec<FontFamily> = by_name.into_values().collect();
        for family in &mut families {
            family.styles.sort_by_key(|s| (s.italic, s.weight));
            family.styles.dedup();
        }
        families.sort_by(|a, b| {
            a.family
                .to_lowercase()
                .cmp(&b.family.to_lowercase())
                .then_with(|| a.family.cmp(&b.family))
        });
        let names = families
            .iter()
            .map(|f| (f.family.to_lowercase(), f.family.clone()))
            .collect();
        Self {
            generation,
            db: Arc::new(db),
            families,
            names,
        }
    }

    /// The family name as the library has it, matched case-insensitively.
    pub fn family(&self, name: &str) -> Option<&str> {
        self.names.get(&name.to_lowercase()).map(String::as_str)
    }

    /// The font files inside `folder` that have a face of one of `families` (matched
    /// case-insensitively), each once, sorted.
    pub fn files_in(&self, folder: &Path, families: &[&str]) -> Vec<PathBuf> {
        let wanted: HashSet<String> = families.iter().map(|name| name.to_lowercase()).collect();
        let files: std::collections::BTreeSet<PathBuf> = self
            .db
            .faces()
            .filter(|face| {
                let family = face.families.first();
                family.is_some_and(|(name, _)| wanted.contains(&name.to_lowercase()))
            })
            .filter_map(|face| match &face.source {
                fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => {
                    path.starts_with(folder).then(|| path.clone())
                }
                fontdb::Source::Binary(_) => None,
            })
            .collect();
        files.into_iter().collect()
    }

    /// The weight of `family`'s face closest to `requested`, among faces of the requested slant
    /// when the family has any (else among all its faces). Ties go to the heavier face. `None`
    /// when the family is not in the library.
    ///
    /// Layout asks for this weight instead of `requested`, so a family without a face of that
    /// weight (an imported regular-only font asked for bold) keeps its own face and is emboldened,
    /// instead of the shaper matching the weight in another family.
    pub fn nearest_weight(&self, family: &str, italic: bool, requested: u16) -> Option<u16> {
        let key = family.to_lowercase();
        let family = self
            .families
            .iter()
            .find(|f| f.family.to_lowercase() == key)?;
        let slanted = family.styles.iter().any(|s| s.italic == italic);
        family
            .styles
            .iter()
            .filter(|s| !slanted || s.italic == italic)
            .map(|s| s.weight)
            .min_by_key(|&w| (w.abs_diff(requested), std::cmp::Reverse(w)))
    }
}

/// Why an imported file was not added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    /// Not a `.ttf`, `.otf` or `.ttc`, or no face could be parsed.
    NotAFont,
    /// The file could not be read.
    Unreadable,
}

/// The result of [`FontLibraryHandle::import`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Families added or already present, in file order, without duplicates.
    pub families: Vec<String>,
    pub rejected: Vec<(PathBuf, RejectReason)>,
}

/// The published library. Cheap to clone; every clone sees new snapshots.
#[derive(Debug, Clone)]
pub struct FontLibraryHandle {
    current: Arc<ArcSwap<FontLibrary>>,
    /// Serialises builders so generations never go backwards.
    building: Arc<Mutex<FontSources>>,
}

impl Default for FontLibraryHandle {
    fn default() -> Self {
        Self::empty()
    }
}

/// Font file extensions the library loads.
const FONT_EXTENSIONS: [&str; 3] = ["ttf", "otf", "ttc"];

fn is_font_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| FONT_EXTENSIONS.iter().any(|f| e.eq_ignore_ascii_case(f)))
}

/// Every font file under `dir` (recursively), sorted, so ids are assigned in a stable order.
fn font_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if is_font_file(&path) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// Loads `paths` (files or folders) into `db`; returns the ids of the new faces.
fn load_paths(db: &mut fontdb::Database, paths: &[PathBuf]) -> HashSet<fontdb::ID> {
    let before: HashSet<fontdb::ID> = db.faces().map(|f| f.id).collect();
    for path in paths {
        let files = if path.is_dir() {
            font_files(path)
        } else {
            vec![path.clone()]
        };
        for file in files {
            if let Err(err) = db.load_font_file(&file) {
                tracing::warn!(path = %file.display(), %err, "cannot load a font");
            }
        }
    }
    db.faces()
        .map(|f| f.id)
        .filter(|id| !before.contains(id))
        .collect()
}

impl FontLibraryHandle {
    /// A library without fonts (generation 0): text lays out with no glyphs.
    pub fn empty() -> Self {
        let library = FontLibrary::build(0, fontdb::Database::new(), &[]);
        Self {
            current: Arc::new(ArcSwap::from_pointee(library)),
            building: Arc::new(Mutex::new(FontSources::default())),
        }
    }

    /// A handle with the fonts of `sources` loaded (blocking: the system scan takes 100-300 ms).
    pub fn load(sources: &FontSources) -> Self {
        let handle = Self::empty();
        handle.reload(sources);
        handle
    }

    /// The current snapshot.
    pub fn library(&self) -> Arc<FontLibrary> {
        self.current.load_full()
    }

    /// The current generation.
    pub fn generation(&self) -> u64 {
        self.current.load().generation
    }

    /// Builds a new snapshot from `sources` and publishes it with the next generation. Blocking;
    /// call it off the main thread.
    pub fn reload(&self, sources: &FontSources) {
        let mut building = self
            .building
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let started = std::time::Instant::now();
        let mut db = fontdb::Database::new();
        let mut bundled: Vec<PathBuf> = sources.bundled.iter().cloned().collect();
        bundled.extend(sources.extra.iter().cloned());
        let bundled = load_paths(&mut db, &bundled);
        let imported = load_paths(
            &mut db,
            &sources.imported.iter().cloned().collect::<Vec<_>>(),
        );
        if sources.system {
            db.load_system_fonts();
        }
        db.set_sans_serif_family(app_core::text::DEFAULT_FONT_FAMILY);
        let generation = self.generation() + 1;
        let library = FontLibrary::build(
            generation,
            db,
            &[
                (FontOrigin::Bundled, bundled),
                (FontOrigin::Imported, imported),
            ],
        );
        tracing::info!(
            generation,
            faces = library.db.len(),
            families = library.families.len(),
            system = sources.system,
            ms = started.elapsed().as_millis() as u64,
            "font library loaded"
        );
        self.current.store(Arc::new(library));
        *building = sources.clone();
    }

    /// Copies font files into `into` (`<app_data>/fonts/`, created if needed), deduplicated by
    /// content hash (a name clash with other content gets a numeric suffix), adds them to the
    /// library as imported fonts (a new generation) and reports the families. Blocking.
    ///
    /// Fails only when `into` cannot be created; a file that cannot be read or parsed is listed
    /// in [`ImportReport::rejected`].
    pub fn import(&self, files: &[PathBuf], into: &Path) -> std::io::Result<ImportReport> {
        std::fs::create_dir_all(into)?;
        let existing: Vec<(PathBuf, blake3::Hash)> = font_files(into)
            .into_iter()
            .filter_map(|path| {
                let hash = blake3::hash(&std::fs::read(&path).ok()?);
                Some((path, hash))
            })
            .collect();
        let mut report = ImportReport::default();
        let mut copied = Vec::new();
        for file in files {
            if !is_font_file(file) {
                report.rejected.push((file.clone(), RejectReason::NotAFont));
                continue;
            }
            let Ok(data) = std::fs::read(file) else {
                report
                    .rejected
                    .push((file.clone(), RejectReason::Unreadable));
                continue;
            };
            let mut probe = fontdb::Database::new();
            probe.load_font_data(data.clone());
            let families: Vec<String> = probe
                .faces()
                .filter_map(|f| f.families.first().map(|(name, _)| name.clone()))
                .collect();
            if families.is_empty() {
                report.rejected.push((file.clone(), RejectReason::NotAFont));
                continue;
            }
            let hash = blake3::hash(&data);
            let known = existing
                .iter()
                .chain(&copied)
                .any(|(_, h): &(PathBuf, blake3::Hash)| *h == hash);
            if !known {
                let target = free_name(into, file);
                std::fs::write(&target, &data)?;
                copied.push((target, hash));
            }
            for family in families {
                if !report.families.contains(&family) {
                    report.families.push(family);
                }
            }
        }
        if !copied.is_empty() {
            let mut sources = self
                .building
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            if sources.imported.is_none() {
                sources.imported = Some(into.to_path_buf());
            }
            self.reload(&sources);
        }
        Ok(report)
    }
}

/// `into/<file name>`, or `into/<stem> (n).<ext>` for the first free n from 2.
fn free_name(into: &Path, file: &Path) -> PathBuf {
    let name = file.file_name().map_or_else(
        || std::ffi::OsString::from("font.ttf"),
        std::ffi::OsStr::to_os_string,
    );
    let first = into.join(&name);
    if !first.exists() {
        return first;
    }
    let stem = file
        .file_stem()
        .map_or_else(|| "font".into(), |s| s.to_string_lossy().into_owned());
    let ext = file
        .extension()
        .map_or_else(|| "ttf".into(), |s| s.to_string_lossy().into_owned());
    (2..)
        .map(|n| into.join(format!("{stem} ({n}).{ext}")))
        .find(|p| !p.exists())
        .expect("a free name exists")
}
