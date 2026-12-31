//! Golden frames of the retouch effects (task 1040, design `face-retouch.md` §9) on a drawn face
//! (`fixtures/media/drawn-face.py`), whose points are known. References live in `tests/golden/retouch/`.

use app_core::ClipId;
use app_core::effects::{EffectInstance, EffectInstanceId, EffectRef, EffectSettings, ParamValue};
use engine::media::mattes::MatteStore;
use engine::render::RenderError;
use uuid::Uuid;

use super::effects::{bundled, max_diff};
use super::*;

const CANVAS: (u32, u32) = (240, 240);
const FACE_EFFECTS: [&str; 5] = [
    "skin-smooth",
    "teeth-whiten",
    "eye-brighten",
    "makeup",
    "face-reshape",
];

/// `effect` with the numbers `params`; the others at 0.
fn only(effect: &str, params: &[(&str, f32)]) -> EffectInstance {
    let catalog = bundled();
    let manifest = catalog.get(&effect.parse().unwrap()).unwrap();
    let boxed = ["width", "height", "center", "rotation"];
    let zero = manifest.params.iter().filter(|spec| {
        matches!(spec.default_value(), ParamValue::Number(_)) && !boxed.contains(&spec.id.as_str())
    });
    let mut values: std::collections::BTreeMap<_, _> = zero
        .map(|spec| (spec.id.clone(), ParamValue::Number(0.0)))
        .collect();
    for (id, value) in params {
        values.insert((*id).to_owned(), ParamValue::Number(*value));
    }
    EffectInstance::new(
        EffectInstanceId(Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0104_0000)),
        EffectRef {
            id: effect.parse().unwrap(),
            version: 1,
        },
        &EffectSettings {
            params: values,
            mix: Some(1.0),
            lut: None,
        },
    )
}

fn scene(effects: Vec<EffectInstance>) -> Project {
    let face = asset("drawn-face.png");
    let mut clip = with_visual(media_clip(&face, Time::ZERO, ms(1000), Time::ZERO), |v| {
        v.fit = FitMode::Fill;
    });
    clip.id = ClipId(Uuid::from_u128(0x1040));
    clip.effects = effects;
    project(CANVAS, vec![face], vec![clip], Vec::new())
}

fn render_f(project: &Project) -> Picture {
    let mut renderer = renderer(scene_gpu(), FailedMedia::Error);
    renderer.set_catalog(bundled());
    renderer.set_mattes(mattes::store(project, &bundled(), &[]));
    Picture::new(CANVAS, render_with(&mut renderer, project, 0, CANVAS))
}

fn golden_f(name: &str, effect: EffectInstance) -> Picture {
    let picture = render_f(&scene(vec![effect]));
    check(&format!("retouch/{name}"), &picture);
    picture
}

/// Rough pixels: the mean step to the pixel on the right, in `x..x + 16`, `y..y + 16`.
fn roughness(picture: &Picture, (left, top): (u32, u32)) -> f64 {
    let at = |x, y| luma(picture.pixel(x, y));
    let steps = (top..top + 16)
        .flat_map(|y| (left..left + 16).map(move |x| (at(x, y) - at(x + 1, y)).abs()));
    steps.sum::<f64>() / 256.0
}

/// The columns of the first and the last pixel of the face in row `y`: skin is red, the wall is blue.
fn face_width(picture: &Picture, y: u32) -> u32 {
    let skin = |x: &u32| {
        let [r, g, b, _] = picture.pixel(*x, y);
        i32::from(r) - i32::from(b) > 40 && g > 90
    };
    (0..CANVAS.0).filter(skin).count() as u32
}

/// Equal but for the rounding of one more pass.
fn same(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1)
}

const FOREHEAD: (u32, u32) = (112, 66);
const TOOTH: (u32, u32) = (117, 168);
const EYE_WHITE: (u32, u32) = (104, 113);
const LIP: (u32, u32) = (120, 175);

#[test]
fn nothing_changes_at_zero() {
    let _serial = serial();
    let plain = render_f(&scene(Vec::new()));
    for effect in FACE_EFFECTS.into_iter().chain(["body-reshape"]) {
        let picture = render_f(&scene(vec![only(effect, &[])]));
        assert!(plain.rgba == picture.rgba, "{effect}");
    }
}

#[test]
fn skin_gets_soft_and_the_rest_stays_sharp() {
    let _serial = serial();
    let plain = render_f(&scene(Vec::new()));
    let half = golden_f(
        "skin-50",
        only("skin-smooth", &[("amount", 0.5), ("texture", 0.3)]),
    );
    let full = golden_f("skin-100", only("skin-smooth", &[("amount", 1.0)]));
    let rough = [&plain, &half, &full].map(|p| roughness(p, FOREHEAD));
    assert!(
        rough[1] < 0.8 * rough[0] && rough[2] < 0.4 * rough[0],
        "{rough:?}"
    );
    for at in [TOOTH, EYE_WHITE, LIP, (20, 20), (96, 112)] {
        assert!(
            same(plain.pixel(at.0, at.1), full.pixel(at.0, at.1)),
            "{at:?}"
        );
    }
}

#[test]
fn teeth_get_white_and_eyes_bright() {
    let _serial = serial();
    let plain = render_f(&scene(Vec::new()));
    let yellow = |p: &Picture| {
        let [r, _, b, _] = p.pixel(TOOTH.0, TOOTH.1);
        i32::from(r) - i32::from(b)
    };
    let teeth = golden_f("teeth", only("teeth-whiten", &[("amount", 1.0)]));
    assert!(yellow(&teeth) < yellow(&plain) / 2);
    assert!(luma(teeth.pixel(TOOTH.0, TOOTH.1)) > luma(plain.pixel(TOOTH.0, TOOTH.1)) + 0.03);
    assert!(same(teeth.pixel(LIP.0, LIP.1), plain.pixel(LIP.0, LIP.1)));

    let eyes = golden_f("eyes", only("eye-brighten", &[("amount", 1.0)]));
    let light = |p: &Picture| luma(p.pixel(EYE_WHITE.0, EYE_WHITE.1));
    assert!(light(&eyes) > light(&plain) + 0.03);
    assert!(same(eyes.pixel(120, 80), plain.pixel(120, 80)));
}

#[test]
fn makeup_goes_on_lips_cheeks_and_lids() {
    let _serial = serial();
    let plain = render_f(&scene(Vec::new()));
    let differs = |p: &Picture, (x, y): (u32, u32)| {
        let (a, b) = (p.pixel(x, y), plain.pixel(x, y));
        a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 4)
    };
    let (cheek, lid) = ((87, 144), (96, 104));
    for (name, param, on, off) in [
        ("lips", "lips", LIP, cheek),
        ("blush", "blush", cheek, LIP),
        ("shadow", "shadow", lid, LIP),
    ] {
        let picture = golden_f(&format!("makeup-{name}"), only("makeup", &[(param, 1.0)]));
        assert!(differs(&picture, on), "{name}");
        assert!(
            !differs(&picture, off) && !differs(&picture, TOOTH),
            "{name}"
        );
    }
    golden_f("makeup-liner", only("makeup", &[("liner", 1.0)]));
}

#[test]
fn a_face_changes_its_shape_and_the_edges_of_the_picture_stay() {
    let _serial = serial();
    let plain = render_f(&scene(Vec::new()));
    let jaw_row = 176;
    let slim = golden_f("reshape-slim", only("face-reshape", &[("slim", 1.0)]));
    let jaw = golden_f("reshape-jaw", only("face-reshape", &[("jaw", 1.0)]));
    let wide = golden_f("reshape-wide", only("face-reshape", &[("slim", -1.0)]));
    let width = |p: &Picture, y| face_width(p, y);
    assert!(width(&slim, 125) + 4 < width(&plain, 125));
    assert!(width(&jaw, jaw_row) + 4 < width(&plain, jaw_row));
    assert!(width(&wide, 125) > width(&plain, 125) + 4);
    let smile = golden_f("reshape-smile", only("face-reshape", &[("smile", 1.0)]));
    assert!(max_diff(&smile, &plain) > 20);
    for param in ["chin", "eyes", "nose"] {
        let picture = golden_f(
            &format!("reshape-{param}"),
            only("face-reshape", &[(param, 1.0)]),
        );
        assert!(max_diff(&picture, &plain) > 10, "{param}");
    }
    for picture in [&slim, &jaw, &wide, &smile] {
        for at in 0..CANVAS.0 {
            for (x, y) in [(at, 0), (at, CANVAS.1 - 1), (0, at), (CANVAS.0 - 1, at)] {
                let (a, b) = (picture.pixel(x, y), plain.pixel(x, y));
                assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 24), "{x} {y}");
            }
        }
    }
}

#[test]
fn a_body_gets_slim_inside_its_box_only() {
    let _serial = serial();
    let plain = render_f(&scene(Vec::new()));
    let boxed = |params: &[(&str, f32)]| {
        let size = [("width", 0.7), ("height", 0.8)];
        only("body-reshape", &[&size, params].concat())
    };
    let slim = golden_f("body-slim", boxed(&[("slim", 1.0)]));
    assert!(face_width(&slim, 125) + 4 < face_width(&plain, 125));
    for at in [(20, 120), (220, 120), (120, 10), (120, 235)] {
        assert!(
            same(slim.pixel(at.0, at.1), plain.pixel(at.0, at.1)),
            "{at:?}"
        );
    }
    golden_f("body-waist", boxed(&[("waist", 1.0)]));
    golden_f("body-legs", boxed(&[("legs", 1.0)]));
    let leaning = [("legs", 1.0), ("rotation", 30.0)];
    golden_f("body-leaning", boxed(&leaning));
}

#[test]
fn without_the_points_the_picture_stays_and_an_export_fails() {
    let _serial = serial();
    let plain = render_f(&scene(Vec::new()));
    let project = scene(vec![only("face-reshape", &[("slim", 1.0)])]);
    let render = |failed| {
        let mut renderer = renderer(scene_gpu(), failed);
        renderer.set_catalog(bundled());
        renderer.set_mattes(MatteStore::default());
        renderer
            .render_frame(&project, 0, CANVAS, OutputFormat::Rgba8)
            .map(|frame| match frame {
                RenderedFrame::Rgba8(rgba) => rgba.to_vec(),
                other => panic!("{other:?}"),
            })
    };
    assert!(render(FailedMedia::Placeholder).unwrap() == plain.rgba);
    let error = render(FailedMedia::Error).unwrap_err();
    assert!(matches!(error, RenderError::MatteMissing(_)), "{error:?}");
}

/// The time of a 1080p frame without and with each effect, read back like an export frame:
/// `cargo test -p engine --release --test golden -- --ignored --nocapture retouching`.
#[test]
#[ignore = "a measurement on this computer's GPU"]
fn timing_of_the_retouching() {
    let _serial = serial();
    let gpu = Arc::new(GpuContext::new().expect("GPU"));
    eprintln!("{} ({:?})", gpu.info().adapter, gpu.info().device_type);
    let time = |effects: Vec<EffectInstance>| {
        let mut project = scene(Vec::new());
        // A face that fills the height, as on a talking head.
        project.settings.width = 1920;
        project.settings.height = 1080;
        let clip = &mut project.tracks[0].clips[0];
        clip.visual.as_mut().unwrap().fit = FitMode::Fit;
        clip.effects = effects;
        let mut renderer = renderer(Arc::clone(&gpu), FailedMedia::Error);
        renderer.set_catalog(bundled());
        renderer.set_mattes(mattes::store(&project, &bundled(), &[]));
        render_with(&mut renderer, &project, 0, (1920, 1080));
        // Other frames: an equal one is not drawn again.
        let started = std::time::Instant::now();
        for n in 1..=20 {
            project.tracks[0].clips[0].visual.as_mut().unwrap().opacity =
                app_core::Animated::constant(1.0 - n as f32 / 1000.0);
            render_with(&mut renderer, &project, n, (1920, 1080));
        }
        started.elapsed() / 20
    };
    eprintln!("none: {:?}", time(Vec::new()));
    let defaults = |effect: &str| {
        let mut instance = only(effect, &[]);
        instance.params.clear();
        instance
    };
    let all = FACE_EFFECTS.into_iter().chain(["body-reshape"]);
    for effect in all.clone() {
        eprintln!("{effect}: {:?}", time(vec![defaults(effect)]));
    }
    eprintln!("all: {:?}", time(all.map(defaults).collect()));
}
