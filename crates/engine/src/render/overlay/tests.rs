use app_core::media::samples;
use app_core::props::{CropInsets, Flip, Vec2, VisualProps};
use app_core::{
    Clip, ClipFields, ClipId, ClipSource, FitMode, Project, Rgba8, Time, Track, TrackKind,
};
use proptest::prelude::*;
use uuid::Uuid;

use super::*;
use crate::render::plan::{NoText, build_plan};
use crate::render::view::{PreviewView, PreviewZoom, present_rect};

const FULL_HD: (u32, u32) = (1920, 1080);
const WINDOW: (u32, u32) = (1280, 720);
const MAIN: ClipId = ClipId(Uuid::from_u128(100));
const TOP: ClipId = ClipId(Uuid::from_u128(200));

/// A 1920 x 1080 project whose main track holds a 1920 x 1080 video clip (`MAIN`) with `visual`.
fn video_project(visual: VisualProps) -> Project {
    let mut project = Project::new("Overlay");
    let video = samples::video(1);
    let main = project.main_index().expect("a main track");
    project.tracks[main].clips = vec![Clip::from(ClipFields {
        id: MAIN,
        source: ClipSource::media_at(video.id, Time::ZERO),
        visual: Some(visual),
        ..Clip::color("Video", Time::ZERO, Time::from_seconds(5), Rgba8::BLACK).into()
    })];
    project.media = vec![video];
    project
}

/// [`video_project`] with default props and an overlay track above it holding a half-size
/// colour clip (`TOP`), the overlay track `locked` or not.
fn two_layers(locked: bool) -> Project {
    let mut project = video_project(VisualProps::default());
    let mut top = Clip::from(ClipFields {
        id: TOP,
        ..Clip::color(
            "Top",
            Time::ZERO,
            Time::from_seconds(5),
            Rgba8 {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
        )
        .into()
    });
    top.visual.as_mut().expect("visual").scale.value = Vec2 { x: 0.5, y: 0.5 };
    let mut track = Track::new(TrackKind::Video, "Overlay");
    track.locked = locked;
    track.clips = vec![top];
    project.tracks.insert(0, track);
    project
}

fn visual(edit: impl FnOnce(&mut VisualProps)) -> VisualProps {
    let mut visual = VisualProps::default();
    edit(&mut visual);
    visual
}

fn selecting(clips: &[ClipId]) -> PreviewOverlay {
    PreviewOverlay {
        selected: clips.to_vec(),
        ..PreviewOverlay::default()
    }
}

fn fit() -> [f32; 4] {
    present_rect(FULL_HD, WINDOW, PreviewView::FIT)
}

/// The layout of `project` at 0 s drawn into `rect`.
fn layout_of(project: &Project, rect: [f32; 4], overlay: &PreviewOverlay) -> PreviewLayout {
    let plan = build_plan(project, Time::ZERO, FULL_HD, &mut NoText);
    layout(
        Some(&plan),
        project,
        &app_core::effects::EffectCatalog::default(),
        rect,
        overlay,
    )
}

fn assert_near(actual: Point, expected: Point, what: &str) {
    let close = (actual.0 - expected.0).abs() <= 0.01 && (actual.1 - expected.1).abs() <= 0.01;
    assert!(close, "{what}: {actual:?}, expected {expected:?}");
}

fn assert_corners(actual: [Point; 4], expected: [Point; 4], what: &str) {
    for (index, (a, e)) in actual.into_iter().zip(expected).enumerate() {
        assert_near(a, e, &format!("{what}, corner {index}"));
    }
}

#[test]
fn at_fit_the_canvas_fills_the_letterbox() {
    let project = video_project(VisualProps::default());
    let layout = layout_of(&project, fit(), &PreviewOverlay::default());
    assert_eq!(layout.canvas, FULL_HD);
    assert_eq!(layout.canvas_rect, [0.0, 0.0, 1280.0, 720.0]);
    assert_eq!(layout.layers.len(), 1);
    let layer = layout.layers[0];
    assert_eq!(layer.clip, MAIN);
    assert!(!layer.locked);
    assert_corners(
        layer.corners,
        [(0.0, 0.0), (1280.0, 0.0), (1280.0, 720.0), (0.0, 720.0)],
        "fit",
    );
    assert_near(layer.pivot, (640.0, 360.0), "pivot");
    assert_eq!(layout.handles, None, "nothing selected");
}

#[test]
fn zoom_and_pan_move_the_layout_with_the_picture() {
    let project = video_project(visual(|v| v.scale.value = Vec2 { x: 0.5, y: 0.5 }));
    let view = PreviewView {
        zoom: PreviewZoom::Percent(200),
        pan: (0.25, 0.0),
    };
    let rect = present_rect(FULL_HD, WINDOW, view);
    assert_eq!(rect, [-2240.0, -720.0, 3840.0, 2160.0]);
    let layer = layout_of(&project, rect, &PreviewOverlay::default()).layers[0];
    // Canvas (480, 270)..(1440, 810), two window pixels per canvas pixel.
    assert_corners(
        layer.corners,
        [
            (-1280.0, -180.0),
            (640.0, -180.0),
            (640.0, 900.0),
            (-1280.0, 900.0),
        ],
        "200 % panned",
    );
    assert_near(layer.pivot, (-320.0, 360.0), "pivot");
}

#[test]
fn rotation_turns_the_corners_clockwise_about_the_pivot() {
    let project = video_project(visual(|v| v.rotation.value = 90.0));
    let layer = layout_of(&project, fit(), &PreviewOverlay::default()).layers[0];
    // The source's top left ends up top right: canvas (1500, -420) at 2/3 scale.
    assert_corners(
        layer.corners,
        [
            (1000.0, -280.0),
            (1000.0, 1000.0),
            (280.0, 1000.0),
            (280.0, -280.0),
        ],
        "90 degrees",
    );
    assert_near(layer.pivot, (640.0, 360.0), "pivot");
}

#[test]
fn crop_and_flip_give_the_visible_quad() {
    let project = video_project(visual(|v| {
        v.crop.value = CropInsets {
            left: 0.25,
            ..CropInsets::default()
        };
        v.flip = Flip {
            horizontal: true,
            vertical: true,
        };
        v.position.value = Vec2 { x: 0.1, y: -0.1 };
    }));
    let layer = layout_of(&project, fit(), &PreviewOverlay::default()).layers[0];
    // 1440 x 1080 visible, fitted at 1:1 (canvas x 240..1680), moved by (192, -108) canvas px,
    // then mirrored on both axes: the source's top left is bottom right.
    let (dx, dy) = (192.0 * 2.0 / 3.0, -108.0 * 2.0 / 3.0);
    assert_corners(
        layer.corners,
        [
            (1120.0 + dx, 720.0 + dy),
            (160.0 + dx, 720.0 + dy),
            (160.0 + dx, dy),
            (1120.0 + dx, dy),
        ],
        "cropped and flipped",
    );
    assert_near(
        layer.pivot,
        (640.0 + dx, 360.0 + dy),
        "pivot after position",
    );
}

#[test]
fn locked_tracks_are_flagged_and_get_no_handles() {
    let project = two_layers(true);
    let layout = layout_of(&project, fit(), &selecting(&[TOP]));
    let flags: Vec<(ClipId, bool)> = layout.layers.iter().map(|l| (l.clip, l.locked)).collect();
    assert_eq!(flags, [(MAIN, false), (TOP, true)], "bottom to top");
    assert_eq!(layout.handles, None, "a locked layer is outlined only");
}

#[test]
fn handles_go_to_exactly_one_selected_unlocked_layer() {
    let project = two_layers(false);
    let handles = |clips: &[ClipId]| {
        layout_of(&project, fit(), &selecting(clips))
            .handles
            .map(|h| h.clip)
    };
    assert_eq!(handles(&[]), None);
    assert_eq!(handles(&[TOP]), Some(TOP));
    assert_eq!(handles(&[MAIN]), Some(MAIN));
    assert_eq!(handles(&[MAIN, TOP]), None, "two selected layers");
    // A selected clip without a layer at the frame (an audio clip, another time) is ignored.
    let elsewhere = ClipId(Uuid::from_u128(300));
    assert_eq!(handles(&[TOP, elsewhere]), Some(TOP));
    assert_eq!(handles(&[elsewhere]), None);
}

#[test]
fn the_rotation_handle_sits_beyond_the_top_edge_in_logical_pixels() {
    let project = two_layers(false);
    let overlay = PreviewOverlay {
        pixel_ratio: 1.5,
        ..selecting(&[TOP])
    };
    let layout = layout_of(&project, fit(), &overlay);
    // The top layer spans window (320, 180)..(960, 540); 24 logical px = 36 window px.
    let handles = layout.handles.expect("handles");
    assert_near(handles.rotate, (640.0, 144.0), "upright");

    // Rotated 90 degrees the source's top edge faces right.
    let project = video_project(visual(|v| v.rotation.value = 90.0));
    let layout = layout_of(&project, fit(), &selecting(&[MAIN]));
    assert_near(
        layout.handles.expect("handles").rotate,
        (1024.0, 360.0),
        "rotated",
    );

    // A zero scale (outside the valid range) is clamped to `MIN_SCALE` by the plan (task 0520),
    // so the quad keeps 1 % of its height (7.2 px): the handle is 24 px above its top edge.
    let project = video_project(visual(|v| v.scale.value = Vec2 { x: 0.5, y: 0.0 }));
    let layout = layout_of(&project, fit(), &selecting(&[MAIN]));
    assert_near(
        layout.handles.expect("handles").rotate,
        (640.0, 332.4),
        "flat",
    );
}

#[test]
fn a_source_preview_or_no_frame_has_no_layers() {
    let project = two_layers(false);
    let layout = layout(
        None,
        &project,
        &app_core::effects::EffectCatalog::default(),
        fit(),
        &selecting(&[TOP]),
    );
    assert_eq!(layout.canvas, FULL_HD);
    assert_eq!(layout.canvas_rect, fit());
    assert!(layout.layers.is_empty());
    assert_eq!(layout.handles, None);
}

#[test]
fn overlays_are_clamped() {
    let overlay = PreviewOverlay {
        selected: vec![MAIN],
        guides: vec![
            Guide::Vertical(f32::NAN),
            Guide::Horizontal(10.0),
            Guide::Vertical(f32::INFINITY),
        ],
        pixel_ratio: f32::NAN,
        ..PreviewOverlay::default()
    }
    .clamped();
    assert_eq!(overlay.guides, [Guide::Horizontal(10.0)]);
    assert_eq!(overlay.pixel_ratio, 1.0);
    let ratio = |pixel_ratio| {
        PreviewOverlay {
            pixel_ratio,
            ..PreviewOverlay::default()
        }
        .clamped()
        .pixel_ratio
    };
    assert_eq!(ratio(0.1), MIN_PIXEL_RATIO);
    assert_eq!(ratio(20.0), MAX_PIXEL_RATIO);
    assert_eq!(ratio(1.25), 1.25);
    let many = PreviewOverlay {
        guides: vec![Guide::Vertical(1.0); 100],
        ..PreviewOverlay::default()
    }
    .clamped();
    assert_eq!(many.guides.len(), MAX_GUIDES);
}

/// The bounding box of the vertices with `colour`.
fn bounds(vertices: &[OverlayVertex], colour: [f32; 4]) -> Option<([f32; 2], [f32; 2])> {
    vertices
        .iter()
        .filter(|v| v.colour == colour)
        .fold(None, |acc, v| {
            let [x, y] = v.position;
            Some(match acc {
                None => ([x, y], [x, y]),
                Some(([x0, y0], [x1, y1])) => ([x0.min(x), y0.min(y)], [x1.max(x), y1.max(y)]),
            })
        })
}

#[test]
fn tessellation_counts_outlines_handles_and_guides() {
    let project = two_layers(false);
    let count = |overlay: &PreviewOverlay| {
        let layout = layout_of(&project, fit(), overlay);
        tessellate(&layout, overlay).len()
    };
    assert_eq!(count(&PreviewOverlay::default()), 0, "nothing to draw");
    // Outline: 4 edges x (halo + white) x 6. Handles: stem 2 x 6, discs 2 x 16 x 3, corners
    // 4 x 2 x 6.
    assert_eq!(count(&selecting(&[TOP])), 48 + 12 + 96 + 48);
    assert_eq!(count(&selecting(&[MAIN, TOP])), 2 * 48, "outlines only");
    let guides = PreviewOverlay {
        guides: vec![Guide::Vertical(960.0), Guide::Horizontal(0.0)],
        ..PreviewOverlay::default()
    };
    assert_eq!(count(&guides), 12, "guides without a selection");
    // A selected locked layer: its outline, no handles.
    let locked = two_layers(true);
    let overlay = selecting(&[TOP]);
    let layout = layout_of(&locked, fit(), &overlay);
    assert_eq!(tessellate(&layout, &overlay).len(), 48);
}

#[test]
fn tessellated_handles_and_guides_are_where_the_layout_says() {
    let project = two_layers(false);
    let overlay = PreviewOverlay {
        guides: vec![Guide::Vertical(960.0)],
        pixel_ratio: 2.0,
        ..selecting(&[TOP])
    };
    let layout = layout_of(&project, fit(), &overlay);
    let vertices = tessellate(&layout, &overlay);

    // The guide: 2 window px on whole pixels at canvas x 960 (window 640), canvas tall.
    assert_eq!(
        bounds(&vertices, MAGENTA),
        Some(([639.0, 0.0], [641.0, 720.0]))
    );
    // White: the outline of (320, 180)..(960, 540) with 2 px caps, the corner squares
    // (16 px around each corner) and the rotation disc (10 px radius at 48 px above the top
    // edge's midpoint) are inside this box and reach its edges.
    let (min, max) = bounds(&vertices, WHITE).expect("white");
    assert_near((min[0], min[1]), (312.0, 132.0 - 10.0), "white top left");
    assert_near((max[0], max[1]), (968.0, 548.0), "white bottom right");
    // Every corner has a white 16 x 16 square centred on it.
    let layer = layout.layer(TOP).expect("top layer");
    for corner in layer.corners {
        let square = vertices.chunks(6).any(|quad| {
            quad.iter().all(|v| v.colour == WHITE)
                && bounds(quad, WHITE)
                    == Some((
                        [corner.0 - 8.0, corner.1 - 8.0],
                        [corner.0 + 8.0, corner.1 + 8.0],
                    ))
        });
        assert!(square, "a handle square on {corner:?}");
    }
}

/// Every corner's offset from the pivot.
fn offsets(layer: &LayoutLayer) -> [Point; 4] {
    layer.corners.map(|c| sub(c, layer.pivot))
}

fn dot(a: Point, b: Point) -> f32 {
    a.0 * b.0 + a.1 * b.1
}

/// Rotates `v` by `degrees` clockwise on a y-down screen.
fn rotate(v: Point, degrees: f32) -> Point {
    let (sin, cos) = f64::from(degrees).to_radians().sin_cos();
    let (x, y) = (f64::from(v.0), f64::from(v.1));
    ((cos * x - sin * y) as f32, (sin * x + cos * y) as f32)
}

fn close(a: Point, b: Point) -> bool {
    let tolerance = 1e-2 + 1e-4 * a.0.abs().max(a.1.abs()).max(b.0.abs()).max(b.1.abs());
    (a.0 - b.0).abs() <= tolerance && (a.1 - b.1).abs() <= tolerance
}

fn fit_mode() -> impl Strategy<Value = FitMode> {
    prop_oneof![
        Just(FitMode::Fit),
        Just(FitMode::Fill),
        Just(FitMode::Stretch)
    ]
}

/// Random props of a video clip: every property the transform composes.
fn props() -> impl Strategy<Value = VisualProps> {
    (
        (-1.0f32..1.0, -1.0f32..1.0),
        (0.1f32..3.0, 0.1f32..3.0, any::<bool>(), any::<bool>()),
        -720.0f32..720.0,
        (0.0f32..0.3, 0.0f32..0.3, 0.0f32..0.3, 0.0f32..0.3),
        (any::<bool>(), any::<bool>()),
        fit_mode(),
    )
        .prop_map(
            |((px, py), (sx, sy, nx, ny), rotation, (l, t, r, b), (fh, fv), fit)| {
                let sign = |negative: bool| if negative { -1.0 } else { 1.0 };
                visual(|v| {
                    v.position.value = Vec2 { x: px, y: py };
                    v.scale.value = Vec2 {
                        x: sx * sign(nx),
                        y: sy * sign(ny),
                    };
                    v.rotation.value = rotation;
                    v.crop.value = CropInsets {
                        left: l,
                        top: t,
                        right: r,
                        bottom: b,
                    };
                    v.flip = Flip {
                        horizontal: fh,
                        vertical: fv,
                    };
                    v.fit = fit;
                })
            },
        )
}

/// Present rectangles with the same window-pixel scale on both axes (the canvas aspect is kept).
fn rect() -> impl Strategy<Value = [f32; 4]> {
    prop_oneof![
        Just(PreviewView::FIT),
        Just(PreviewView {
            zoom: PreviewZoom::Percent(200),
            pan: (0.25, -0.1),
        }),
        Just(PreviewView {
            zoom: PreviewZoom::Percent(50),
            pan: (0.0, 0.0),
        }),
    ]
    .prop_map(|view| present_rect(FULL_HD, WINDOW, view))
}

fn the_layer(visual: VisualProps, rect: [f32; 4]) -> LayoutLayer {
    layout_of(&video_project(visual), rect, &PreviewOverlay::default()).layers[0]
}

// The contract the UI's drag math relies on (preview-manipulation.md §6, §9). These fail if
// the composition of `build_plan` stops being `position + R · S · F · local`.
proptest! {
    #[test]
    fn position_moves_every_corner_by_canvas_rect_units(
        start in props(), rect in rect(), dx in -0.5f32..0.5, dy in -0.5f32..0.5,
    ) {
        let before = the_layer(start.clone(), rect);
        let mut moved = start;
        moved.position.value.x += dx;
        moved.position.value.y += dy;
        let after = the_layer(moved, rect);
        let shift = (dx * rect[2], dy * rect[3]);
        for (a, b) in after.corners.iter().zip(before.corners) {
            prop_assert!(close(*a, add(b, shift)), "{a:?} vs {b:?} + {shift:?}");
        }
        prop_assert!(close(after.pivot, add(before.pivot, shift)));
    }

    #[test]
    fn uniform_scale_scales_the_offsets_from_the_pivot(
        start in props(), rect in rect(), k in 0.2f32..3.0,
    ) {
        let before = the_layer(start.clone(), rect);
        let mut scaled = start;
        scaled.scale.value.x *= k;
        scaled.scale.value.y *= k;
        let after = the_layer(scaled, rect);
        prop_assert!(close(after.pivot, before.pivot), "the pivot stays");
        for (a, b) in offsets(&after).iter().zip(offsets(&before)) {
            prop_assert!(close(*a, mul(b, k)), "{a:?} vs {k} x {b:?}");
        }
    }

    #[test]
    fn per_axis_scale_acts_along_the_layer_axes(
        start in props(), rect in rect(), kx in 0.2f32..3.0, ky in 0.2f32..3.0,
    ) {
        let before = the_layer(start.clone(), rect);
        let [c0, c1, _, c3] = before.corners;
        let ax = normalized(sub(c1, c0)).expect("width");
        let ay = normalized(sub(c3, c0)).expect("height");
        let mut scaled = start;
        scaled.scale.value.x *= kx;
        scaled.scale.value.y *= ky;
        let after = the_layer(scaled, rect);
        for (a, b) in offsets(&after).iter().zip(offsets(&before)) {
            let along_x = (dot(*a, ax), kx * dot(b, ax));
            let along_y = (dot(*a, ay), ky * dot(b, ay));
            prop_assert!(close((along_x.0, along_y.0), (along_x.1, along_y.1)),
                "{along_x:?} {along_y:?}");
        }
    }

    #[test]
    fn rotation_turns_the_offsets_clockwise_with_or_without_flip(
        start in props(), rect in rect(), theta in -400.0f32..400.0,
    ) {
        let before = the_layer(start.clone(), rect);
        let mut turned = start;
        turned.rotation.value += theta;
        let after = the_layer(turned, rect);
        prop_assert!(close(after.pivot, before.pivot), "the pivot stays");
        for (a, b) in offsets(&after).iter().zip(offsets(&before)) {
            prop_assert!(close(*a, rotate(b, theta)), "{a:?} vs {b:?} turned {theta}");
        }
    }
}

/// The overlay on WARP (render-graph.md §12): a project frame composited and presented like the
/// preview does it, then the overlay pass; the same frame from `OfflineRenderer` (export) has
/// none of it.
mod warp {
    use std::sync::Arc;

    use super::*;
    use crate::media::readers::{ReaderOptions, ReaderPool};
    use crate::render::present::PresentPass;
    use crate::render::{
        Compositor, GpuContext, OUTPUT_FORMAT, OfflineOptions, OfflineRenderer, OutputFormat,
        Readback, RenderedFrame, create_canvas,
    };

    const SIZE: (u32, u32) = (128, 128);
    const RED: [u8; 3] = [255, 0, 0];
    const BLACK: [u8; 3] = [0, 0, 0];
    const WHITE_PX: [u8; 3] = [255, 255, 255];
    const MAGENTA_PX: [u8; 3] = [255, 0, 255];

    /// A 128 x 128 project: black background, a red half-size colour clip (window 32..96).
    fn scene() -> Project {
        let mut project = Project::new("Overlay");
        project.settings.width = SIZE.0;
        project.settings.height = SIZE.1;
        let mut clip = Clip::from(ClipFields {
            id: MAIN,
            ..Clip::color(
                "Red",
                Time::ZERO,
                Time::from_seconds(1),
                Rgba8 {
                    r: 255,
                    g: 0,
                    b: 0,
                    a: 255,
                },
            )
            .into()
        });
        clip.visual.as_mut().expect("visual").scale.value = Vec2 { x: 0.5, y: 0.5 };
        let main = project.main_index().expect("a main track");
        project.tracks[main].clips = vec![clip];
        project
    }

    fn pixel(rgba: &[u8], (x, y): (u32, u32)) -> [u8; 3] {
        let at = ((y * SIZE.0 + x) * 4) as usize;
        [rgba[at], rgba[at + 1], rgba[at + 2]]
    }

    fn assert_pixels(rgba: &[u8], expected: &[((u32, u32), [u8; 3])], case: &str) {
        for &(at, colour) in expected {
            let actual = pixel(rgba, at);
            let near = actual.iter().zip(colour).all(|(a, e)| a.abs_diff(e) <= 1);
            assert!(near, "{case}: {at:?} is {actual:?}, expected {colour:?}");
        }
    }

    /// The preview path: composite, present at `Fit`, overlay.
    fn preview(gpu: &GpuContext, project: &Project, overlay: &PreviewOverlay) -> Vec<u8> {
        let plan = build_plan(project, Time::ZERO, SIZE, &mut NoText);
        let rect = present_rect(SIZE, SIZE, PreviewView::FIT);
        let layout = layout(
            Some(&plan),
            project,
            &app_core::effects::EffectCatalog::default(),
            rect,
            overlay,
        );
        let (_texture, canvas) = create_canvas(&gpu.device, SIZE);
        let mut compositor = Compositor::new(gpu);
        let mut frames = ReaderPool::new(None, ReaderOptions::default(), |_| {});
        let mut present = PresentPass::new(&gpu.device, OUTPUT_FORMAT);
        let mut pass = OverlayPass::new(&gpu.device, OUTPUT_FORMAT);
        let mut readback = Readback::new(&gpu.device, SIZE);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        assert!(
            compositor
                .render(gpu, &mut encoder, &plan, &mut frames, &canvas)
                .drawn
        );
        present.encode_rect(
            &gpu.device,
            &gpu.queue,
            &mut encoder,
            &canvas,
            &readback.view,
            rect,
        );
        pass.encode(
            &gpu.device,
            &gpu.queue,
            &mut encoder,
            &readback.view,
            SIZE,
            &tessellate(&layout, overlay),
        );
        readback.encode_copy(&mut encoder);
        let submission = gpu.queue.submit([encoder.finish()]);
        compositor.submitted(gpu);
        readback.read(gpu, submission).expect("read-back").to_vec()
    }

    #[test]
    fn the_overlay_is_drawn_in_the_preview_only() {
        let gpu = Arc::new(
            GpuContext::for_tests().expect("the test GPU (WARP on Windows, Metal on macOS)"),
        );
        // The preview surface's format builds too (the read-back below is `Rgba8Unorm`).
        let _ = OverlayPass::new(&gpu.device, wgpu::TextureFormat::Bgra8Unorm);
        let project = scene();
        let overlay = PreviewOverlay {
            guides: vec![Guide::Vertical(110.0)],
            ..selecting(&[MAIN])
        };
        let shown = preview(&gpu, &project, &overlay);
        // Corner handles: white 8 x 8 squares centred on the layer corners (32, 32) ... (96, 96),
        // inside and outside the picture; the rotation disc 24 px above the top edge.
        let handles = [
            ((30, 30), WHITE_PX),
            ((34, 34), WHITE_PX),
            ((93, 30), WHITE_PX),
            ((97, 97), WHITE_PX),
            ((30, 97), WHITE_PX),
            ((64, 8), WHITE_PX),
        ];
        assert_pixels(&shown, &handles, "handles");
        assert_pixels(&shown, &[((110, 120), MAGENTA_PX)], "guide");
        // The picture is unchanged away from the overlay.
        let picture = [
            ((64, 64), RED),
            ((50, 70), RED),
            ((10, 120), BLACK),
            ((120, 64), BLACK),
            ((64, 112), BLACK),
        ];
        assert_pixels(&shown, &picture, "picture");
        // The dark border of a handle darkens the picture (straight alpha 0.6 over red).
        let halo = pixel(&shown, (36, 36));
        assert!(
            (80..=120).contains(&halo[0]) && halo[1] == 0,
            "handle border over the picture: {halo:?}"
        );

        // Unselected: the picture only.
        let plain = preview(&gpu, &project, &PreviewOverlay::default());
        assert_pixels(
            &plain,
            &[((30, 30), BLACK), ((34, 34), RED), ((64, 8), BLACK)],
            "no overlay",
        );

        // Export: the same frame without any overlay pixels.
        let mut offline = OfflineRenderer::new(Arc::clone(&gpu), OfflineOptions::default());
        let exported = match offline
            .render_frame(&project, 0, SIZE, OutputFormat::Rgba8)
            .expect("render")
        {
            RenderedFrame::Rgba8(rgba) => rgba.to_vec(),
            RenderedFrame::Gpu(_) => panic!("asked for Rgba8"),
        };
        assert_eq!(exported, plain, "export equals the preview without overlay");
        assert_pixels(
            &exported,
            &[
                ((30, 30), BLACK),
                ((34, 34), RED),
                ((64, 8), BLACK),
                ((110, 120), BLACK),
            ],
            "export",
        );
    }
}

/// A selected clip with keyframed position shows its motion path through the keyframe centres;
/// without handles (two selected) or with fewer than two position keyframes there is none.
#[test]
fn the_motion_path_runs_through_the_position_keyframes() {
    use app_core::{Easing, Keyframe};
    let key = |t: i64, x: f32, y: f32| Keyframe {
        time: Time::from_seconds(t),
        value: Vec2 { x, y },
        easing: Easing::EaseInOut,
    };
    let project = video_project(visual(|v| {
        v.scale.value = Vec2 { x: 0.5, y: 0.5 };
        v.position.keyframes = vec![key(0, -0.25, 0.0), key(2, 0.25, -0.25), key(4, 0.0, 0.25)];
    }));
    let layout = layout_of(&project, fit(), &selecting(&[MAIN]));
    assert_eq!(layout.motion_path.len(), 3);
    for (actual, expected) in
        layout
            .motion_path
            .iter()
            .zip([(320.0, 360.0), (960.0, 180.0), (640.0, 540.0)])
    {
        assert_near(*actual, expected, "path point");
    }
    let mesh = tessellate(&layout, &selecting(&[MAIN]));
    let without = PreviewLayout {
        motion_path: Vec::new(),
        ..layout.clone()
    };
    assert!(mesh.len() > tessellate(&without, &selecting(&[MAIN])).len());

    let unselected = layout_of(&project, fit(), &PreviewOverlay::default());
    assert!(unselected.motion_path.is_empty());
    let still = video_project(visual(|v| v.position.keyframes = vec![key(0, 0.1, 0.1)]));
    assert!(
        layout_of(&still, fit(), &selecting(&[MAIN]))
            .motion_path
            .is_empty()
    );
}

/// Two colour clips on the main track with a 1 s transition on the cut at 2 s, the layout at `t`.
fn transition_layout(t: Time, selected: &[ClipId]) -> PreviewLayout {
    use app_core::effects::{EffectCatalog, EffectRef, PackageSource};
    let mut package = PackageSource::new(
        "dissolve",
        r#"{"id":"dissolve","version":1,"kind":"transition","category":"basic",
        "name":{"en":"Dissolve"},"transition":{"defaultDurationMs":500}}"#,
    );
    package.shader =
        Some("fn fx_main(uv: vec2<f32>) -> vec4<f32> { return fx_sample(src, uv); }".into());
    let (catalog, errors) = EffectCatalog::from_packages(vec![package]);
    assert!(errors.is_empty(), "{errors:?}");
    let mut project = Project::new("Transition");
    let main = project.main_index().expect("a main track");
    let mut left = Clip::from(ClipFields {
        id: MAIN,
        ..Clip::color("A", Time::ZERO, Time::from_seconds(2), Rgba8::BLACK).into()
    });
    left.transition = Some(app_core::Transition {
        effect: EffectRef {
            id: "dissolve".parse().unwrap(),
            version: 1,
        },
        duration: Time::from_seconds(1),
        params: Default::default(),
    });
    let right = Clip::from(ClipFields {
        id: TOP,
        ..Clip::color(
            "B",
            Time::from_seconds(2),
            Time::from_seconds(2),
            Rgba8::BLACK,
        )
        .into()
    });
    project.tracks[main].clips = vec![left, right];
    let plan = crate::render::plan::build_plan_with(&project, t, FULL_HD, &mut NoText, &catalog);
    assert_eq!(plan.transitions.len(), 1);
    layout(
        Some(&plan),
        &project,
        &app_core::effects::EffectCatalog::default(),
        fit(),
        &selecting(selected),
    )
}

#[test]
fn a_transition_exposes_the_selected_side_else_the_side_of_the_cut() {
    let before = Time(app_core::FLICKS_PER_SECOND * 18 / 10);
    let after = Time(app_core::FLICKS_PER_SECOND * 22 / 10);
    let clips = |layout: &PreviewLayout| layout.layers.iter().map(|l| l.clip).collect::<Vec<_>>();
    assert_eq!(clips(&transition_layout(before, &[])), [MAIN]);
    assert_eq!(clips(&transition_layout(after, &[])), [TOP]);
    // The selected side gets the hit-testing and the handles.
    let layout = transition_layout(after, &[MAIN]);
    assert_eq!(clips(&layout), [MAIN]);
    assert_eq!(layout.handles.map(|h| h.clip), Some(MAIN));
    assert_eq!(clips(&transition_layout(before, &[TOP])), [TOP]);
}
