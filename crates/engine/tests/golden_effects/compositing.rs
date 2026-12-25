//! Golden frames of compositing (task 0560): blend modes, the `mask` and `chroma-key` packages
//! and video with an alpha channel. References live in `tests/golden/compositing/`.

use app_core::ClipId;
use app_core::effects::{EffectInstance, EffectInstanceId, EffectRef, EffectSettings, ParamValue};
use app_core::props::BlendMode;
use engine::render::LutStore;
use uuid::Uuid;

use super::effects::{bundled, max_diff};
use super::*;

/// An instance of a bundled package with a fixed id and any kind of parameter value.
fn instance(effect: &str, params: &[(&str, ParamValue)]) -> EffectInstance {
    EffectInstance::new(
        EffectInstanceId(Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0560)),
        EffectRef {
            id: effect.parse().unwrap(),
            version: 1,
        },
        &EffectSettings {
            params: params
                .iter()
                .map(|(id, value)| ((*id).to_owned(), value.clone()))
                .collect(),
            mix: Some(1.0),
            lut: None,
        },
    )
}

pub(super) fn render_c(project: &Project, n: i64) -> Picture {
    let size = (project.settings.width, project.settings.height);
    let mut renderer = renderer(scene_gpu(), FailedMedia::Placeholder);
    renderer.set_catalog(bundled());
    renderer.set_luts(LutStore::default());
    Picture::new(size, render_with(&mut renderer, project, n, size))
}

fn golden_c(name: &str, project: &Project) -> Picture {
    golden_c_at(name, project, 10)
}

fn golden_c_at(name: &str, project: &Project, n: i64) -> Picture {
    let picture = render_c(project, n);
    check(&format!("compositing/{name}"), &picture);
    picture
}

/// The `WIDE` testsrc2 video filling the canvas, a fixed clip id.
fn video_clip(video: &MediaAsset) -> Clip {
    let mut clip = with_visual(media_clip(video, Time::ZERO, ms(1000), Time::ZERO), |v| {
        v.fit = FitMode::Fill;
    });
    clip.id = ClipId(Uuid::from_u128(0x0560));
    clip
}

/// A warm gradient-free colour card on the main track and the testsrc2 video above it in `mode`.
fn blend_scene(mode: BlendMode) -> Project {
    let video = asset("h264-aac.mp4");
    let base = color_clip(Time::ZERO, ms(1000), Rgba8::rgb(0xc0, 0x70, 0x30));
    let top = with_visual(video_clip(&video), |v| v.blend = mode);
    project(WIDE, vec![video], vec![base], vec![(vec![top], false)])
}

fn mode_name(mode: BlendMode) -> String {
    let debug = format!("{mode:?}");
    let mut name = String::new();
    for (i, c) in debug.chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            name.push('-');
        }
        name.push(c.to_ascii_lowercase());
    }
    name
}

#[test]
fn every_blend_mode() {
    let _serial = serial();
    let normal = render_c(&blend_scene(BlendMode::Normal), 10);
    for mode in BlendMode::ALL {
        let picture = golden_c(&format!("blend-{}", mode_name(mode)), &blend_scene(mode));
        if mode.is_normal() {
            assert_eq!(picture.rgba, normal.rgba);
        } else {
            assert!(
                max_diff(&normal, &picture) > 8,
                "{mode:?} changes the picture"
            );
        }
    }
}

/// Two colour cards: the blended pixel follows the W3C formulas (compositing-1 §10).
#[test]
fn blend_modes_match_the_formulas_on_flat_colours() {
    let _serial = serial();
    let (b, s) = ([0.75f32, 0.4, 0.2], [0.5f32, 0.8, 0.1]);
    let to8 = |c: [f32; 3]| {
        Rgba8::rgb(
            (c[0] * 255.0).round() as u8,
            (c[1] * 255.0).round() as u8,
            (c[2] * 255.0).round() as u8,
        )
    };
    type Formula = fn(f32, f32) -> f32;
    let cases: [(BlendMode, Formula); 6] = [
        (BlendMode::Multiply, |b, s| b * s),
        (BlendMode::Screen, |b, s| b + s - b * s),
        (BlendMode::Darken, f32::min),
        (BlendMode::Lighten, f32::max),
        (BlendMode::Difference, |b, s| (b - s).abs()),
        (BlendMode::Add, |b, s| (b + s).min(1.0)),
    ];
    for (mode, formula) in cases {
        let base = color_clip(Time::ZERO, ms(1000), to8(b));
        let top = with_visual(color_clip(Time::ZERO, ms(1000), to8(s)), |v| v.blend = mode);
        let project = project(SMALL, Vec::new(), vec![base], vec![(vec![top], false)]);
        let actual = render_c(&project, 0).pixel(32, 18);
        // The canvas holds display-referred R'G'B' (render-graph.md §5.1), so the formulas
        // apply to the 8-bit values as they are, like a browser's mix-blend-mode.
        for i in 0..3 {
            let q = |c: f32| (c * 255.0).round() / 255.0;
            let expected = formula(q(b[i]), q(s[i])) * 255.0;
            assert!(
                (f32::from(actual[i]) - expected).abs() <= 2.0,
                "{mode:?} channel {i}: {actual:?} vs {expected}"
            );
        }
    }
}

/// The video on a blue background with `effects`.
fn masked(effects: Vec<EffectInstance>) -> Project {
    let video = asset("h264-aac.mp4");
    let mut clip = video_clip(&video);
    clip.effects = effects;
    project(WIDE, vec![video], vec![clip], Vec::new())
}

fn mask(shape: &str, extra: &[(&str, ParamValue)]) -> EffectInstance {
    let mut params = vec![("shape", ParamValue::Choice(shape.to_owned()))];
    params.extend(extra.iter().cloned());
    instance("mask", &params)
}

const BACKGROUND: [u8; 3] = [0x20, 0x40, 0x60];

fn is_background(pixel: [u8; 4]) -> bool {
    (0..3).all(|i| pixel[i].abs_diff(BACKGROUND[i]) <= 2)
}

#[test]
fn every_mask_shape() {
    let _serial = serial();
    let plain = render_c(&masked(Vec::new()), 10);
    for shape in ["linear", "mirror", "circle", "rectangle", "heart", "star"] {
        // The square video filling the wide canvas shows only its middle 56 % in height, all
        // inside the default 0.6 band: narrow the mirror band so it hides a part.
        let extra = match shape {
            "mirror" => vec![("height", ParamValue::Number(0.3))],
            _ => Vec::new(),
        };
        let picture = golden_c(&format!("mask-{shape}"), &masked(vec![mask(shape, &extra)]));
        assert!(max_diff(&plain, &picture) > 8, "{shape} hides a part");
        // Every shape keeps the centre (the linear one is the half below the centre line:
        // look just below it).
        let inside = picture.pixel(64, 40);
        assert_eq!(inside, plain.pixel(64, 40), "{shape} keeps the centre");
    }
    // Outside the default circle the background shows.
    let circle = render_c(&masked(vec![mask("circle", &[])]), 10);
    assert!(
        is_background(circle.pixel(1, 1)),
        "{:?}",
        circle.pixel(1, 1)
    );
}

#[test]
fn mask_feather_invert_and_transform() {
    let _serial = serial();
    let plain = render_c(&masked(Vec::new()), 10);
    let sharp = render_c(&masked(vec![mask("circle", &[])]), 10);
    let feathered = golden_c(
        "mask-circle-feather",
        &masked(vec![mask(
            "circle",
            &[("feather", ParamValue::Number(0.3))],
        )]),
    );
    assert!(max_diff(&sharp, &feathered) > 8);
    let inverted = golden_c(
        "mask-circle-invert",
        &masked(vec![mask("circle", &[("invert", ParamValue::Bool(true))])]),
    );
    assert!(
        is_background(inverted.pixel(64, 36)),
        "{:?}",
        inverted.pixel(64, 36)
    );
    assert_eq!(inverted.pixel(1, 1), plain.pixel(1, 1));
    golden_c(
        "mask-rectangle-moved",
        &masked(vec![mask(
            "rectangle",
            &[
                ("center", ParamValue::Point(Vec2 { x: 0.3, y: 0.4 })),
                ("width", ParamValue::Number(0.4)),
                ("height", ParamValue::Number(0.3)),
                ("rotation", ParamValue::Number(30.0)),
                ("roundness", ParamValue::Number(0.5)),
            ],
        )]),
    );
}

#[test]
fn chroma_key_removes_the_key_colour() {
    let _serial = serial();
    let video = asset("h264-aac.mp4");
    let main = video_clip(&video);
    // A pure green card in the middle, keyed out: the video shows through.
    let mut green = with_visual(
        color_clip(Time::ZERO, ms(1000), Rgba8::rgb(0, 0xff, 0)),
        |v| v.scale.value = Vec2 { x: 0.5, y: 0.5 },
    );
    green.effects = vec![instance("chroma-key", &[])];
    let keyed = project(
        WIDE,
        vec![video.clone()],
        vec![main.clone()],
        vec![(vec![green], false)],
    );
    let alone = project(WIDE, vec![video.clone()], vec![main], Vec::new());
    let (keyed, alone) = (render_c(&keyed, 10), render_c(&alone, 10));
    assert!(
        max_diff(&keyed, &alone) <= 2,
        "{}",
        max_diff(&keyed, &alone)
    );
    // A red card with the same key stays red.
    let mut red = color_clip(Time::ZERO, ms(1000), Rgba8::rgb(0xe0, 0x20, 0x20));
    red.effects = vec![instance("chroma-key", &[])];
    let stays = render_c(&project(SMALL, Vec::new(), vec![red], Vec::new()), 0);
    let [r, g, b, _] = stays.pixel(32, 18);
    assert!(r > 0xd0 && g < 0x30 && b < 0x30, "{r} {g} {b}");
    // The testsrc2 video keyed on its green, over the blue background.
    let mut clip = video_clip(&video);
    clip.effects = vec![instance(
        "chroma-key",
        &[
            ("key", ParamValue::Color(Rgba8::rgb(0x00, 0xc0, 0x00))),
            ("intensity", ParamValue::Number(0.3)),
        ],
    )];
    golden_c(
        "chroma-key-video",
        &project(WIDE, vec![video], vec![clip], Vec::new()),
    );
}

/// The alpha fixture (0.3 s, left half transparent) over a colour card; render frame 5.
fn alpha_scene(name: &str) -> Project {
    let video = asset(name);
    let base = color_clip(Time::ZERO, ms(300), Rgba8::rgb(0xc0, 0x70, 0x30));
    let top = with_visual(media_clip(&video, Time::ZERO, ms(300), Time::ZERO), |v| {
        v.fit = FitMode::Fill;
    });
    project(WIDE, vec![video], vec![base], vec![(vec![top], false)])
}

fn check_alpha(name: &str, picture: &Picture) {
    let left = picture.pixel(8, 36);
    assert!(
        left[0].abs_diff(0xc0) <= 2 && left[1].abs_diff(0x70) <= 2 && left[2].abs_diff(0x30) <= 2,
        "{name}: the transparent half shows the card: {left:?}"
    );
    let right = picture.pixels_in((72, 0, 128, 72));
    assert!(
        right
            .filter(|p| p[0].abs_diff(0xc0) > 8 || p[1].abs_diff(0x70) > 8)
            .count()
            > 1000,
        "{name}: the opaque half shows the video"
    );
}

#[test]
fn prores_4444_with_alpha() {
    let _serial = serial();
    let picture = golden_c_at("alpha-prores4444", &alpha_scene("prores4444-alpha.mov"), 5);
    check_alpha("prores", &picture);
}

/// QuickTime Animation (`argb`): its decoder never flags keyframes, so frame 5 needs the reader
/// to stop waiting for one after the seek. No golden picture: the alpha check is the point.
#[test]
fn quicktime_animation_with_alpha() {
    let _serial = serial();
    let picture = render_c(&alpha_scene("qtrle-alpha.mov"), 5);
    check_alpha("qtrle", &picture);
}

/// The macOS FFmpeg build has no libvpx, and FFmpeg's own VP9 decoder drops the alpha layer.
#[test]
#[cfg_attr(target_os = "macos", ignore = "no libvpx in the macOS FFmpeg build")]
fn vp9_with_alpha() {
    let _serial = serial();
    let picture = golden_c_at("alpha-vp9", &alpha_scene("vp9-alpha.webm"), 5);
    check_alpha("vp9", &picture);
}
