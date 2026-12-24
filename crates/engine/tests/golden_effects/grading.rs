//! Curves and HSL of the `adjust` package (task 0760, design `curves-hsl.md` §7): golden frames,
//! and `app_core` as the oracle of the shader on flat colours. Rendered like `scenes.rs`.

use app_core::adjust::{CURVE_HUE_RANGE, HSL_BANDS, HSL_HUE_RANGE, hsl_at, hue, shift_colour};
use app_core::effects::{CurveDomain, EffectInstance, ParamValue, curve};

use super::compositing::render_c;
use super::compounds::effect;
use super::effects::{bundled, max_diff};
use super::*;

fn points(list: &[(f32, f32)]) -> Vec<Vec2> {
    list.iter().map(|&(x, y)| Vec2 { x, y }).collect()
}

fn curve_param(list: &[(f32, f32)]) -> ParamValue {
    ParamValue::Curve(points(list))
}

/// A master curve that is about three times as steep as the diagonal around middle grey.
pub(super) fn steep_curve() -> ParamValue {
    curve_param(&[(0.3, 0.0), (0.7, 1.0)])
}

fn video_scene(params: &[(&str, ParamValue)]) -> Project {
    let video = asset("h264-aac.mp4");
    let mut clip = with_visual(media_clip(&video, Time::ZERO, ms(1000), Time::ZERO), |v| {
        v.fit = FitMode::Fill;
    });
    clip.effects = vec![effect("adjust", params)];
    project(WIDE, vec![video], vec![clip], Vec::new())
}

/// The graded pixel of a flat `colour`, 0..=255.
fn graded(colour: [u8; 3], instance: &EffectInstance) -> [f32; 3] {
    let [r, g, b] = colour;
    let mut clip = color_clip(Time::ZERO, ms(1000), Rgba8::rgb(r, g, b));
    clip.effects = vec![instance.clone()];
    let picture = render_c(&project(SMALL, Vec::new(), vec![clip], Vec::new()), 0);
    let p = picture.pixel(32, 18);
    [p[0], p[1], p[2]].map(f32::from)
}

fn assert_close(actual: [f32; 3], expected: [f32; 3], what: &str) {
    for i in 0..3 {
        assert!(
            (actual[i] - expected[i] * 255.0).abs() <= 1.5,
            "{what}: {actual:?}, expected {:?}",
            expected.map(|c| c * 255.0)
        );
    }
}

const COLOURS: [[u8; 3]; 8] = [
    [0xd0, 0x30, 0x20],
    [0xe0, 0x90, 0x60],
    [0xc0, 0xc8, 0x20],
    [0x20, 0x80, 0x38],
    [0x30, 0xa0, 0xb0],
    [0x28, 0x40, 0xc0],
    [0x90, 0x40, 0xb0],
    [0x70, 0x70, 0x70],
];

#[test]
fn curves_and_hsl_scenes() {
    let _serial = serial();
    let neutral = render_c(&video_scene(&[]), 10);
    let s_curve = [(0.0, 0.0), (0.25, 0.12), (0.75, 0.88), (1.0, 1.0)];
    let scenes: [(&str, Vec<(&str, ParamValue)>); 7] = [
        ("curve-master", vec![("curveMaster", curve_param(&s_curve))]),
        (
            "curve-channels",
            vec![
                ("curveRed", curve_param(&[(0.0, 0.15), (1.0, 1.0)])),
                (
                    "curveGreen",
                    curve_param(&[(0.0, 0.0), (0.5, 0.4), (1.0, 1.0)]),
                ),
                ("curveBlue", curve_param(&[(0.0, 0.0), (1.0, 0.8)])),
            ],
        ),
        (
            "curve-hue-hue",
            vec![("curveHueHue", curve_param(&[(0.0, 0.5), (0.4, 0.9)]))],
        ),
        (
            "curve-hue-sat",
            vec![("curveHueSat", curve_param(&[(0.1, 0.0), (0.6, 0.8)]))],
        ),
        (
            "curve-hue-lum",
            vec![("curveHueLum", curve_param(&[(0.0, 0.1), (0.5, 0.9)]))],
        ),
        (
            "curve-luma-sat",
            vec![("curveLumaSat", curve_param(&[(0.2, 0.0), (0.8, 0.7)]))],
        ),
        (
            "hsl",
            vec![
                ("hslRedHue", ParamValue::Number(0.8)),
                ("hslGreenSat", ParamValue::Number(-0.9)),
                ("hslBlueLum", ParamValue::Number(0.7)),
                ("hslYellowLum", ParamValue::Number(-0.6)),
            ],
        ),
    ];
    for (name, params) in scenes {
        let picture = render_c(&video_scene(&params), 10);
        check(&format!("grading/{name}"), &picture);
        assert!(
            max_diff(&neutral, &picture) > 8,
            "{name} changes the picture"
        );
    }
}

#[test]
fn tone_curves_match_the_model() {
    let _serial = serial();
    let master = points(&[(0.0, 0.05), (0.3, 0.2), (0.7, 0.85), (1.0, 0.95)]);
    let blue = points(&[(0.1, 0.0), (0.5, 0.6), (1.0, 0.7)]);
    let instance = effect(
        "adjust",
        &[
            ("curveMaster", ParamValue::Curve(master.clone())),
            ("curveBlue", ParamValue::Curve(blue.clone())),
        ],
    );
    for colour in COLOURS {
        let at = |c: u8| curve::sample(CurveDomain::Tone, &master, f32::from(c) / 255.0);
        let expected = [
            at(colour[0]),
            at(colour[1]),
            curve::sample(CurveDomain::Tone, &blue, at(colour[2])),
        ];
        assert_close(graded(colour, &instance), expected, &format!("{colour:?}"));
    }
}

#[test]
fn hsl_and_hue_curves_match_the_model() {
    let _serial = serial();
    let mut bands = [[0.0f32; 3]; 8];
    let mut params = Vec::new();
    let names: Vec<String> = HSL_BANDS
        .iter()
        .flat_map(|(band, _)| ["Hue", "Sat", "Lum"].map(|v| format!("hsl{band}{v}")))
        .collect();
    for (i, name) in names.iter().enumerate() {
        // Every slider at its own value, so a swapped pair shows.
        let value = ((i * 7) % 24) as f32 / 24.0 - 0.5;
        bands[i / 3][i % 3] = value;
        params.push((name.as_str(), ParamValue::Number(value)));
    }
    let hue_hue = points(&[(0.1, 0.4), (0.7, 0.7)]);
    let hue_sat = points(&[(0.0, 0.6), (0.3, 0.3), (0.8, 0.5)]);
    let hue_lum = points(&[(0.2, 0.3), (0.6, 0.6)]);
    let luma_sat = points(&[(0.0, 0.4), (1.0, 0.6)]);
    for (name, points) in [
        ("curveHueHue", &hue_hue),
        ("curveHueSat", &hue_sat),
        ("curveHueLum", &hue_lum),
        ("curveLumaSat", &luma_sat),
    ] {
        params.push((name, ParamValue::Curve(points.clone())));
    }
    let instance = effect("adjust", &params);
    assert!(bundled().check_instance(&instance).is_ok());
    let change = |domain, points: &[Vec2], x| curve::sample(domain, points, x) * 2.0 - 1.0;
    for colour in COLOURS {
        let rgb = colour.map(|c| f32::from(c) / 255.0);
        let h = hue(rgb);
        let [turn, saturation, lightness] = hsl_at(&bands, h);
        let turn = turn * HSL_HUE_RANGE + change(CurveDomain::Hue, &hue_hue, h) * CURVE_HUE_RANGE;
        let saturation = (1.0 + saturation)
            * (1.0 + change(CurveDomain::Hue, &hue_sat, h))
            * (1.0 + change(CurveDomain::Luma, &luma_sat, app_core::adjust::luma(rgb)));
        let lightness = lightness + change(CurveDomain::Hue, &hue_lum, h);
        let expected = shift_colour(rgb, turn, saturation, lightness);
        assert_close(graded(colour, &instance), expected, &format!("{colour:?}"));
    }
}

/// Twenty different curves in one frame (more than the runner keeps) each draw their own table.
#[test]
fn many_curved_clips_in_one_frame_keep_their_own_curves() {
    let _serial = serial();
    let level = |i: usize| i as f32 / 20.0;
    let clip = |i: usize| {
        let mut clip = color_clip(Time::ZERO, ms(1000), Rgba8::rgb(0x80, 0x80, 0x80));
        clip.effects = vec![effect(
            "adjust",
            &[(
                "curveMaster",
                curve_param(&[(0.0, level(i)), (1.0, level(i))]),
            )],
        )];
        clip.renew_effect_ids();
        let visual = clip.visual.as_mut().unwrap();
        visual.scale.value = Vec2 { x: 0.05, y: 1.0 };
        visual.position.value.x = (i as f32 + 0.5) / 20.0 - 0.5;
        clip
    };
    let tracks = (1..20).map(|i| (vec![clip(i)], false)).collect();
    let picture = render_c(&project((200, 20), Vec::new(), vec![clip(0)], tracks), 0);
    for i in 0..20 {
        let x = i as u32 * 10 + 5;
        assert_close(
            {
                let p = picture.pixel(x, 10);
                [p[0], p[1], p[2]].map(f32::from)
            },
            [level(i); 3],
            &format!("clip {i}"),
        );
    }
}
