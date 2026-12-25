//! The classical face tracker (ADR-0013 §5, design `face-tracking.md` §5.3): links per-frame
//! detections into [`RegionTrack`]s by predicted-box IoU or centre distance with greedy
//! matching, bridges short misses, drops short tracks, and smooths the rest. Pure and
//! deterministic.

use app_core::Time;
use app_core::Vec2;
use app_core::tracking::{MAX_SAMPLE_GAP, RegionSample, RegionTrack};

use crate::detect::{Face, iou};

/// Most face tracks one run blurs (design §5.4): each is three GPU passes at source size.
pub const MAX_TRACKS: usize = 8;

/// Least share of a track's analysed frames that must have a detection of their own (the rest is
/// gap fill), so a box that flickers in and out (a cartoon face on a poster, a pattern) is not
/// blurred (design §5.3, from the real-clip check of 2026-12-15).
pub const MIN_DETECTION_RATIO: f32 = 0.5;

/// How detections become tracks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackerOptions {
    /// Detections below this score are ignored.
    pub min_score: f32,
    /// A detection continues a track when its IoU with the track's predicted box is at least
    /// this, or its centre is within half the larger box of the prediction.
    pub match_iou: f32,
    /// A track survives this long without a detection (at most [`MAX_SAMPLE_GAP`]).
    pub max_gap: Time,
    /// Tracks shorter than this are dropped (false positives).
    pub min_length: Time,
    /// Tracks with fewer detections are dropped.
    pub min_detections: u32,
    /// Tracks where fewer than this share of the frames from first to last detection have a
    /// detection are dropped ([`MIN_DETECTION_RATIO`]).
    pub min_detection_ratio: f32,
    /// Where two faces meet closely enough that the boxes alone cannot tell who is who
    /// afterwards, end both tracks and start new ones (task 0775: the user chooses single faces,
    /// so a track must never change from one person to another). `false` when every face is
    /// blurred anyway.
    pub split_meetings: bool,
}

impl Default for TrackerOptions {
    /// For video: design §5.3 defaults.
    fn default() -> Self {
        Self {
            min_score: 0.6,
            match_iou: 0.3,
            max_gap: Time::from_seconds(1),
            min_length: Time::from_flicks(app_core::FLICKS_PER_SECOND * 3 / 10),
            min_detections: 3,
            min_detection_ratio: MIN_DETECTION_RATIO,
            split_meetings: false,
        }
    }
}

impl TrackerOptions {
    /// For a single picture (photo, freeze frame): every confident face is a track.
    pub fn still() -> Self {
        Self {
            min_length: Time::ZERO,
            min_detections: 1,
            ..Self::default()
        }
    }
}

/// A track being built: its observations (frame index, face).
#[derive(Debug, Clone)]
struct Live {
    observations: Vec<(usize, Face)>,
    /// It is (or was, since its last detection) mixed up with another face
    /// ([`TrackerOptions::split_meetings`]).
    met: bool,
    /// One end of it is such a meeting: part of a longer track, so it is kept however short.
    cut: bool,
}

impl Live {
    fn new(frame: usize, face: Face) -> Self {
        Self {
            observations: vec![(frame, face)],
            met: false,
            cut: false,
        }
    }

    fn last(&self) -> (usize, Face) {
        self.observations[self.observations.len() - 1]
    }

    /// The box expected at `frame`: the last centre moved on by the velocity of the last two
    /// observations, the velocity halved for every frame without a detection; the size of the
    /// last observation.
    fn predicted(&self, frames: &[(Time, Vec<Face>)], frame: usize) -> Face {
        let (i1, f1) = self.last();
        let mut face = f1;
        if self.observations.len() >= 2 {
            let (i0, f0) = self.observations[self.observations.len() - 2];
            let dt = (frames[i1].0 - frames[i0].0).flicks() as f32;
            if dt > 0.0 {
                let mut damping = 1.0;
                for j in i1 + 1..=frame {
                    let k = (frames[j].0 - frames[j - 1].0).flicks() as f32 / dt * damping;
                    face.center.x += (f1.center.x - f0.center.x) * k;
                    face.center.y += (f1.center.y - f0.center.y) * k;
                    damping *= 0.5;
                }
            }
        }
        face
    }

    /// Frames since the last detection, not counting `frame` itself.
    fn missed(&self, frame: usize) -> usize {
        (frame - self.last().0).saturating_sub(1)
    }
}

/// Matching cost of `detection` against `predicted`, or `None` when they may not match. The
/// centre-distance gate is half the larger box, widened by half of that for every missed frame
/// (the prediction loses track of a moving face while it is not seen).
fn cost(predicted: &Face, detection: &Face, match_iou: f32, missed: usize) -> Option<(f32, f32)> {
    let overlap = iou(predicted.bounds(), detection.bounds());
    let dx = (predicted.center.x - detection.center.x).abs();
    let dy = (predicted.center.y - detection.center.y).abs();
    let gate = 0.5 * (1.0 + 0.5 * missed as f32);
    let near = dx <= gate * predicted.size.x.max(detection.size.x)
        && dy <= gate * predicted.size.y.max(detection.size.y);
    (overlap >= match_iou || near).then_some((1.0 - overlap, dx.hypot(dy)))
}

/// Links per-frame detections into tracks (media time). `frames` are the analysed frames in time
/// order (an empty list for a frame without faces); every returned track satisfies
/// [`RegionTrack::check`] and has one sample per analysed frame from its first to its last
/// detection. Tracks are ordered by first appearance, then by size (largest first).
pub fn track_faces(frames: &[(Time, Vec<Face>)], options: &TrackerOptions) -> Vec<RegionTrack> {
    track_faces_counted(frames, options).0
}

/// [`track_faces`], and how many times a track was cut because two faces met
/// ([`TrackerOptions::split_meetings`]).
pub fn track_faces_counted(
    frames: &[(Time, Vec<Face>)],
    options: &TrackerOptions,
) -> (Vec<RegionTrack>, u32) {
    let mut cuts = 0;
    let max_gap = options.max_gap.min(MAX_SAMPLE_GAP);
    let mut live: Vec<Live> = Vec::new();
    let mut ended: Vec<Live> = Vec::new();
    for (index, (time, faces)) in frames.iter().enumerate() {
        // End tracks that missed too long.
        let (keep, stale): (Vec<Live>, Vec<Live>) = live
            .into_iter()
            .partition(|track| *time - frames[track.last().0].0 <= max_gap);
        live = keep;
        ended.extend(stale);
        let detections: Vec<Face> = faces
            .iter()
            .copied()
            .filter(|f| f.score >= options.min_score && f.size.x > 0.0 && f.size.y > 0.0)
            .collect();
        // Greedy assignment by ascending cost.
        let mut pairs: Vec<(f32, f32, usize, usize)> = Vec::new();
        let predictions: Vec<Face> = live.iter().map(|t| t.predicted(frames, index)).collect();
        for (t, track) in live.iter().enumerate() {
            let predicted = predictions[t];
            for (d, detection) in detections.iter().enumerate() {
                if let Some((c, distance)) = cost(
                    &predicted,
                    detection,
                    options.match_iou,
                    track.missed(index),
                ) {
                    pairs.push((c, distance, t, d));
                }
            }
        }
        pairs.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(a.1.total_cmp(&b.1))
                .then(a.2.cmp(&b.2))
                .then(a.3.cmp(&b.3))
        });
        let mut track_used: Vec<Option<usize>> = vec![None; live.len()];
        let mut detection_used = vec![false; detections.len()];
        for (_, _, t, d) in pairs {
            if track_used[t].is_some() || detection_used[d] {
                continue;
            }
            track_used[t] = Some(d);
            detection_used[d] = true;
            live[t].observations.push((index, detections[d]));
        }
        if options.split_meetings {
            let meeting = meetings(&predictions, &detections, &track_used, options.match_iou);
            for (t, now) in meeting.into_iter().enumerate() {
                if now {
                    live[t].met = true;
                } else if live[t].met && track_used[t].is_some() {
                    // Apart again: who is who is a guess, so a new track starts here.
                    let Some((_, face)) = live[t].observations.pop() else {
                        continue;
                    };
                    let mut next = Live::new(index, face);
                    next.cut = true;
                    let mut before = std::mem::replace(&mut live[t], next);
                    before.cut = true;
                    ended.push(before);
                    cuts += 1;
                }
            }
        }
        for (d, detection) in detections.into_iter().enumerate() {
            if !detection_used[d] {
                live.push(Live::new(index, detection));
            }
        }
    }
    ended.extend(live);
    let mut tracks: Vec<(Time, f32, RegionTrack)> = ended
        .into_iter()
        .filter(|track| {
            if track.cut {
                return track.observations.len() >= 2;
            }
            let first = frames[track.observations[0].0].0;
            let last = frames[track.last().0].0;
            let span = track.last().0 - track.observations[0].0 + 1;
            let ratio = track.observations.len() as f32 / span as f32;
            track.observations.len() as u32 >= options.min_detections
                && last - first >= options.min_length
                && ratio >= options.min_detection_ratio
        })
        .map(|track| {
            let samples = finish(frames, &track);
            let first = samples[0].time;
            let area =
                samples.iter().map(|s| s.size.x * s.size.y).sum::<f32>() / samples.len() as f32;
            (first, area, RegionTrack { samples })
        })
        .collect();
    tracks.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
    (
        tracks.into_iter().map(|(_, _, track)| track).collect(),
        cuts,
    )
}

/// Which tracks cannot be told from another one on this frame: two tracks whose detections would
/// fit about as well the other way round, or a track without a detection where the face of
/// another track is (one face hides the other).
fn meetings(
    predictions: &[Face],
    detections: &[Face],
    matched: &[Option<usize>],
    match_iou: f32,
) -> Vec<bool> {
    /// How much worse (in summed `1 - IoU`) the swapped assignment may be and still count: with
    /// perfect predictions, two boxes overlapping by an IoU of 0.45 or more, so also two people
    /// who walk past each other at a steady speed. Cutting too often costs the user one more tick;
    /// too rarely, it blurs the wrong person.
    const MARGIN: f32 = 1.1;
    let fit = |t: usize, d: usize| cost(&predictions[t], &detections[d], match_iou, 0);
    let mut met = vec![false; predictions.len()];
    for a in 0..predictions.len() {
        for b in a + 1..predictions.len() {
            let mixed = match (matched[a], matched[b]) {
                (Some(da), Some(db)) => match (fit(a, db), fit(b, da)) {
                    (Some(x), Some(y)) => {
                        let own = |t, d| fit(t, d).map_or(1.0, |c| c.0);
                        x.0 + y.0 <= own(a, da) + own(b, db) + MARGIN
                    }
                    _ => false,
                },
                (Some(da), None) => fit(b, da).is_some(),
                (None, Some(db)) => fit(a, db).is_some(),
                (None, None) => false,
            };
            if mixed {
                met[a] = true;
                met[b] = true;
            }
        }
    }
    met
}

/// One sample per analysed frame from the first to the last observation: misses filled by
/// linear interpolation, then centre smoothed over 5 samples and size over 9 (centred moving
/// averages, the window shrinking at the ends).
fn finish(frames: &[(Time, Vec<Face>)], track: &Live) -> Vec<RegionSample> {
    let obs = &track.observations;
    let (first, last) = (obs[0].0, obs[obs.len() - 1].0);
    let mut dense: Vec<(Vec2, Vec2)> = Vec::with_capacity(last - first + 1);
    for pair in obs.windows(2) {
        let ((i0, f0), (i1, f1)) = (pair[0], pair[1]);
        let (t0, t1) = (frames[i0].0, frames[i1].0);
        for frame in frames.iter().take(i1).skip(i0) {
            let e = (frame.0 - t0).flicks() as f32 / (t1 - t0).flicks() as f32;
            let lerp = |a: Vec2, b: Vec2| Vec2 {
                x: a.x + (b.x - a.x) * e,
                y: a.y + (b.y - a.y) * e,
            };
            dense.push((lerp(f0.center, f1.center), lerp(f0.size, f1.size)));
        }
    }
    let (_, end) = obs[obs.len() - 1];
    dense.push((end.center, end.size));
    let centers = smooth(&dense.iter().map(|d| d.0).collect::<Vec<_>>(), 2);
    let sizes = smooth(&dense.iter().map(|d| d.1).collect::<Vec<_>>(), 4);
    (first..=last)
        .zip(centers.into_iter().zip(sizes))
        .map(|(i, (center, size))| RegionSample {
            time: frames[i].0,
            center,
            size,
        })
        .collect()
}

/// Centred moving average with `radius` on each side; near the ends the window shrinks
/// symmetrically so the ends stay put.
fn smooth(values: &[Vec2], radius: usize) -> Vec<Vec2> {
    (0..values.len())
        .map(|i| {
            let r = radius.min(i).min(values.len() - 1 - i);
            let window = &values[i - r..=i + r];
            let n = window.len() as f32;
            Vec2 {
                x: window.iter().map(|v| v.x).sum::<f32>() / n,
                y: window.iter().map(|v| v.y).sum::<f32>() / n,
            }
        })
        .collect()
}

/// At most `max` tracks: when there are more, the ones with the largest `duration x mean area`
/// stay (in their original order) and the number left out is returned.
pub fn cap_tracks(tracks: Vec<RegionTrack>, max: usize) -> (Vec<RegionTrack>, u32) {
    if tracks.len() <= max {
        return (tracks, 0);
    }
    let weight = |track: &RegionTrack| {
        let (first, last) = track.span();
        let area = track
            .samples
            .iter()
            .map(|s| s.size.x * s.size.y)
            .sum::<f32>()
            / track.samples.len() as f32;
        ((last - first).flicks() as f64 + 1.0) * f64::from(area)
    };
    let mut order: Vec<usize> = (0..tracks.len()).collect();
    order.sort_by(|&a, &b| {
        weight(&tracks[b])
            .total_cmp(&weight(&tracks[a]))
            .then(a.cmp(&b))
    });
    let mut keep = vec![false; tracks.len()];
    for &i in order.iter().take(max) {
        keep[i] = true;
    }
    let skipped = (tracks.len() - max) as u32;
    let kept = tracks
        .into_iter()
        .zip(keep)
        .filter_map(|(track, keep)| keep.then_some(track))
        .collect();
    (kept, skipped)
}

#[cfg(test)]
mod tests;
