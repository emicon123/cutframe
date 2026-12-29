//! Mattes of one tracked object (ADR-0018 decision 2, design `local-cutout.md` §5). A segmentation
//! model cuts the object out of a few **keyframes** per second, prompted with points made from the
//! object's tracked box and the user's marks; between them the matte moves with the box.
//!
//! [`SlimSam`] runs the model; [`ObjectMattes`] does everything else with any [`ObjectModel`].

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::atomic::AtomicBool;

use app_core::cutout::CutoutMark;
use app_core::tracking::RegionTrack;
use app_core::{FLICKS_PER_SECOND, Time, Vec2};

use super::filter::{MatteFilter, MatteInput, StableMatte, matte_margin};
use super::picture::{RgbPicture, Window};
use crate::VisionError;
use crate::detect::iou;
use crate::region::{GreyImage, Region};

mod slimsam;

pub use slimsam::{OBJECT_THREADS, SlimSam};

/// Media time between keyframes (ADR-0018, spike S5): the first frame at or after each multiple is
/// one, and so is the first frame of a scene and of the track.
pub const OBJECT_KEYFRAME_STEP: Time = Time(FLICKS_PER_SECOND / 2);
/// Media time to push before and after a run, so that its mattes do not depend on where it was cut
/// out of the video: a bridged gap, the keyframe after it that its last one is compared with, and
/// the window of the filter down to 25 fps.
pub const OBJECT_MARGIN: Time =
    Time(BRIDGE.0 + NEIGHBOUR.0 + matte_margin(1) as i64 * (FLICKS_PER_SECOND / 25));
/// Side of the square picture the model looks at, pixels.
pub const OBJECT_CROP_SIDE: u32 = 1024;
/// Side of the masks it gives.
pub const MASK_SIDE: usize = 256;

/// Longest time between two good keyframes that is filled from both: one miss (up to 0.5 s) and some
/// slack for frames that do not lie on the grid.
const BRIDGE: Time = Time(OBJECT_KEYFRAME_STEP.0 * 2 + FLICKS_PER_SECOND / 10);
/// Keyframes farther apart are not compared; one step with the same slack.
const NEIGHBOUR: Time = Time(OBJECT_KEYFRAME_STEP.0 + FLICKS_PER_SECOND / 10);
/// Long side of the mattes, pixels.
const MATTE_LONG: u32 = 960;
/// Side of the crop, in long sides of the box.
const CROP: f32 = 1.6;
/// The points made from the box, from its middle in box sides. A box does not tell the shape of what is
/// in it, and a point beside the object spoils the mask, so the model is asked several times: about
/// the middle only, about something that fills the box and about something like a cross. Looking at
/// the picture takes nearly all of the time, not the questions.
const LAYOUTS: [&[([f32; 2], bool)]; 3] = [
    &[([0.0, 0.0], true)],
    &[
        ([0.0, 0.0], true),
        ([-0.25, -0.25], true),
        ([0.25, -0.25], true),
        ([-0.25, 0.25], true),
        ([0.25, 0.25], true),
        ([-0.6, 0.0], false),
        ([0.6, 0.0], false),
        ([0.0, -0.6], false),
        ([0.0, 0.6], false),
    ],
    &[
        ([0.0, 0.0], true),
        ([0.0, -0.35], true),
        ([0.0, 0.35], true),
        ([-0.3, 0.0], true),
        ([0.3, 0.0], true),
        ([-0.6, 0.0], false),
        ([0.6, 0.0], false),
        ([0.0, -0.6], false),
        ([0.0, 0.6], false),
    ],
];
/// A point made from the box gives way to an opposite mark this close, in box sides.
const YIELD: f32 = 0.05;
/// A keyframe whose best candidate scores less is a miss.
const MIN_SCORE: f32 = 0.5;
/// How much the mean likeness (IoU) to the two neighbouring keyframes counts beside the score.
const STEADY: f32 = 1.0;
/// A choice less like both neighbours than this is a miss when they are at least [`ALIKE`] each other.
const STRAY: f32 = 0.5;
const ALIKE: f32 = 0.75;
/// Side of a [`Shape`] and what it covers, in box sides.
const SHAPE_SIDE: usize = 64;
const SHAPE_SPAN: f32 = 1.6;
/// Logits at which the matte is fully in or out. The model leaves the ground around -2 to -5, so a plain
/// sigmoid would show its ghost.
const EDGE: f32 = 1.5;
/// Logits are cut here before they are smoothed, so that a sure pixel does not outweigh its neighbours.
const SURE: f32 = 4.0;
/// The colour around the picture: the mean the model was trained with.
const OUTSIDE_COLOR: [u8; 3] = [124, 116, 104];

/// One point that tells the model what to cut out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PromptPoint {
    /// In the crop, 0..1.
    pub at: Vec2,
    /// Whether it belongs to the object.
    pub keep: bool,
}

/// One mask the model offers.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// How well the model believes it fits, 0..1.
    pub iou: f32,
    /// [`MASK_SIDE`] rows of as many logits over the crop; positive inside.
    pub logits: Vec<f32>,
}

/// Cuts an object out of a picture.
pub trait ObjectModel: Send {
    /// All masks for each of `prompts` in `crop`, a square of [`OBJECT_CROP_SIDE`]. May return
    /// [`VisionError::Cancelled`] early once `cancel` is set.
    fn candidates(
        &mut self,
        crop: &RgbPicture,
        prompts: &[Vec<PromptPoint>],
        cancel: &AtomicBool,
    ) -> Result<Vec<Candidate>, VisionError>;
}

/// The size of the mattes for a picture of this size: long side 960, never larger than the picture.
pub fn object_matte_size(width: u32, height: u32) -> (u32, u32) {
    let long = width.max(height).max(1);
    if long <= MATTE_LONG {
        return (width, height);
    }
    let side = |n: u32| (n * MATTE_LONG + long / 2) / long;
    (side(width).max(1), side(height).max(1))
}

/// The box of `track` at media time `time`; `None` outside of its span.
pub fn region_at(track: &RegionTrack, time: Time) -> Option<Region> {
    let inside = !track.samples.is_empty() && {
        let (first, last) = track.span();
        (first..=last).contains(&time)
    };
    inside.then(|| {
        let (center, size) = track.value_at(time);
        Region { center, size }
    })
}

/// One frame for [`ObjectMattes::push`].
#[derive(Debug)]
pub struct ObjectFrame {
    /// The source frame's media time; grows from frame to frame.
    pub time: Time,
    /// Long side up to 1920 (more gives nothing); all of one size.
    pub picture: RgbPicture,
    /// The object's tracked box; `None` outside of the track.
    pub region: Option<Region>,
    /// The first frame of a new scene.
    pub cut: bool,
}

/// The object in one keyframe.
#[derive(Debug, Clone)]
struct Mask {
    region: Region,
    /// What the logits cover, in fractions of the picture: left, top, width, height.
    window: [f32; 4],
    /// [`smooth`].
    logits: Vec<f32>,
}

/// A candidate that fits the box.
#[derive(Debug)]
struct Offer {
    /// How many of the user's marks it agrees with.
    agreed: usize,
    /// Predicted IoU times the fit to the box times [`sureness`].
    score: f32,
    shape: Shape,
    mask: Mask,
}

/// A keyframe.
#[derive(Debug)]
struct Key {
    time: Time,
    /// The shape of the offer that is best without a look at other keyframes.
    first: Option<Shape>,
    choice: Choice,
}

#[derive(Debug)]
enum Choice {
    /// The keyframe after it may still matter.
    Open(Vec<Offer>),
    /// `None` for a miss.
    Made(Option<Mask>),
}

impl Key {
    fn is_open(&self) -> bool {
        matches!(self.choice, Choice::Open(_))
    }

    fn mask(&self) -> Option<&Mask> {
        match &self.choice {
            Choice::Made(mask) => mask.as_ref(),
            Choice::Open(_) => None,
        }
    }
}

/// A frame that waits for the keyframe after it.
#[derive(Debug)]
struct Waiting {
    time: Time,
    cut: bool,
    luma: GreyImage,
    region: Option<Region>,
}

/// Makes the steady mattes of one object from frames [pushed](Self::push) in order. Every frame
/// comes out once, in order; its matte is `None` where the object is lost. It holds the frames of
/// about two seconds as small grey pictures.
#[derive(Debug)]
pub struct ObjectMattes<M> {
    model: M,
    marks: Vec<CutoutMark>,
    /// Size of the pictures.
    size: Option<(u32, u32)>,
    /// The last frame's time and whether it had a box.
    last: Option<(Time, bool)>,
    /// Keyframes of the current part: frames of one scene that all have a box, or none.
    keys: VecDeque<Key>,
    waiting: VecDeque<Waiting>,
    filter: MatteFilter,
    /// `cut` and "lost" of the frames in the filter.
    filtered: VecDeque<(bool, bool)>,
    /// Whether the last frame given to the filter was lost.
    was_lost: bool,
}

impl<M: ObjectModel> ObjectMattes<M> {
    /// `marks`: the user's corrections.
    pub fn new(model: M, marks: Vec<CutoutMark>) -> Self {
        Self {
            model,
            marks,
            size: None,
            last: None,
            keys: VecDeque::new(),
            waiting: VecDeque::new(),
            filter: MatteFilter::new(),
            filtered: VecDeque::new(),
            was_lost: false,
        }
    }

    /// Whether the model will run on a frame at `time` with a box if it is pushed next.
    fn is_keyframe(&self, time: Time, cut: bool) -> bool {
        let cell = |t: Time| t.flicks().div_euclid(OBJECT_KEYFRAME_STEP.flicks());
        self.last
            .is_none_or(|(last, boxed)| cut || !boxed || cell(last) != cell(time))
    }

    /// The next frame; returns those that are finished now. Takes seconds on a keyframe.
    ///
    /// Errors: [`VisionError::InvalidImage`] when the size changed (the frame is not taken);
    /// [`VisionError::Cancelled`] and [`VisionError::Model`], after which the run is over.
    pub fn push(
        &mut self,
        frame: ObjectFrame,
        cancel: &AtomicBool,
    ) -> Result<Vec<StableMatte>, VisionError> {
        let ObjectFrame {
            time,
            picture,
            region,
            cut,
        } = frame;
        let size = (picture.width(), picture.height());
        if self.size.is_some_and(|s| s != size) {
            return Err(VisionError::InvalidImage);
        }
        self.size = Some(size);
        let mut out = Vec::new();
        if self
            .last
            .is_some_and(|(_, boxed)| cut || boxed != region.is_some())
        {
            self.end_part(&mut out)?;
        }
        if let Some(region) = region
            && self.is_keyframe(time, cut)
        {
            let offers = self.keyframe(&picture, region, cancel)?;
            self.keys.push_back(Key {
                time,
                first: first_choice(&offers).map(|i| offers[i].shape.clone()),
                choice: Choice::Open(offers),
            });
        }
        self.last = Some((time, region.is_some()));
        let (width, height) = object_matte_size(size.0, size.1);
        self.waiting.push_back(Waiting {
            time,
            cut,
            luma: picture.scaled(width, height).luma(),
            region,
        });
        self.resolve(false, &mut out)?;
        Ok(out)
    }

    /// The frames that are left.
    pub fn finish(mut self) -> Result<Vec<StableMatte>, VisionError> {
        let mut out = Vec::new();
        self.end_part(&mut out)?;
        let rest = std::mem::take(&mut self.filter).finish();
        self.hand_out(rest, &mut out);
        Ok(out)
    }

    fn keyframe(
        &mut self,
        picture: &RgbPicture,
        region: Region,
        cancel: &AtomicBool,
    ) -> Result<Vec<Offer>, VisionError> {
        let (width, height) = (picture.width(), picture.height());
        let Some(prompt) = Prompt::new(region, &self.marks, width, height) else {
            return Ok(Vec::new());
        };
        let side = OBJECT_CROP_SIDE;
        let crop = picture.part(prompt.crop, side, side, OUTSIDE_COLOR);
        let candidates = self.model.candidates(&crop, &prompt.prompts, cancel)?;
        let (width, height) = (width as f32, height as f32);
        let crop = prompt.crop;
        let window = [
            crop.x / width,
            crop.y / height,
            crop.width / width,
            crop.height / height,
        ];
        let seen = [
            seen_samples(crop.x, crop.width, width),
            seen_samples(crop.y, crop.height, height),
        ];
        let offers = candidates.into_iter().filter_map(|candidate| {
            let (agreed, score) = rated(&candidate, prompt.bounds, &prompt.marks)?;
            let logits = smooth(&candidate.logits, seen.clone());
            Some(Offer {
                agreed,
                score: score * sureness(&logits, &seen),
                shape: Shape::new(&candidate.logits, region, window),
                mask: Mask {
                    region,
                    window,
                    logits,
                },
            })
        });
        Ok(offers.collect())
    }

    /// Makes the choices of the keyframes whose neighbours are known.
    fn settle(&mut self, now: Time, ended: bool) {
        for i in 0..self.keys.len() {
            let time = self.keys[i].time;
            let known = ended || i + 1 < self.keys.len() || now - time > NEIGHBOUR;
            if !known {
                return;
            }
            let shape = |k: Option<usize>| {
                let key = self.keys.get(k?)?;
                let near = (key.time - time).flicks().abs() <= NEIGHBOUR.flicks();
                key.first.as_ref().filter(|_| near)
            };
            let Choice::Open(offers) = &self.keys[i].choice else {
                continue;
            };
            let best = steady_choice(offers, shape(i.checked_sub(1)), shape(Some(i + 1)));
            let key = &mut self.keys[i];
            if let Choice::Open(offers) = &mut key.choice {
                let mask = best.map(|best| offers.swap_remove(best).mask);
                key.choice = Choice::Made(mask);
            }
        }
    }

    /// Finishes the frames of the current part.
    fn end_part(&mut self, out: &mut Vec<StableMatte>) -> Result<(), VisionError> {
        self.resolve(true, out)?;
        self.keys.clear();
        Ok(())
    }

    /// Hands the frames to the filter whose keyframes are known.
    fn resolve(&mut self, ended: bool, out: &mut Vec<StableMatte>) -> Result<(), VisionError> {
        let Some(mut now) = self.waiting.back().map(|f| f.time) else {
            return Ok(());
        };
        self.settle(now, ended);
        let open = self.keys.iter().position(Key::is_open);
        let made = open.unwrap_or(self.keys.len());
        if let Some(open) = open {
            // All that is known is what was before it.
            now = Time(self.keys[open].time.flicks() - 1);
        }
        let keys: Vec<(Time, bool)> = (self.keys.iter().take(made))
            .map(|key| (key.time, key.mask().is_some()))
            .collect();
        while let Some(frame) = self.waiting.front() {
            let shown = match frame.region {
                Some(region) => match source(&keys, frame.time, now, ended) {
                    Some(source) => self.drawn(source, region, &frame.luma),
                    None => break,
                },
                None => None,
            };
            let Some(frame) = self.waiting.pop_front() else {
                break;
            };
            let lost = shown.is_none();
            let start = frame.cut || lost != self.was_lost;
            self.was_lost = lost;
            self.filtered.push_back((frame.cut, lost));
            let done = self.filter.push(MatteInput {
                time: frame.time,
                matte: Some(shown.unwrap_or_else(|| GreyImage {
                    data: vec![0; frame.luma.data.len()],
                    ..frame.luma
                })),
                luma: frame.luma,
                // Nothing is averaged across the moment the object is lost or found.
                cut: start,
            })?;
            self.hand_out(done, out);
        }
        // The keyframes before the last good one that a waiting frame can still use. The next choice needs
        // the one before it.
        let first = self.waiting.front().map(|f| f.time);
        let before =
            |key: &Key| first.is_none_or(|first| key.time <= first) && key.mask().is_some();
        let keep = self.keys.iter().rposition(before).unwrap_or(0);
        self.keys.drain(..keep.min(made.saturating_sub(1)));
        Ok(())
    }

    fn hand_out(&mut self, done: Vec<StableMatte>, out: &mut Vec<StableMatte>) {
        out.extend(done.into_iter().map(|matte| {
            let (cut, lost) = self.filtered.pop_front().unwrap_or((matte.cut, false));
            StableMatte {
                time: matte.time,
                cut,
                matte: matte.matte.filter(|_| !lost),
            }
        }));
    }

    /// The matte of a frame whose box is `region`, in the size of `luma`.
    fn drawn(&self, source: Source, region: Region, luma: &GreyImage) -> Option<GreyImage> {
        let (width, height) = (luma.width, luma.height);
        let draw = |i: usize| {
            let mask = self.keys[i].mask()?;
            Some(mask.drawn(region, width, height))
        };
        let alpha = match source {
            Source::Lost => return None,
            Source::Key(i) => draw(i)?,
            Source::Between(i, k, part) => {
                let mut alpha = draw(i)?;
                for (a, b) in alpha.iter_mut().zip(draw(k)?) {
                    *a += (b - *a) * part;
                }
                alpha
            }
        };
        Some(GreyImage {
            width,
            height,
            data: alpha.iter().map(|a| (a * 255.0 + 0.5) as u8).collect(),
        })
    }
}

/// Where the matte of a frame comes from; the numbers are indices of keyframes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Source {
    Lost,
    Key(usize),
    /// The share of the second one, 0..1.
    Between(usize, usize, f32),
}

/// What the frame at `time` shows, given the keyframes `(time, good)` up to the frame at `now`; `None`
/// when a later one may still matter. `ended`: there is none.
///
/// Between two good keyframes at most [`BRIDGE`] apart both are mixed. Elsewhere the keyframe
/// nearest in time decides: a good one is moved along, a miss means lost.
fn source(keys: &[(Time, bool)], time: Time, now: Time, ended: bool) -> Option<Source> {
    let next = keys.partition_point(|key| key.0 <= time);
    let before = keys[..next].iter().rposition(|key| key.1);
    let after = keys[next..].iter().position(|key| key.1).map(|i| next + i);
    if let Some(i) = before
        && keys[i].0 == time
    {
        return Some(Source::Key(i));
    }
    match (before, after) {
        (Some(i), Some(k)) if keys[k].0 - keys[i].0 <= BRIDGE => {
            let span = (keys[k].0 - keys[i].0).flicks() as f32;
            let part = (time - keys[i].0).flicks() as f32 / span;
            return Some(Source::Between(i, k, part));
        }
        (Some(i), None) if !ended && now - keys[i].0 <= BRIDGE => return None,
        _ => {}
    }
    let nearest = match (next.checked_sub(1), keys.get(next)) {
        (_, None) if !ended => return None,
        (Some(i), Some(key)) if time - keys[i].0 <= key.0 - time => i,
        (_, Some(_)) => next,
        (Some(i), None) => i,
        (None, None) => return Some(Source::Lost),
    };
    Some(if keys[nearest].1 {
        Source::Key(nearest)
    } else {
        Source::Lost
    })
}

impl Mask {
    /// The opacity, 0..1, moved and scaled from the box of the keyframe to `region`.
    fn drawn(&self, region: Region, width: u32, height: u32) -> Vec<f32> {
        // The sample left of (above) a matte pixel and the share of the one after it.
        let axis = |count: u32, now: [f32; 2], key: [f32; 2], from: f32, length: f32| {
            let last = MASK_SIDE as f32;
            (0..count).map(move |i| {
                let place = (i as f32 + 0.5) / count as f32;
                let place = key[0] + (place - now[0]) / now[1] * key[1];
                let at = (place - from) / length * last;
                (0.0..last).contains(&at).then(|| {
                    let at = (at - 0.5).clamp(0.0, last - 1.0);
                    let left = (at as usize).min(MASK_SIDE - 2);
                    (left, at - left as f32)
                })
            })
        };
        let [x, y, w, h] = self.window;
        let (now, key) = (region, self.region);
        let columns: Vec<_> = axis(
            width,
            [now.center.x, now.size.x],
            [key.center.x, key.size.x],
            x,
            w,
        )
        .collect();
        let rows = axis(
            height,
            [now.center.y, now.size.y],
            [key.center.y, key.size.y],
            y,
            h,
        );
        let mut out = Vec::with_capacity(columns.len() * height as usize);
        for row in rows {
            let Some((top, down)) = row else {
                out.resize(out.len() + columns.len(), 0.0);
                continue;
            };
            let line = |y: usize| &self.logits[y * MASK_SIDE..(y + 1) * MASK_SIDE];
            let (upper, lower) = (line(top), line(top + 1));
            out.extend(columns.iter().map(|column| {
                column.map_or(0.0, |(left, right)| {
                    let across = |line: &[f32]| line[left] + (line[left + 1] - line[left]) * right;
                    let (a, b) = (across(upper), across(lower));
                    opacity(a + (b - a) * down)
                })
            }));
        }
        out
    }
}

fn opacity(logit: f32) -> f32 {
    (0.5 + logit / (2.0 * EDGE)).clamp(0.0, 1.0)
}

/// The share, 0..1, of all that is not fully out of the matte that is fully in it. Low for a mask with
/// half-transparent parts: a piece of the ground that came along, or a hole in the object.
/// `seen` as in [`smooth`]; what is beyond does not count.
fn sureness(smoothed: &[f32], [columns, rows]: &[Range<usize>; 2]) -> f32 {
    let lines = smoothed.as_chunks::<MASK_SIDE>().0;
    let seen = || lines[rows.clone()].iter().flat_map(|l| &l[columns.clone()]);
    let above = |edge: f32| seen().filter(|l| **l > edge).count() as f32;
    above(EDGE) / above(-EDGE).max(1.0)
}

/// The mean of the 3 x 3 cut logits around each one: takes out the model's checkerboard and the steps
/// of the coarse mask. `seen` are the columns and the rows that show the picture; beyond them the
/// last one goes on, so that an object cut off by the edge of the picture does not fade there.
fn smooth(logits: &[f32], seen: [Range<usize>; 2]) -> Vec<f32> {
    let [columns, rows] = seen.map(|seen| {
        let inside = move |i: usize| i.clamp(seen.start, seen.end - 1);
        move |i: usize| [i.saturating_sub(1), i, i + 1].map(&inside)
    });
    let wide: Vec<f32> = logits
        .as_chunks::<MASK_SIDE>()
        .0
        .iter()
        .flat_map(|row| {
            let cut = |x: usize| row[x].clamp(-SURE, SURE);
            let sum = |x| columns(x).into_iter().map(cut).sum::<f32>();
            (0..MASK_SIDE).map(sum).collect::<Vec<_>>()
        })
        .collect();
    (0..MASK_SIDE * MASK_SIDE)
        .map(|i| {
            let (x, y) = (i % MASK_SIDE, i / MASK_SIDE);
            let down = rows(y).into_iter().map(|y| wide[y * MASK_SIDE + x]);
            down.sum::<f32>() / 9.0
        })
        .collect()
}

/// The mask samples along one axis that lie fully in a picture of `size` pixels, for a crop of `length`
/// pixels from `from` on.
fn seen_samples(from: f32, length: f32, size: f32) -> Range<usize> {
    let count = MASK_SIDE as f32;
    let at = |place: f32| ((place - from) / length * count).clamp(0.0, count);
    let (start, end) = (at(0.0).ceil() as usize, at(size).floor() as usize);
    if start < end {
        start..end
    } else {
        0..MASK_SIDE
    }
}

/// What the model is asked about one keyframe.
#[derive(Debug, PartialEq)]
struct Prompt {
    /// In pixels of the picture.
    crop: Window,
    /// One for each of [`LAYOUTS`], with the marks.
    prompts: Vec<Vec<PromptPoint>>,
    /// The marks inside the crop.
    marks: Vec<PromptPoint>,
    /// The visible part of the box in the crop: left, top, right, bottom, 0..1.
    bounds: [f32; 4],
}

impl Prompt {
    /// `None` when nothing of the box is in the picture.
    fn new(region: Region, marks: &[CutoutMark], width: u32, height: u32) -> Option<Self> {
        let picture = [width as f32, height as f32];
        let center = [region.center.x * picture[0], region.center.y * picture[1]];
        let size = [region.size.x * picture[0], region.size.y * picture[1]];
        let low = [0, 1].map(|i| (center[i] - size[i] / 2.0).max(0.0));
        let high = [0, 1].map(|i| (center[i] + size[i] / 2.0).min(picture[i]));
        let seen = [high[0] - low[0], high[1] - low[1]];
        if !seen.iter().all(|side| *side >= 1.0) {
            return None;
        }
        let side = seen[0].max(seen[1]) * CROP;
        let crop = Window {
            x: (low[0] + high[0] - side) / 2.0,
            y: (low[1] + high[1] - side) / 2.0,
            width: side,
            height: side,
        };
        let marks: Vec<([f32; 2], bool)> = marks
            .iter()
            .map(|mark| {
                let at = [mark.at.x, mark.at.y];
                let place = [0, 1].map(|i| center[i] + (at[i] - 0.5) * size[i]);
                (place, mark.keep)
            })
            .collect();
        let yields = |(at, keep): ([f32; 2], bool)| {
            marks.iter().any(|(mark, other)| {
                let away = [0, 1].map(|i| (mark[i] - at[i]) / seen[i]);
                *other != keep && away[0].hypot(away[1]) < YIELD
            })
        };
        let in_crop = |[x, y]: [f32; 2]| Vec2 {
            x: (x - crop.x) / side,
            y: (y - crop.y) / side,
        };
        let prompt_point = |(at, keep): ([f32; 2], bool)| {
            let seen = (0..2).all(|i| (0.0..picture[i]).contains(&at[i]));
            let at = in_crop(at);
            let inside = (0.0..1.0).contains(&at.x) && (0.0..1.0).contains(&at.y);
            (seen && inside).then_some(PromptPoint { at, keep })
        };
        let kept: Vec<_> = marks.iter().copied().filter_map(prompt_point).collect();
        let prompts = LAYOUTS
            .iter()
            .map(|layout| {
                let points = layout.iter().map(|(at, keep)| {
                    let place = [0, 1].map(|i| (low[i] + high[i]) / 2.0 + at[i] * seen[i]);
                    (place, *keep)
                });
                let automatic = points.filter(|p| !yields(*p)).filter_map(prompt_point);
                automatic.chain(kept.iter().copied()).collect()
            })
            // A mark may have taken the only point.
            .filter(|points: &Vec<_>| !points.is_empty())
            .collect();
        let (low, high) = (in_crop(low), in_crop(high));
        Some(Self {
            crop,
            prompts,
            marks: kept,
            bounds: [low.x, low.y, high.x, high.y],
        })
    }
}

/// How many of the marks a candidate agrees with, and its predicted IoU times the fit of its bounds to
/// the box; `None` when that is too little.
fn rated(candidate: &Candidate, bounds: [f32; 4], marks: &[PromptPoint]) -> Option<(usize, f32)> {
    let score = candidate.iou * iou(mask_bounds(&candidate.logits)?, bounds);
    let place = |v: f32| (v * MASK_SIDE as f32) as usize;
    let agrees = |mark: &&PromptPoint| {
        let logit = candidate.logits[place(mark.at.y) * MASK_SIDE + place(mark.at.x)];
        (logit > 0.0) == mark.keep
    };
    (score >= MIN_SCORE).then(|| (marks.iter().filter(agrees).count(), score))
}

/// The offer that is best by `rate` among those that agree with most of the marks.
fn best_offer(offers: &[Offer], rate: impl Fn(&Offer) -> f32) -> Option<usize> {
    let rated = offers.iter().map(|offer| (offer.agreed, rate(offer)));
    let best = |a: &(usize, (usize, f32)), b: &(usize, (usize, f32))| {
        a.1.0.cmp(&b.1.0).then(a.1.1.total_cmp(&b.1.1))
    };
    rated.enumerate().max_by(best).map(|(i, _)| i)
}

/// The best offer of a keyframe on its own.
fn first_choice(offers: &[Offer]) -> Option<usize> {
    best_offer(offers, |offer| offer.score)
}

/// The best offer of a keyframe that also looks like the first choices of the keyframes `before` and
/// `after` it; `None` when nothing looks like either of them while they look alike.
///
/// Only their first choices count, not what they became: so a keyframe depends on its two
/// neighbours and on nothing else, wherever a run starts.
fn steady_choice(offers: &[Offer], before: Option<&Shape>, after: Option<&Shape>) -> Option<usize> {
    let near: Vec<&Shape> = before.into_iter().chain(after).collect();
    let likeness = |offer: &Offer| {
        let sum: f32 = near.iter().map(|shape| offer.shape.likeness(shape)).sum();
        // One alone may be the wrong one, so it counts half.
        sum / 2.0
    };
    let best = best_offer(offers, |offer| offer.score + STEADY * likeness(offer))?;
    let stray = |near: &Shape| offers[best].shape.likeness(near) < STRAY;
    let spoiled = before.zip(after).is_some_and(|(before, after)| {
        before.likeness(after) >= ALIKE && stray(before) && stray(after)
    });
    (!spoiled).then_some(best)
}

/// Where a mask is, measured in its box, so that masks of two keyframes can be compared.
#[derive(Debug, Clone, PartialEq)]
struct Shape {
    /// [`SHAPE_SIDE`] rows over [`SHAPE_SPAN`] boxes around the middle; `None` where the model saw
    /// nothing of the picture.
    inside: Vec<Option<bool>>,
}

impl Shape {
    /// `window`: what the logits cover, see [`Mask::window`].
    fn new(logits: &[f32], region: Region, window: [f32; 4]) -> Self {
        // The samples that the columns (rows) fall on.
        let axis = |center: f32, size: f32, from: f32, length: f32| -> Vec<Option<usize>> {
            let sample = |i: usize| {
                let place = (i as f32 + 0.5) / SHAPE_SIDE as f32 - 0.5;
                let place = center + place * SHAPE_SPAN * size;
                let at = (place - from) / length;
                let seen = (0.0..1.0).contains(&place) && (0.0..1.0).contains(&at);
                seen.then_some(((at * MASK_SIDE as f32) as usize).min(MASK_SIDE - 1))
            };
            (0..SHAPE_SIDE).map(sample).collect()
        };
        let [x, y, w, h] = window;
        let columns = axis(region.center.x, region.size.x, x, w);
        let rows = axis(region.center.y, region.size.y, y, h);
        let inside = rows.iter().flat_map(|row| {
            let line = columns.iter();
            line.map(move |column| Some(logits[(*row)? * MASK_SIDE + (*column)?] > 0.0))
        });
        Self {
            inside: inside.collect(),
        }
    }

    /// IoU, 0..1, of what both could see.
    fn likeness(&self, other: &Self) -> f32 {
        let (mut both, mut any) = (0u32, 0u32);
        for (a, b) in self.inside.iter().zip(&other.inside) {
            if let (Some(a), Some(b)) = (a, b) {
                both += u32::from(*a && *b);
                any += u32::from(*a || *b);
            }
        }
        if any == 0 {
            return 1.0;
        }
        both as f32 / any as f32
    }
}

/// Left, top, right, bottom of the positive logits, 0..1; `None` when there are none.
fn mask_bounds(logits: &[f32]) -> Option<[f32; 4]> {
    let mut bounds: Option<[usize; 4]> = None;
    for (i, _) in logits.iter().enumerate().filter(|(_, l)| **l > 0.0) {
        let (x, y) = (i % MASK_SIDE, i / MASK_SIDE);
        let b = bounds.get_or_insert([x, y, x, y]);
        *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    let part = |n: usize| n as f32 / MASK_SIDE as f32;
    bounds.map(|[l, t, r, b]| [part(l), part(t), part(r + 1), part(b + 1)])
}

#[cfg(test)]
mod tests;
