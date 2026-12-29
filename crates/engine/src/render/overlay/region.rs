//! The tracking box over the preview (task 0766, design `region-tracking.md` §6): the source-UV
//! mapping of the clip being tracked (the UI turns a drag into a box with it), the box the user is
//! drawing (white) and the box of a stored tracked region at the frame (yellow). Pure geometry;
//! [`super::tessellate`] draws the result.

use app_core::placement::SourcePlacement;
use app_core::tracking::{ANALYSIS_STEP, TrackedRegionId};
use app_core::{ClipId, Project, Time, Vec2};

use super::{HALO, HALO_WIDTH, Mesh, OUTLINE_WIDTH, Point, WHITE, add, mul, sub};
use crate::render::plan::{LayerContent, LayerPlan};

/// The tracked box's colour (`#FFD400`).
const YELLOW: [f32; 4] = [1.0, 0.831, 0.0, 1.0];
/// Fill of the box being drawn: white at 15 %.
const DRAFT_FILL: [f32; 4] = [1.0, 1.0, 1.0, 0.15];
/// Width of the tracked box's outline, logical pixels.
const TRACKED_WIDTH: f32 = 1.5;
/// Fill of a chosen face: yellow at 20 %.
const CHOSEN_FILL: [f32; 4] = [1.0, 0.831, 0.0, 0.2];
/// Width of a chosen face's outline, logical pixels.
const CHOSEN_WIDTH: f32 = 2.5;
/// The plate of an unchosen face's number, and the digits of a chosen one.
const TAG_DARK: [f32; 4] = [0.08, 0.08, 0.08, 0.9];

/// A box in a clip's source picture: centre and size in 0..1 (x right, y down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionBox {
    pub center: Vec2,
    pub size: Vec2,
}

/// What `setPreviewOverlay.region` asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionTarget {
    pub clip: ClipId,
    /// The box being drawn (source UV).
    pub draft: Option<RegionBox>,
    /// A stored region whose box at the frame is drawn.
    pub tracked: Option<TrackedRegionId>,
}

/// The tracking box of a [`super::PreviewLayout`], in preview-window pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutRegion {
    pub clip: ClipId,
    /// The window point of the clip's source UV (0, 0) and the window vectors of +1 u and +1 v
    /// (the whole uncropped source): `window = origin + u * uv.x + v * uv.y`.
    pub origin: Point,
    pub u: Point,
    pub v: Point,
    /// The draft box's corners (top left, top right, bottom right, bottom left of the box in
    /// source space), when drawn.
    pub draft: Option<[Point; 4]>,
    /// The stored region's box at the frame, when the frame's media time is inside its span.
    pub tracked: Option<[Point; 4]>,
}

/// One face to draw a box around.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceMark {
    pub region: TrackedRegionId,
    /// The user ticked it.
    pub chosen: bool,
}

/// What `setPreviewOverlay.faces` asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct FacesTarget {
    pub clip: ClipId,
    pub marks: Vec<FaceMark>,
}

/// A face's box on screen, in preview-window pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutFace {
    pub region: TrackedRegionId,
    /// The number drawn on it (`TrackedRegion::number`).
    pub number: u32,
    pub chosen: bool,
    /// Top left, top right, bottom right, bottom left of the box in source space.
    pub corners: [Point; 4],
}

/// Where the source picture of `layer` is on the canvas.
pub(super) fn placement_of(layer: &LayerPlan) -> SourcePlacement {
    SourcePlacement {
        transform: layer.transform,
        crop: layer.crop,
        stabilize: layer.stabilize,
    }
}

/// The boxes of `target`'s faces that are in the picture `layer` shows. A face seen in one frame
/// only (a photo, a freeze frame) is there for the whole layer.
pub(super) fn layout_faces(
    project: &Project,
    target: &FacesTarget,
    layer: &LayerPlan,
    to_window: impl Fn(Point) -> Point,
) -> Vec<LayoutFace> {
    let (media, sample_time) = match &layer.content {
        LayerContent::Video {
            media, sample_time, ..
        } => (*media, Some(*sample_time)),
        LayerContent::Image { media, .. } => (*media, None),
        _ => return Vec::new(),
    };
    let placement = placement_of(layer);
    let half = Time::from_flicks(ANALYSIS_STEP.flicks() / 2);
    target
        .marks
        .iter()
        .filter_map(|mark| {
            let region = project
                .tracked_region(mark.region)
                .filter(|r| r.media == media)?;
            let (first, last) = region.track.span();
            let time = match sample_time {
                Some(t) if region.track.samples.len() > 1 => {
                    // As long as its blur would be visible.
                    (first - half <= t && t <= last + half).then_some(t)?
                }
                _ => first,
            };
            let (center, size) = region.track.value_at(time);
            let (hx, hy) = (size.x / 2.0, size.y / 2.0);
            Some(LayoutFace {
                region: region.id,
                number: region.number,
                chosen: mark.chosen,
                corners: [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)]
                    .map(|(x, y)| to_window(placement.canvas_point((center.x + x, center.y + y)))),
            })
        })
        .collect()
}

/// Draws the face boxes: white and thin when not chosen, yellow, thick and lightly filled when
/// chosen, each with its number on a tag at the top left.
pub(super) fn draw_faces(mesh: &mut Mesh, faces: &[LayoutFace], ratio: f32) {
    // Chosen ones last, so they stay on top where boxes overlap.
    for chosen in [false, true] {
        for face in faces.iter().filter(|f| f.chosen == chosen) {
            let (width, colour) = if chosen {
                mesh.quad(face.corners, CHOSEN_FILL);
                (CHOSEN_WIDTH, YELLOW)
            } else {
                (OUTLINE_WIDTH, WHITE)
            };
            mesh.outline(&face.corners, (width + 2.0 * HALO_WIDTH) * ratio, HALO);
            mesh.outline(&face.corners, width * ratio, colour);
            let (tag, ink) = if chosen {
                (YELLOW, TAG_DARK)
            } else {
                (TAG_DARK, WHITE)
            };
            let min = |axis: fn(&Point) -> f32| {
                face.corners.iter().map(axis).fold(f32::INFINITY, f32::min)
            };
            draw_number(
                mesh,
                (min(|p| p.0), min(|p| p.1)),
                face.number,
                ratio,
                tag,
                ink,
            );
        }
    }
}

/// The seven segments of a digit, `(x0, y0, x1, y1)` in digit widths and half heights.
const SEGMENTS: [(f32, f32, f32, f32); 7] = [
    (0.0, 0.0, 1.0, 0.0),
    (1.0, 0.0, 1.0, 1.0),
    (1.0, 1.0, 1.0, 2.0),
    (0.0, 2.0, 1.0, 2.0),
    (0.0, 1.0, 0.0, 2.0),
    (0.0, 0.0, 0.0, 1.0),
    (0.0, 1.0, 1.0, 1.0),
];
/// Per digit, which of [`SEGMENTS`] are lit (bit `n` = segment `n`).
const DIGITS: [u8; 10] = [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 0x07, 0x7f, 0x6f];

/// `number` on a `tag`-coloured plate whose top left corner is `at`. The overlay draws only
/// triangles, so the digits are made of strokes.
fn draw_number(mesh: &mut Mesh, at: Point, number: u32, ratio: f32, tag: [f32; 4], ink: [f32; 4]) {
    let digits: Vec<usize> = number
        .to_string()
        .bytes()
        .map(|b| usize::from(b - b'0'))
        .collect();
    let (width, half, gap, pad) = (5.0 * ratio, 4.5 * ratio, 4.0 * ratio, 4.0 * ratio);
    let count = digits.len() as f32;
    let plate = (
        count * width + (count - 1.0) * gap + 2.0 * pad,
        2.0 * half + 2.0 * pad,
    );
    mesh.rect(at, add(at, plate), tag);
    for (n, digit) in digits.into_iter().enumerate() {
        let origin = add(at, (pad + n as f32 * (width + gap), pad));
        for (bit, (x0, y0, x1, y1)) in SEGMENTS.into_iter().enumerate() {
            if DIGITS[digit] & (1 << bit) != 0 {
                let point = |x: f32, y: f32| add(origin, (x * width, y * half));
                mesh.line(point(x0, y0), point(x1, y1), 1.5 * ratio, ink);
            }
        }
    }
}

/// The tracking box of `target` on its exposed `layer`. `to_window` maps canvas to window
/// pixels.
pub(super) fn layout_region(
    project: &Project,
    target: RegionTarget,
    layer: &LayerPlan,
    to_window: impl Fn(Point) -> Point,
) -> Option<LayoutRegion> {
    let (media, sample_time) = match &layer.content {
        LayerContent::Video {
            media, sample_time, ..
        } => (Some(*media), Some(*sample_time)),
        LayerContent::Image { media, .. } => (Some(*media), None),
        _ => return None,
    };
    let placement = placement_of(layer);
    let origin = to_window(placement.canvas_point((0.0, 0.0)));
    let u = sub(to_window(placement.canvas_point((1.0, 0.0))), origin);
    let v = sub(to_window(placement.canvas_point((0.0, 1.0))), origin);
    let window = |(x, y): Point| add(origin, add(mul(u, x), mul(v, y)));
    let corners = |center: Vec2, size: Vec2| {
        let (hx, hy) = (size.x / 2.0, size.y / 2.0);
        [
            (center.x - hx, center.y - hy),
            (center.x + hx, center.y - hy),
            (center.x + hx, center.y + hy),
            (center.x - hx, center.y + hy),
        ]
        .map(window)
    };
    let draft = target.draft.map(|b| corners(b.center, b.size));
    let tracked = target
        .tracked
        .and_then(|id| project.tracked_region(id))
        .filter(|region| Some(region.media) == media)
        .zip(sample_time)
        .and_then(|(region, t)| {
            let (first, last) = region.track.span();
            (first <= t && t <= last).then(|| {
                let (center, size) = region.track.value_at(t);
                corners(center, size)
            })
        });
    Some(LayoutRegion {
        clip: target.clip,
        origin,
        u,
        v,
        draft,
        tracked,
    })
}

/// Draws the tracked box (yellow on a halo), then the draft box (light fill, white on a halo).
pub(super) fn draw_region(mesh: &mut Mesh, region: &LayoutRegion, ratio: f32) {
    if let Some(corners) = &region.tracked {
        mesh.outline(corners, (TRACKED_WIDTH + 2.0 * HALO_WIDTH) * ratio, HALO);
        mesh.outline(corners, TRACKED_WIDTH * ratio, YELLOW);
    }
    if let Some(corners) = &region.draft {
        mesh.quad(*corners, DRAFT_FILL);
        mesh.outline(corners, (OUTLINE_WIDTH + 2.0 * HALO_WIDTH) * ratio, HALO);
        mesh.outline(corners, OUTLINE_WIDTH * ratio, WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{PreviewOverlay, layout, tessellate};
    use super::*;
    use crate::render::plan::{NoText, build_plan};
    use app_core::effects::EffectCatalog;
    use app_core::media::samples;
    use app_core::tracking::{RegionSample, RegionTrack, TrackedRegion, TrackedRegionKind};
    use app_core::{Animated, Clip, ClipSource, Flip, Rgba8, Track, TrackKind};

    /// A 1920 x 1080 project with the 5 s video on the main track (0..4 s), rotated 90 degrees
    /// and flipped as asked, a hidden-free overlay card on top, and a region over media 1..2 s.
    fn project(rotation: f32, flip: bool) -> (Project, ClipId, TrackedRegionId) {
        let mut p = Project::new("Region");
        p.media = vec![samples::video(1)];
        let mut clip = Clip::color("v", Time::ZERO, Time::from_seconds(4), Rgba8::BLACK);
        clip.source = ClipSource::media_at(p.media[0].id, Time::ZERO);
        let visual = clip.visual.as_mut().unwrap();
        visual.rotation = Animated::constant(rotation);
        visual.flip = Flip {
            horizontal: flip,
            vertical: false,
        };
        let id = clip.id;
        let main = p.main_index().unwrap();
        p.tracks[main].clips.push(clip);
        p.tracks.insert(0, Track::new(TrackKind::Video, "Video 2"));
        let step = app_core::FLICKS_PER_SECOND / 30;
        let samples = (30..=60)
            .map(|k| RegionSample {
                time: Time::from_flicks(k * step),
                center: Vec2 { x: 0.25, y: 0.5 },
                size: Vec2 { x: 0.1, y: 0.2 },
            })
            .collect();
        let region = TrackedRegion {
            id: TrackedRegionId::new(),
            media: p.media[0].id,
            kind: TrackedRegionKind::Object,
            number: 1,
            name: None,
            track: RegionTrack { samples },
        };
        let region_id = region.id;
        p.tracked_regions.push(region);
        (p, id, region_id)
    }

    fn overlay(clip: ClipId, tracked: Option<TrackedRegionId>) -> PreviewOverlay {
        PreviewOverlay {
            region: Some(RegionTarget {
                clip,
                draft: Some(RegionBox {
                    center: Vec2 { x: 0.5, y: 0.5 },
                    size: Vec2 { x: 0.5, y: 0.5 },
                }),
                tracked,
            }),
            ..PreviewOverlay::default()
        }
    }

    fn near(a: Point, b: Point) -> bool {
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01
    }

    #[test]
    fn the_region_is_laid_out_without_handles_and_follows_rotation_and_flip() {
        let catalog = EffectCatalog::default();
        // A window that shows the canvas at half size.
        let rect = [0.0, 0.0, 960.0, 540.0];
        let (p, clip, _) = project(0.0, false);
        let plan = build_plan(&p, Time::from_seconds(1), (960, 540), &mut NoText);
        let laid_out = layout(Some(&plan), &p, &catalog, rect, &overlay(clip, None));
        assert!(laid_out.handles.is_none());
        let region = laid_out.region.expect("laid out");
        assert!(near(region.origin, (0.0, 0.0)));
        assert!(near(region.u, (960.0, 0.0)) && near(region.v, (0.0, 540.0)));
        let draft = region.draft.unwrap();
        assert!(near(draft[0], (240.0, 135.0)) && near(draft[2], (720.0, 405.0)));

        // Rotated a quarter turn clockwise: +u points down; flipped: +u points left.
        let (p, clip, _) = project(90.0, false);
        let plan = build_plan(&p, Time::from_seconds(1), (960, 540), &mut NoText);
        let region = layout(Some(&plan), &p, &catalog, rect, &overlay(clip, None))
            .region
            .unwrap();
        assert!(
            region.u.0.abs() < 0.01 && region.u.1 > 0.0,
            "{:?}",
            region.u
        );
        let (p, clip, _) = project(0.0, true);
        let plan = build_plan(&p, Time::from_seconds(1), (960, 540), &mut NoText);
        let region = layout(Some(&plan), &p, &catalog, rect, &overlay(clip, None))
            .region
            .unwrap();
        assert!(region.u.0 < 0.0, "{:?}", region.u);
    }

    #[test]
    fn the_tracked_box_is_drawn_only_inside_its_span() {
        let catalog = EffectCatalog::default();
        let rect = [0.0, 0.0, 960.0, 540.0];
        let (p, clip, region) = project(0.0, false);
        let at = |seconds: f64| {
            let plan = build_plan(
                &p,
                Time::from_flicks((seconds * app_core::FLICKS_PER_SECOND as f64) as i64),
                (960, 540),
                &mut NoText,
            );
            layout(
                Some(&plan),
                &p,
                &catalog,
                rect,
                &overlay(clip, Some(region)),
            )
        };
        let inside = at(1.5);
        let tracked = inside.region.as_ref().unwrap().tracked.unwrap();
        assert!(near(tracked[0], (192.0, 216.0)), "{tracked:?}");
        let mesh = tessellate(&inside, &overlay(clip, Some(region)));
        assert!(mesh.iter().any(|v| v.colour == YELLOW));
        assert!(mesh.iter().any(|v| v.colour == DRAFT_FILL));
        let outside = at(3.0);
        assert!(outside.region.as_ref().unwrap().tracked.is_none());
        let mesh = tessellate(&outside, &overlay(clip, Some(region)));
        assert!(!mesh.iter().any(|v| v.colour == YELLOW));
    }

    #[test]
    fn face_boxes_are_laid_out_while_the_face_is_there_and_show_the_choice() {
        let catalog = EffectCatalog::default();
        let rect = [0.0, 0.0, 960.0, 540.0];
        let (mut p, clip, first) = project(0.0, false);
        let mut second = p.tracked_regions[0].clone();
        second.id = TrackedRegionId::new();
        second.number = 27;
        for sample in &mut second.track.samples {
            sample.center.x = 0.75;
        }
        let second_id = second.id;
        p.tracked_regions.push(second);
        let overlay = |chosen: bool| PreviewOverlay {
            faces: Some(FacesTarget {
                clip,
                marks: vec![
                    FaceMark {
                        region: first,
                        chosen,
                    },
                    FaceMark {
                        region: second_id,
                        chosen: false,
                    },
                    // Deleted meanwhile.
                    FaceMark {
                        region: TrackedRegionId::new(),
                        chosen: true,
                    },
                ],
            }),
            ..PreviewOverlay::default()
        };
        let at = |seconds: i64, chosen: bool| {
            let plan = build_plan(&p, Time::from_seconds(seconds), (960, 540), &mut NoText);
            layout(Some(&plan), &p, &catalog, rect, &overlay(chosen))
        };
        let there = at(1, true);
        assert_eq!(there.faces.len(), 2);
        assert_eq!(
            (there.faces[0].region, there.faces[0].chosen),
            (first, true)
        );
        assert!(near(there.faces[0].corners[0], (192.0, 216.0)));
        assert!(near(there.faces[0].corners[2], (288.0, 324.0)));
        assert_eq!(there.faces[1].number, 27);
        let filled = |mesh: Vec<super::super::OverlayVertex>| {
            mesh.iter().filter(|v| v.colour == CHOSEN_FILL).count()
        };
        assert_eq!(filled(tessellate(&there, &overlay(true))), 6, "one box");
        assert_eq!(filled(tessellate(&at(1, false), &overlay(false))), 0);
        // The region ends at media 2 s.
        assert!(at(3, true).faces.is_empty());
    }

    #[test]
    fn a_hidden_clip_has_no_region() {
        let catalog = EffectCatalog::default();
        let (mut p, clip, _) = project(0.0, false);
        let main = p.main_index().unwrap();
        p.tracks[main].hidden = true;
        let plan = build_plan(&p, Time::from_seconds(1), (960, 540), &mut NoText);
        let laid_out = layout(
            Some(&plan),
            &p,
            &catalog,
            [0.0, 0.0, 960.0, 540.0],
            &overlay(clip, None),
        );
        assert!(laid_out.region.is_none());
    }
}
