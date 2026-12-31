//! Golden frames of the video effects library (task 0570, F2.38-F2.43). Every listed `effect`
//! package of the repository's `effects/` folder gets a reference at its defaults, found by
//! reading the catalogue, so adding a package needs no Rust change: its first run writes the
//! reference with `CUTFRAME_UPDATE_GOLDEN=1`. References live in `tests/golden/video-effects/`.

use app_core::ClipId;
use app_core::effects::{
    EffectInstance, EffectInstanceId, EffectKind, EffectRef, EffectSettings, ParamValue,
};
use engine::render::LutStore;
use uuid::Uuid;

use super::effects::{bundled, max_diff};
use super::*;

/// An instance of a bundled package with an id from `n` and any kind of parameter value.
fn instance(effect: &str, n: u128, params: &[(&str, ParamValue)]) -> EffectInstance {
    EffectInstance::new(
        EffectInstanceId(Uuid::from_u128(
            0x0193_0000_0000_7000_8000_0000_0000_0000 | n,
        )),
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

/// The `WIDE` testsrc2 video filling the canvas with `effects`, a fixed clip id.
fn scene(effects: Vec<EffectInstance>) -> Project {
    let video = asset("h264-aac.mp4");
    let mut clip = with_visual(media_clip(&video, Time::ZERO, ms(1000), Time::ZERO), |v| {
        v.fit = FitMode::Fill;
    });
    clip.id = ClipId(Uuid::from_u128(0x0570));
    clip.effects = effects;
    project(WIDE, vec![video], vec![clip], Vec::new())
}

fn render_v(project: &Project, n: i64) -> Picture {
    let size = (project.settings.width, project.settings.height);
    let mut renderer = renderer(scene_gpu(), FailedMedia::Placeholder);
    renderer.set_catalog(bundled());
    renderer.set_luts(LutStore::default());
    renderer.set_mattes(mattes::store(project, &bundled(), &[]));
    Picture::new(size, render_with(&mut renderer, project, n, size))
}

fn golden_v(name: &str, project: &Project) -> Picture {
    let picture = render_v(project, 10);
    check(&format!("video-effects/{name}"), &picture);
    picture
}

/// The listed effect packages (not `mask`, `chroma-key` and other hidden helpers; those that read faces
/// are in `faces.rs`).
fn library_effects() -> Vec<String> {
    bundled()
        .packages()
        .filter(|p| p.manifest.kind == EffectKind::Effect && !p.manifest.hidden)
        .filter(|p| !p.manifest.faces)
        .map(|p| p.manifest.id.as_str().to_owned())
        .collect()
}

#[test]
fn at_least_fifteen_effects_ship_as_data() {
    let effects = library_effects();
    assert!(effects.len() >= 15, "{effects:?}");
}

#[test]
fn every_effect_at_its_defaults() {
    let _serial = serial();
    let plain = render_v(&scene(Vec::new()), 10);
    for effect in library_effects() {
        let picture = golden_v(&effect, &scene(vec![instance(&effect, 1, &[])]));
        assert!(
            max_diff(&plain, &picture) > 4,
            "{effect} changes the picture at its defaults"
        );
    }
}

#[test]
fn time_driven_effects_move_between_frames() {
    let _serial = serial();
    for effect in ["shake", "zoom-pulse", "digital-glitch", "vhs", "film-grain"] {
        let project = scene(vec![instance(effect, 1, &[])]);
        assert!(
            max_diff(&render_v(&project, 3), &render_v(&project, 10)) > 4,
            "{effect} changes over time"
        );
    }
}

#[test]
fn a_stack_runs_in_order() {
    let _serial = serial();
    let pixelate = || instance("pixelate", 1, &[]);
    let kaleidoscope = || instance("kaleidoscope", 2, &[]);
    let first = golden_v(
        "stack-pixelate-kaleidoscope",
        &scene(vec![pixelate(), kaleidoscope()]),
    );
    let second = render_v(&scene(vec![kaleidoscope(), pixelate()]), 10);
    assert!(max_diff(&first, &second) > 4, "the order matters");
    let mut off = kaleidoscope();
    off.enabled = false;
    assert_eq!(
        render_v(&scene(vec![pixelate(), off]), 10).rgba,
        render_v(&scene(vec![pixelate()]), 10).rgba,
        "a disabled effect is skipped"
    );
}

#[test]
fn a_region_is_blurred_or_pixelated_and_the_rest_is_untouched() {
    let _serial = serial();
    let plain = render_v(&scene(Vec::new()), 10);
    let region = |mode: &str, invert: bool| {
        scene(vec![instance(
            "privacy-blur",
            1,
            &[
                ("mode", ParamValue::Choice(mode.into())),
                ("shape", ParamValue::Choice("rectangle".into())),
                ("center", ParamValue::Point(Vec2 { x: 0.25, y: 0.5 })),
                ("width", ParamValue::Number(0.3)),
                ("height", ParamValue::Number(0.5)),
                ("strength", ParamValue::Number(0.08)),
                ("feather", ParamValue::Number(0.0)),
                ("invert", ParamValue::Bool(invert)),
            ],
        )])
    };
    for (name, project) in [
        ("privacy-mosaic", region("mosaic", false)),
        ("privacy-blur-rectangle", region("blur", false)),
        ("privacy-blur-outside", region("blur", true)),
    ] {
        let picture = golden_v(name, &project);
        let inverted = name.ends_with("outside");
        // Far right of the picture: outside the rectangle.
        let mut outside = (110u32..126).flat_map(|x| (4..68).map(move |y| (x, y)));
        let changed = outside.any(|(x, y)| picture.pixel(x, y) != plain.pixel(x, y));
        assert_eq!(changed, inverted, "{name}: outside the region");
        assert!(max_diff(&plain, &picture) > 4, "{name}: the region changes");
    }
}

/// What `AddFaceBlurs` produces (F3.39, design `face-tracking.md` §9): a `privacy-blur` whose
/// centre is keyframed (linear) and whose intensity holds 1 and then 0. The blurred ellipse moves
/// from the left to the right half, and the hold key hides it.
#[test]
fn a_keyframed_region_follows_its_centre() {
    use app_core::{Easing, Keyframe};
    let _serial = serial();
    let frame = |n: i64| Time::from_frames(n, FrameRate::FPS_30);
    let mut blur = instance(
        "privacy-blur",
        1,
        &[
            ("width", ParamValue::Number(0.3)),
            ("height", ParamValue::Number(0.5)),
            ("strength", ParamValue::Number(0.08)),
        ],
    );
    let point = |x: f32| ParamValue::Point(Vec2 { x, y: 0.5 });
    blur.params.insert(
        "center".into(),
        Animated {
            value: point(0.25),
            keyframes: vec![
                Keyframe {
                    time: frame(0),
                    value: point(0.25),
                    easing: Easing::Linear,
                },
                Keyframe {
                    time: frame(20),
                    value: point(0.75),
                    easing: Easing::Linear,
                },
            ],
        },
    );
    blur.mix = Animated {
        value: 1.0,
        keyframes: vec![
            Keyframe {
                time: frame(0),
                value: 1.0,
                easing: Easing::Hold,
            },
            Keyframe {
                time: frame(25),
                value: 0.0,
                easing: Easing::Hold,
            },
        ],
    };
    let project = scene(vec![blur]);
    let start = render_v(&project, 0);
    check("video-effects/privacy-blur-keyframed-start", &start);
    let end = render_v(&project, 20);
    check("video-effects/privacy-blur-keyframed-end", &end);
    let plain_start = render_v(&scene(Vec::new()), 0);
    let plain_end = render_v(&scene(Vec::new()), 20);
    // Columns well inside the left (x 16..32) and right (x 96..112) halves of the 128 px canvas.
    let differs = |a: &Picture, b: &Picture, xs: std::ops::Range<u32>| {
        xs.flat_map(|x| (30..42).map(move |y| (x, y)))
            .any(|(x, y)| a.pixel(x, y) != b.pixel(x, y))
    };
    assert!(
        differs(&start, &plain_start, 16..32),
        "blurred on the left first"
    );
    assert!(
        !differs(&start, &plain_start, 96..112),
        "not yet on the right"
    );
    assert!(differs(&end, &plain_end, 96..112), "then on the right");
    assert!(
        !differs(&end, &plain_end, 16..32),
        "and no longer on the left"
    );
    assert_eq!(
        render_v(&project, 26).rgba,
        render_v(&scene(Vec::new()), 26).rgba
    );
}

#[test]
fn an_effect_segment_affects_the_tracks_below() {
    let _serial = serial();
    let mut project = scene(Vec::new());
    let mut segment = Clip::adjustment("Effect", Time::ZERO, ms(500));
    segment.id = ClipId(Uuid::from_u128(0x0571));
    segment.effects = vec![instance("mirror", 3, &[])];
    let mut track = Track::new(TrackKind::Adjustment, "Effects");
    track.clips = vec![segment];
    project.tracks.insert(0, track);
    project.validate().expect("valid");
    let inside = golden_v("effect-segment-mirror", &project);
    let plain = render_v(&scene(Vec::new()), 10);
    assert!(
        max_diff(&inside, &plain) > 4,
        "the segment mirrors the video below"
    );
    let mut after = project.clone();
    after.tracks[0].clips.clear();
    assert_eq!(render_v(&project, 20).rgba, render_v(&after, 20).rgba);
}
