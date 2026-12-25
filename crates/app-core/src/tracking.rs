//! Regions followed over time (design `face-tracking.md` §3, F3.39): the tracked face boxes the
//! `vision` crate produces, in media time, and the pure conversion into the keyframes of one
//! `privacy-blur` instance on one clip ([`region_keyframes`]).
//!
//! Stored tracks (design `region-tracking.md` §3.1, schema v15): a [`TrackedRegion`] is a region of
//! a media asset kept in the project, so several followers can use it; [`follow`] turns one into
//! the position keyframes of another clip.
//!
//! Coordinates are the effect source space (`effects.md` §5.2): the upright source picture, 0..1
//! with x right and y down; sizes are fractions of the picture's width and height.

use serde::{Deserialize, Serialize};

use crate::media::{MediaId, MediaKind};
use crate::model::Clip;
use crate::props::{Animated, Easing, Keyframe, Vec2};
use crate::time::{FrameRate, Time};

/// Media-time step of face analysis: 15 analysed frames per second (design §5.1). Exact in flicks.
pub const ANALYSIS_STEP: Time = Time::from_flicks(crate::time::FLICKS_PER_SECOND / 15);

/// Longest time between two consecutive samples of a [`RegionTrack`]: longer misses split a track.
pub const MAX_SAMPLE_GAP: Time = Time::from_seconds(1);

/// Most samples one track may hold (60 minutes at [`ANALYSIS_STEP`], with room to spare).
pub const MAX_SAMPLES: usize = 100_000;

/// Most tracked regions one project may hold.
pub const MAX_TRACKED_REGIONS: usize = 256;
/// Most faces one "Find faces" run stores (task 0775): the largest ones are kept.
pub const MAX_FOUND_FACES: usize = 64;
/// Most regions one blur command follows: each is three GPU passes at source size.
pub const MAX_BLURRED_REGIONS: usize = 8;
/// Longest user name of a tracked region, in chars.
pub const MAX_REGION_NAME: usize = 100;
/// Thinning tolerance of stored tracks' centres, picture fractions (1 px of a 1920 px picture).
pub const STORED_CENTER_TOLERANCE: f32 = 0.0005;
/// Thinning tolerance of stored tracks' sizes, picture fractions.
pub const STORED_SIZE_TOLERANCE: f32 = 0.002;

crate::model::id_type!(
    /// Id of a stored tracked region (UUID v7, like every id).
    TrackedRegionId
);

/// What made a stored region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum TrackedRegionKind {
    /// Drawn by the user and followed by the region tracker.
    Object,
    /// Found by the face detector ("Find faces").
    Face,
}

impl TrackedRegionKind {
    /// Whether a region of this kind may belong to media of kind `media`: objects are tracked in
    /// videos, faces are found in videos and photos.
    pub fn fits(self, media: MediaKind) -> bool {
        match self {
            Self::Object => media == MediaKind::Video,
            Self::Face => matches!(media, MediaKind::Video | MediaKind::Image),
        }
    }

    /// The keyframe options of a region of this kind at the project's `rate`.
    pub fn keyframe_options(self, rate: FrameRate) -> KeyframeOptions {
        match self {
            Self::Object => KeyframeOptions::for_object(rate),
            Self::Face => KeyframeOptions::for_rate(rate),
        }
    }
}

/// A region of a media file followed over time, kept in the project so several followers can use
/// it (design `region-tracking.md` §3.1). Media time and source space, so trims, splits, speed
/// changes and every clip of the media share it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedRegion {
    pub id: TrackedRegionId,
    pub media: MediaId,
    pub kind: TrackedRegionKind,
    /// Shown as "Object {number}" / "Face {number}" when `name` is `None`; unique per media and
    /// kind, from 1, never reused while the region exists.
    pub number: u32,
    /// The user's name, trimmed, 1..=100 chars; `None` = the default name (the UI's text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The samples, thinned ([`RegionTrack::thinned`]); [`RegionTrack::check`] holds.
    pub track: RegionTrack,
}

impl TrackedRegion {
    /// Whether `name` is a valid stored name: trimmed, 1..=[`MAX_REGION_NAME`] chars.
    pub fn name_valid(name: &str) -> bool {
        let chars = name.chars().count();
        name.trim() == name && (1..=MAX_REGION_NAME).contains(&chars)
    }
}

/// One observation of a tracked region.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegionSample {
    /// Media time of the frame, flicks.
    pub time: Time,
    pub center: Vec2,
    pub size: Vec2,
}

/// A region followed over time (one face). Invariant ([`RegionTrack::check`]): 1 to
/// [`MAX_SAMPLES`] samples, sorted by `time` with unique times, finite values, positive sizes, and
/// consecutive samples at most [`MAX_SAMPLE_GAP`] apart, so the region is visible from the first
/// to the last sample and absent elsewhere.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegionTrack {
    pub samples: Vec<RegionSample>,
}

impl RegionTrack {
    /// Whether the invariant holds.
    pub fn check(&self) -> bool {
        let finite = |v: Vec2| v.x.is_finite() && v.y.is_finite();
        !self.samples.is_empty()
            && self.samples.len() <= MAX_SAMPLES
            && self
                .samples
                .iter()
                .all(|s| finite(s.center) && finite(s.size) && s.size.x > 0.0 && s.size.y > 0.0)
            && self
                .samples
                .windows(2)
                .all(|w| w[0].time < w[1].time && (w[1].time - w[0].time) <= MAX_SAMPLE_GAP)
    }

    /// First and last sample time.
    pub fn span(&self) -> (Time, Time) {
        (
            self.samples[0].time,
            self.samples[self.samples.len() - 1].time,
        )
    }

    /// Centre and size at media time `t`: linear between the samples around it, the end sample
    /// outside `[first, last]`. The track must not be empty.
    pub fn value_at(&self, t: Time) -> (Vec2, Vec2) {
        let samples = &self.samples;
        let next = samples.partition_point(|s| s.time <= t);
        if next == 0 {
            return (samples[0].center, samples[0].size);
        }
        if next == samples.len() {
            let last = samples[next - 1];
            return (last.center, last.size);
        }
        let (a, b) = (samples[next - 1], samples[next]);
        let e = (t - a.time).flicks() as f32 / (b.time - a.time).flicks() as f32;
        let lerp = |x: Vec2, y: Vec2| Vec2 {
            x: x.x + (y.x - x.x) * e,
            y: x.y + (y.y - x.y) * e,
        };
        (lerp(a.center, b.center), lerp(a.size, b.size))
    }

    /// Fewer samples with the same shape: Ramer-Douglas-Peucker on centre and size (tolerances
    /// in picture fractions, measured against linear interpolation in time), first and last
    /// kept, and consecutive kept samples at most [`MAX_SAMPLE_GAP`] apart, so [`Self::check`]
    /// still holds when it held before. Idempotent.
    pub fn thinned(&self, center_tolerance: f32, size_tolerance: f32) -> RegionTrack {
        let samples = &self.samples;
        if samples.len() <= 2 {
            return self.clone();
        }
        let error = |s: usize, e: usize, k: usize| {
            let (a, b, x) = (samples[s], samples[e], samples[k]);
            let f = (x.time - a.time).flicks() as f32 / (b.time - a.time).flicks().max(1) as f32;
            let d = |p: f32, q: f32, v: f32| (v - (p + (q - p) * f)).abs();
            (d(a.center.x, b.center.x, x.center.x).max(d(a.center.y, b.center.y, x.center.y))
                / center_tolerance)
                .max(
                    d(a.size.x, b.size.x, x.size.x).max(d(a.size.y, b.size.y, x.size.y))
                        / size_tolerance,
                )
        };
        let too_long = |s: usize, e: usize| samples[e].time - samples[s].time > MAX_SAMPLE_GAP;
        let keep = thin(0, samples.len() - 1, error, too_long);
        RegionTrack {
            samples: keep.into_iter().map(|k| samples[k]).collect(),
        }
    }
}

/// The keyframed values of one region on one clip (clip-local flicks, like every keyframe).
#[derive(Debug, Clone, PartialEq)]
pub struct RegionKeyframes {
    pub center: Animated<Vec2>,
    pub width: Animated<f32>,
    pub height: Animated<f32>,
    /// 1 while the region is visible, 0 elsewhere (`Hold` keys); constant 1 when visible over
    /// the whole clip.
    pub visible: Animated<f32>,
}

/// How [`region_keyframes`] samples and thins a track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyframeOptions {
    /// Grid step for candidate keys: one frame of the project rate.
    pub step: Time,
    /// Max deviation of linear interpolation from the dense curve, in picture fractions.
    pub center_tolerance: f32,
    pub size_tolerance: f32,
    /// The blur covers more than the detector's box (forehead, hair, chin, ears): factors on
    /// width and height.
    pub pad: Vec2,
    /// Clamp of width and height (the `privacy-blur` range).
    pub size_range: (f32, f32),
    /// How far before the first and after the last sample the region still counts as visible:
    /// half the analysis step, so the first and last analysed frames count fully.
    pub edge_hold: Time,
    /// Object tracks: the region counts as visible over the whole clip (outside the tracked span
    /// the values hold), so a blur stays where the object was last seen instead of switching
    /// off. Faces: `false` (`Hold` keys on `visible`).
    pub always_visible: bool,
}

impl KeyframeOptions {
    /// The defaults of design §3.1 with candidate keys on `rate`'s frame grid.
    pub fn for_rate(rate: FrameRate) -> Self {
        Self {
            step: rate.frame_duration(),
            center_tolerance: 0.004,
            size_tolerance: 0.008,
            pad: Vec2 { x: 1.5, y: 1.6 },
            size_range: (0.02, 1.0),
            edge_hold: Time::from_flicks(ANALYSIS_STEP.flicks() / 2),
            always_visible: false,
        }
    }

    /// Object tracks (design `region-tracking.md` §3.2): a small pad and visible over the whole
    /// clip.
    pub fn for_object(rate: FrameRate) -> Self {
        Self {
            pad: Vec2 { x: 1.1, y: 1.1 },
            always_visible: true,
            ..Self::for_rate(rate)
        }
    }
}

/// One candidate: centre x, centre y, width, height.
type Values = [f32; 4];

/// Keyframes of `track` on `clip` (a media or freeze clip). `None` when the region is never
/// visible inside the clip, or the clip has no source mapping (colour, text, shape).
///
/// Deterministic, integer time: candidates on `options.step` from the clip start, each looked up
/// at [`Clip::source_time`] (trim, speed, reverse, loops and freeze handled there), thinned per
/// visible run with Ramer-Douglas-Peucker to `options`' tolerances (design §3.2).
pub fn region_keyframes(
    clip: &Clip,
    track: &RegionTrack,
    options: &KeyframeOptions,
) -> Option<RegionKeyframes> {
    if track.samples.is_empty() || options.step <= Time::ZERO || clip.duration <= Time::ZERO {
        return None;
    }
    let padded = |center: Vec2, size: Vec2| -> Values {
        let (x, width) = fit_side(center.x, size.x * options.pad.x, options.size_range);
        let (y, height) = fit_side(center.y, size.y * options.pad.y, options.size_range);
        [x, y, width, height]
    };
    // A single observation (a photo, a freeze frame): the region is there for the whole clip.
    if track.samples.len() == 1 {
        clip.source_time(clip.start)?;
        let s = track.samples[0];
        return Some(constant(padded(s.center, s.size)));
    }
    let (first, last) = track.span();
    let (from, to) = (first - options.edge_hold, last + options.edge_hold);
    let count = (clip.duration.flicks() - 1) / options.step.flicks() + 1;
    let mut times = Vec::with_capacity(count as usize);
    let mut values: Vec<Option<Values>> = Vec::with_capacity(count as usize);
    for j in 0..count {
        let local = Time::from_flicks(j * options.step.flicks());
        let media = clip.source_time(clip.start + local)?;
        times.push(local);
        let inside = options.always_visible || (from <= media && media <= to);
        values.push(inside.then(|| {
            let (center, size) = track.value_at(media);
            padded(center, size)
        }));
    }
    // Maximal runs of visible candidates, as index ranges.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < values.len() {
        if values[i].is_none() {
            i += 1;
            continue;
        }
        let start = i;
        while i < values.len() && values[i].is_some() {
            i += 1;
        }
        runs.push((start, i - 1));
    }
    if runs.is_empty() {
        return None;
    }
    let dense: Vec<Values> = values.iter().map(|v| v.unwrap_or_default()).collect();
    let mut keys: Vec<usize> = Vec::new();
    for &(a, b) in &runs {
        let error = |s: usize, e: usize, k: usize| {
            let t = (k - s) as f32 / (e - s) as f32;
            let line = |c: usize| dense[s][c] + (dense[e][c] - dense[s][c]) * t;
            let d = |c: usize| (dense[k][c] - line(c)).abs();
            (d(0).max(d(1)) / options.center_tolerance).max(d(2).max(d(3)) / options.size_tolerance)
        };
        keys.extend(thin(a, b, error, |_, _| false));
    }
    if keys.iter().all(|&k| dense[k] == dense[keys[0]]) && runs == [(0, values.len() - 1)] {
        return Some(constant(dense[keys[0]]));
    }
    let lane = |f: &dyn Fn(&Values) -> f32| Animated {
        value: f(&dense[keys[0]]),
        keyframes: keys
            .iter()
            .map(|&k| Keyframe {
                time: times[k],
                value: f(&dense[k]),
                easing: Easing::Linear,
            })
            .collect(),
    };
    let center = Animated {
        value: Vec2 {
            x: dense[keys[0]][0],
            y: dense[keys[0]][1],
        },
        keyframes: keys
            .iter()
            .map(|&k| Keyframe {
                time: times[k],
                value: Vec2 {
                    x: dense[k][0],
                    y: dense[k][1],
                },
                easing: Easing::Linear,
            })
            .collect(),
    };
    let visible = if runs == [(0, values.len() - 1)] {
        Animated::constant(1.0)
    } else {
        let mut keyframes = Vec::new();
        let hold = |time: Time, value: f32| Keyframe {
            time,
            value,
            easing: Easing::Hold,
        };
        if runs[0].0 > 0 {
            keyframes.push(hold(Time::ZERO, 0.0));
        }
        for &(a, b) in &runs {
            keyframes.push(hold(times[a], 1.0));
            if b + 1 < times.len() {
                keyframes.push(hold(times[b + 1], 0.0));
            }
        }
        Animated {
            value: 1.0,
            keyframes,
        }
    };
    Some(RegionKeyframes {
        center,
        width: lane(&|v| v[2]),
        height: lane(&|v| v[3]),
        visible,
    })
}

/// Centre and length of one box side, clamped to `range`. A side longer than the range (an object
/// right in front of the camera) is first cut to the picture: shortening it about its own centre
/// would uncover the edge the object still reaches.
fn fit_side(center: f32, length: f32, (lo, hi): (f32, f32)) -> (f32, f32) {
    if length <= hi {
        return (center, length.max(lo));
    }
    let start = (center - length / 2.0).max(0.0);
    let end = (center + length / 2.0).min(1.0);
    if end <= start {
        return (center, hi);
    }
    ((start + end) / 2.0, (end - start).clamp(lo, hi))
}

fn constant(v: Values) -> RegionKeyframes {
    RegionKeyframes {
        center: Animated::constant(Vec2 { x: v[0], y: v[1] }),
        width: Animated::constant(v[2]),
        height: Animated::constant(v[3]),
        visible: Animated::constant(1.0),
    }
}

/// Ramer-Douglas-Peucker over the indices `a..=b`: the indices to keep, sorted, `a` and `b`
/// always included. `error(s, e, k)` is the deviation of `k` from the segment `s..e` in units of
/// the tolerance (> 1 splits); `split(s, e)` forces a split of a segment within tolerance (the
/// gap rule). A split takes the first index with the largest error, so thinning the result again
/// keeps it.
fn thin(
    a: usize,
    b: usize,
    error: impl Fn(usize, usize, usize) -> f32,
    split: impl Fn(usize, usize) -> bool,
) -> Vec<usize> {
    let mut keep = vec![a];
    if b > a {
        // Segments still to check, as (start, end); processed so `keep` stays sorted.
        let mut stack = vec![(a, b)];
        let mut ends = Vec::new();
        while let Some((s, e)) = stack.pop() {
            let mut worst = (-1.0f32, s);
            for k in s + 1..e {
                let err = error(s, e, k);
                if err > worst.0 {
                    worst = (err, k);
                }
            }
            if worst.1 > s && (worst.0 > 1.0 || split(s, e)) {
                // Right half first on the stack top after the left: push right, then left.
                stack.push((worst.1, e));
                stack.push((s, worst.1));
            } else {
                ends.push(e);
            }
        }
        keep.extend(ends);
    }
    keep
}

pub mod faces;
pub mod follow;
pub mod reframe;

#[cfg(test)]
mod tests;
