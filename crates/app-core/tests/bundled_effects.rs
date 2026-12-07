//! Every bundled package manifest in the repository's `effects/` folder parses (task 0540 §K),
//! and only `adjust` packages take a LUT.

use app_core::effects::{EffectKind, EffectManifest};

#[test]
fn every_bundled_manifest_parses() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../effects");
    let mut count = 0;
    for entry in std::fs::read_dir(&dir).expect("the effects folder") {
        let folder = entry.expect("an entry").path();
        let path = folder.join("effect.json");
        if !path.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("readable");
        let manifest = EffectManifest::parse(&text)
            .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        assert_eq!(
            manifest.id.as_str(),
            folder.file_name().unwrap().to_string_lossy(),
            "the folder is the id"
        );
        assert!(
            !manifest.lut || manifest.kind == EffectKind::Adjust,
            "{}: lut on a non-adjust package",
            manifest.id
        );
        count += 1;
    }
    assert!(count >= 27, "found {count} packages");
}

#[test]
fn the_adjust_package_is_neutral_by_default() {
    let text = include_str!("../../../effects/adjust/effect.json");
    let manifest = EffectManifest::parse(text).expect("adjust parses");
    assert_eq!(manifest.kind, EffectKind::Adjust);
    assert!(manifest.lut && !manifest.mix);
    assert_eq!(manifest.params.len(), 17);
    for spec in &manifest.params {
        let neutral = if spec.id == "lutAmount" { 1.0 } else { 0.0 };
        assert_eq!(
            spec.default_value(),
            app_core::effects::ParamValue::Number(neutral),
            "{}",
            spec.id
        );
    }
}
