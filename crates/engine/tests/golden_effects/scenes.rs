//! Golden frames of filters, `adjust`, LUTs and adjustment layers (task 0540 §K), through the
//! offline path on WARP like every other scene of `golden.rs`. References live in
//! `tests/golden/effects/`. The catalogue is the repository's `effects/` folder, read like the
//! shell reads it, so the bundled shaders are what is tested.
//!
//! The before/after split and the preview/export parity scene render through a headless
//! `PreviewHandle` and compare with the offline renderer on the preview's own device, so they do
//! not depend on which adapter the preview picked.

use std::time::Duration;

use app_core::effects::{
    EffectCatalog, EffectInstance, EffectInstanceId, EffectRef, EffectSettings, PackageSource,
    ParamValue,
};
use app_core::props::{Animated, Easing, Keyframe};
use app_core::{ClipId, LutId, LutItem};
use engine::render::LutStore;
use uuid::Uuid;

use super::*;

/// The adjust parameters and the non-neutral values of their scenes (§K).
const ADJUST_SCENES: &[(&str, f32)] = &[
    ("exposure", 0.5),
    ("exposure", -0.5),
    ("brightness", 0.5),
    ("contrast", 0.5),
    ("contrast", -0.5),
    ("temperature", 0.5),
    ("tint", 0.5),
    ("saturation", 0.5),
    ("highlights", 0.5),
    ("shadows", 0.5),
    ("whites", 0.5),
    ("blacks", 0.5),
    ("vibrance", 0.5),
    ("fade", 0.5),
    ("sharpen", 0.5),
    ("clarity", 0.5),
    ("vignette", 0.5),
    ("grain", 0.5),
];

const FILTERS: &[&str] = &[
    "warm-film",
    "clean-bright",
    "portrait-soft",
    "golden-hour",
    "cool-breeze",
    "teal-orange",
    "faded-matte",
    "retro-70s",
    "mono-classic",
    "mono-noir",
    "vivid-pop",
    "moody",
];

/// The repository's packages.
pub(super) fn bundled() -> Arc<EffectCatalog> {
    static CATALOG: OnceLock<Arc<EffectCatalog>> = OnceLock::new();
    Arc::clone(CATALOG.get_or_init(|| {
        let dir = manifest().join("../../effects");
        let mut folders: Vec<PathBuf> = std::fs::read_dir(&dir)
            .expect("the effects folder")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.join("effect.json").is_file())
            .collect();
        folders.sort();
        let sources = folders
            .iter()
            .map(|folder| {
                let mut source = PackageSource::new(
                    folder.file_name().unwrap().to_string_lossy(),
                    std::fs::read_to_string(folder.join("effect.json")).unwrap(),
                );
                source.shader = std::fs::read_to_string(folder.join("shader.wgsl")).ok();
                source
            })
            .collect();
        let (catalog, errors) = EffectCatalog::from_packages(sources);
        assert!(errors.is_empty(), "{errors:?}");
        Arc::new(catalog)
    }))
}

/// An instance with a fixed id (the grain seed depends on it).
fn instance(effect: &str, params: &[(&str, f32)], mix: f32) -> EffectInstance {
    EffectInstance::new(
        EffectInstanceId(Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0540)),
        EffectRef {
            id: effect.parse().unwrap(),
            version: 1,
        },
        &EffectSettings {
            params: params
                .iter()
                .map(|(id, value)| ((*id).to_owned(), ParamValue::Number(*value)))
                .collect(),
            mix: Some(mix),
            lut: None,
        },
    )
}

/// An `adjust` instance with `params`.
pub(super) fn adjust(params: &[(&str, f32)]) -> EffectInstance {
    instance("adjust", params, 1.0)
}

/// The `WIDE` testsrc2 video filling the canvas with `effects`, a fixed clip id.
fn scene(effects: Vec<EffectInstance>) -> Project {
    let video = asset("h264-aac.mp4");
    let mut clip = with_visual(media_clip(&video, Time::ZERO, ms(1000), Time::ZERO), |v| {
        v.fit = FitMode::Fill;
    });
    clip.id = ClipId(Uuid::from_u128(0x0540));
    clip.effects = effects;
    project(WIDE, vec![video], vec![clip], Vec::new())
}

/// Renders frame `n` of `project` on WARP with the bundled catalogue and `luts`.
fn render_fx(project: &Project, n: i64, luts: &LutStore) -> Picture {
    let size = (project.settings.width, project.settings.height);
    let mut renderer = renderer(scene_gpu(), FailedMedia::Placeholder);
    renderer.set_catalog(bundled());
    renderer.set_luts(luts.clone());
    Picture::new(size, render_with(&mut renderer, project, n, size))
}

fn golden_fx(name: &str, project: &Project, luts: &LutStore) -> Picture {
    let picture = render_fx(project, 10, luts);
    check(&format!("effects/{name}"), &picture);
    picture
}

/// The largest channel difference between two pictures.
pub(super) fn max_diff(a: &Picture, b: &Picture) -> u8 {
    assert_eq!(a.size, b.size);
    a.rgba
        .iter()
        .zip(&b.rgba)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

/// `project` with a LUT table entry `id` on the adjust instance of its clip.
fn with_lut(mut project: Project, id: LutId) -> Project {
    project.luts.push(LutItem {
        id,
        name: "Sample".into(),
        path: MediaPath::absolute("sample-9.cube"),
    });
    let main = project.main_index().unwrap();
    project.tracks[main].clips[0].effects[0].lut = Some(id);
    project.validate().expect("valid");
    project
}

fn sample_lut() -> Arc<app_core::lut::CubeLut> {
    let text = std::fs::read_to_string(manifest().join("tests/fixtures/luts/sample-9.cube"))
        .expect("sample LUT");
    Arc::new(app_core::lut::parse_cube(&text).expect("parses"))
}

#[test]
fn a_default_adjust_instance_is_the_input() {
    let _serial = serial();
    let luts = LutStore::default();
    let plain = render_fx(&scene(Vec::new()), 10, &luts);
    let adjusted = render_fx(&scene(vec![instance("adjust", &[], 1.0)]), 10, &luts);
    assert!(
        max_diff(&plain, &adjusted) <= 1,
        "{}",
        max_diff(&plain, &adjusted)
    );
}

#[test]
fn adjust_parameters() {
    let _serial = serial();
    let luts = LutStore::default();
    let plain = render_fx(&scene(Vec::new()), 10, &luts);
    for &(param, value) in ADJUST_SCENES {
        let sign = if value < 0.0 { "-neg" } else { "" };
        let picture = golden_fx(
            &format!("adjust-{param}{sign}"),
            &scene(vec![instance("adjust", &[(param, value)], 1.0)]),
            &luts,
        );
        assert!(
            max_diff(&plain, &picture) > 2,
            "{param} {value} changes the picture"
        );
    }
}

#[test]
fn adjust_with_the_sample_lut() {
    let _serial = serial();
    let luts = LutStore::default();
    let id = LutId(Uuid::from_u128(0x1u128));
    luts.insert(id, sample_lut());
    let full = golden_fx(
        "adjust-lut",
        &with_lut(scene(vec![instance("adjust", &[], 1.0)]), id),
        &luts,
    );
    let half = golden_fx(
        "adjust-lutAmount",
        &with_lut(
            scene(vec![instance("adjust", &[("lutAmount", 0.5)], 1.0)]),
            id,
        ),
        &luts,
    );
    let plain = render_fx(&scene(Vec::new()), 10, &luts);
    assert!(max_diff(&plain, &full) > 8);
    assert!(max_diff(&full, &half) > 2);
}

#[test]
fn an_identity_lut_is_the_input_and_a_missing_one_is_no_lut() {
    let _serial = serial();
    let luts = LutStore::default();
    let identity = LutId(Uuid::from_u128(0x2u128));
    luts.insert(identity, Arc::new(app_core::lut::CubeLut::identity(17)));
    let plain = render_fx(&scene(vec![instance("adjust", &[], 1.0)]), 10, &luts);
    let with_identity = render_fx(
        &with_lut(scene(vec![instance("adjust", &[], 1.0)]), identity),
        10,
        &luts,
    );
    assert!(max_diff(&plain, &with_identity) <= 1);
    // In the table, not in the store (file missing): renders exactly as no LUT.
    let missing = LutId(Uuid::from_u128(0x3u128));
    let without = render_fx(
        &with_lut(
            scene(vec![instance("adjust", &[("exposure", 0.3)], 1.0)]),
            missing,
        ),
        10,
        &luts,
    );
    let no_lut = render_fx(
        &scene(vec![instance("adjust", &[("exposure", 0.3)], 1.0)]),
        10,
        &luts,
    );
    assert_eq!(without.rgba, no_lut.rgba);
}

/// `app_core::adjust::grade`, which auto adjust measures with, is the oracle of the shader.
#[test]
fn adjust_cpu_oracle() {
    let _serial = serial();
    let luts = LutStore::default();
    let settings = [
        ("temperature", 0.4),
        ("tint", -0.3),
        ("exposure", 0.25),
        ("whites", 0.3),
        ("blacks", -0.2),
        ("contrast", 0.2),
        ("brightness", 0.3),
        ("vibrance", 0.25),
    ];
    let values = settings.map(|(k, v)| (k.to_owned(), v)).into();
    for grey in [0x10u8, 0x40, 0x80, 0xb0, 0xe0] {
        let colour = Rgba8::rgb(grey, grey.saturating_add(0x10), grey.saturating_sub(0x18));
        let mut clip = color_clip(Time::ZERO, ms(1000), colour);
        clip.effects = vec![instance("adjust", &settings, 1.0)];
        let project = project(SMALL, Vec::new(), vec![clip], Vec::new());
        let picture = render_fx(&project, 0, &luts);
        let rgb = [colour.r, colour.g, colour.b].map(|c| f32::from(c) / 255.0);
        let expected = app_core::adjust::grade(rgb, &values).map(|c| c * 255.0);
        // The mean of one tile of the output dither (ADR-0014).
        let tile: Vec<_> = picture.pixels_in((32, 16, 40, 24)).collect();
        let actual: [f32; 3] =
            std::array::from_fn(|i| tile.iter().map(|p| f32::from(p[i])).sum::<f32>() / 64.0);
        for i in 0..3 {
            assert!(
                (actual[i] - expected[i]).abs() <= 1.5,
                "grey {grey:#x}: {actual:?} vs {expected:?}"
            );
        }
    }
}

#[test]
fn filters_at_full_intensity() {
    let _serial = serial();
    let luts = LutStore::default();
    let plain = render_fx(&scene(Vec::new()), 10, &luts);
    for filter in FILTERS {
        let picture = golden_fx(
            &format!("filter-{filter}"),
            &scene(vec![instance(filter, &[], 1.0)]),
            &luts,
        );
        assert!(
            max_diff(&plain, &picture) > 4,
            "{filter} changes the picture"
        );
    }
}

#[test]
fn intensity_blends_linearly_and_follows_keyframes() {
    let _serial = serial();
    let luts = LutStore::default();
    let at = |mix: f32| render_fx(&scene(vec![instance("mono-noir", &[], mix)]), 10, &luts);
    let (none, half, full) = (at(0.0), at(0.5), at(1.0));
    for ((a, b), m) in none.rgba.iter().zip(&full.rgba).zip(&half.rgba) {
        let mid = (f32::from(*a) + f32::from(*b)) / 2.0;
        assert!((f32::from(*m) - mid).abs() <= 1.0, "{a} {b} -> {m}");
    }
    // Keyed 0 at frame 0 and 1 at frame 20: frames 0, 10 and 20 are 0, 0.5 and 1.
    let mut keyed = instance("mono-noir", &[], 1.0);
    keyed.mix = Animated {
        value: 0.0,
        keyframes: vec![
            Keyframe {
                time: Time::ZERO,
                value: 0.0,
                easing: Easing::Linear,
            },
            Keyframe {
                time: Time::from_frames(20, FrameRate::FPS_30),
                value: 1.0,
                easing: Easing::Linear,
            },
        ],
    };
    let project = scene(vec![keyed]);
    let at_fixed =
        |mix: f32, n: i64| render_fx(&scene(vec![instance("mono-noir", &[], mix)]), n, &luts);
    assert!(max_diff(&render_fx(&project, 0, &luts), &at_fixed(0.0, 0)) <= 1);
    assert!(max_diff(&render_fx(&project, 10, &luts), &at_fixed(0.5, 10)) <= 1);
    assert!(max_diff(&render_fx(&project, 20, &luts), &at_fixed(1.0, 20)) <= 1);
}

#[test]
fn a_disabled_instance_is_no_instance() {
    let _serial = serial();
    let luts = LutStore::default();
    let mut disabled = instance("vivid-pop", &[], 1.0);
    disabled.enabled = false;
    assert_eq!(
        render_fx(&scene(vec![disabled]), 10, &luts).rgba,
        render_fx(&scene(Vec::new()), 10, &luts).rgba
    );
}

/// The testsrc2 video on the main track, a mono-classic adjustment clip for the first half
/// second above it and a red square overlay above that.
fn adjustment_scene() -> Project {
    let mut project = scene(Vec::new());
    let mut adjustment = Clip::adjustment("Adjustment", Time::ZERO, ms(500));
    adjustment.id = ClipId(Uuid::from_u128(0x0541));
    adjustment.effects = vec![instance("mono-classic", &[], 1.0)];
    let mut track = Track::new(TrackKind::Adjustment, "Adjustment");
    track.clips = vec![adjustment];
    project.tracks.insert(0, track);
    let square = with_visual(
        color_clip(Time::ZERO, ms(1000), Rgba8::rgb(220, 30, 30)),
        |v| {
            v.scale.value = Vec2 { x: 0.25, y: 0.25 };
        },
    );
    let mut top = Track::new(TrackKind::Video, "Top");
    top.clips = vec![square];
    project.tracks.insert(0, top);
    project.validate().expect("valid");
    project
}

#[test]
fn an_adjustment_clip_affects_only_the_tracks_below() {
    let _serial = serial();
    let luts = LutStore::default();
    let project = adjustment_scene();
    let inside = render_fx(&project, 5, &luts);
    check("effects/adjustment-layer", &inside);
    // The square above stays red; the video below is grey.
    let [r, g, b, _] = inside.pixel(64, 36);
    assert!(r > 180 && g < 60 && b < 60, "{r} {g} {b}");
    let [r, g, b, _] = inside.pixel(4, 4);
    assert!(
        r.abs_diff(g) <= 2 && g.abs_diff(b) <= 2,
        "grey below: {r} {g} {b}"
    );
    // After the adjustment clip ends nothing is graded.
    let mut without = project.clone();
    without.tracks[1].clips.clear();
    assert_eq!(
        render_fx(&project, 20, &luts).rgba,
        render_fx(&without, 20, &luts).rgba
    );
}

/// A headless preview of `project` with the bundled catalogue and `luts`.
pub(super) fn preview_of(project: Project, luts: &LutStore) -> engine::preview::PreviewHandle {
    preview_with(project, luts, &Default::default())
}

/// [`preview_of`] with `mattes`.
pub(super) fn preview_with(
    project: Project,
    luts: &LutStore,
    mattes: &engine::media::mattes::MatteStore,
) -> engine::preview::PreviewHandle {
    let snapshot = Arc::new(arc_swap::ArcSwap::from_pointee(project));
    let setup = engine::preview::PreviewSetup {
        catalog: bundled(),
        luts: luts.clone(),
        mattes: mattes.clone(),
        fonts: test_fonts(),
        ..engine::preview::PreviewSetup::new(snapshot)
    };
    engine::preview::PreviewHandle::spawn(setup).expect("a preview GPU")
}

/// Renders `project` frame 0 offline on `gpu` (the preview's device).
pub(super) fn offline_on(gpu: Arc<GpuContext>, project: &Project, luts: &LutStore) -> Picture {
    let size = (project.settings.width, project.settings.height);
    let mut renderer = renderer(gpu, FailedMedia::Placeholder);
    renderer.set_catalog(bundled());
    renderer.set_luts(luts.clone());
    Picture::new(size, render_with(&mut renderer, project, 0, size))
}

#[test]
fn the_preview_matches_the_export_and_splits_before_and_after() {
    let _serial = serial();
    let luts = LutStore::default();
    let project = adjustment_scene();
    let preview = preview_of(project.clone(), &luts);
    let frame = |preview: &engine::preview::PreviewHandle| {
        let frame = preview
            .render_frame(WIDE.0, WIDE.1, Duration::from_secs(60))
            .expect("a preview frame");
        Picture::new((frame.width, frame.height), frame.rgba)
    };
    let gpu = preview.gpu().expect("the preview's device");
    let after = offline_on(Arc::clone(&gpu), &project, &luts);
    // The preview draws what its readers hold: wait until the video frame is decoded.
    let settled = |preview: &engine::preview::PreviewHandle, expected: &Picture| {
        let mut last = frame(preview);
        for _ in 0..200 {
            if max_diff(&last, expected) <= 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
            last = frame(preview);
        }
        last
    };
    let first = settled(&preview, &after);
    assert!(
        max_diff(&first, &after) <= 1,
        "preview/export parity: {}",
        max_diff(&first, &after)
    );

    // Before/after: the left half without looks, the right half with them, a white divider.
    let mut bare = project.clone();
    bare.tracks[1].clips[0].effects.clear();
    let before = offline_on(gpu, &bare, &luts);
    preview.set_compare(true);
    let split = frame(&preview);
    if std::env::var(UPDATE_ENV).is_ok_and(|v| v == "1") {
        write_png(
            &manifest().join("../../target/golden/effects-split.png"),
            &split,
        );
    }
    let half = WIDE.0 / 2;
    for y in 0..WIDE.1 {
        for x in 0..WIDE.0 {
            let expected = if x < half - 1 {
                before.pixel(x, y)
            } else if x > half {
                after.pixel(x, y)
            } else {
                [255, 255, 255, 255]
            };
            let actual = split.pixel(x, y);
            let worst = (0..4)
                .map(|i| actual[i].abs_diff(expected[i]))
                .max()
                .unwrap();
            assert!(worst <= 1, "({x}, {y}): {actual:?} vs {expected:?}");
        }
    }
    preview.set_compare(false);
    assert!(
        max_diff(&settled(&preview, &after), &after) <= 1,
        "compare off again"
    );
}
