//! Where the parts of a face are (ADR-0020, design `face-retouch.md` §4): the face detector finds the
//! faces, the embedded landmark model (478 points, Apache-2.0) finds the parts of each, and
//! [`FaceScanner`] follows them from frame to frame and steadies the points.

use std::collections::VecDeque;

use app_core::faces::{
    FACE_POINTS, FaceShape, FaceTable, MAX_FACES, MESH_VERTICES, NOSE_BRIDGE, OVAL,
};
use app_core::{Time, Vec2};
use tract_linalg::multithread::Executor;
use tract_onnx::prelude::*;
use tract_onnx::tract_core::runtime::RunOptions;

use crate::detect::{DETECTOR_THREADS, FaceDetector, iou};
use crate::{RgbPicture, VisionError};

/// The embedded model (`models/SOURCE.md`).
pub const MESH_MODEL: &[u8] = include_bytes!("../models/face_landmarks_478.onnx");
/// SHA-256 of [`MESH_MODEL`], lower-case hex.
pub const MESH_MODEL_SHA256: &str =
    "983ecb7fc843ddac9c08584b995516a78b9e56c671d67339dd059f6213f1b5ef";

/// Long side of the pictures [`FaceScanner`] gets the most from, pixels.
pub const FACE_SCAN_SIDE: u32 = 1280;
/// Long side of the picture faces are looked for in.
const DETECT_SIDE: u32 = 640;
/// Frames from one search for new faces to the next; known faces are followed in every frame.
const DETECT_EVERY: i64 = 5;
/// Least score of a new face.
const MIN_SCORE: f32 = 0.6;
/// Faces that cover each other more than this are one.
const SAME_FACE: f32 = 0.3;
/// The model's input, pixels per side.
const SIDE: usize = 256;
const VERTICES: usize = 478;
/// The crop is this much larger than the face: the margin the model was trained with.
const MARGIN: f32 = 1.5;
/// Frames on each side that steady the points of a frame.
const STEADY: usize = 2;
/// Frames on each side over which a face fades in and out.
const FADE: usize = 4;
/// A point that moved this much of the width of the face counts exp(-1) in the mean of its neighbours.
const STILL: f32 = 0.012;

/// How many frames before and after a run [`FaceScanner`] needs to give what a longer run would.
pub const FACE_SCAN_MARGIN: usize = FADE + DETECT_EVERY as usize;

type Points = [Vec2; FACE_POINTS];

/// A turned square of a picture, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Crop {
    center: Vec2,
    side: f32,
    /// The direction of the square's x axis.
    axis: Vec2,
}

impl Crop {
    /// The picture's pixel at `(u, v)` of the square, 0..1.
    fn pixel(&self, u: f32, v: f32) -> Vec2 {
        let (u, v) = ((u - 0.5) * self.side, (v - 0.5) * self.side);
        Vec2 {
            x: self.center.x + u * self.axis.x - v * self.axis.y,
            y: self.center.y + u * self.axis.y + v * self.axis.x,
        }
    }

    /// Around `vertices`, with the eyes level.
    fn around(vertices: &[Vec2]) -> Self {
        // The outer corners of the eyes.
        let (a, b) = (vertices[33], vertices[263]);
        let (x, y) = (b.x - a.x, b.y - a.y);
        let length = x.hypot(y).max(1e-3);
        let axis = Vec2 {
            x: x / length,
            y: y / length,
        };
        let along = |v: &Vec2| (v.x * axis.x + v.y * axis.y, v.y * axis.x - v.x * axis.y);
        let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
        for (u, v) in vertices.iter().map(along) {
            low = [low[0].min(u), low[1].min(v)];
            high = [high[0].max(u), high[1].max(v)];
        }
        let (u, v) = ((low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0);
        Self {
            center: Vec2 {
                x: u * axis.x - v * axis.y,
                y: u * axis.y + v * axis.x,
            },
            side: (high[0] - low[0]).max(high[1] - low[1]) * MARGIN,
            axis,
        }
    }
}

/// The landmark model.
pub struct FaceMesh {
    plan: Arc<TypedRunnableModel>,
}

impl std::fmt::Debug for FaceMesh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FaceMesh").finish_non_exhaustive()
    }
}

fn failed(what: &str, error: impl std::fmt::Debug) -> VisionError {
    VisionError::Model(format!("face landmarks, {what}: {error:?}"))
}

impl FaceMesh {
    pub fn new() -> Result<Self, VisionError> {
        let options = RunOptions {
            executor: Some(Executor::multithread_with_name(
                DETECTOR_THREADS,
                "face-mesh",
            )),
            ..RunOptions::default()
        };
        let load = || {
            tract_onnx::onnx()
                .model_for_read(&mut &MESH_MODEL[..])?
                .with_input_fact(0, f32::fact([1, SIDE, SIDE, 3]).into())?
                .into_optimized()?
                .into_runnable_with_options(&options)
        };
        let plan = load().map_err(|e| failed("load", e))?;
        Ok(Self { plan })
    }

    /// The vertices of the face in `crop`, in pixels of `picture`; `None` when there is none.
    fn vertices(
        &self,
        picture: &RgbPicture,
        crop: &Crop,
    ) -> Result<Option<Vec<Vec2>>, VisionError> {
        let input = sample(picture, crop);
        let input =
            Tensor::from_shape(&[1, SIDE, SIDE, 3], &input).map_err(|e| failed("input", e))?;
        let outputs = self
            .plan
            .run(tvec!(input.into()))
            .map_err(|e| failed("run", e))?;
        let floats = |at: usize, count: usize| -> Result<&[f32], VisionError> {
            let output = outputs.get(at).ok_or_else(|| failed("output", at))?;
            let floats = output
                .try_as_plain_ram()
                .and_then(|view| view.as_slice::<f32>())
                .map_err(|e| failed("output", e))?;
            (floats.len() == count)
                .then_some(floats)
                .ok_or_else(|| failed("output", (at, floats.len())))
        };
        // The second output is the logit of "there is a face".
        if floats(1, 1)?[0] <= 0.0 {
            return Ok(None);
        }
        let vertices = floats(0, VERTICES * 3)?.as_chunks::<3>().0.iter();
        let vertices: Vec<Vec2> = vertices
            .map(|[x, y, _]| crop.pixel(x / SIDE as f32, y / SIDE as f32))
            .collect();
        let finite = vertices.iter().all(|v| v.x.is_finite() && v.y.is_finite());
        Ok(finite.then_some(vertices))
    }
}

/// The pixels under `crop`, RGB 0..1, black outside of the picture. Each is the mean of enough samples
/// that a large face does not flicker.
fn sample(picture: &RgbPicture, crop: &Crop) -> Vec<f32> {
    let (width, height) = (picture.width() as i64, picture.height() as i64);
    let data = picture.data();
    let taps = ((crop.side / SIDE as f32).ceil() as usize).clamp(1, 4);
    let steps = (SIDE * taps) as f32;
    let scale = 1.0 / (255.0 * (taps * taps) as f32);
    let mut out = Vec::with_capacity(SIDE * SIDE * 3);
    for at in 0..SIDE * SIDE {
        let mut sum = [0.0f32; 3];
        for tap in 0..taps * taps {
            let u = (at % SIDE * taps + tap % taps) as f32 + 0.5;
            let v = (at / SIDE * taps + tap / taps) as f32 + 0.5;
            let Vec2 { x, y } = crop.pixel(u / steps, v / steps);
            let (x, y) = (x - 0.5, y - 0.5);
            let (left, top) = (x.floor(), y.floor());
            let (fx, fy) = (x - left, y - top);
            for (dx, dy, weight) in [
                (0, 0, (1.0 - fx) * (1.0 - fy)),
                (1, 0, fx * (1.0 - fy)),
                (0, 1, (1.0 - fx) * fy),
                (1, 1, fx * fy),
            ] {
                let (x, y) = (left as i64 + dx, top as i64 + dy);
                if (0..width).contains(&x) && (0..height).contains(&y) {
                    let pixel = (y * width + x) as usize * 3;
                    for (sum, value) in sum.iter_mut().zip(&data[pixel..pixel + 3]) {
                        *sum += weight * f32::from(*value);
                    }
                }
            }
        }
        out.extend(sum.map(|sum| sum * scale));
    }
    out
}

/// A face that is followed.
#[derive(Debug, Clone)]
struct Live {
    /// Another one for every face that appears.
    id: u64,
    vertices: Vec<Vec2>,
}

fn bounds(vertices: &[Vec2]) -> [f32; 4] {
    let start = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    vertices.iter().fold(start, |b, v| {
        [b[0].min(v.x), b[1].min(v.y), b[2].max(v.x), b[3].max(v.y)]
    })
}

/// What was found in a frame, before it is steadied.
#[derive(Debug, Clone)]
struct Seen {
    time: Time,
    cut: bool,
    faces: [Option<(u64, Box<Points>)>; MAX_FACES],
}

/// The faces of one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ScannedFrame {
    pub time: Time,
    pub cut: bool,
    pub faces: FaceTable,
}

/// Finds and follows the faces of a run of frames. They come out [`FADE`] frames later.
#[derive(Debug)]
pub struct FaceScanner {
    detector: FaceDetector,
    mesh: FaceMesh,
    live: [Option<Live>; MAX_FACES],
    next_id: u64,
    window: Window,
}

impl FaceScanner {
    pub fn new() -> Result<Self, VisionError> {
        Ok(Self {
            detector: FaceDetector::new()?,
            mesh: FaceMesh::new()?,
            live: Default::default(),
            next_id: 0,
            window: Window::default(),
        })
    }

    /// The next frame. `index` is its number in the media, so that every run looks for new faces in the
    /// same frames; `cut`: a new scene starts with it.
    pub fn push(
        &mut self,
        time: Time,
        index: i64,
        cut: bool,
        picture: &RgbPicture,
    ) -> Result<Vec<ScannedFrame>, VisionError> {
        if cut {
            self.live = Default::default();
        }
        let mut lost = false;
        for at in 0..MAX_FACES {
            let Some(face) = &self.live[at] else {
                continue;
            };
            let found = self.mesh.vertices(picture, &Crop::around(&face.vertices))?;
            let others = self.live[..at].iter().flatten();
            let again = |found: &Vec<Vec2>| {
                let found = bounds(found);
                others
                    .clone()
                    .any(|other| iou(bounds(&other.vertices), found) > SAME_FACE)
            };
            match found.filter(|found| !again(found)) {
                Some(vertices) => {
                    let id = face.id;
                    self.live[at] = Some(Live { id, vertices });
                }
                None => {
                    self.live[at] = None;
                    lost = true;
                }
            }
        }
        let first = self.window.frames.is_empty();
        if first || cut || lost || index.rem_euclid(DETECT_EVERY) == 0 {
            self.find(picture)?;
        }
        let size = (picture.width() as f32, picture.height() as f32);
        let points = |face: &Live| {
            let point = |n: usize| {
                let vertex = face.vertices[MESH_VERTICES[n]];
                Vec2 {
                    x: vertex.x / size.0,
                    y: vertex.y / size.1,
                }
            };
            (face.id, Box::new(std::array::from_fn(point)))
        };
        let faces = std::array::from_fn(|at: usize| self.live[at].as_ref().map(points));
        let aspect = size.0 / size.1;
        Ok(self.window.push(Seen { time, cut, faces }, aspect))
    }

    /// The frames that are still held.
    pub fn finish(mut self) -> Vec<ScannedFrame> {
        self.window.finish()
    }

    /// Looks for faces that are not followed yet, the largest first, while there is room.
    fn find(&mut self, picture: &RgbPicture) -> Result<(), VisionError> {
        if self.live.iter().all(Option::is_some) {
            return Ok(());
        }
        let (width, height) = (picture.width(), picture.height());
        let scale = (DETECT_SIDE as f32 / width.max(height) as f32).min(1.0);
        let side = |length: u32| ((length as f32 * scale).round() as u32).max(1);
        let small = picture.scaled(side(width), side(height));
        let mut found = self
            .detector
            .detect(small.data(), small.width(), small.height())?;
        found.retain(|face| face.score >= MIN_SCORE);
        found.sort_by(|a, b| (b.size.x * b.size.y).total_cmp(&(a.size.x * a.size.y)));
        let (width, height) = (width as f32, height as f32);
        for face in found {
            let Some(free) = self.live.iter().position(Option::is_none) else {
                break;
            };
            let [left, top, right, bottom] = face.bounds();
            let around = [left * width, top * height, right * width, bottom * height];
            let known = |around: [f32; 4]| {
                let mut live = self.live.iter().flatten();
                live.any(|face| iou(bounds(&face.vertices), around) > SAME_FACE)
            };
            if known(around) {
                continue;
            }
            let crop = Crop {
                center: Vec2 {
                    x: face.center.x * width,
                    y: face.center.y * height,
                },
                side: (face.size.x * width).max(face.size.y * height) * MARGIN,
                axis: Vec2 { x: 1.0, y: 0.0 },
            };
            // Once more with the eyes level.
            let Some(rough) = self.mesh.vertices(picture, &crop)? else {
                continue;
            };
            let Some(vertices) = self.mesh.vertices(picture, &Crop::around(&rough))? else {
                continue;
            };
            if known(bounds(&vertices)) {
                continue;
            }
            self.next_id += 1;
            let id = self.next_id;
            self.live[free] = Some(Live { id, vertices });
        }
        Ok(())
    }
}

/// Steadies the points of a frame with those of its neighbours, and fades faces in and out.
#[derive(Debug, Default)]
struct Window {
    frames: VecDeque<Seen>,
    /// The frames before this one came out.
    next: usize,
    /// Width / height of the pictures.
    aspect: f32,
}

impl Window {
    fn push(&mut self, seen: Seen, aspect: f32) -> Vec<ScannedFrame> {
        self.aspect = aspect;
        self.frames.push_back(seen);
        let mut out = Vec::new();
        while self.next + FADE < self.frames.len() {
            out.push(self.steady(self.next));
            self.next += 1;
            if self.next > FADE {
                self.frames.pop_front();
                self.next -= 1;
            }
        }
        out
    }

    fn finish(&mut self) -> Vec<ScannedFrame> {
        let out = (self.next..self.frames.len()).map(|at| self.steady(at));
        let out = out.collect();
        self.next = self.frames.len();
        out
    }

    fn steady(&self, at: usize) -> ScannedFrame {
        let frame = &self.frames[at];
        // The frames of the same scene.
        let start = (at.saturating_sub(FADE)..=at)
            .rev()
            .find(|n| self.frames[*n].cut)
            .unwrap_or(at.saturating_sub(FADE));
        let end = (at + 1..self.frames.len().min(at + FADE + 1))
            .find(|n| self.frames[*n].cut)
            .unwrap_or(self.frames.len().min(at + FADE + 1));
        let face = |slot: usize| {
            let near = (start..end)
                .filter(|n| self.frames[*n].faces[slot].is_some())
                .min_by_key(|n| (n.abs_diff(at), *n))?;
            let (id, own) = self.frames[near].faces[slot].as_ref()?;
            let same = |n: usize| {
                let (other, points) = self.frames[n].faces[slot].as_ref()?;
                (other == id).then_some(points)
            };
            let seen = (start..end).filter(|n| same(*n).is_some()).count();
            let fade = seen as f32 / (end - start) as f32;
            let width = self.distance(own[OVAL.start + 8], own[OVAL.start + 28]);
            let still = STILL * width.max(1e-4);
            let around = start.max(near.saturating_sub(STEADY))..end.min(near + STEADY + 1);
            let steady = |point: usize| {
                let (mut x, mut y, mut sum) = (0.0, 0.0, 0.0);
                for n in around.clone() {
                    let Some(points) = same(n) else {
                        continue;
                    };
                    let moved = self.distance(points[point], own[point]) / still;
                    let weight = (-moved * moved).exp() / (1 + n.abs_diff(near)) as f32;
                    x += points[point].x * weight;
                    y += points[point].y * weight;
                    sum += weight;
                }
                Vec2 {
                    x: x / sum,
                    y: y / sum,
                }
            };
            let points: Points = std::array::from_fn(steady);
            let weight = fade * self.frontal(&points);
            (weight > 0.0).then_some(FaceShape { weight, points })
        };
        ScannedFrame {
            time: frame.time,
            cut: frame.cut,
            faces: std::array::from_fn(face),
        }
    }

    /// 1 for a face that looks here, 0 for one that is turned so far away that the model guesses the far
    /// half.
    fn frontal(&self, points: &Points) -> f32 {
        let middle = points[NOSE_BRIDGE];
        let a = self.distance(points[OVAL.start + 28], middle);
        let b = self.distance(points[OVAL.start + 8], middle);
        let ratio = a.min(b) / a.max(b).max(1e-4);
        let t = ((ratio - 0.06) / 0.14).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// In heights of the picture.
    fn distance(&self, a: Vec2, b: Vec2) -> f32 {
        ((a.x - b.x) * self.aspect).hypot(a.y - b.y)
    }
}

#[cfg(test)]
mod tests;
