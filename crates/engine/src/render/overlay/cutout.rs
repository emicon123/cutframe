//! The brush of an object cutout over the preview (task 0930, design `local-cutout.md` §7): the
//! stored marks where they are in this frame, and the stroke being drawn. Green keeps, red removes.

use app_core::{ClipId, Project, Vec2};

use super::region::placement_of;
use super::{HALO, HALO_WIDTH, Mesh, Point};
use crate::render::plan::{LayerContent, LayerPlan};

const KEEP: [f32; 4] = [0.2, 0.85, 0.35, 1.0];
const REMOVE: [f32; 4] = [0.95, 0.25, 0.25, 1.0];
/// Radius of a mark, logical pixels.
const MARK_RADIUS: f32 = 5.0;
/// Width of the stroke, logical pixels.
const STROKE_WIDTH: f32 = 6.0;

/// What `setPreviewOverlay.cutout` asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct CutoutTarget {
    pub clip: ClipId,
    /// The stroke so far, in source UV.
    pub draft: Vec<Vec2>,
    /// Whether the stroke keeps or removes.
    pub keep: bool,
}

/// The brush of a [`super::PreviewLayout`], in preview-window pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutCutout {
    /// The stored marks and whether each keeps; empty where the object's track does not reach.
    pub marks: Vec<(Point, bool)>,
    pub stroke: Vec<Point>,
    pub keep: bool,
}

pub(super) fn layout_cutout(
    project: &Project,
    target: &CutoutTarget,
    layer: &LayerPlan,
    to_window: impl Fn(Point) -> Point,
) -> LayoutCutout {
    let placement = placement_of(layer);
    let window = |at: Vec2| to_window(placement.canvas_point((at.x, at.y)));
    LayoutCutout {
        marks: marks(project, target.clip, layer)
            .unwrap_or_default()
            .into_iter()
            .map(|(at, keep)| (window(at), keep))
            .collect(),
        stroke: target.draft.iter().copied().map(window).collect(),
        keep: target.keep,
    }
}

/// The marks of `clip` in the frame of `layer`, in source UV: they move with the object's box.
fn marks(project: &Project, clip: ClipId, layer: &LayerPlan) -> Option<Vec<(Vec2, bool)>> {
    let LayerContent::Video { sample_time, .. } = &layer.content else {
        return None;
    };
    let subject = project.clip(clip)?.1.cutout()?;
    let track = &project.tracked_region(subject.region()?)?.track;
    let (first, last) = track.span();
    if !(first..=last).contains(sample_time) {
        return None;
    }
    let (center, size) = track.value_at(*sample_time);
    let marks = subject.marks().iter().map(|mark| {
        let at = Vec2 {
            x: center.x + (mark.at.x - 0.5) * size.x,
            y: center.y + (mark.at.y - 0.5) * size.y,
        };
        (at, mark.keep)
    });
    Some(marks.collect())
}

pub(super) fn draw_cutout(mesh: &mut Mesh, cutout: &LayoutCutout, ratio: f32) {
    let colour = |keep| if keep { KEEP } else { REMOVE };
    for &(at, keep) in &cutout.marks {
        mesh.disc(at, (MARK_RADIUS + HALO_WIDTH) * ratio, HALO);
        mesh.disc(at, MARK_RADIUS * ratio, colour(keep));
    }
    // One colour over all of the halo, so that the parts of the stroke do not cover each other.
    for (width, colour) in [
        (STROKE_WIDTH + 2.0 * HALO_WIDTH, HALO),
        (STROKE_WIDTH, colour(cutout.keep)),
    ] {
        for &at in &cutout.stroke {
            mesh.disc(at, width / 2.0 * ratio, colour);
        }
        for pair in cutout.stroke.windows(2) {
            mesh.line(pair[0], pair[1], width * ratio, colour);
        }
    }
}

#[cfg(test)]
mod tests {
    use app_core::cutout::{CutoutMark, CutoutSubject};
    use app_core::effects::EffectCatalog;
    use app_core::media::samples;
    use app_core::tracking::{
        RegionSample, RegionTrack, TrackedRegion, TrackedRegionId, TrackedRegionKind,
    };
    use app_core::{Clip, ClipSource, Rgba8, Time};

    use super::super::{PreviewLayout, PreviewOverlay, layout, tessellate};
    use super::*;
    use crate::render::plan::{NoText, build_plan};

    /// 1920 x 1080, a video at 0..4 s with an object that moves right from 1 s to 2 s; one mark that
    /// keeps its middle and one that removes its top left corner.
    fn project() -> (Project, ClipId) {
        let mut p = Project::new("Brush");
        p.media = vec![samples::video(1)];
        let sample = |k: i64| RegionSample {
            time: Time::from_flicks(k * app_core::FLICKS_PER_SECOND / 30),
            center: Vec2 {
                x: 0.25 + (k - 30) as f32 / 60.0,
                y: 0.5,
            },
            size: Vec2 { x: 0.1, y: 0.2 },
        };
        let region = TrackedRegion {
            id: TrackedRegionId::new(),
            media: p.media[0].id,
            kind: TrackedRegionKind::Object,
            number: 1,
            name: None,
            track: RegionTrack {
                samples: (30..=60).map(sample).collect(),
            },
        };
        let mark = |x, y, keep| CutoutMark {
            at: Vec2 { x, y },
            keep,
        };
        let mut clip = Clip::color("v", Time::ZERO, Time::from_seconds(4), Rgba8::BLACK);
        clip.source = ClipSource::media_at(p.media[0].id, Time::ZERO);
        clip.visual.as_mut().unwrap().cutout = CutoutSubject::Object {
            region: region.id,
            marks: vec![mark(0.5, 0.5, true), mark(0.0, 0.0, false)],
        };
        let id = clip.id;
        p.tracked_regions.push(region);
        let main = p.main_index().unwrap();
        p.tracks[main].clips.push(clip);
        p.validate().unwrap();
        (p, id)
    }

    fn shown(p: &Project, overlay: &PreviewOverlay, at: Time) -> PreviewLayout {
        let catalog = EffectCatalog::default();
        let plan = build_plan(p, at, (1920, 1080), &mut NoText);
        // The canvas at half its size, 10 px from the left.
        let rect = [10.0, 0.0, 960.0, 540.0];
        layout(Some(&plan), p, &catalog, rect, overlay)
    }

    fn overlay(clip: ClipId, draft: Vec<Vec2>) -> PreviewOverlay {
        PreviewOverlay {
            cutout: Some(CutoutTarget {
                clip,
                draft,
                keep: false,
            }),
            ..PreviewOverlay::default()
        }
    }

    fn close(a: Point, b: Point) -> bool {
        (a.0 - b.0).abs() < 0.6 && (a.1 - b.1).abs() < 0.6
    }

    #[test]
    fn marks_move_with_the_object_and_the_clip_is_mapped() {
        let (p, clip) = project();
        let overlay = overlay(clip, vec![Vec2 { x: 0.5, y: 0.5 }]);
        let start = shown(&p, &overlay, Time::from_seconds(1));
        let cutout = start.cutout.as_ref().unwrap();
        // The plan samples the middle of a frame: the object is half a frame (8 px) further.
        assert!(close(cutout.marks[0].0, (258.0, 270.0)), "{cutout:?}");
        assert!(close(cutout.marks[1].0, (210.0, 216.0)), "{cutout:?}");
        assert_eq!([cutout.marks[0].1, cutout.marks[1].1], [true, false]);
        assert!(close(cutout.stroke[0], (490.0, 270.0)));
        let region = start.region.as_ref().expect("for the pointer");
        assert_eq!(
            (region.clip, region.draft, region.tracked),
            (clip, None, None)
        );
        assert!(close(region.u, (960.0, 0.0)) && close(region.origin, (10.0, 0.0)));

        let later = shown(
            &p,
            &overlay,
            Time::from_flicks(3 * app_core::FLICKS_PER_SECOND / 2),
        );
        let moved = later.cutout.unwrap().marks[0].0;
        assert!(close(moved, (498.0, 270.0)), "{moved:?}");
        // Outside of the track only the stroke is drawn.
        let outside = shown(&p, &overlay, Time::from_seconds(3)).cutout.unwrap();
        assert_eq!((outside.marks.len(), outside.stroke.len()), (0, 1));
    }

    #[test]
    fn green_keeps_and_red_removes() {
        let (p, clip) = project();
        let nothing = shown(&p, &PreviewOverlay::default(), Time::from_seconds(1));
        assert_eq!((nothing.cutout, nothing.region), (None, None));
        let points = [0.3, f32::NAN, 0.4].map(|x| Vec2 { x, y: 0.5 });
        let overlay = overlay(clip, points.to_vec()).clamped();
        assert_eq!(overlay.cutout.as_ref().unwrap().draft.len(), 2);
        let vertices = tessellate(&shown(&p, &overlay, Time::from_seconds(1)), &overlay);
        let count = |colour| vertices.iter().filter(|v| v.colour == colour).count();
        // A disc has 16 triangles, a line two.
        assert_eq!(count(KEEP), 48, "one mark");
        assert_eq!(count(REMOVE), 48 + 2 * 48 + 6, "one mark and the stroke");
    }
}
