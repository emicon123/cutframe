//! Golden frames of transitions (task 0550, design `effects.md` §11), through the offline path on
//! WARP like every other scene of `golden.rs`, with the repository's packages. References live in
//! `tests/golden/effects/`.
//!
//! The scene: `numbered-gop.mp4` (2 s, frame n shows n as bars) on the main track for the first
//! second, then the `testsrc2` clip `h264-aac.mp4` (1 s) for half a second, both filling a [`WIDE`]
//! canvas, with a 20-frame transition on the cut at frame 30: its window is frames 20..40, so
//! frames 25, 30 and 35 are progress 0.25, 0.5 and 0.75.
//!
//! "With handles" the left clip plays source 0..1 s (1 s of media after it) and the right one
//! 0.5..1 s (0.5 s before it). "Without handles" the left clip plays the last second of its
//! media and the right one starts at 0: each side holds its edge frame for its half of the window
//! (design §4.5), which the scenes check exactly against renders of the clips alone.

use std::time::Duration;

use app_core::effects::{EffectRef, ParamValue};
use app_core::{ClipFields, ClipId, Transition};
use engine::render::LutStore;
use uuid::Uuid;

use super::effects::{bundled, max_diff, preview_of};
use super::*;

/// Every transition package with its golden frame.
const PACKAGES: &[&str] = &[
    "cross-dissolve",
    "fade-black",
    "fade-white",
    "wipe",
    "slide",
    "push",
    "zoom",
    "blur",
    "spin",
    "glitch",
    "flash",
    "light-leak",
    "page-curl",
    "ink",
    "shape-reveal",
    "whip-pan",
    "pixelize",
    "blinds",
    "barn-door",
    "clock-wipe",
    "mosaic",
    "swirl",
    "ripple",
];

/// A parameter id and its value.
type Param = (&'static str, ParamValue);

/// Project frames of the window.
const WINDOW_FRAMES: i64 = 20;

fn transition(effect: &str, params: &[(&str, ParamValue)]) -> Transition {
    Transition {
        effect: EffectRef {
            id: effect.parse().unwrap(),
            version: 1,
        },
        duration: Time::from_frames(WINDOW_FRAMES, FrameRate::FPS_30),
        params: params
            .iter()
            .map(|(id, value)| ((*id).to_owned(), value.clone()))
            .collect(),
    }
}

/// The scene (module docs) with `transition` on the cut; `handles` or not.
fn scene(transition: Option<Transition>, handles: bool) -> Project {
    let numbered = asset("numbered-gop.mp4");
    let testsrc = asset("h264-aac.mp4");
    let fill = |mut clip: Clip, id: u128| {
        clip.id = ClipId(Uuid::from_u128(id));
        with_visual(clip, |v| v.fit = FitMode::Fill)
    };
    let (left_in, right_in) = if handles {
        (Time::ZERO, ms(500))
    } else {
        (ms(1000), Time::ZERO)
    };
    let mut left = fill(media_clip(&numbered, Time::ZERO, ms(1000), left_in), 0x0550);
    left.transition = transition;
    let right = fill(media_clip(&testsrc, ms(1000), ms(500), right_in), 0x0551);
    project(WIDE, vec![numbered, testsrc], vec![left, right], Vec::new())
}

/// `project` with only clip `index` of its main track, moved to an overlay track (the main track
/// stays contiguous from 0) without its transition.
fn alone(project: &Project, index: usize) -> Project {
    let mut project = project.clone();
    let main = project.main_index().unwrap();
    let clip = project.tracks[main].clips.remove(index);
    project.tracks[main].clips.clear();
    let mut track = Track::new(TrackKind::Video, "Alone");
    track.clips = vec![Clip::from(ClipFields {
        transition: None,
        ..clip.into()
    })];
    project.tracks.insert(0, track);
    project.validate().expect("valid");
    project
}

/// Renders frame `n` of `project` on WARP with the bundled catalogue.
fn render_n(project: &Project, n: i64) -> Picture {
    let size = (project.settings.width, project.settings.height);
    let mut renderer = renderer(scene_gpu(), FailedMedia::Placeholder);
    renderer.set_catalog(bundled());
    Picture::new(size, render_with(&mut renderer, project, n, size))
}

/// Checks that `actual` is the per-pixel mix of `a` and `b` at `progress`, within 1/255.
fn assert_mix(actual: &Picture, a: &Picture, b: &Picture, progress: f32, what: &str) {
    for (i, ((x, y), m)) in a.rgba.iter().zip(&b.rgba).zip(&actual.rgba).enumerate() {
        let expected = f32::from(*x) + (f32::from(*y) - f32::from(*x)) * progress;
        assert!(
            (f32::from(*m) - expected).abs() <= 1.0,
            "{what}: byte {i}: {m} vs {expected} ({x} -> {y})"
        );
    }
}

#[test]
fn every_transition_package_at_its_defaults() {
    let _serial = serial();
    let plain = render_n(&scene(None, true), 27);
    for id in PACKAGES {
        let picture = render_n(&scene(Some(transition(id, &[])), true), 27);
        check(&format!("effects/transition-{id}"), &picture);
        assert!(
            max_diff(&plain, &picture) > 4,
            "{id} changes the picture of a plain cut"
        );
    }
}

#[test]
fn transition_parameters_change_the_picture() {
    let _serial = serial();
    let choice = |id: &str| ParamValue::Choice(id.into());
    let scenes: &[(&str, &str, &[Param])] = &[
        (
            "wipe",
            "wipe-up-soft",
            &[
                ("direction", choice("up")),
                ("softness", ParamValue::Number(0.3)),
            ],
        ),
        ("push", "push-down", &[("direction", choice("down"))]),
        ("zoom", "zoom-out", &[("mode", choice("out"))]),
        (
            "shape-reveal",
            "shape-reveal-heart",
            &[("shape", choice("heart"))],
        ),
        (
            "shape-reveal",
            "shape-reveal-star",
            &[("shape", choice("star"))],
        ),
        ("whip-pan", "whip-pan-up", &[("direction", choice("up"))]),
        (
            "blinds",
            "blinds-vertical",
            &[("orientation", choice("vertical"))],
        ),
        (
            "barn-door",
            "barn-door-horizontal",
            &[("orientation", choice("horizontal"))],
        ),
        (
            "clock-wipe",
            "clock-wipe-counterclockwise",
            &[("direction", choice("counterclockwise"))],
        ),
        (
            "pixelize",
            "pixelize-large",
            &[("size", ParamValue::Number(0.2))],
        ),
        (
            "fade-black",
            "fade-black-red",
            &[("color", ParamValue::Color(Rgba8::rgb(200, 20, 20)))],
        ),
    ];
    for (id, name, params) in scenes {
        let defaults = render_n(&scene(Some(transition(id, &[])), true), 27);
        let picture = render_n(&scene(Some(transition(id, params)), true), 27);
        check(&format!("effects/transition-{name}"), &picture);
        assert!(
            max_diff(&defaults, &picture) > 4,
            "{name} differs from the defaults"
        );
    }
}

/// Cross dissolve at progress 0.25, 0.5 and 0.75 is exactly the mix of the two sides: with
/// handles each side continues its source; without, each holds its edge frame (the documented
/// degradation, design §4.5).
#[test]
fn cross_dissolve_with_and_without_handles() {
    let _serial = serial();
    for handles in [true, false] {
        let project = scene(Some(transition("cross-dissolve", &[])), handles);
        // Each side extended over the whole window: the clip alone, its source moved so its
        // handle frames are its own frames.
        let left = alone(&project, 0);
        let right = alone(&project, 1);
        for (n, progress) in [(25, 0.25), (30, 0.5), (35, 0.75)] {
            let suffix = if handles { "handles" } else { "held" };
            let picture = render_n(&project, n);
            check(
                &format!(
                    "effects/transition-dissolve-{suffix}-{}",
                    (progress * 100.0) as u32
                ),
                &picture,
            );
            // Side A at frame n: its own frame before the cut; after it, its handle, which
            // without handle media is the held last frame (frame 29 shows source 59 of 60).
            let a = if n < 30 {
                render_n(&left, n)
            } else if handles {
                let mut longer = left.clone();
                longer.tracks[0].clips[0].duration = ms(2000);
                longer.validate().expect("valid");
                render_n(&longer, n)
            } else {
                render_n(&left, 29)
            };
            // Side B: its own frame after the cut; before it, its handle or the held first frame.
            let b = if n >= 30 {
                render_n(&right, n)
            } else if handles {
                // Source 0.5 s + (t - 1 s): the same clip starting at 0.5 s from source 0.
                let mut earlier = right.clone();
                let clip = &mut earlier.tracks[0].clips[0];
                clip.start = ms(500);
                clip.source = ClipSource::media_at(earlier.media[1].id, Time::ZERO);
                earlier.validate().expect("valid");
                render_n(&earlier, n)
            } else {
                render_n(&right, 30)
            };
            assert_mix(&picture, &a, &b, progress, &format!("{suffix} frame {n}"));
        }
    }
}

/// The preview draws a transition exactly like the export (design §5.7).
#[test]
fn the_preview_draws_a_transition_like_the_export() {
    let _serial = serial();
    let luts = LutStore::default();
    let project = scene(Some(transition("wipe", &[])), true);
    let preview = preview_of(project.clone(), &luts);
    let gpu = preview.gpu().expect("the preview's device");
    let size = (project.settings.width, project.settings.height);
    let mut renderer = renderer(gpu, FailedMedia::Placeholder);
    renderer.set_catalog(bundled());
    let n = 27;
    let expected = Picture::new(size, render_with(&mut renderer, &project, n, size));
    preview.seek(
        Time::from_frames(n, FrameRate::FPS_30),
        engine::transport::SeekMode::Exact,
    );
    let frame = || {
        let frame = preview
            .render_frame(WIDE.0, WIDE.1, Duration::from_secs(60))
            .expect("a preview frame");
        Picture::new((frame.width, frame.height), frame.rgba)
    };
    // The preview draws what its readers hold: wait until both sides are decoded.
    let mut last = frame();
    for _ in 0..200 {
        if max_diff(&last, &expected) <= 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        last = frame();
    }
    assert!(
        max_diff(&last, &expected) <= 1,
        "preview/export parity: {}",
        max_diff(&last, &expected)
    );
}

/// The reader limits of `capture_frame_at` (`src-tauri/src/mcp/handlers.rs`).
const CAPTURE: OfflineOptions = OfflineOptions {
    max_readers: 2,
    max_hw_readers: 1,
    below_normal_priority: false,
    failed_media: FailedMedia::Placeholder,
};

/// Frames at progress 0.25, 0.5 and 0.75 of the window.
const WINDOW_SAMPLES: [i64; 3] = [25, 30, 35];

/// One renderer made with `options`, for frames of the scenes below.
fn offline(gpu: Arc<GpuContext>, options: OfflineOptions) -> OfflineRenderer {
    let mut renderer = OfflineRenderer::new(gpu, options);
    renderer.set_fonts(test_fonts());
    renderer.set_catalog(bundled());
    renderer
}

fn frame_of(renderer: &mut OfflineRenderer, project: &Project, n: i64) -> Picture {
    Picture::new(WIDE, render_with(renderer, project, n, WIDE))
}

/// [`scene`] with a cross dissolve and `overlays` above it, each on its own track of the given kind
/// (bottom to top).
fn scene_under(media: &[MediaAsset], overlays: Vec<(TrackKind, Clip)>) -> Project {
    let mut project = scene(Some(transition("cross-dissolve", &[])), true);
    project.media.extend_from_slice(media);
    for (kind, clip) in overlays {
        let mut track = Track::new(kind, "Overlay");
        track.clips = vec![clip];
        project.tracks.insert(0, track);
    }
    project.validate().expect("valid");
    project
}

/// `clip` in the cell `index` of a 3 x 3 grid of the canvas.
fn in_cell(clip: Clip, index: usize) -> Clip {
    with_visual(clip, |v| {
        v.fit = FitMode::Stretch;
        v.scale.value = Vec2 { x: 0.3, y: 0.3 };
        v.position.value = Vec2 {
            x: (index % 3) as f32 / 3.0 - 1.0 / 3.0,
            y: (index / 3) as f32 / 3.0 - 1.0 / 3.0,
        };
    })
}

/// The canvas pixels well inside cell `index` of [`in_cell`].
fn cell(index: usize) -> (u32, u32, u32, u32) {
    let (x, y) = (index as u32 % 3 * 42, index as u32 / 3 * 24);
    (x + 10, y + 6, x + 32, y + 18)
}

/// How many pixels in `area` differ visibly between `a` and `b`.
fn changed(a: &Picture, b: &Picture, area: (u32, u32, u32, u32)) -> usize {
    a.pixels_in(area)
        .zip(b.pixels_in(area))
        .filter(|(a, b)| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 8))
        .count()
}

/// Task 1002: a transition between two videos below more videos than the renderer has readers.
/// Every video is in the picture, in the capture and in the export, and nothing else changes.
#[test]
fn videos_above_a_transition_are_never_left_out() {
    let _serial = serial();
    // Each is a media of its own, also the second time.
    let files = [
        "vp8.webm",
        "mpeg4.m4v",
        "av1.mkv",
        "hevc-portrait-cw90-vfr.mov",
        "vp8.webm",
        "mpeg4.m4v",
        "av1.mkv",
        "hevc-portrait-cw90-vfr.mov",
    ]
    .map(asset);
    let clips: Vec<(TrackKind, Clip)> = files
        .iter()
        .enumerate()
        .map(|(i, file)| {
            let clip = media_clip(file, ms(800), ms(400), Time::ZERO);
            (TrackKind::Video, in_cell(clip, i))
        })
        .collect();
    let bare = scene_under(&[], Vec::new());
    let mut reference = offline(scene_gpu(), OfflineOptions::default());
    // One overlay is one video more than the capture has readers, three are one more than the
    // export has, and all of them are more than any renderer opens at once.
    for (count, options) in [
        (1, CAPTURE),
        (3, OfflineOptions::default()),
        (files.len(), CAPTURE),
        (files.len(), OfflineOptions::default()),
    ] {
        let project = scene_under(&files[..count], clips[..count].to_vec());
        let mut renderer = offline(scene_gpu(), options);
        for n in WINDOW_SAMPLES {
            let under = frame_of(&mut reference, &bare, n);
            let picture = frame_of(&mut renderer, &project, n);
            for i in 0..files.len() + 1 {
                let changed = changed(&under, &picture, cell(i));
                let what = format!("frame {n}, {count} videos above, cell {i}: {options:?}");
                if i < count {
                    assert!(changed > 60, "{what}: only {changed} of 264 pixels changed");
                } else {
                    assert_eq!(changed, 0, "{what}: the transition below changed");
                }
            }
        }
    }
}

/// Task 1002: the preview, the capture and the export draw a transition below an overlay alike,
/// for every kind of overlay, over the whole canvas with half opacity and smaller than it.
#[test]
fn a_transition_below_an_overlay_is_the_same_in_preview_capture_and_export() {
    let _serial = serial();
    let video = asset("vp8.webm");
    let photo = asset("image.png");
    let mut adjustment = Clip::adjustment("Adjustment", Time::ZERO, ms(1500));
    adjustment.effects = vec![super::effects::adjust(&[("saturation", -1.0)])];
    let above = |media: &MediaAsset| media_clip(media, ms(800), ms(400), Time::ZERO);
    let kinds = [
        ("another video", TrackKind::Video, above(&video)),
        // Its media is set below: every `scene` has new ids.
        ("the file of clip B", TrackKind::Video, above(&video)),
        (
            "a photo",
            TrackKind::Video,
            media_clip(&photo, Time::ZERO, ms(1500), Time::ZERO),
        ),
        (
            "a shape",
            TrackKind::Video,
            shape_clip(ShapeKind::Ellipse, ShapeStyle::default()),
        ),
        (
            "a text",
            TrackKind::Text,
            Clip::text("T", Time::ZERO, ms(1500), "Title"),
        ),
        ("an adjustment layer", TrackKind::Adjustment, adjustment),
    ];
    let luts = LutStore::default();
    for (what, kind, clip) in kinds {
        for full in [true, false] {
            // An adjustment layer always covers the canvas.
            if clip.visual.is_none() && !full {
                continue;
            }
            let mut clip = clip.clone();
            if let Some(visual) = &mut clip.visual {
                if full {
                    visual.opacity.value = 0.5;
                } else {
                    visual.scale.value = Vec2 { x: 0.4, y: 0.4 };
                }
            }
            let mut project = scene_under(&[video.clone(), photo.clone()], vec![(kind, clip)]);
            if what == "the file of clip B" {
                let source = ClipSource::media_at(project.media[1].id, Time::ZERO);
                project.tracks[0].clips[0].source = source;
            }
            let preview = preview_of(project.clone(), &luts);
            let gpu = preview.gpu().expect("the preview's device");
            let mut capture = offline(Arc::clone(&gpu), CAPTURE);
            let mut export = offline(gpu, OfflineOptions::default());
            for n in WINDOW_SAMPLES {
                let what = format!("{what}, full screen: {full}, frame {n}");
                let exported = frame_of(&mut export, &project, n);
                let captured = frame_of(&mut capture, &project, n);
                assert_eq!(max_diff(&captured, &exported), 0, "capture, {what}");
                preview.seek(
                    Time::from_frames(n, FrameRate::FPS_30),
                    engine::transport::SeekMode::Exact,
                );
                let mut difference = u8::MAX;
                for _ in 0..200 {
                    let frame = preview
                        .render_frame(WIDE.0, WIDE.1, Duration::from_secs(60))
                        .expect("a preview frame");
                    let shown = Picture::new((frame.width, frame.height), frame.rgba);
                    difference = max_diff(&shown, &exported);
                    if difference <= 1 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                assert!(difference <= 1, "preview, {what}: {difference}");
            }
        }
    }
}
