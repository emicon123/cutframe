//! Compound clips (task 0640, design `compound-group-speed-curves.md` §4.6): combining changes no
//! picture at 1x, the preview and the export draw compounds the same, a compound that plays at
//! another speed or backwards shows the intended frames, and golden frames of what is new
//! (effects, a mask and a transition on a whole compound, blend modes over nothing).

use std::time::Duration;

use app_core::effects::{EffectInstance, EffectInstanceId, EffectRef, EffectSettings, ParamValue};
use app_core::props::BlendMode;
use app_core::{
    ClipFields, ClipId, Document, SpeedCurveChoice, SpeedCurvePreset, Transition,
    command::{CombineClips, Command, SetClipReverse, SetClipSpeed, SetSpeedCurve},
};
use engine::render::LutStore;
use uuid::Uuid;

use super::effects::{bundled, max_diff, offline_on, preview_of};
use super::*;

fn edited(project: Project, command: impl Command + 'static) -> Project {
    let mut document = Document::new(project);
    document.execute(Box::new(command)).expect("the edit");
    (*document.root_snapshot()).clone()
}

/// `project` with `clips` combined, and the compound's id.
fn combined(project: &Project, clips: Vec<ClipId>) -> (Project, ClipId) {
    let command = CombineClips::new(clips, "Compound");
    let id = command.clip_id();
    (edited(project.clone(), command), id)
}

fn ids(project: &Project) -> Vec<ClipId> {
    project.timeline().clips().map(|clip| clip.id).collect()
}

fn clip_mut(project: &mut Project, id: ClipId) -> &mut Clip {
    project
        .tracks
        .iter_mut()
        .flat_map(|track| &mut track.clips)
        .find(|clip| clip.id == id)
        .expect("the clip")
}

pub(super) fn effect(id: &str, params: &[(&str, ParamValue)]) -> EffectInstance {
    EffectInstance::new(
        EffectInstanceId(Uuid::from_u128(0x0640)),
        EffectRef {
            id: id.parse().unwrap(),
            version: 1,
        },
        &EffectSettings {
            params: params
                .iter()
                .map(|(id, value)| ((*id).to_owned(), value.clone()))
                .collect(),
            mix: None,
            lut: None,
        },
    )
}

fn dissolve() -> Transition {
    Transition {
        effect: EffectRef {
            id: "cross-dissolve".parse().unwrap(),
            version: 1,
        },
        duration: Time::from_frames(20, FrameRate::FPS_30),
        params: Default::default(),
    }
}

fn catalog_renderer() -> OfflineRenderer {
    let mut renderer = renderer(scene_gpu(), FailedMedia::Error);
    renderer.set_catalog(bundled());
    renderer
}

fn picture(renderer: &mut OfflineRenderer, project: &Project, n: i64) -> Picture {
    let size = (project.settings.width, project.settings.height);
    Picture::new(size, render_with(renderer, project, n, size))
}

/// Two videos with a dissolve between them (frames 20..40; the first fitted, so the background
/// shows), a half transparent shape in the corner, a title with a shadow over the empty part and
/// an adjusted first clip.
fn busy_scene() -> Project {
    let numbered = asset("numbered-gop.mp4");
    let testsrc = asset("h264-aac.mp4");
    let mut left = media_clip(&numbered, Time::ZERO, ms(1000), Time::ZERO);
    left.transition = Some(dissolve());
    left.effects = vec![effect("adjust", &[("exposure", ParamValue::Number(0.3))])];
    let right = media_clip(&testsrc, ms(1000), ms(500), ms(500));
    let shape = with_visual(
        Clip::from(ClipFields {
            duration: ms(1500),
            ..shape_clip(ShapeKind::Ellipse, ShapeStyle::default()).into()
        }),
        |v| {
            v.opacity.value = 0.5;
            v.position.value = Vec2 { x: 0.3, y: 0.2 };
            v.scale.value = Vec2 { x: 0.4, y: 0.4 };
        },
    );
    let mut project = project(
        WIDE,
        vec![numbered, testsrc],
        vec![left, right],
        vec![(vec![shape], false)],
    );
    let mut text = Track::new(TrackKind::Text, "Text");
    text.clips = vec![with_visual(
        Clip::text("Title", ms(200), ms(1100), "Combine"),
        |v| v.position.value = Vec2 { x: -0.2, y: -0.2 },
    )];
    project.tracks.insert(0, text);
    project.validate().expect("valid");
    project
}

#[test]
fn combining_changes_no_picture_at_1x() {
    let _serial = serial();
    let plain = busy_scene();
    let (once, compound) = combined(&plain, ids(&plain));
    assert_eq!(ids(&once), [compound], "one clip is left");
    // Twice: the videos and the shape first, then that compound with the title.
    let title = plain.tracks[0].clips[0].id;
    let rest = ids(&plain).into_iter().filter(|id| *id != title).collect();
    let (inner, _) = combined(&plain, rest);
    let (twice, _) = combined(&inner, ids(&inner));
    let mut renderers = [catalog_renderer(), catalog_renderer(), catalog_renderer()];
    for n in [0, 5, 19, 20, 25, 30, 39, 40, 44] {
        let expected = picture(&mut renderers[0], &plain, n);
        for (project, renderer, what) in [(&once, 1, "one"), (&twice, 2, "nested")] {
            let actual = picture(&mut renderers[renderer], project, n);
            let diff = max_diff(&expected, &actual);
            assert!(diff <= 1, "{what}, frame {n}: {diff}/255");
        }
    }
}

/// The frames of the source that a compound of the whole numbered clip shows.
fn shown(project: &Project, frames: impl Iterator<Item = i64>) -> Vec<i64> {
    let mut renderer = catalog_renderer();
    frames
        .map(|n| i64::from(shown_frame(&picture(&mut renderer, project, n))))
        .collect()
}

#[test]
fn compounds_at_other_speeds_and_backwards_show_the_mapped_frames() {
    let _serial = serial();
    let video = asset("numbered-gop.mp4");
    let clip = media_clip(&video, Time::ZERO, ms(2000), Time::ZERO);
    let plain = numbered_project(vec![clip], video);
    let (project, id) = combined(&plain, ids(&plain));
    let frame = FrameRate::FPS_30.frame_duration();

    let reversed = edited(project.clone(), SetClipReverse::new(vec![id], true));
    let backwards: Vec<i64> = (0..60).rev().collect();
    assert_eq!(shown(&reversed, 0..60), backwards);

    let fast = edited(
        project.clone(),
        SetClipSpeed::new(vec![id], Speed::new(200).unwrap()),
    );
    let doubled: Vec<i64> = (0..30).map(|n| 2 * n).collect();
    assert_eq!(
        shown(&fast, 0..30),
        doubled,
        "the frame at each frame's start"
    );

    // Trimmed: the first half second gone.
    let mut trimmed = project.clone();
    let clip = clip_mut(&mut trimmed, id);
    clip.duration = ms(1500);
    if let ClipSource::Compound { source_in, .. } = &mut clip.source {
        *source_in = ms(500);
    }
    assert_eq!(shown(&trimmed, 0..3), [15, 16, 17]);

    let choice = SpeedCurveChoice::Preset {
        preset: SpeedCurvePreset::Hero,
    };
    let curved = edited(project, SetSpeedCurve::new(vec![id], &choice).unwrap());
    let compound = curved.clip(id).unwrap().1.clone();
    let count = compound.duration.to_frames(FrameRate::FPS_30);
    // The nested clip starts at 0 at 1x and samples its frame's centre.
    let expected: Vec<i64> = (0..count)
        .map(|n| {
            let nested = compound
                .nested_frame_time(Time::from_frames(n, FrameRate::FPS_30), frame)
                .unwrap();
            (nested + Time(frame.flicks() / 2)).to_frames(FrameRate::FPS_30)
        })
        .collect();
    assert!(expected.windows(2).all(|w| w[0] <= w[1]), "{expected:?}");
    assert_eq!(shown(&curved, 0..count), expected);
}

/// The busy scene combined, with looks on the compound itself.
fn looks_scene() -> Project {
    let plain = busy_scene();
    let (mut project, id) = combined(&plain, ids(&plain));
    let clip = clip_mut(&mut project, id);
    clip.effects = vec![effect("mono-noir", &[])];
    clip.effects[0].id = EffectInstanceId(Uuid::from_u128(0x0641));
    project
}

#[test]
fn the_preview_draws_compounds_like_the_export_also_in_before_and_after() {
    let _serial = serial();
    let luts = LutStore::default();
    let project = looks_scene();
    let mut bare = project.clone();
    for clip in bare.tracks.iter_mut().flat_map(|track| &mut track.clips) {
        clip.effects.clear();
        if let ClipSource::Compound { timeline, .. } = &mut clip.source {
            for clip in timeline.tracks.iter_mut().flat_map(|t| &mut t.clips) {
                clip.effects.clear();
            }
        }
    }
    let preview = preview_of(project.clone(), &luts);
    let gpu = preview.gpu().expect("the preview's device");
    let after = offline_on(Arc::clone(&gpu), &project, &luts);
    let before = offline_on(gpu, &bare, &luts);
    assert!(max_diff(&before, &after) > 8, "the looks show");
    let settled = |expected: &dyn Fn(&Picture) -> bool| {
        for _ in 0..200 {
            let frame = preview
                .render_frame(WIDE.0, WIDE.1, Duration::from_secs(60))
                .expect("a preview frame");
            let picture = Picture::new((frame.width, frame.height), frame.rgba);
            if expected(&picture) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    };
    assert!(settled(&|p| max_diff(p, &after) <= 1), "preview = export");
    preview.set_compare(true);
    let half = WIDE.0 / 2;
    let split = |p: &Picture| {
        (0..WIDE.1).all(|y| {
            (0..WIDE.0)
                .filter(|x| !(half - 1..=half).contains(x))
                .all(|x| {
                    let side = if x < half { &before } else { &after };
                    p.pixel(x, y)
                        .iter()
                        .zip(side.pixel(x, y))
                        .all(|(a, b)| a.abs_diff(b) <= 1)
                })
        })
    };
    assert!(settled(&split), "before left, after right");
    preview.set_compare(false);
    assert!(settled(&|p| max_diff(p, &after) <= 1), "and back");
}

#[test]
fn looks_and_transitions_apply_to_the_whole_compound() {
    let _serial = serial();
    let plain = busy_scene();
    let (mut project, id) = combined(&plain, ids(&plain));
    let testsrc = project.media[1].clone();
    let clip = clip_mut(&mut project, id);
    clip.effects = vec![
        effect("mono-noir", &[]),
        effect("mask", &[("shape", ParamValue::Choice("ellipse".into()))]),
    ];
    // Different ids than the effect inside.
    clip.effects[0].id = EffectInstanceId(Uuid::from_u128(0x0641));
    clip.effects[1].id = EffectInstanceId(Uuid::from_u128(0x0642));
    clip.transition = Some(dissolve());
    let next = media_clip(&testsrc, ms(1500), ms(500), ms(500));
    let main = project.main_index().unwrap();
    project.tracks[main].clips.push(next);
    project.validate().expect("valid");
    let mut renderer = catalog_renderer();
    for (name, n) in [("looks", 10), ("transition", 45)] {
        check(
            &format!("compounds/{name}"),
            &picture(&mut renderer, &project, n),
        );
    }
}

/// A blend mode inside a compound sees only what is inside it: over nothing it is plain "over".
#[test]
fn blending_inside_a_compound_ignores_the_picture_below_it() {
    let _serial = serial();
    let below = color_clip(Time::ZERO, ms(1000), Rgba8::rgb(0xc0, 0x40, 0x20));
    let square = |x: f32, color, blend| {
        with_visual(color_clip(Time::ZERO, ms(1000), color), |v| {
            v.scale.value = Vec2 { x: 0.4, y: 0.6 };
            v.position.value = Vec2 { x, y: 0.0 };
            v.blend = blend;
        })
    };
    let blue = Rgba8::rgb(0x20, 0x60, 0xe0);
    let grey = Rgba8::rgb(0x80, 0x80, 0x80);
    let plain = project(
        WIDE,
        Vec::new(),
        vec![below],
        vec![
            (vec![square(-0.1, blue, BlendMode::Normal)], false),
            (vec![square(0.1, grey, BlendMode::Multiply)], false),
        ],
    );
    let overlays = vec![plain.tracks[0].clips[0].id, plain.tracks[1].clips[0].id];
    let (inside, _) = combined(&plain, overlays);
    let picture = golden("compounds/blend-inside", &inside, 0);
    let expected = golden("compounds/blend-outside", &plain, 0);
    // Where the squares overlap both multiply blue; right of the blue one only the plain project
    // multiplies the clip below.
    let (overlap, alone) = ((64, 36), (92, 36));
    assert_eq!(
        picture.pixel(overlap.0, overlap.1),
        expected.pixel(overlap.0, overlap.1)
    );
    assert_eq!(picture.pixel(alone.0, alone.1), [0x80, 0x80, 0x80, 255]);
    assert_ne!(expected.pixel(alone.0, alone.1), [0x80, 0x80, 0x80, 255]);
}
