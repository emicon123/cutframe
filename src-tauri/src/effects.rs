//! The shell's effect package library (ADR-0008, design `effects.md` §3.1): the bundled
//! `effects/` folder is read once at start-up, before the first project, into an immutable
//! [`EffectCatalog`] shared by `list_effects`, the `media://effect` route and (from task 0540) the
//! render plan.
//!
//! Reading is a few small files per package, so it stays on the start-up thread; a package that
//! does not parse is skipped with a warning and never keeps the app from starting.

use std::path::{Path, PathBuf};

use app_core::effects::{EffectCatalog, PackageSource};
use tauri::{AppHandle, Manager};

/// Folder of the packages, in the resource directory and in the repository.
pub const EFFECTS_DIR: &str = "effects";
/// The manifest of one package, inside its folder.
pub const MANIFEST_FILE: &str = "effect.json";
/// The optional shader of one package.
pub const SHADER_FILE: &str = "shader.wgsl";
/// The optional preview strip of one package (design §9.2).
pub const PREVIEW_FILE: &str = "preview.png";

/// The bundled `effects/` folder: the Tauri resource folder of an installed build; in a debug build
/// without it (`tauri dev` before the resources are copied), the repository's `effects/`.
pub fn bundled_dir(app: &AppHandle) -> Option<PathBuf> {
    let installed = app
        .path()
        .resource_dir()
        .ok()
        .map(|dir| dir.join(EFFECTS_DIR))
        .filter(|dir| dir.is_dir());
    if installed.is_some() {
        return installed;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../")
        .join(EFFECTS_DIR);
    if cfg!(debug_assertions) && repo.is_dir() {
        return Some(repo);
    }
    tracing::warn!("no bundled effects folder; the library is empty");
    None
}

/// Reads every `<id>/effect.json` (plus its optional `shader.wgsl` and `preview.png`) of `dir` into
/// a catalogue. `None` (or an unreadable folder) gives the empty catalogue; each package that does
/// not load is logged and left out.
pub fn load(dir: Option<&Path>) -> EffectCatalog {
    let Some(dir) = dir else {
        return EffectCatalog::default();
    };
    let packages = match read(dir) {
        Ok(packages) => packages,
        Err(err) => {
            tracing::warn!(%err, path = %dir.display(), "cannot read the effects folder");
            return EffectCatalog::default();
        }
    };
    let (catalog, errors) = EffectCatalog::from_packages(packages);
    for error in &errors {
        tracing::warn!(%error, "effect package skipped");
    }
    tracing::info!(packages = catalog.len(), "effect library loaded");
    catalog
}

/// The package sources of `dir`, sorted by folder name. A folder without `effect.json` is skipped
/// (it is not a package), an unreadable file is an error for the whole folder.
fn read(dir: &Path) -> std::io::Result<Vec<PackageSource>> {
    let mut folders: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();

    let mut sources = Vec::with_capacity(folders.len());
    for folder in folders {
        let name = match folder.file_name().and_then(|name| name.to_str()) {
            Some(name) => name.to_owned(),
            None => {
                tracing::warn!(path = %folder.display(), "an effect folder needs a UTF-8 name");
                continue;
            }
        };
        let manifest = match std::fs::read_to_string(folder.join(MANIFEST_FILE)) {
            Ok(manifest) => manifest,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => {
                tracing::warn!(%err, package = %name, "cannot read the manifest");
                continue;
            }
        };
        sources.push(PackageSource {
            id: name,
            manifest,
            shader: optional_text(&folder, SHADER_FILE),
            preview: optional_bytes(&folder, PREVIEW_FILE),
        });
    }
    Ok(sources)
}

/// The optional file as text; `None` when it is missing or unreadable (logged).
fn optional_text(folder: &Path, file: &str) -> Option<String> {
    let path = folder.join(file);
    match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            tracing::warn!(%err, path = %path.display(), "cannot read the file");
            None
        }
    }
}

/// The optional file as bytes; `None` when it is missing or unreadable (logged).
fn optional_bytes(folder: &Path, file: &str) -> Option<Vec<u8>> {
    let path = folder.join(file);
    match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            tracing::warn!(%err, path = %path.display(), "cannot read the file");
            None
        }
    }
}

/// The repository's `effects/` folder, for tests.
#[cfg(test)]
pub fn repository_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../")
        .join(EFFECTS_DIR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_packages_load() {
        use app_core::effects::{AnimationSlot, EffectId, EffectKind};

        let dir = repository_dir();
        assert!(dir.is_dir(), "{} is missing", dir.display());
        let catalog = load(Some(&dir));
        assert!(catalog.len() >= 2, "expected the two sample packages");
        for id in ["warm-film", "gaussian-blur"] {
            let id: EffectId = id.parse().unwrap();
            let package = catalog
                .package(&id)
                .unwrap_or_else(|| panic!("{id} is missing"));
            assert_eq!(package.manifest.id, id);
            assert!(package.shader().is_some(), "{id} has no shader");
        }
        // The animation packages (task 0580) are motion only: no shader, one slot each.
        for (id, slot) in [
            ("fade-in", AnimationSlot::In),
            ("fade-out", AnimationSlot::Out),
            ("zoom-in", AnimationSlot::In),
            ("zoom-out", AnimationSlot::Out),
            ("slide-in-left", AnimationSlot::In),
            ("slide-in-right", AnimationSlot::In),
            ("slide-out-left", AnimationSlot::Out),
            ("slide-out-right", AnimationSlot::Out),
            ("spin-in", AnimationSlot::In),
            ("spin-out", AnimationSlot::Out),
            ("bounce-in", AnimationSlot::In),
            ("pulse", AnimationSlot::Combo),
            ("ken-burns", AnimationSlot::Combo),
        ] {
            let id: EffectId = id.parse().unwrap();
            let package = catalog
                .package(&id)
                .unwrap_or_else(|| panic!("{id} is missing"));
            let manifest = &package.manifest;
            assert_eq!(manifest.kind, EffectKind::Animation, "{id}");
            assert_eq!(manifest.slots(), &[slot], "{id}");
            assert!(package.shader().is_none(), "{id} needs no shader");
            let animation = manifest.animation.as_ref().expect("an animation block");
            assert!(animation.default_duration_ms > 0, "{id}");
        }
    }

    #[test]
    fn a_missing_folder_gives_the_empty_catalogue() {
        let catalog = load(None);
        assert!(catalog.is_empty());
        let catalog = load(Some(Path::new("C:/does/not/exist")));
        assert!(catalog.is_empty());
    }

    #[test]
    fn a_folder_without_a_manifest_is_not_a_package() {
        let root = std::env::temp_dir().join(format!("cutframe-effects-{}", std::process::id()));
        let folder = root.join("not-a-package");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("shader.wgsl"), "// no manifest").unwrap();
        let catalog = load(Some(&root));
        assert!(catalog.is_empty());
        std::fs::remove_dir_all(&root).ok();
    }
}
