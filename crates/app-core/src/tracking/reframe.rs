//! Auto reframe (F3.40, design `motion-analysis.md` §7): the scale and the position keys with which a
//! clip fills a canvas of another ratio and its subject stays in view. Pure; baked once per run.

use std::ops::Range;

use super::{RegionTrack, thin};
use crate::media::MediaKind;
use crate::model::{Clip, ClipSource, Project};
use crate::motion::stabilize_map;
use crate::placement::{
    SourcePlacement, fit_size, place, sin_cos_degrees, source_size, visible_size,
};
use crate::props::{Animated, Easing, FitMode, Keyframe, MAX_SCALE, Vec2};
use crate::time::{FLICKS_PER_SECOND, Time};

/// The view rests while the subject is within this part of the canvas from its centre.
const DEAD_ZONE: f64 = 0.08;
/// The reach of the smoothing, media-independent timeline time.
const SIGMA: Time = Time::from_flicks(FLICKS_PER_SECOND * 6 / 10);
/// Largest deviation of the thinned keys from the smooth path, canvas fractions.
const TOLERANCE: f64 = 0.0007;
/// Less spare picture than this on both sides is none, canvas pixels.
const NO_ROOM: f64 = 0.5;

/// A part of the video without a cut, in media time, and who to follow in it.
#[derive(Debug, Clone, PartialEq)]
pub struct SubjectScene {
    pub range: Range<Time>,
    /// `None`: nobody; the picture is centred.
    pub subject: Option<RegionTrack>,
}

/// How a clip fills the canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct Reframe {
    /// The scale on top of `fill`, on both axes; 1 unless the clip is rotated.
    pub scale: f32,
    pub position: Animated<Vec2>,
}

/// Why a clip cannot be reframed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReframeError {
    #[error("the clip is not a video")]
    NotVideo,
    /// A rotation that would need a larger scale than a clip can have.
    #[error("the picture cannot fill the canvas")]
    TooSmall,
}

/// One project frame of the clip.
struct Frame {
    /// Clip-local time.
    time: Time,
    /// Index of its scene, if any.
    scene: Option<usize>,
    /// Where the subject is with the clip at position 0, canvas pixels from the centre.
    subject: (f64, f64),
    /// Sine and cosine of the clip's rotation.
    turn: (f64, f64),
    /// How far the picture can move along its own axes, canvas pixels.
    room: (f64, f64),
}

impl Frame {
    /// The position nearest `(x, y)` (canvas pixels) at which the picture covers the canvas.
    fn clamp(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let (sin, cos) = self.turn;
        let along = (cos * x + sin * y).clamp(-self.room.0, self.room.0);
        let across = (cos * y - sin * x).clamp(-self.room.1, self.room.1);
        (cos * along - sin * across, sin * along + cos * across)
    }
}

/// The centre of the part of a box that lies in the picture: the box of an object that comes close
/// can be larger than the picture and its centre outside it.
fn seen_centre((center, size): (Vec2, Vec2)) -> Vec2 {
    let axis = |c: f32, s: f32| {
        f32::midpoint((c - s / 2.0).clamp(0.0, 1.0), (c + s / 2.0).clamp(0.0, 1.0))
    };
    Vec2 {
        x: axis(center.x, size.x),
        y: axis(center.y, size.y),
    }
}

/// How `clip` fills the project's canvas and follows the subjects of `scenes`; `Ok(None)` when the
/// picture has the canvas's ratio, so there is nothing to choose. Crop, rotation, flip and
/// stabilisation stay as they are; in and out animations are not counted in.
pub fn reframe(
    project: &Project,
    clip: &Clip,
    scenes: &[SubjectScene],
) -> Result<Option<Reframe>, ReframeError> {
    let video = matches!(clip.source, ClipSource::Media { loop_len: None, .. })
        && clip
            .source
            .media()
            .and_then(|id| project.media_asset(id))
            .is_some_and(|asset| asset.kind == MediaKind::Video);
    let (Some(visual), Some(size), true) =
        (clip.visual.as_ref(), source_size(project, clip), video)
    else {
        return Err(ReframeError::NotVideo);
    };
    let canvas = (project.settings.width, project.settings.height);
    let (cw, ch) = (f64::from(canvas.0), f64::from(canvas.1));
    let step = project.settings.frame_rate.frame_duration();
    let count = (clip.duration.flicks() - 1).max(0) / step.flicks() + 1;
    let times = (0..count).map(|k| Time::from_flicks(k * step.flicks()));

    // Half of the filled picture and of the canvas's extent along the picture's axes.
    let extents = |local: Time| {
        let crop = visual.crop.at(local);
        let (w, h) = fit_size(visible_size(size, crop), (cw, ch), FitMode::Fill);
        let (sin, cos) = sin_cos_degrees(visual.rotation.at(local));
        let need = (
            (cos.abs() * cw + sin.abs() * ch) / 2.0,
            (sin.abs() * cw + cos.abs() * ch) / 2.0,
        );
        ((w / 2.0, h / 2.0), need, (sin, cos))
    };
    let needed = times
        .clone()
        .map(|local| {
            let ((w, h), (nx, ny), _) = extents(local);
            (nx / w).max(ny / h)
        })
        .fold(1.0, f64::max);
    // Unrotated, `fill` is exactly enough.
    let scale = if needed > 1.0 + 1e-6 {
        (needed * (1.0 + 1e-6)) as f32
    } else {
        1.0
    };
    if scale > MAX_SCALE {
        return Err(ReframeError::TooSmall);
    }
    let sign = visual.scale.at(Time::ZERO);
    let signed = Vec2 {
        x: scale.copysign(sign.x),
        y: scale.copysign(sign.y),
    };

    let mut frames = Vec::with_capacity(count as usize);
    for local in times {
        let sample = clip
            .frame_sample_time(clip.start + local, step)
            .ok_or(ReframeError::NotVideo)?;
        let ((w, h), (nx, ny), turn) = extents(local);
        let scene = scenes.iter().position(|s| s.range.contains(&sample));
        let subject = scene
            .and_then(|i| scenes[i].subject.as_ref())
            .map(|track| seen_centre(track.value_at(sample)));
        let crop = visual.crop.at(local);
        let placement = SourcePlacement {
            transform: place(
                visible_size(size, crop),
                canvas,
                FitMode::Fill,
                signed,
                visual.rotation.at(local),
                Vec2::ZERO,
                visual.flip,
            ),
            crop,
            stabilize: stabilize_map(project, clip, sample),
        };
        let subject = subject.map_or((0.0, 0.0), |p| {
            let (x, y) = placement.canvas_point((p.x, p.y));
            (f64::from(x) - cw / 2.0, f64::from(y) - ch / 2.0)
        });
        let scale = f64::from(scale);
        frames.push(Frame {
            time: local,
            scene,
            subject,
            turn,
            room: ((w * scale - nx).max(0.0), (h * scale - ny).max(0.0)),
        });
    }
    if frames
        .iter()
        .all(|f| f.room.0 < NO_ROOM && f.room.1 < NO_ROOM)
    {
        return Ok(None);
    }

    // Where the room changes along the clip, a straight line between two keys could leave it.
    let steady_room = !visual.crop.is_animated() && !visual.rotation.is_animated();
    let mut keyframes: Vec<Keyframe<Vec2>> = Vec::new();
    for run in frames.chunk_by(|a, b| a.scene == b.scene) {
        let path = smooth_path(run, step, (cw * DEAD_ZONE, ch * DEAD_ZONE));
        let error = |s: usize, e: usize, k: usize| {
            let f = (k - s) as f64 / (e - s) as f64;
            let line = |a: f64, b: f64| a + (b - a) * f;
            let dx = (path[k].0 - line(path[s].0, path[e].0)).abs() / cw;
            let dy = (path[k].1 - line(path[s].1, path[e].1)).abs() / ch;
            (dx.max(dy) / TOLERANCE) as f32
        };
        let keep = if steady_room {
            thin(0, run.len() - 1, error, |_, _| false)
        } else {
            (0..run.len()).collect()
        };
        // The view jumps to the next scene.
        if let Some(last) = keyframes.last_mut() {
            last.easing = Easing::Hold;
        }
        keyframes.extend(keep.into_iter().map(|k| Keyframe {
            time: run[k].time,
            value: Vec2 {
                x: (path[k].0 / cw) as f32,
                y: (path[k].1 / ch) as f32,
            },
            easing: Easing::Linear,
        }));
    }
    let first = keyframes[0].value;
    let position = if keyframes.iter().all(|k| k.value == first) {
        Animated::constant(first)
    } else {
        Animated {
            value: first,
            keyframes,
        }
    };
    Ok(Some(Reframe { scale, position }))
}

/// The positions (canvas pixels) that keep the subject of one scene near the canvas centre: the
/// camera rests while the subject stays inside the dead zone, and moves softly. Every one covers the
/// canvas.
fn smooth_path(run: &[Frame], step: Time, dead_zone: (f64, f64)) -> Vec<(f64, f64)> {
    let mut resting: Vec<(f64, f64)> = Vec::with_capacity(run.len());
    for frame in run {
        let want = frame.clamp((-frame.subject.0, -frame.subject.1));
        let next = match resting.last() {
            None => want,
            Some(&(x, y)) => {
                let follow = |at: f64, want: f64, slack: f64| at.clamp(want - slack, want + slack);
                (
                    follow(x, want.0, dead_zone.0),
                    follow(y, want.1, dead_zone.1),
                )
            }
        };
        resting.push(next);
    }
    let reach = 3.0 * SIGMA.flicks() as f64 / step.flicks() as f64;
    let radius = reach as usize;
    // The falloff of `motion::correction`: like a Gaussian, zero at three sigma.
    let weights: Vec<f64> = (0..=radius)
        .map(|i| (1.0 - (i as f64 / reach).powi(2)).max(0.0).powi(4))
        .collect();
    // Past its ends the path goes on point-mirrored, so a camera that is moving there is not held back.
    let last = resting.len() as i64 - 1;
    let at = |j: i64| {
        let edge = j.clamp(0, last);
        let mirrored = (2 * edge - j).clamp(0, last);
        let ((ex, ey), (mx, my)) = (resting[edge as usize], resting[mirrored as usize]);
        if j == edge {
            (ex, ey)
        } else {
            (2.0 * ex - mx, 2.0 * ey - my)
        }
    };
    run.iter()
        .zip(0i64..)
        .map(|(frame, i)| {
            let mut sum = (0.0, 0.0, 0.0);
            for j in i - radius as i64..=i + radius as i64 {
                let w = weights[i.abs_diff(j) as usize];
                let (x, y) = at(j);
                sum = (sum.0 + w * x, sum.1 + w * y, sum.2 + w);
            }
            frame.clamp((sum.0 / sum.2, sum.1 / sum.2))
        })
        .collect()
}

#[cfg(test)]
mod tests;
