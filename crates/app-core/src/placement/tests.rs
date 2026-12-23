use proptest::prelude::*;

use super::*;
use crate::media::samples;
use crate::model::ClipFields;
use crate::model::{ClipId, Rgba8};
use crate::props::{Animated, FitMode};

fn project() -> Project {
    let mut project = Project::new("Placement");
    project.media = vec![samples::video(1), samples::audio(2)];
    project
}

fn video_clip(project: &Project, visual: VisualProps) -> Clip {
    Clip::from(ClipFields {
        visual: Some(visual),
        ..Clip::color("v", Time::ZERO, Time::from_seconds(4), Rgba8::MIGRATED_GRAY).into()
    })
    .with_source(ClipSource::media_at(project.media[0].id, Time::ZERO))
}

trait WithSource {
    fn with_source(self, source: ClipSource) -> Clip;
}

impl WithSource for Clip {
    fn with_source(mut self, source: ClipSource) -> Clip {
        self.source = source;
        self.id = ClipId::new();
        self
    }
}

fn near(a: (f32, f32), b: (f32, f32), tolerance: f32) -> bool {
    (a.0 - b.0).abs() <= tolerance && (a.1 - b.1).abs() <= tolerance
}

#[test]
fn a_full_frame_clip_maps_source_uv_onto_the_canvas() {
    let project = project();
    let clip = video_clip(&project, VisualProps::default());
    let placement = source_placement(&project, &clip, Time::ZERO, &EffectCatalog::default())
        .expect("a video clip is placed");
    assert_eq!(placement.transform, Affine2::rect(0.0, 0.0, 1920.0, 1080.0));
    assert_eq!(placement.canvas_point((0.25, 0.5)), (480.0, 540.0));
}

#[test]
fn clips_without_a_picture_have_no_placement() {
    let project = project();
    let catalog = EffectCatalog::default();
    let colour = Clip::color("c", Time::ZERO, Time::from_seconds(1), Rgba8::MIGRATED_GRAY);
    assert_eq!(
        source_placement(&project, &colour, Time::ZERO, &catalog),
        None
    );
    let audio = video_clip(&project, VisualProps::default())
        .with_source(ClipSource::media_at(project.media[1].id, Time::ZERO));
    assert_eq!(
        source_placement(&project, &audio, Time::ZERO, &catalog),
        None
    );
}

#[test]
fn crop_maps_the_visible_corners_onto_the_layer_quad() {
    let project = project();
    let visual = VisualProps {
        crop: Animated::constant(CropInsets {
            left: 0.1,
            top: 0.2,
            right: 0.3,
            bottom: 0.0,
        }),
        ..VisualProps::default()
    };
    let clip = video_clip(&project, visual);
    let placement =
        source_placement(&project, &clip, Time::ZERO, &EffectCatalog::default()).expect("placed");
    assert!(near(
        placement.canvas_point((0.1, 0.2)),
        placement.transform.apply((0.0, 0.0)),
        1e-3
    ));
    assert!(near(
        placement.canvas_point((0.7, 1.0)),
        placement.transform.apply((1.0, 1.0)),
        1e-3
    ));
}

fn arb_visual() -> impl Strategy<Value = VisualProps> {
    (
        (-0.5f32..0.5, -0.5f32..0.5),
        (0.1f32..3.0, 0.1f32..3.0),
        -360.0f32..360.0,
        (any::<bool>(), any::<bool>()),
        (0.0f32..0.4, 0.0f32..0.4, 0.0f32..0.4, 0.0f32..0.4),
        prop_oneof![
            Just(FitMode::Fit),
            Just(FitMode::Fill),
            Just(FitMode::Stretch)
        ],
    )
        .prop_map(
            |(position, scale, rotation, (h, v), (left, top, right, bottom), fit)| VisualProps {
                position: Animated::constant(Vec2 {
                    x: position.0,
                    y: position.1,
                }),
                scale: Animated::constant(Vec2 {
                    x: scale.0,
                    y: scale.1,
                }),
                rotation: Animated::constant(rotation),
                crop: Animated::constant(CropInsets {
                    left,
                    top,
                    right,
                    bottom,
                }),
                flip: Flip {
                    horizontal: h,
                    vertical: v,
                },
                fit,
                ..VisualProps::default()
            },
        )
}

proptest! {
    /// Without crop the source centre is the layer's pivot: the canvas centre plus position; the
    /// visible corners are the transform of the unit corners; distances scale with |scale|.
    #[test]
    fn placement_properties(visual in arb_visual()) {
        let project = project();
        let catalog = EffectCatalog::default();
        let uncropped = VisualProps { crop: Animated::constant(CropInsets::default()), ..visual.clone() };
        let clip = video_clip(&project, uncropped.clone());
        let placement = source_placement(&project, &clip, Time::ZERO, &catalog).expect("placed");
        let position = uncropped.position.value;
        let centre = placement.canvas_point((0.5, 0.5));
        prop_assert!(near(centre, (1920.0 * (0.5 + position.x), 1080.0 * (0.5 + position.y)), 0.05));

        // Distances scale with |scale|: compare with the same clip at scale 1.
        let unit = VisualProps { scale: Animated::constant(Vec2::ONE), ..uncropped.clone() };
        let base = source_placement(&project, &video_clip(&project, unit), Time::ZERO, &catalog)
            .expect("placed");
        let length = |p: &SourcePlacement, a: (f32, f32), b: (f32, f32)| {
            let (pa, pb) = (p.canvas_point(a), p.canvas_point(b));
            (pa.0 - pb.0).hypot(pa.1 - pb.1)
        };
        let scale = uncropped.scale.value;
        let horizontal = length(&placement, (0.0, 0.5), (1.0, 0.5));
        prop_assert!((horizontal - scale.x.abs() * length(&base, (0.0, 0.5), (1.0, 0.5))).abs() < 0.1);
        let vertical = length(&placement, (0.5, 0.0), (0.5, 1.0));
        prop_assert!((vertical - scale.y.abs() * length(&base, (0.5, 0.0), (0.5, 1.0))).abs() < 0.1);

        // With crop, the corners of the visible part are the transform of the unit corners.
        let cropped = source_placement(&project, &video_clip(&project, visual.clone()), Time::ZERO, &catalog)
            .expect("placed");
        let c = visual.crop.value;
        for (uv, unit) in [
            ((c.left, c.top), (0.0, 0.0)),
            ((1.0 - c.right, c.top), (1.0, 0.0)),
            ((1.0 - c.right, 1.0 - c.bottom), (1.0, 1.0)),
            ((c.left, 1.0 - c.bottom), (0.0, 1.0)),
        ] {
            prop_assert!(near(cropped.canvas_point(uv), cropped.transform.apply(unit), 0.05));
        }
    }
}
