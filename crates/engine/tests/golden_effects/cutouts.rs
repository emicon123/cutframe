//! Golden frames of cutouts and of the effects that follow the person (task 0930, design
//! `local-cutout.md` §10), with synthetic mattes. References live in `tests/golden/cutout/`.

use app_core::ClipId;
use app_core::command::{CombineClips, Command};
use app_core::effects::{EffectInstance, EffectInstanceId, EffectRef, EffectSettings, ParamValue};
use engine::media::mattes::MatteStore;
use engine::render::RenderError;
use std::time::Duration;
use uuid::Uuid;

use super::effects::{bundled, max_diff, preview_with};
use super::*;

fn instance(effect: &str, n: u128, params: &[(&str, ParamValue)]) -> EffectInstance {
    let params = params.iter();
    EffectInstance::new(
        EffectInstanceId(Uuid::from_u128(
            0x0193_0000_0000_7000_8000_0000_0930_0000 | n,
        )),
        EffectRef {
            id: effect.parse().unwrap(),
            version: 1,
        },
        &EffectSettings {
            params: params
                .map(|(id, value)| ((*id).to_owned(), value.clone()))
                .collect(),
            mix: Some(1.0),
            lut: None,
        },
    )
}

/// The testsrc2 video with `effects` over a blue canvas.
fn clip(video: &MediaAsset, effects: Vec<EffectInstance>) -> Clip {
    let mut clip = with_visual(media_clip(video, Time::ZERO, ms(1000), Time::ZERO), |v| {
        v.fit = FitMode::Fill;
    });
    clip.id = ClipId(Uuid::from_u128(0x0930));
    clip.effects = effects;
    clip
}

fn over_blue(media: Vec<MediaAsset>, main: Vec<Clip>) -> Project {
    let mut project = project(WIDE, media, main, Vec::new());
    project.background = CanvasBackground::Color {
        color: Rgba8::rgb(0x20, 0x40, 0xc0),
    };
    project
}

fn scene(effects: Vec<EffectInstance>) -> Project {
    let video = asset("h264-aac.mp4");
    let clip = clip(&video, effects);
    over_blue(vec![video], vec![clip])
}

fn render_m(project: &Project, n: i64, mattes: MatteStore) -> Picture {
    let size = (project.settings.width, project.settings.height);
    let mut renderer = renderer(scene_gpu(), FailedMedia::Error);
    renderer.set_catalog(bundled());
    renderer.set_mattes(mattes);
    Picture::new(size, render_with(&mut renderer, project, n, size))
}

fn golden_m(name: &str, project: &Project) -> Picture {
    let picture = render_m(project, 10, mattes::store(project, &bundled(), &[]));
    check(&format!("cutout/{name}"), &picture);
    picture
}

/// Where the figure is at frame 10, outside it, and the canvas colour.
const INSIDE: (u32, u32) = (56, 50);
const OUTSIDE: (u32, u32) = (10, 20);

fn is_blue([r, g, b, _]: [u8; 4]) -> bool {
    r.abs_diff(0x20) < 4 && g.abs_diff(0x40) < 4 && b.abs_diff(0xc0) < 4
}

#[test]
fn a_cutout_keeps_the_figure() {
    let _serial = serial();
    let plain = render_m(&scene(Vec::new()), 10, MatteStore::default());
    let cut = golden_m("cutout", &scene(vec![instance("cutout", 1, &[])]));
    assert!(is_blue(cut.pixel(OUTSIDE.0, OUTSIDE.1)));
    assert_eq!(
        cut.pixel(INSIDE.0, INSIDE.1),
        plain.pixel(INSIDE.0, INSIDE.1),
        "untouched inside"
    );
    let inverted = golden_m(
        "cutout-invert",
        &scene(vec![instance(
            "cutout",
            1,
            &[("invert", ParamValue::Bool(true))],
        )]),
    );
    assert!(is_blue(inverted.pixel(INSIDE.0, INSIDE.1)));
    assert_eq!(
        inverted.pixel(OUTSIDE.0, OUTSIDE.1),
        plain.pixel(OUTSIDE.0, OUTSIDE.1)
    );
}

#[test]
fn feather_softens_and_the_edge_moves_both_ways() {
    let _serial = serial();
    let with = |name: &str, shift: f32| {
        let params = [
            ("feather", ParamValue::Number(0.04)),
            ("shift", ParamValue::Number(shift)),
        ];
        golden_m(name, &scene(vec![instance("cutout", 1, &params)]))
    };
    let kept = |picture: &Picture| {
        let all = (0..WIDE.1).flat_map(|y| (0..WIDE.0).map(move |x| (x, y)));
        all.filter(|&(x, y)| !is_blue(picture.pixel(x, y))).count()
    };
    let shrunk = kept(&with("cutout-shrunk", -0.7));
    let soft = kept(&with("cutout-feather", 0.0));
    assert!(shrunk < soft, "{shrunk} {soft}");
    let grown = with("cutout-grown", 0.7);
    // More of the picture shows in the soft edge.
    let blue = |p: &Picture| {
        let all = (0..WIDE.1).flat_map(|y| (0..WIDE.0).map(move |x| (x, y)));
        all.filter(|&(x, y)| is_blue(p.pixel(x, y))).count()
    };
    assert!(blue(&grown) <= WIDE.0 as usize * WIDE.1 as usize - soft);
}

#[test]
fn effects_that_follow_the_person() {
    let _serial = serial();
    let plain = render_m(&scene(Vec::new()), 10, MatteStore::default());
    for effect in ["person-outline", "person-glow", "person-trail"] {
        // Their references are `video-effects/<id>`.
        let project = scene(vec![instance(effect, 1, &[])]);
        let picture = render_m(&project, 10, mattes::store(&project, &bundled(), &[]));
        assert!(max_diff(&plain, &picture) > 20, "{effect} is visible");
        assert_eq!(
            picture.pixel(INSIDE.0, INSIDE.1),
            plain.pixel(INSIDE.0, INSIDE.1),
            "{effect} is behind the figure"
        );
    }
}

/// The outline is drawn after the cutout, over the transparent part.
#[test]
fn a_cut_out_figure_with_an_outline() {
    let _serial = serial();
    let params = [("width", ParamValue::Number(0.03))];
    let picture = golden_m(
        "cutout-outline",
        &scene(vec![
            instance("cutout", 1, &[]),
            instance("person-outline", 2, &params),
        ]),
    );
    assert!(is_blue(picture.pixel(OUTSIDE.0, OUTSIDE.1)));
    let white = |x| picture.pixel(x, 50)[..3].iter().all(|c| *c > 200);
    assert!((0..WIDE.0).any(white), "a white line beside the figure");
}

/// The matte belongs to the source picture: what moves the picture moves it too.
#[test]
fn the_matte_follows_the_picture() {
    let _serial = serial();
    let video = asset("h264-aac.mp4");
    let moved = with_visual(clip(&video, vec![instance("cutout", 1, &[])]), |v| {
        v.crop.value = CropInsets {
            left: 0.2,
            top: 0.1,
            right: 0.1,
            bottom: 0.2,
        };
        v.rotation.value = 20.0;
        v.flip = Flip {
            horizontal: true,
            vertical: false,
        };
    });
    let mut plain = moved.clone();
    plain.effects.clear();
    let cut = golden_m("cutout-moved", &over_blue(vec![video.clone()], vec![moved]));
    let whole = render_m(
        &over_blue(vec![video], vec![plain]),
        10,
        MatteStore::default(),
    );
    let all = (0..WIDE.1).flat_map(|y| (0..WIDE.0).map(move |x| (x, y)));
    let same = all.filter(|&(x, y)| {
        let (a, b) = (cut.pixel(x, y), whole.pixel(x, y));
        !is_blue(a) && a == b
    });
    assert!(same.count() > 500, "the figure is the picture's own");
}

#[test]
fn a_photo_is_cut_out() {
    let _serial = serial();
    let photo = asset("image.png");
    let clip = clip(&photo, vec![instance("cutout", 1, &[])]);
    let project = over_blue(vec![photo], vec![clip]);
    golden_m("cutout-photo", &project);
}

#[test]
fn a_transition_mixes_two_cutouts_and_a_compound_holds_one() {
    let _serial = serial();
    let video = asset("h264-aac.mp4");
    let mut left = clip(&video, vec![instance("cutout", 1, &[])]);
    left.duration = ms(400);
    left.transition = Some(app_core::Transition {
        effect: EffectRef {
            id: "cross-dissolve".parse().unwrap(),
            version: 1,
        },
        duration: ms(300),
        params: Default::default(),
    });
    let mut right = clip(&video, vec![instance("person-outline", 2, &[])]);
    right.id = ClipId(Uuid::from_u128(0x0931));
    right.start = ms(400);
    right.duration = ms(400);
    right.source = ClipSource::media_at(video.id, ms(400));
    let ids = vec![left.id, right.id];
    let mut project = over_blue(vec![video], vec![left, right]);
    let mixed = golden_m("transition", &project);

    CombineClips::new(ids.clone(), "Compound")
        .apply(&mut project)
        .unwrap();
    let mattes = mattes::store(&project, &bundled(), &[]);
    let inside = render_m(&project, 10, mattes);
    assert!(max_diff(&mixed, &inside) <= 2, "the same inside a compound");
    let missing = try_render(&project, FailedMedia::Error);
    let Err(RenderError::MatteMissing(clip)) = missing else {
        panic!("{missing:?}");
    };
    assert!(ids.contains(&clip), "names the clip, not the compound");
}

fn try_render(project: &Project, failed: FailedMedia) -> Result<Picture, RenderError> {
    let mut renderer = renderer(scene_gpu(), failed);
    renderer.set_catalog(bundled());
    match renderer.render_frame(project, 10, WIDE, OutputFormat::Rgba8)? {
        RenderedFrame::Rgba8(rgba) => Ok(Picture::new(WIDE, rgba.to_vec())),
        other => panic!("{other:?}"),
    }
}

#[test]
fn without_a_matte_an_export_fails_and_a_picture_is_drawn_whole() {
    let _serial = serial();
    let plain = render_m(&scene(Vec::new()), 10, MatteStore::default());
    for effect in ["cutout", "person-outline", "person-glow", "person-trail"] {
        let project = scene(vec![instance(effect, 1, &[])]);
        let clip = ClipId(Uuid::from_u128(0x0930));
        assert_eq!(
            try_render(&project, FailedMedia::Error).err(),
            Some(RenderError::MatteMissing(clip))
        );
        let whole = try_render(&project, FailedMedia::Placeholder).unwrap();
        assert_eq!(whole.rgba, plain.rgba, "{effect}");
    }
}

/// No silhouettes of the scene before a cut.
#[test]
fn a_trail_stops_at_a_cut() {
    let _serial = serial();
    let trail = scene(vec![instance("person-trail", 1, &[])]);
    let plain = render_m(&scene(Vec::new()), 10, MatteStore::default());
    let whole = render_m(&trail, 10, mattes::store(&trail, &bundled(), &[]));
    assert!(max_diff(&plain, &whole) > 20);
    // Frame 10 is the first of its scene.
    let frame = Time::from_frames(10, FrameRate::FPS_30);
    let cut = render_m(&trail, 10, mattes::store(&trail, &bundled(), &[frame]));
    assert!(max_diff(&plain, &cut) <= 1);
}

#[test]
fn the_preview_matches_the_export_and_waits_for_nothing_that_is_missing() {
    let _serial = serial();
    let project = scene(vec![
        instance("cutout", 1, &[]),
        instance("person-trail", 2, &[]),
    ]);
    let mattes = MatteStore::default();
    let preview = preview_with(project.clone(), &Default::default(), &mattes);
    let settled = |expected: &Picture| {
        let mut last = None;
        for _ in 0..200 {
            let frame = preview
                .render_frame(WIDE.0, WIDE.1, Duration::from_secs(60))
                .expect("a preview frame");
            let frame = Picture::new((frame.width, frame.height), frame.rgba);
            if max_diff(&frame, expected) <= 1 {
                return frame;
            }
            last = Some(frame);
            std::thread::sleep(Duration::from_millis(50));
        }
        last.unwrap()
    };
    let whole = render_m(&scene(Vec::new()), 0, MatteStore::default());
    assert!(max_diff(&settled(&whole), &whole) <= 1, "whole at first");
    // The job delivers a chunk: the same preview draws the cutout.
    let made = mattes::store(&project, &bundled(), &[]);
    let main = project.main_index().unwrap();
    let clip = &project.tracks[main].clips[0];
    let need = engine::media::mattes::needed(&project, clip, &bundled()).unwrap();
    let chunk = mattes::walk(need.chunks.start, need.step, &[]);
    mattes.insert(need.key, need.step, chunk.into());
    let export = render_m(&project, 0, made);
    assert!(max_diff(&whole, &export) > 20);
    assert!(max_diff(&settled(&export), &export) <= 1);
}
