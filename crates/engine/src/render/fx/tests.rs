//! The `Params` layout and packing, half floats, LUT texels and the bundled-shader test
//! (design `effects.md` §10): every shader package of the repository's `effects/` folder
//! compiles through the prelude and wrapper on the test GPU (WARP on Windows).

use std::path::Path;

use app_core::effects::{EffectCatalog, EffectManifest, PackageSource, ParamMap, ParamValue};

use super::*;

fn manifest(params: &str) -> EffectManifest {
    EffectManifest::parse(&format!(
        r#"{{"id":"probe","version":1,"kind":"filter","category":"warm",
        "name":{{"en":"Probe"}},"params":[{params}]}}"#
    ))
    .expect("probe manifest")
}

fn float(id: &str, default: f32) -> String {
    format!(
        r#"{{"id":"{id}","type":"float","default":{default},"min":-10,"max":10,"name":{{"en":"{id}"}}}}"#
    )
}

#[test]
fn an_empty_layout_has_one_unused_vector() {
    let layout = ParamsLayout::of(&manifest("")).unwrap();
    assert_eq!(layout.size, 16);
    assert!(layout.wgsl.contains("_unused: vec4<f32>"));
}

#[test]
fn fields_are_aligned_and_the_struct_is_rounded_to_16() {
    let point = r#"{"id":"centre","type":"point","default":{"x":0.5,"y":0.5},"name":{"en":"c"}}"#;
    let color = r##"{"id":"tint","type":"color","default":"#ff8000ff","name":{"en":"t"}}"##;
    let manifest = manifest(&[float("a", 1.0), point.into(), color.into()].join(","));
    let layout = ParamsLayout::of(&manifest).unwrap();
    // a: f32 at 0; centre: vec2 at 8 (one pad); tint: vec4 at 16; size 32.
    assert_eq!(layout.offsets, vec![0, 8, 16]);
    assert_eq!(layout.size, 32);
    assert!(layout.wgsl.contains("_pad0: u32"));
    let bytes = pack_params(&manifest, &ParamMap::new());
    assert_eq!(bytes.len(), 32);
    assert_eq!(f32::from_le_bytes(bytes[0..4].try_into().unwrap()), 1.0);
    assert_eq!(f32::from_le_bytes(bytes[8..12].try_into().unwrap()), 0.5);
    assert_eq!(f32::from_le_bytes(bytes[16..20].try_into().unwrap()), 1.0);
    let green = f32::from_le_bytes(bytes[20..24].try_into().unwrap());
    assert!((green - 128.0 / 255.0).abs() < 1e-6);
}

#[test]
fn packing_uses_values_and_falls_back_to_defaults() {
    let manifest = manifest(&[float("a", 1.0), float("b", 2.0)].join(","));
    let mut values = ParamMap::new();
    values.insert("a".into(), ParamValue::Number(-3.0));
    // A mistyped value writes the default.
    values.insert("b".into(), ParamValue::Bool(true));
    let bytes = pack_params(&manifest, &values);
    assert_eq!(f32::from_le_bytes(bytes[0..4].try_into().unwrap()), -3.0);
    assert_eq!(f32::from_le_bytes(bytes[4..8].try_into().unwrap()), 2.0);
}

#[test]
fn curves_are_numbered_in_the_order_of_their_table_rows() {
    let curve = |id: &str, domain: &str| {
        format!(r#"{{"id":"{id}","type":"curve","domain":"{domain}","name":{{"en":"{id}"}}}}"#)
    };
    let manifest = manifest(&[curve("a", "tone"), curve("b", "hue"), curve("c", "luma")].join(","));
    let flat = |y: f32| {
        ParamValue::Curve(vec![
            app_core::Vec2 { x: 0.0, y },
            app_core::Vec2 { x: 0.9, y },
        ])
    };
    let handles = |values: &ParamMap| -> Vec<u32> {
        pack_params(&manifest, values)[..12]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect()
    };
    let mut values = ParamMap::new();
    assert_eq!(handles(&values), [0, 0, 0]);
    assert!(pack_curves(&manifest, &values).is_empty());
    values.insert("a".into(), ParamValue::Curve(Vec::new()));
    values.insert("b".into(), flat(1.0));
    values.insert("c".into(), flat(0.25));
    assert_eq!(handles(&values), [0, 1, 2]);
    let table = pack_curves(&manifest, &values);
    assert_eq!(table.len(), 2 * CURVE_SAMPLES);
    assert!(table[..CURVE_SAMPLES].iter().all(|&v| v == 1.0));
    assert!(table[CURVE_SAMPLES..].iter().all(|&v| v == -0.5));
    // A curve that does not fit is neutral in both.
    values.insert("b".into(), flat(2.0));
    assert_eq!(handles(&values), [0, 0, 1]);
    assert_eq!(pack_curves(&manifest, &values).len(), CURVE_SAMPLES);
}

#[test]
fn a_layout_over_the_limit_is_refused() {
    // 17 colours: 272 bytes, over the 256-byte uniform slot.
    let many: Vec<String> = (0..17)
        .map(|i| {
            format!(r##"{{"id":"c{i}","type":"color","default":"#000000ff","name":{{"en":"c"}}}}"##)
        })
        .collect();
    let manifest = manifest(&many.join(","));
    assert!(ParamsLayout::of(&manifest).is_none());
    assert!(pack_params(&manifest, &ParamMap::new()).is_empty());
}

#[test]
fn half_floats_round_trip_common_values() {
    for (value, bits) in [
        (0.0f32, 0x0000u16),
        (1.0, 0x3c00),
        (-2.0, 0xc000),
        (0.5, 0x3800),
        (65504.0, 0x7bff),
    ] {
        assert_eq!(f16_bits(value), bits, "{value}");
    }
    // Out of range saturates to infinity.
    assert_eq!(f16_bits(1.0e9), 0x7c00);
}

#[test]
fn lut_texels_hold_rgba_halves() {
    let lut = CubeLut::identity(2);
    let texels = lut_texels(&lut);
    assert_eq!(texels.len(), 2 * 2 * 2 * 8);
    // The last entry is white with alpha 1.
    let last: Vec<u16> = texels[texels.len() - 8..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect();
    assert_eq!(last, vec![0x3c00; 4]);
}

#[test]
fn the_lut_store_counts_generations() {
    let store = LutStore::default();
    let id = app_core::model::LutId::new();
    let first = store.generation();
    store.insert(id, Arc::new(CubeLut::identity(2)));
    assert!(store.contains(id));
    assert!(store.generation() > first);
    let clone = store.clone();
    clone.remove(id);
    assert!(!store.contains(id), "clones share the map");
}

/// The repository's packages, read like the shell reads them.
fn bundled() -> EffectCatalog {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../effects");
    let mut sources = Vec::new();
    let mut folders: Vec<_> = std::fs::read_dir(&dir)
        .expect("effects folder")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join("effect.json").is_file())
        .collect();
    folders.sort();
    for folder in folders {
        let mut source = PackageSource::new(
            folder.file_name().unwrap().to_str().unwrap(),
            std::fs::read_to_string(folder.join("effect.json")).unwrap(),
        );
        source.shader = std::fs::read_to_string(folder.join("shader.wgsl")).ok();
        sources.push(source);
    }
    let (catalog, errors) = EffectCatalog::from_packages(sources);
    assert!(errors.is_empty(), "packages failed to load: {errors:?}");
    catalog
}

#[test]
fn every_bundled_shader_compiles() {
    let catalog = bundled();
    let shaders = catalog.packages().filter(|p| p.shader().is_some()).count();
    assert!(shaders >= 2, "expected shader packages, found {shaders}");
    for package in catalog.packages() {
        if package.shader().is_some() {
            assert!(
                ParamsLayout::of(&package.manifest).is_some(),
                "{}: params too large",
                package.manifest.id
            );
        }
    }
    let gpu = crate::render::GpuContext::for_tests().expect("the test GPU");
    let errors = compile_catalog(&gpu.device, &catalog);
    assert!(errors.is_empty(), "shader errors: {errors:#?}");
}
