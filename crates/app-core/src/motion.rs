//! Stabilisation data and maths (F3.34, design `motion-analysis.md` §3, §4, §6): the camera's motion
//! through a part of a video ([`MotionPath`], stored in the project), the steadied view of a clip
//! ([`Stabilize`]) and the correction of one frame ([`stabilize_map`]). Pure and deterministic, so
//! the render plan stays a function of the project.
//!
//! Coordinates are centred on the upright picture, x right, y down, in picture heights. A step
//! moves the point `p` of the frame before to `e^ln_scale R(angle) p + (dx, dy)`.

use std::ops::Range;
use std::sync::Arc;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use serde::{Deserialize, Serialize};

use crate::media::{MediaId, MediaKind};
use crate::model::{Clip, ClipSource, Project};
use crate::placement::{Affine2, source_size};
use crate::time::{FLICKS_PER_SECOND, Time};

/// Most frames of one path: 30 minutes at 30 fps.
pub const MAX_MOTION_SAMPLES: usize = 54_000;
/// Most paths one project may hold.
pub const MAX_MOTION_PATHS: usize = 256;
/// The largest zoom of any level.
pub const MAX_STABILIZE_ZOOM: f32 = 1.30;
/// How long the last correction takes to fade out past the ends of a path.
const FADE: Time = Time::from_flicks(FLICKS_PER_SECOND / 2);

/// Bytes of one stored frame: `u32` flicks since the frame before, then four `i16` steps.
const FRAME_BYTES: usize = 12;
/// One unit of a stored step.
const UNIT: f64 = 1.0 / 65_536.0;
/// A frame shown longer than this is stored again as a still one, so the `u32` is enough.
const LONGEST_FRAME: i64 = 5 * FLICKS_PER_SECOND;

/// The motion from the frame before to this one.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MotionStep {
    pub dx: f32,
    pub dy: f32,
    /// Radians, clockwise on the screen.
    pub angle: f32,
    pub ln_scale: f32,
}

/// The motion summed up from the start of the path to the frame at `time`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MotionSample {
    pub time: Time,
    pub dx: f64,
    pub dy: f64,
    pub angle: f64,
    pub ln_scale: f64,
}

/// The samples of a path, one per source frame. Never empty.
#[derive(Debug, Clone, PartialEq)]
pub struct MotionSamples {
    /// As stored in the file.
    packed: Vec<u8>,
    sums: Vec<MotionSample>,
}

impl MotionSamples {
    /// Quantises `frames` (media time and the step to that frame, in time order; the first step is
    /// ignored). A rounding error is carried into the next step, so it never adds up; a step beyond
    /// what fits (half a picture) counts as no motion. `None` without frames or when the times do
    /// not rise.
    pub fn from_steps(frames: &[(Time, MotionStep)]) -> Option<Self> {
        let start = frames.first()?.0;
        let mut packed = Vec::with_capacity(frames.len() * FRAME_BYTES);
        packed.extend([0; FRAME_BYTES]);
        let mut push = |gap: i64, step: [i16; 4]| {
            packed.extend((gap as u32).to_le_bytes());
            for value in step {
                packed.extend(value.to_le_bytes());
            }
        };
        let mut previous = start;
        let mut carry = [0f64; 4];
        for &(time, step) in &frames[1..] {
            let mut gap = (time - previous).flicks();
            if gap <= 0 {
                return None;
            }
            while gap > LONGEST_FRAME {
                push(LONGEST_FRAME, [0; 4]);
                gap -= LONGEST_FRAME;
            }
            previous = time;
            let values = [step.dx, step.dy, step.angle, step.ln_scale].map(f64::from);
            let usable = values.iter().all(|v| v.is_finite() && v.abs() < 0.499);
            let mut stored = [0i16; 4];
            if usable {
                for ((value, carry), stored) in values.iter().zip(&mut carry).zip(&mut stored) {
                    let wanted = value + *carry;
                    let units = (wanted / UNIT).round();
                    *carry = wanted - units * UNIT;
                    *stored = units as i16;
                }
            }
            push(gap, stored);
        }
        Self::from_packed(start, packed)
    }

    /// The samples of a path starting at `start`; `None` when the bytes break the format.
    fn from_packed(start: Time, packed: Vec<u8>) -> Option<Self> {
        let (frames, rest) = packed.as_chunks::<FRAME_BYTES>();
        if !rest.is_empty() || frames.first()? != &[0; FRAME_BYTES] {
            return None;
        }
        let mut sums: Vec<MotionSample> = Vec::with_capacity(frames.len());
        // Summed in whole units, so the same bytes always give the same numbers.
        let mut units = [0i64; 4];
        let mut time = start;
        for (index, frame) in frames.iter().enumerate() {
            let gap = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]);
            if index > 0 && gap == 0 {
                return None;
            }
            time = Time::from_flicks(time.flicks().checked_add(i64::from(gap))?);
            for (sum, bytes) in units.iter_mut().zip(frame[4..].as_chunks::<2>().0) {
                *sum += i64::from(i16::from_le_bytes(*bytes));
            }
            let [dx, dy, angle, ln_scale] = units.map(|u| u as f64 * UNIT);
            sums.push(MotionSample {
                time,
                dx,
                dy,
                angle,
                ln_scale,
            });
        }
        Some(Self { packed, sums })
    }

    pub fn as_slice(&self) -> &[MotionSample] {
        &self.sums
    }

    /// Index of the frame shown at media time `t`: the last sample at or before it, else the
    /// first one.
    pub fn shown_at(&self, t: Time) -> usize {
        self.sums.partition_point(|s| s.time <= t).saturating_sub(1)
    }
}

/// The camera's motion through a part of a video (schema v23). Kept in media time, so trims, splits
/// and speed changes share it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StoredPath", into = "StoredPath")]
pub struct MotionPath {
    pub media: MediaId,
    /// The analysed media time, half-open. The first sample is at `start`.
    pub start: Time,
    pub end: Time,
    pub samples: Arc<MotionSamples>,
}

/// [`MotionPath`] in the project file.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredPath {
    media: MediaId,
    start: Time,
    end: Time,
    samples: String,
}

impl From<MotionPath> for StoredPath {
    fn from(path: MotionPath) -> Self {
        Self {
            media: path.media,
            start: path.start,
            end: path.end,
            samples: BASE64_STANDARD.encode(&path.samples.packed),
        }
    }
}

impl TryFrom<StoredPath> for MotionPath {
    type Error = &'static str;

    fn try_from(stored: StoredPath) -> Result<Self, Self::Error> {
        let samples = BASE64_STANDARD
            .decode(&stored.samples)
            .ok()
            .and_then(|packed| MotionSamples::from_packed(stored.start, packed))
            .ok_or("invalid motion samples")?;
        Ok(Self {
            media: stored.media,
            start: stored.start,
            end: stored.end,
            samples: Arc::new(samples),
        })
    }
}

impl MotionPath {
    /// The path of `frames` ([`MotionSamples::from_steps`]) up to `end`; `None` when they make no
    /// valid path.
    pub fn new(media: MediaId, end: Time, frames: &[(Time, MotionStep)]) -> Option<Self> {
        let path = Self {
            media,
            start: frames.first()?.0,
            end,
            samples: Arc::new(MotionSamples::from_steps(frames)?),
        };
        path.check().then_some(path)
    }

    /// Whether the invariant holds: `0 <= start < end`, all samples inside, at most
    /// [`MAX_MOTION_SAMPLES`]. (That the times rise from `start` on follows from the format.)
    pub fn check(&self) -> bool {
        let samples = self.samples.as_slice();
        self.start >= Time::ZERO
            && samples.len() <= MAX_MOTION_SAMPLES
            && samples.first().is_some_and(|s| s.time == self.start)
            && samples.last().is_some_and(|s| s.time < self.end)
    }

    /// Whether the path spans all of `range`.
    pub fn covers(&self, range: &Range<Time>) -> bool {
        self.start <= range.start && range.end <= self.end
    }
}

/// How strongly a clip is stabilised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum StabilizeLevel {
    /// Takes out jitter; the picture stays lively.
    Light,
    Medium,
    /// As if on a tripod or a dolly.
    Strong,
}

impl StabilizeLevel {
    /// The reach of the smoothing, media seconds.
    fn sigma(self) -> f64 {
        match self {
            Self::Light => 0.3,
            Self::Medium => 0.7,
            Self::Strong => 1.5,
        }
    }

    /// The largest zoom the level may cost.
    pub fn max_zoom(self) -> f32 {
        match self {
            Self::Light => 1.08,
            Self::Medium => 1.15,
            Self::Strong => MAX_STABILIZE_ZOOM,
        }
    }
}

/// The stabilisation of a clip ([`crate::props::VisualProps::stabilize`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Stabilize {
    pub level: StabilizeLevel,
    /// How much the picture is enlarged to hide its moving borders, `1..=`[`MAX_STABILIZE_ZOOM`]. The
    /// same over the whole clip.
    pub zoom: f32,
}

impl Stabilize {
    pub(crate) fn check(&self) -> bool {
        (1.0..=MAX_STABILIZE_ZOOM).contains(&self.zoom)
    }
}

/// How a stabilised frame shows its source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StabilizeMap {
    /// A point of the steadied picture → the point of the source shown there, both on the unit
    /// square over the whole upright picture.
    pub to_source: Affine2,
    /// [`Stabilize::zoom`].
    pub zoom: f32,
}

/// What is added to a frame's own motion to steady it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Correction {
    dx: f64,
    dy: f64,
    angle: f64,
    ln_scale: f64,
}

impl Correction {
    fn scaled(self, by: f64) -> Self {
        Self {
            dx: self.dx * by,
            dy: self.dy * by,
            angle: self.angle * by,
            ln_scale: self.ln_scale * by,
        }
    }

    /// `part` of the way from this correction to `other`.
    fn towards(self, other: Self, part: f64) -> Self {
        let mix = |a: f64, b: f64| a + (b - a) * part;
        Self {
            dx: mix(self.dx, other.dx),
            dy: mix(self.dy, other.dy),
            angle: mix(self.angle, other.angle),
            ln_scale: mix(self.ln_scale, other.ln_scale),
        }
    }

    /// The matrix `e^-ln_scale R(-angle)`, row by row.
    fn back(self) -> [[f64; 2]; 2] {
        let (sin, cos) = self.angle.sin_cos();
        let k = (-self.ln_scale).exp();
        [[k * cos, k * sin], [-k * sin, k * cos]]
    }

    /// The smallest zoom with which no corner of the steadied picture lies outside the source.
    fn zoom(self, aspect: f64) -> f64 {
        let half = [aspect / 2.0, 0.5];
        let m = self.back();
        // A corner y shows the source at x = (m y) w - m d, with w = 1 / zoom.
        let mut w = 1.0f64;
        for (row, half) in m.iter().zip(half) {
            let shift = row[0] * self.dx + row[1] * self.dy;
            for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                let a = row[0] * sx * aspect / 2.0 + row[1] * sy * 0.5;
                if a > 0.0 {
                    w = w.min((half + shift) / a);
                }
                if a < 0.0 {
                    w = w.min((half - shift) / -a);
                }
            }
        }
        if w > 0.0 { 1.0 / w } else { f64::INFINITY }
    }

    /// The part of the correction that needs at most `zoom`.
    fn within(self, zoom: f64, aspect: f64) -> Self {
        if self.zoom(aspect) <= zoom {
            return self;
        }
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..20 {
            let mid = f64::midpoint(low, high);
            if self.scaled(mid).zoom(aspect) <= zoom {
                low = mid;
            } else {
                high = mid;
            }
        }
        self.scaled(low)
    }

    fn to_source(self, zoom: f64, aspect: f64) -> Affine2 {
        // x = m (y / zoom - d), with y = ((u - 1/2) aspect, v - 1/2) and x likewise.
        let m = self.back();
        let row = |r: usize, unit: f64| {
            let a = m[r][0] * aspect / zoom / unit;
            let b = m[r][1] / zoom / unit;
            let shift = (m[r][0] * self.dx + m[r][1] * self.dy) / unit;
            [
                a as f32,
                b as f32,
                (0.5 - shift - f64::midpoint(a, b)) as f32,
            ]
        };
        Affine2 {
            rows: [row(0, aspect), row(1, 1.0)],
        }
    }
}

/// The correction of sample `index`: a straight line fitted to the motion around it, minus the motion
/// itself. The weights fall off like a Gaussian and end at three sigma. A line rather than an
/// average, so a steady pan is left alone, at the ends of the path too.
fn correction(samples: &[MotionSample], index: usize, level: StabilizeLevel) -> Correction {
    let own = samples[index];
    let reach = 3.0 * level.sigma() * FLICKS_PER_SECOND as f64;
    let window = Time::from_flicks(reach as i64);
    let from = samples.partition_point(|s| s.time <= own.time - window);
    let to = samples.partition_point(|s| s.time < own.time + window);
    let (mut w0, mut w1, mut w2) = (0.0, 0.0, 0.0);
    let mut sums = [[0.0f64; 2]; 4];
    for s in &samples[from..to] {
        let x = (s.time - own.time).flicks() as f64 / reach;
        let falloff = 1.0 - x * x;
        let w = falloff * falloff * falloff * falloff;
        w0 += w;
        w1 += w * x;
        w2 += w * x * x;
        let values = [
            s.dx - own.dx,
            s.dy - own.dy,
            s.angle - own.angle,
            s.ln_scale - own.ln_scale,
        ];
        for (sum, value) in sums.iter_mut().zip(values) {
            sum[0] += w * value;
            sum[1] += w * x * value;
        }
    }
    let determinant = w0 * w2 - w1 * w1;
    let [dx, dy, angle, ln_scale] = sums.map(|[y, xy]| {
        if determinant > 1e-12 {
            (w2 * y - w1 * xy) / determinant
        } else {
            0.0
        }
    });
    Correction {
        dx,
        dy,
        angle,
        ln_scale,
    }
}

/// The correction at media time `t`, fading out past the ends of the path: that of the frame shown
/// then, or with `between` one between it and the next.
fn correction_at(path: &MotionPath, t: Time, level: StabilizeLevel, between: bool) -> Correction {
    let outside = (path.start - t).max(t - path.end).max(Time::ZERO);
    if outside >= FADE {
        return Correction::default();
    }
    let index = path.samples.shown_at(t);
    let samples = path.samples.as_slice();
    let mut own = correction(samples, index, level);
    if between && let Some(next) = samples.get(index + 1) {
        let gap = (next.time - samples[index].time).flicks() as f64;
        let part = (t - samples[index].time).flicks() as f64 / gap;
        own = own.towards(correction(samples, index + 1, level), part.clamp(0.0, 1.0));
    }
    own.scaled(1.0 - outside.flicks() as f64 / FADE.flicks() as f64)
}

/// Fewer frames than this are not worth a thread (about 5 ms).
const MIN_ZOOM_PART: usize = 2_000;

/// The zoom that hides the borders of a picture of `aspect` over the media time `used`, at most the
/// level's.
pub fn zoom_for(path: &MotionPath, used: &Range<Time>, level: StabilizeLevel, aspect: f64) -> f32 {
    let samples = path.samples.as_slice();
    let first = path.samples.shown_at(used.start);
    let last = path.samples.shown_at((used.end - Time(1)).max(used.start));
    let most = |range: Range<usize>| {
        range
            .map(|i| correction(samples, i, level).zoom(aspect))
            .fold(1.0, f64::max)
    };
    // A level is changed on the main thread: a long clip is shared out, a normal one is one part.
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let part = (last + 1 - first).div_ceil(threads).max(MIN_ZOOM_PART);
    let needed = std::thread::scope(|scope| {
        let parts: Vec<_> = (first + part..=last)
            .step_by(part)
            .map(|from| scope.spawn(move || most(from..(from + part).min(last + 1))))
            .collect();
        parts
            .into_iter()
            .map(|p| p.join().unwrap_or(f64::INFINITY))
            .fold(most(first..(first + part).min(last + 1)), f64::max)
    });
    // A little more, so that rounding to `f32` never leaves too little.
    let zoom = if needed > 1.0 { needed + 1e-4 } else { 1.0 };
    (zoom.min(f64::from(level.max_zoom()))) as f32
}

/// The media and the media time a clip shows, if it can be stabilised: video media clips that do not
/// loop, and freeze frames of a video.
pub(crate) fn steady_range(project: &Project, clip: &Clip) -> Option<(MediaId, Range<Time>)> {
    clip.visual.as_ref()?;
    let (media, range) = match clip.source {
        ClipSource::Media {
            media,
            loop_len: None,
            ..
        } => (media, clip.source_in()..clip.source_end()?),
        ClipSource::Freeze { media, source_time } => {
            (media, source_time..source_time + Time::from_flicks(1))
        }
        _ => return None,
    };
    let video = project.media_asset(media)?.kind == MediaKind::Video;
    video.then_some((media, range))
}

impl Project {
    /// The stored motion of what `clip` shows: a path over its whole used range, else the one that
    /// shares most of it.
    pub fn motion_path(&self, clip: &Clip) -> Option<&MotionPath> {
        let (media, range) = steady_range(self, clip)?;
        let shared = |p: &&MotionPath| p.end.min(range.end) - p.start.max(range.start);
        self.motion_paths
            .iter()
            .filter(|p| p.media == media)
            .filter(|p| shared(p) > Time::ZERO)
            .max_by_key(shared)
    }

    /// Whether the motion of everything `clip` shows is stored, so its stabilisation needs no
    /// analysis.
    pub fn motion_covered(&self, clip: &Clip) -> bool {
        steady_range(self, clip)
            .is_some_and(|(_, range)| self.motion_path(clip).is_some_and(|p| p.covers(&range)))
    }
}

/// How `clip` shows its source at media time `t`; `None` when it is not stabilised. Without a stored
/// path the picture is only enlarged.
pub fn stabilize_map(project: &Project, clip: &Clip, t: Time) -> Option<StabilizeMap> {
    map_at(project, clip, t, false)
}

/// [`stabilize_map`] for a picture made of the two source frames around `t`
/// ([`crate::frame_fx::FrameWork::interpolates`]): its correction lies between theirs.
pub fn stabilize_map_between(project: &Project, clip: &Clip, t: Time) -> Option<StabilizeMap> {
    map_at(project, clip, t, true)
}

fn map_at(project: &Project, clip: &Clip, t: Time, between: bool) -> Option<StabilizeMap> {
    let Stabilize { level, zoom } = clip.visual.as_ref()?.stabilize?;
    let (width, height) = source_size(project, clip)?;
    let aspect = f64::from(width.max(1)) / f64::from(height.max(1));
    let steady = f64::from(zoom);
    let correction = project
        .motion_path(clip)
        .map(|path| correction_at(path, t, level, between).within(steady, aspect))
        .unwrap_or_default();
    Some(StabilizeMap {
        to_source: correction.to_source(steady, aspect),
        zoom,
    })
}

#[cfg(test)]
mod tests;
