//! Follow keyframes (design `region-tracking.md` §3.4): the `position` keys that make one clip move
//! with a tracked region as another clip shows it on the canvas. Pure; baked once per Follow.

use super::{TrackedRegion, thin};
use crate::effects::EffectCatalog;
use crate::model::{Clip, ClipSource, Project};
use crate::placement::source_placement;
use crate::props::{Animated, Easing, Keyframe, Vec2};
use crate::time::{FrameRate, Time};

/// How [`follow_keyframes`] samples and thins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FollowOptions {
    /// Candidate keys: one project frame.
    pub step: Time,
    /// Max deviation of the thinned keys from the dense path, canvas fractions (≈1.3 px at 1920).
    pub tolerance: f32,
}

impl FollowOptions {
    pub fn for_rate(rate: FrameRate) -> Self {
        Self {
            step: rate.frame_duration(),
            tolerance: 0.0007,
        }
    }
}

/// Why a follower cannot follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FollowError {
    /// The follower and the source clip do not overlap in time.
    #[error("the clips do not overlap in time")]
    NoOverlap,
    /// The source clip has no picture placed on the canvas.
    #[error("the source clip has no picture")]
    NotPlaced,
    /// The follower has no position (no visual, or an adjustment clip).
    #[error("the follower has no position")]
    NotVisual,
}

/// The `position` keyframes that make `follower` move with `region` as `source` shows it.
///
/// Candidates: `t = follower.start + j * step` with `follower.start <= t < follower.end()` and
/// `source.start <= t < source.end()`. Object point at `t`: `P(t) =
/// source_placement(source, t).canvas_point(region.value_at(source.source_time(t)).center)`, as a
/// position `p(t) = (P.x / W - 0.5, P.y / H - 0.5)`. Anchor `a` = the candidate nearest `at`;
/// offset `o = follower.position.at(a - follower.start) - p(a)`. Keys at `t - follower.start`
/// with value `p(t) + o`, thinned with RDP to `tolerance`, `Linear` easing; a single candidate (or
/// a path that thins to one value) gives a constant.
pub fn follow_keyframes(
    project: &Project,
    follower: &Clip,
    source: &Clip,
    region: &TrackedRegion,
    at: Time,
    catalog: &EffectCatalog,
    options: &FollowOptions,
) -> Result<Animated<Vec2>, FollowError> {
    let visual = follower
        .visual
        .as_ref()
        .filter(|_| !matches!(follower.source, ClipSource::Adjustment {}))
        .ok_or(FollowError::NotVisual)?;
    let step = options.step.flicks();
    if step <= 0 || follower.duration <= Time::ZERO {
        return Err(FollowError::NoOverlap);
    }
    let from = source.start.max(follower.start);
    let to = source.end().min(follower.end());
    if from >= to {
        return Err(FollowError::NoOverlap);
    }
    // j_min = ceil((from - follower.start) / step); t_j < to.
    let first = (from - follower.start).flicks();
    let j_min = first.div_euclid(step) + i64::from(first.rem_euclid(step) != 0);
    let last = (to - follower.start).flicks() - 1;
    let j_max = last.div_euclid(step);
    if j_max < j_min {
        return Err(FollowError::NoOverlap);
    }
    let (w, h) = (
        project.settings.width as f32,
        project.settings.height as f32,
    );
    let mut times = Vec::with_capacity((j_max - j_min + 1) as usize);
    let mut path: Vec<Vec2> = Vec::with_capacity(times.capacity());
    for j in j_min..=j_max {
        let local = Time::from_flicks(j * step);
        let t = follower.start + local;
        let media = source.source_time(t).ok_or(FollowError::NotPlaced)?;
        let placement =
            source_placement(project, source, t, catalog).ok_or(FollowError::NotPlaced)?;
        let (center, _) = region.track.value_at(media);
        let (x, y) = placement.canvas_point((center.x, center.y));
        times.push(local);
        path.push(Vec2 {
            x: x / w - 0.5,
            y: y / h - 0.5,
        });
    }
    // The anchor: the candidate nearest `at` (ties to the earlier one).
    let anchor_local = at - follower.start;
    let anchor = times
        .iter()
        .enumerate()
        .min_by_key(|(_, t)| (**t - anchor_local).flicks().abs())
        .map_or(0, |(i, _)| i);
    let current = visual.position.at(times[anchor]);
    let offset = Vec2 {
        x: current.x - path[anchor].x,
        y: current.y - path[anchor].y,
    };
    let values: Vec<Vec2> = path
        .iter()
        .map(|p| Vec2 {
            x: p.x + offset.x,
            y: p.y + offset.y,
        })
        .collect();
    let tolerance = options.tolerance.max(f32::EPSILON);
    let error = |s: usize, e: usize, k: usize| {
        let f = (k - s) as f32 / (e - s) as f32;
        let d = |a: f32, b: f32, v: f32| (v - (a + (b - a) * f)).abs();
        d(values[s].x, values[e].x, values[k].x).max(d(values[s].y, values[e].y, values[k].y))
            / tolerance
    };
    let keys = thin(0, values.len() - 1, error, |_, _| false);
    let constant = keys.iter().all(|&k| {
        (values[k].x - values[keys[0]].x).abs() <= tolerance
            && (values[k].y - values[keys[0]].y).abs() <= tolerance
    });
    if keys.len() == 1 || constant {
        return Ok(Animated::constant(values[anchor]));
    }
    Ok(Animated {
        value: values[keys[0]],
        keyframes: keys
            .iter()
            .map(|&k| Keyframe {
                time: times[k],
                value: values[k],
                easing: Easing::Linear,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests;
