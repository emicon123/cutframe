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
        let manifest =
            EffectManifest::parse(&text).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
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
    // 17 sliders, 8 x 3 HSL sliders and 8 curves.
    assert_eq!(manifest.params.len(), 17 + 24 + 8);
    for (band, _) in app_core::adjust::HSL_BANDS {
        for value in ["Hue", "Sat", "Lum"] {
            assert!(manifest.param(&format!("hsl{band}{value}")).is_some());
        }
    }
    for spec in &manifest.params {
        if spec.id.starts_with("curve") {
            assert_eq!(
                spec.default_value(),
                app_core::effects::ParamValue::Curve(Vec::new())
            );
            assert!(!spec.kind.animatable());
            continue;
        }
        let neutral = if spec.id == "lutAmount" { 1.0 } else { 0.0 };
        assert_eq!(
            spec.default_value(),
            app_core::effects::ParamValue::Number(neutral),
            "{}",
            spec.id
        );
    }
}

/// The four text reveal packages (F2.20) load, sit in the `text` category and reveal text only
/// in the in or out slot (design `text-advanced.md` §3.4).
#[test]
fn the_reveal_packages_are_text_only() {
    use app_core::effects::{AnimationSlot, RevealUnit};

    for (id, slot, unit, soft) in [
        ("typewriter", AnimationSlot::In, RevealUnit::Char, 0.0),
        ("typewriter-out", AnimationSlot::Out, RevealUnit::Char, 0.0),
        ("word-by-word", AnimationSlot::In, RevealUnit::Word, 0.0),
        ("letters-fade-in", AnimationSlot::In, RevealUnit::Char, 3.0),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../effects")
            .join(id)
            .join("effect.json");
        let text = std::fs::read_to_string(&path).expect("readable");
        let manifest = EffectManifest::parse(&text).unwrap_or_else(|err| panic!("{id}: {err}"));
        assert_eq!(manifest.kind, EffectKind::Animation, "{id}");
        assert_eq!(manifest.category, "text", "{id}");
        assert!(manifest.name.contains_key("pl"), "{id}: Polish name");
        let spec = manifest.animation.expect("an animation block");
        assert_eq!(spec.slots, [slot], "{id}");
        let reveal = spec.reveal.expect("a reveal block");
        assert_eq!((reveal.unit, reveal.soft), (unit, soft), "{id}");
    }
}
