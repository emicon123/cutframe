//! The tracking box over the preview (task 0766, design `region-tracking.md` §6): the source-UV
//! mapping of the clip being tracked (the UI turns a drag into a box with it), the box the user is
//! drawing (white) and the box of a stored tracked region at the frame (yellow). Pure geometry;
//! [`super::tessellate`] draws the result.

use app_core::placement::SourcePlacement;
use app_core::tracking::TrackedRegionId;
use app_core::{ClipId, Project, Vec2};

use super::{HALO, HALO_WIDTH, Mesh, OUTLINE_WIDTH, Point, WHITE, add, mul, sub};
use crate::render::plan::{LayerContent, LayerPlan};

/// The tracked box's colour (`#FFD400`).
const YELLOW: [f32; 4] = [1.0, 0.831, 0.0, 1.0];
/// Fill of the box being drawn: white at 15 %.
const DRAFT_FILL: [f32; 4] = [1.0, 1.0, 1.0, 0.15];
/// Width of the tracked box's outline, logical pixels.
const TRACKED_WIDTH: f32 = 1.5;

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

/// The tracking box of `target` on its exposed `layer`. `to_window` maps canvas to window
/// pixels.
pub(super) fn layout_region(
    project: &Project,
    target: RegionTarget,
    layer: &LayerPlan,
    to_window: impl Fn(Point) -> Point,
) -> Option<LayoutRegion> {
    let (media, sample_time) = match layer.content {
        LayerContent::Video {
            media, sample_time, ..
        } => (Some(media), Some(sample_time)),
        LayerContent::Image { media, .. } => (Some(media), None),
        _ => return None,
    };
    let placement = SourcePlacement {
        transform: layer.transform,
        crop: layer.crop,
        stabilize: layer.stabilize,
    };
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
    use app_core::{Animated, Clip, ClipSource, Flip, Rgba8, Time, Track, TrackKind};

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
