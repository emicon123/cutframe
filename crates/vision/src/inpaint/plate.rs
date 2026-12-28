//! The empty stage behind an object (design `object-removal.md` §4.2). [`Planner`] sees every frame
//! once, small and grey, and groups the frames into scenes the camera shows from about one place;
//! [`Stage`] is the picture of one scene without the object, put together from the frames that show
//! each part of it.

use std::collections::VecDeque;

use super::align::{Fit, Homography, Pyramid, Rect, align};
use super::synth::{self, Canvas, Pixel};
use super::{Cancelled, Picture, Remover};
use crate::GreyImage;

/// Frames kept to look back at when a new scene starts.
const HISTORY: usize = 90;
/// A scene fades into the next one over this many frames.
const FADE: usize = 8;
/// The stage of one scene is at most this many pictures large.
const MAX_AREA: f64 = 2.0;
/// Frames of a scene are at most this much larger or smaller than its first one.
const MAX_ZOOM: f64 = 1.5;
/// Values kept per stage pixel; the middle one shows.
const DEPTH: usize = 9;
/// Frames that a stage is made of, at most.
const MAX_SOURCES: usize = 40;
/// Frames considered for it.
const MAX_CANDIDATES: usize = 240;
/// Long side of the grid on which sources are chosen.
const GRID: f64 = 128.0;

const START: Fit = Fit {
    map: Homography::IDENTITY,
    gain: 1.0,
    bias: 0.0,
};

/// One frame of a scene.
#[derive(Debug, Clone, Copy)]
struct Placed {
    index: usize,
    fit: Fit,
    /// The object in the frame; pixels inside are never taken.
    object: Rect,
    /// The part of the frame to be replaced.
    tile: Rect,
}

/// The frames `first..=last` and how they lie over the scene's first frame.
#[derive(Debug)]
pub struct Scene {
    first: usize,
    last: usize,
    /// Of `first..=last`, then up to [`FADE`] frames before `first`, latest first.
    frames: Vec<Placed>,
    fade: Vec<Placed>,
    /// The stage in the scene's coordinates.
    area: Rect,
    sources: Vec<Placed>,
}

struct Open {
    anchor: Pyramid,
    object: Rect,
    first: usize,
    frames: Vec<Placed>,
    before: Vec<Placed>,
    area: Rect,
}

/// The first look at the video.
#[derive(Default)]
pub struct Planner {
    open: Option<Open>,
    history: VecDeque<(usize, GreyImage, Rect, Rect)>,
    scenes: Vec<Scene>,
}

impl std::fmt::Debug for Planner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Planner")
            .field("scenes", &self.scenes.len())
            .finish_non_exhaustive()
    }
}

impl Planner {
    /// Frame `index` (counted from 0, none left out), the object in it and the part to replace.
    pub fn push(&mut self, index: usize, grey: GreyImage, object: Rect, tile: Rect) {
        let pyramid = Pyramid::new(&grey);
        let placed = self
            .open
            .as_ref()
            .and_then(|open| place(open, &pyramid, index, object, tile));
        match (placed, &mut self.open) {
            (Some(placed), Some(open)) => {
                open.area = open.area.union(&tile.mapped(&placed.fit.map));
                open.frames.push(placed);
            }
            _ => {
                self.close();
                self.start(index, pyramid, object, tile);
            }
        }
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back((index, grey, object, tile));
    }

    fn start(&mut self, index: usize, anchor: Pyramid, object: Rect, tile: Rect) {
        let mut open = Open {
            anchor,
            object,
            first: index,
            frames: vec![Placed {
                index,
                fit: START,
                object,
                tile,
            }],
            before: Vec::new(),
            area: tile,
        };
        for (index, grey, object, tile) in self.history.iter().rev() {
            let near = open.before.last().unwrap_or(&open.frames[0]).fit;
            let found = align(
                &open.anchor,
                Some(&open.object),
                &Pyramid::new(grey),
                Some(object),
                &near,
            );
            let Some(fit) = found else {
                break;
            };
            let placed = Placed {
                index: *index,
                fit,
                object: *object,
                tile: *tile,
            };
            if open.before.len() < FADE {
                open.area = open.area.union(&tile.mapped(&fit.map));
            }
            open.before.push(placed);
        }
        self.open = Some(open);
    }

    fn close(&mut self) {
        if let Some(open) = self.open.take() {
            self.scenes.push(finish(open));
        }
    }

    pub fn finish(mut self) -> Vec<Scene> {
        self.close();
        self.scenes
    }
}

fn place(open: &Open, picture: &Pyramid, index: usize, object: Rect, tile: Rect) -> Option<Placed> {
    let near = open.frames.last()?.fit;
    let mask = Some(&object);
    let anchor = &open.anchor;
    let fit = align(anchor, Some(&open.object), picture, mask, &near)
        // The camera may have stopped or turned suddenly.
        .or_else(|| align(anchor, Some(&open.object), picture, mask, &START))?;
    let area = open.area.union(&tile.mapped(&fit.map));
    let zoom = fit.map.scale();
    let fits = area.area() <= MAX_AREA * open.anchor.bounds().area()
        && (1.0 / MAX_ZOOM..=MAX_ZOOM).contains(&zoom);
    fits.then_some(Placed {
        index,
        fit,
        object,
        tile,
    })
}

/// Chooses the frames that show what is behind the object, and how much around it is needed.
fn finish(open: Open) -> Scene {
    let bounds = open.anchor.bounds();
    let last = open.frames.last().map_or(open.first, |f| f.index);
    let mut fade = open.before.clone();
    fade.truncate(FADE);

    // Room for patches, in case a part is never seen.
    let margin = open.frames.iter().fold(0.0f64, |most, f| {
        most.max(f.object.width().max(f.object.height()))
    });
    let wanted = open.area.grown(0.6 * margin);
    let near = open
        .frames
        .iter()
        .map(|f| bounds.mapped(&f.fit.map))
        .fold(open.area, |all, r| all.union(&r));
    let area = Rect {
        x0: wanted.x0.max(near.x0),
        y0: wanted.y0.max(near.y0),
        x1: wanted.x1.min(near.x1),
        y1: wanted.y1.min(near.y1),
    };

    let cell = area.width().max(area.height()) / GRID;
    let (w, h) = (
        (area.width() / cell).ceil().max(1.0) as usize,
        (area.height() / cell).ceil().max(1.0) as usize,
    );
    let place = |i: usize| {
        (
            area.x0 + ((i % w) as f64 + 0.5) * cell,
            area.y0 + ((i / w) as f64 + 0.5) * cell,
        )
    };
    // What is behind the object somewhere counts; the surroundings are only good to have.
    let mut worth = vec![0.3f32; w * h];
    for frame in open.frames.iter().chain(&fade) {
        if let Some(back) = frame.fit.map.inverse() {
            for (i, worth) in worth.iter_mut().enumerate() {
                let (x, y) = place(i);
                let (x, y) = back.apply(x, y);
                if frame.object.contains(x, y) {
                    *worth = 1.0;
                }
            }
        }
    }
    let all: Vec<&Placed> = open.frames.iter().chain(&open.before).collect();
    let stride = all.len().div_ceil(MAX_CANDIDATES).max(1);
    let mut candidates: Vec<(&Placed, Vec<bool>)> = all
        .into_iter()
        .step_by(stride)
        .filter_map(|frame| {
            let back = frame.fit.map.inverse()?;
            let sees = (0..w * h).map(|i| {
                let (x, y) = place(i);
                let (x, y) = back.apply(x, y);
                bounds.contains(x, y) && !frame.object.contains(x, y)
            });
            Some((frame, sees.collect()))
        })
        .collect();
    let mut seen = vec![0u8; w * h];
    let mut sources = Vec::new();
    while sources.len() < MAX_SOURCES {
        let gain = |sees: &[bool]| -> f32 {
            sees.iter()
                .zip(&seen)
                .zip(&worth)
                .filter(|((sees, seen), _)| **sees && (**seen as usize) < DEPTH)
                .map(|((_, seen), worth)| worth * (DEPTH as f32 - f32::from(*seen)))
                .sum()
        };
        let best = candidates
            .iter()
            .enumerate()
            .map(|(i, (frame, sees))| (i, gain(sees) * (0.8 + 0.2 * apart(frame, &sources))))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((at, gain)) = best.filter(|(_, gain)| *gain > 0.0) else {
            break;
        };
        // Enough: the rest would add a cell or two.
        if sources.len() >= DEPTH && gain < 0.5 {
            break;
        }
        let (frame, sees) = candidates.swap_remove(at);
        for (seen, sees) in seen.iter_mut().zip(sees) {
            *seen += u8::from(sees && (*seen as usize) < DEPTH);
        }
        sources.push(*frame);
    }
    Scene {
        first: open.first,
        last,
        frames: open.frames,
        fade,
        area,
        sources,
    }
}

/// How far `frame` is from the chosen ones, 0..=1: frames far apart in time do not show the same
/// passer-by in the same place.
fn apart(frame: &Placed, chosen: &[Placed]) -> f32 {
    /// Frames after which it makes no difference.
    const FAR: usize = 60;
    let nearest = chosen.iter().map(|c| c.index.abs_diff(frame.index)).min();
    nearest.unwrap_or(FAR).min(FAR) as f32 / FAR as f32
}

impl Scene {
    /// The fit of frame `index`, and how much of this scene shows there (less than 1 while it fades in).
    pub fn at(&self, index: usize) -> Option<(Fit, f32)> {
        if (self.first..=self.last).contains(&index) {
            return Some((self.frames[index - self.first].fit, 1.0));
        }
        let ago = self.first.checked_sub(index + 1)?;
        let frame = self.fade.get(ago)?;
        Some((
            frame.fit,
            1.0 - (ago + 1) as f32 / (self.fade.len() + 1) as f32,
        ))
    }

    pub fn first(&self) -> usize {
        self.first
    }

    pub fn last(&self) -> usize {
        self.last
    }

    /// The first and last frame a stage is made of.
    pub fn source_span(&self) -> Option<(usize, usize)> {
        let all = self.sources.iter().map(|s| s.index);
        Some((all.clone().min()?, all.max()?))
    }
}

/// Splits scenes, in time order, into runs whose stages fit in memory together. Scenes of different
/// runs do not fade into each other.
pub fn batches(scenes: Vec<Scene>, width: usize) -> Vec<Vec<Scene>> {
    /// Stage pixels of one run: 5 bytes each at most (three full planes of a colour, or 4:2:0).
    const MOST: f64 = 120e6;
    let pixels = |scene: &Scene| scene.area.area() * (width as f64).powi(2);
    let mut runs: Vec<Vec<Scene>> = Vec::new();
    let mut room = 0.0;
    for scene in scenes {
        let need = pixels(&scene);
        match runs.last_mut() {
            Some(run) if need <= room => run.push(scene),
            _ => {
                runs.push(vec![scene]);
                room = MOST;
            }
        }
        room -= need;
    }
    runs
}

/// The second pass over one run of scenes. A stage under work takes much more memory than a done one,
/// so each is started with its first frame and settled after its last.
#[derive(Debug)]
pub struct Stages {
    first: usize,
    last: usize,
    waiting: Vec<Scene>,
    open: Vec<Stage>,
    done: Vec<Stage>,
}

impl Stages {
    pub fn new(scenes: Vec<Scene>) -> Self {
        let spans = || scenes.iter().filter_map(Scene::source_span);
        Self {
            first: spans().map(|s| s.0).min().unwrap_or(0),
            last: spans().map(|s| s.1).max().unwrap_or(0),
            waiting: scenes,
            open: Vec::new(),
            done: Vec::new(),
        }
    }

    /// The first and last frame to push.
    pub fn span(&self) -> (usize, usize) {
        (self.first, self.last)
    }

    /// Whether frame `index` is needed.
    pub fn wants(&self, index: usize) -> bool {
        let scenes = self
            .waiting
            .iter()
            .chain(self.open.iter().map(|s| &s.scene));
        scenes
            .flat_map(|scene| &scene.sources)
            .any(|s| s.index == index)
    }

    /// Takes frame `index`, in time order.
    pub fn push(
        &mut self,
        index: usize,
        picture: &Picture,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), Cancelled> {
        let due = |scene: &mut Scene| scene.source_span().is_some_and(|s| s.0 <= index);
        for scene in self.waiting.extract_if(.., due) {
            self.open.push(Stage::new(scene, picture));
        }
        for stage in &mut self.open {
            stage.push(index, picture);
        }
        let over = |stage: &mut Stage| stage.scene.source_span().is_none_or(|s| s.1 <= index);
        for mut stage in self.open.extract_if(.., over) {
            stage.finish(cancelled)?;
            self.done.push(stage);
        }
        Ok(())
    }

    /// The done stages. One whose last frames never came is made of what did.
    pub fn finish(mut self, cancelled: &dyn Fn() -> bool) -> Result<Remover, Cancelled> {
        for mut stage in std::mem::take(&mut self.open) {
            stage.finish(cancelled)?;
            self.done.push(stage);
        }
        self.done.sort_by_key(|stage| stage.scene.first);
        Ok(Remover { stages: self.done })
    }
}

/// One plane of a stage: the median of what was seen, 0 where nothing was.
#[derive(Debug)]
struct StagePlane {
    /// Pixels per picture width.
    scale: f64,
    width: usize,
    height: usize,
    /// `DEPTH` values per pixel.
    seen: Vec<u16>,
    count: Vec<u8>,
    /// After [`Stage::finish`].
    data: Vec<u16>,
}

/// The scene without the object.
#[derive(Debug)]
pub struct Stage {
    pub scene: Scene,
    planes: Vec<StagePlane>,
    max: f32,
    /// The part of the replaced pixels that had to be made up, 0..=1.
    pub made_up: f32,
}

impl Stage {
    /// For pictures shaped like `like`.
    pub fn new(scene: Scene, like: &Picture) -> Self {
        let planes = like
            .planes
            .iter()
            .map(|plane| {
                let scale = like.width as f64 / plane.step as f64;
                let width = (scene.area.width() * scale).ceil().max(1.0) as usize + 1;
                let height = (scene.area.height() * scale).ceil().max(1.0) as usize + 1;
                StagePlane {
                    scale,
                    width,
                    height,
                    seen: vec![0; width * height * DEPTH],
                    count: vec![0; width * height],
                    data: Vec::new(),
                }
            })
            .collect();
        Self {
            scene,
            planes,
            max: f32::from(like.max),
            made_up: 0.0,
        }
    }

    /// Takes what frame `index` shows of the stage.
    pub fn push(&mut self, index: usize, picture: &Picture) {
        let Some(source) = self.scene.sources.iter().find(|s| s.index == index) else {
            return;
        };
        let Some(back) = source.fit.map.inverse() else {
            return;
        };
        // Greys as the scene's first frame has them.
        let scale = self.max / 255.0;
        let (gain, bias) = (source.fit.gain, source.fit.bias * scale);
        for (n, (plane, stage)) in picture.planes.iter().zip(&mut self.planes).enumerate() {
            let middle = (
                picture.width as f64 / plane.step as f64 / 2.0,
                picture.height as f64 / plane.step as f64 / 2.0,
            );
            let light = n == 0 || picture.rgb;
            for y in 0..stage.height {
                let v = self.scene.area.y0 + (y as f64 + 0.5) / stage.scale;
                for x in 0..stage.width {
                    let at = y * stage.width + x;
                    let count = stage.count[at] as usize;
                    if count == DEPTH {
                        continue;
                    }
                    let u = self.scene.area.x0 + (x as f64 + 0.5) / stage.scale;
                    let (px, py) = back.apply(u, v);
                    if source.object.contains(px, py) {
                        continue;
                    }
                    let place = (
                        (px * stage.scale + middle.0 - 0.5) as f32,
                        (py * stage.scale + middle.1 - 0.5) as f32,
                    );
                    if let Some(value) = plane.cubic(place.0, place.1) {
                        let value = if light { (value - bias) / gain } else { value };
                        stage.seen[at * DEPTH + count] = value.clamp(0.0, self.max).round() as u16;
                        stage.count[at] += 1;
                    }
                }
            }
        }
    }

    /// Settles every pixel and makes up what was never seen.
    pub fn finish(&mut self, cancelled: &dyn Fn() -> bool) -> Result<(), Cancelled> {
        for plane in &mut self.planes {
            plane.data = plane
                .seen
                .as_chunks_mut::<DEPTH>()
                .0
                .iter_mut()
                .zip(&plane.count)
                .map(|(seen, &count)| match count as usize {
                    0 => 0,
                    n => {
                        let seen = &mut seen[..n];
                        seen.sort_unstable();
                        seen[(n - 1) / 2].midpoint(seen[n / 2])
                    }
                })
                .collect();
            plane.seen = Vec::new();
        }
        self.make_up(cancelled)
    }

    /// Pixels of plane `n` that some frame replaces.
    fn needed(&self, n: usize) -> Vec<bool> {
        let plane = &self.planes[n];
        let mut needed = vec![false; plane.width * plane.height];
        for frame in self.scene.frames.iter().chain(&self.scene.fade) {
            let tile = frame.tile.mapped(&frame.fit.map);
            let area = &self.scene.area;
            let x0 = ((tile.x0 - area.x0) * plane.scale).floor().max(0.0) as usize;
            let y0 = ((tile.y0 - area.y0) * plane.scale).floor().max(0.0) as usize;
            let x1 =
                (((tile.x1 - area.x0) * plane.scale).ceil().max(0.0) as usize).min(plane.width);
            let y1 =
                (((tile.y1 - area.y0) * plane.scale).ceil().max(0.0) as usize).min(plane.height);
            for y in y0..y1 {
                if x0 < x1 {
                    needed[y * plane.width + x0..y * plane.width + x1].fill(true);
                }
            }
        }
        needed
    }

    fn make_up(&mut self, cancelled: &dyn Fn() -> bool) -> Result<(), Cancelled> {
        let needed = self.needed(0);
        let unseen = needed
            .iter()
            .zip(&self.planes[0].count)
            .filter(|(needed, count)| **needed && **count == 0)
            .count();
        self.made_up = unseen as f32 / needed.iter().filter(|n| **n).count().max(1) as f32;
        if unseen == 0 {
            return Ok(());
        }
        // All planes at the brightness's size; the offsets then copy real pixels of each plane.
        let (w, h) = (self.planes[0].width, self.planes[0].height);
        let mut data = Vec::with_capacity(w * h);
        let mut kinds = Vec::with_capacity(w * h);
        let ratios = [0, 1, 2].map(|n| self.planes[n].scale / self.planes[0].scale);
        let place = |n: usize, x: usize, y: usize| {
            let plane = &self.planes[n];
            let px = ((x as f64 + 0.5) * ratios[n]) as usize;
            let py = ((y as f64 + 0.5) * ratios[n]) as usize;
            py.min(plane.height - 1) * plane.width + px.min(plane.width - 1)
        };
        for y in 0..h {
            for x in 0..w {
                let places = [0, 1, 2].map(|n| place(n, x, y));
                let known = (0..3).all(|n| self.planes[n].count[places[n]] > 0);
                kinds.push(match (known, needed[y * w + x]) {
                    (true, _) => Pixel::Known,
                    (false, true) => Pixel::Hole,
                    (false, false) => Pixel::Void,
                });
                data.push([0, 1, 2].map(|n| f32::from(self.planes[n].data[places[n]]) / self.max));
            }
        }
        let mut canvas = Canvas {
            width: w,
            height: h,
            data,
        };
        let done = synth::complete(&mut canvas, &kinds, cancelled);
        if cancelled() {
            return Err(Cancelled);
        }
        if done.is_none() {
            // Hardly anything is known: a smooth transition is all there can be.
            synth::smooth(&mut canvas, &kinds);
        }
        let max = self.max;
        for (n, plane) in self.planes.iter_mut().enumerate() {
            let ratio = ratios[n];
            for y in 0..plane.height {
                for x in 0..plane.width {
                    let at = y * plane.width + x;
                    if plane.count[at] > 0 {
                        continue;
                    }
                    let (x0, x1) = (
                        (x as f64 / ratio) as usize,
                        ((x + 1) as f64 / ratio) as usize,
                    );
                    let (y0, y1) = (
                        (y as f64 / ratio) as usize,
                        ((y + 1) as f64 / ratio) as usize,
                    );
                    let mut sum = 0.0;
                    let mut count = 0;
                    for cy in y0..y1.max(y0 + 1).min(h) {
                        for cx in x0..x1.max(x0 + 1).min(w) {
                            if kinds[cy * w + cx] == Pixel::Hole {
                                sum += canvas.data[cy * w + cx][n];
                                count += 1;
                            }
                        }
                    }
                    if count > 0 {
                        plane.data[at] = (sum / count as f32 * max).clamp(0.0, max).round() as u16;
                        plane.count[at] = 1;
                    }
                }
            }
        }
        Ok(())
    }

    /// Plane `n` at a place in centred coordinates; `None` where nothing is known.
    pub fn sample(&self, n: usize, u: f64, v: f64) -> Option<f32> {
        let plane = &self.planes[n];
        let x = ((u - self.scene.area.x0) * plane.scale - 0.5) as f32;
        let y = ((v - self.scene.area.y0) * plane.scale - 0.5) as f32;
        super::cubic(plane.width, plane.height, x, y, |at| {
            (plane.count[at] > 0).then(|| f32::from(plane.data[at]))
        })
    }
}
