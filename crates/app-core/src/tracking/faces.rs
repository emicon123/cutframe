//! Matching found faces with the stored ones (task 0775, design `region-tracking.md` §14), so
//! running "Find faces" again on the same video adds only faces that are not in the project yet.
//! Pure.

use super::{
    RegionSample, RegionTrack, STORED_CENTER_TOLERANCE, STORED_SIZE_TOLERANCE, TrackedRegion,
    TrackedRegionId, TrackedRegionKind,
};
use crate::media::MediaId;
use crate::props::Vec2;

/// Least mean overlap (intersection over union) of two tracks of the same face.
const SAME_FACE_IOU: f32 = 0.5;
/// Least share of the shorter track's samples during which both tracks exist.
const SAME_FACE_SHARE: f32 = 0.5;

/// Where a found face ends up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// It is this stored region.
    Stored(TrackedRegionId),
    /// It is entry `n` of [`FacePlan::added`].
    New(usize),
}

/// What storing found faces changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FacePlan {
    /// Per found face; `None` when there was no room for it.
    pub of_track: Vec<Option<Slot>>,
    /// Tracks of new regions (thinned), in order.
    pub added: Vec<RegionTrack>,
    /// Stored regions whose track grows, with the new track.
    pub grown: Vec<(TrackedRegionId, RegionTrack)>,
    /// Faces without room.
    pub skipped: usize,
}

/// Matches `tracks` found in `media` with the faces already in `regions`; at most `room` faces
/// are added.
pub fn plan_faces(
    regions: &[TrackedRegion],
    media: MediaId,
    tracks: &[RegionTrack],
    room: usize,
) -> FacePlan {
    let mut plan = FacePlan::default();
    let stored: Vec<&TrackedRegion> = regions
        .iter()
        .filter(|r| r.media == media && r.kind == TrackedRegionKind::Face)
        .collect();
    for track in tracks {
        let best = stored
            .iter()
            .filter_map(|r| similarity(&r.track, track).map(|s| (s, *r)))
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, region)) = best {
            plan.of_track.push(Some(Slot::Stored(region.id)));
            let at = plan.grown.iter().position(|(id, _)| *id == region.id);
            let current = at.map_or(&region.track, |i| &plan.grown[i].1);
            if let Some(track) = union(current, track) {
                match at {
                    Some(i) => plan.grown[i].1 = track,
                    None => plan.grown.push((region.id, track)),
                }
            }
        } else if plan.added.len() < room {
            plan.of_track.push(Some(Slot::New(plan.added.len())));
            plan.added.push(thinned(track));
        } else {
            plan.of_track.push(None);
            plan.skipped += 1;
        }
    }
    plan
}

fn thinned(track: &RegionTrack) -> RegionTrack {
    track.thinned(STORED_CENTER_TOLERANCE, STORED_SIZE_TOLERANCE)
}

/// Mean overlap of the two tracks while both exist; `None` when they are not the same face.
/// `found` is dense (a sample per analysed frame), `stored` is thinned.
fn similarity(stored: &RegionTrack, found: &RegionTrack) -> Option<f32> {
    let (first, last) = stored.span();
    let shared: Vec<&RegionSample> = found
        .samples
        .iter()
        .filter(|s| first <= s.time && s.time <= last)
        .collect();
    if shared.is_empty() {
        // A face of one frame inside the found track.
        let (a, b) = found.span();
        if stored.samples.len() != 1 || first < a || first > b {
            return None;
        }
        let s = stored.samples[0];
        let overlap = iou(found.value_at(first), (s.center, s.size));
        return (overlap >= SAME_FACE_IOU).then_some(overlap);
    }
    // The shorter track's length in samples of the found one's grid.
    let (a, b) = found.span();
    let ratio = |x: i64, y: i64| if y <= 0 { 1.0 } else { x as f32 / y as f32 };
    let both = (last.min(b) - first.max(a)).flicks();
    let shorter = (last - first).min(b - a).flicks();
    if ratio(both, shorter) < SAME_FACE_SHARE {
        return None;
    }
    let mean = shared
        .iter()
        .map(|s| iou(stored.value_at(s.time), (s.center, s.size)))
        .sum::<f32>()
        / shared.len() as f32;
    (mean >= SAME_FACE_IOU).then_some(mean)
}

/// `stored` continued by the samples of `found` outside its span; `None` when it does not reach
/// further.
fn union(stored: &RegionTrack, found: &RegionTrack) -> Option<RegionTrack> {
    let (first, last) = stored.span();
    let before = found.samples.iter().filter(|s| s.time < first);
    let after = found.samples.iter().filter(|s| s.time > last);
    let samples: Vec<RegionSample> = before
        .chain(&stored.samples)
        .chain(after)
        .copied()
        .collect();
    if samples.len() == stored.samples.len() {
        return None;
    }
    let track = thinned(&RegionTrack { samples });
    track.check().then_some(track)
}

/// Intersection over union of two boxes (centre, size).
fn iou(a: (Vec2, Vec2), b: (Vec2, Vec2)) -> f32 {
    let shared = |ca: f32, sa: f32, cb: f32, sb: f32| {
        ((ca + sa / 2.0).min(cb + sb / 2.0) - (ca - sa / 2.0).max(cb - sb / 2.0)).max(0.0)
    };
    let both = shared(a.0.x, a.1.x, b.0.x, b.1.x) * shared(a.0.y, a.1.y, b.0.y, b.1.y);
    let either = a.1.x * a.1.y + b.1.x * b.1.y - both;
    if either > 0.0 { both / either } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Time;
    use crate::tracking::ANALYSIS_STEP;

    /// A face at y `y` moving right, on analysis frames `from..=to`.
    fn face(from: i64, to: i64, y: f32) -> RegionTrack {
        RegionTrack {
            samples: (from..=to)
                .map(|k| RegionSample {
                    time: Time::from_flicks(k * ANALYSIS_STEP.flicks()),
                    center: Vec2 {
                        x: 0.2 + 0.005 * k as f32,
                        y,
                    },
                    size: Vec2 { x: 0.1, y: 0.13 },
                })
                .collect(),
        }
    }

    fn stored(media: MediaId, track: &RegionTrack) -> TrackedRegion {
        TrackedRegion {
            id: TrackedRegionId::new(),
            media,
            kind: TrackedRegionKind::Face,
            number: 1,
            name: None,
            track: thinned(track),
        }
    }

    #[test]
    fn a_face_found_again_is_the_stored_one_and_grows_when_it_reaches_further() {
        let media = MediaId::new();
        let regions = [stored(media, &face(20, 60, 0.3))];
        let same = plan_faces(&regions, media, &[face(20, 60, 0.3)], 9);
        assert_eq!(same.of_track, [Some(Slot::Stored(regions[0].id))]);
        assert!(same.added.is_empty() && same.grown.is_empty());

        // The clip was trimmed out: the same face, longer at both ends.
        let more = plan_faces(&regions, media, &[face(0, 90, 0.3)], 9);
        assert!(more.added.is_empty());
        let (id, track) = &more.grown[0];
        assert_eq!(*id, regions[0].id);
        assert_eq!(track.span(), face(0, 90, 0.3).span());
        assert!(track.check());

        // The clip was trimmed in: nothing to do.
        let less = plan_faces(&regions, media, &[face(30, 40, 0.3)], 9);
        assert!(less.added.is_empty() && less.grown.is_empty());
    }

    #[test]
    fn other_faces_times_and_media_are_new_and_room_is_respected() {
        let media = MediaId::new();
        let regions = [stored(media, &face(20, 60, 0.3))];
        // Somewhere else in the picture; the same place later; one that barely meets it.
        let found = [face(20, 60, 0.7), face(80, 120, 0.3), face(58, 120, 0.3)];
        let plan = plan_faces(&regions, media, &found, 2);
        assert_eq!(
            plan.of_track,
            [Some(Slot::New(0)), Some(Slot::New(1)), None]
        );
        assert_eq!(plan.skipped, 1);
        let other = plan_faces(&regions, MediaId::new(), &[face(20, 60, 0.3)], 9);
        assert_eq!(other.of_track, [Some(Slot::New(0))]);
    }

    #[test]
    fn a_face_of_one_frame_matches_the_track_through_it() {
        let media = MediaId::new();
        // Stored from a freeze frame, then found in the whole clip, and the other way round.
        let regions = [stored(media, &face(30, 30, 0.3))];
        let plan = plan_faces(&regions, media, &[face(0, 90, 0.3)], 9);
        assert_eq!(plan.of_track, [Some(Slot::Stored(regions[0].id))]);
        assert_eq!(plan.grown[0].1.span(), face(0, 90, 0.3).span());
        let regions = [stored(media, &face(0, 90, 0.3))];
        let plan = plan_faces(&regions, media, &[face(30, 30, 0.3)], 9);
        assert_eq!(plan.of_track, [Some(Slot::Stored(regions[0].id))]);
        assert!(plan.grown.is_empty());
    }
}
