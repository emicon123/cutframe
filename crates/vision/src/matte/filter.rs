//! Steady mattes from the per-frame output of a model (design `local-cutout.md` §4.3). Pure,
//! deterministic, single-threaded. In this order, always within one scene:
//!
//! 1. **One bad frame:** where the picture stands still, an inferred matte that is far outside both
//!    inferred neighbours takes their mean.
//! 2. **Fill:** frames without an inferred matte are mixed linearly in time from their neighbours.
//! 3. **Average:** a symmetric 5-frame window whose weights vanish where the picture changes, so
//!    still parts stop flickering and moving parts do not lag.

use std::collections::VecDeque;

use app_core::Time;

use crate::VisionError;
use crate::region::GreyImage;

/// Most frames in a row without an inferred matte.
pub const MAX_MATTE_GAP: usize = 8;

/// Frames the window reaches to each side.
const REACH: usize = 2;
/// Weight of the frame itself, in parts of which the others are counted.
const UNIT: f32 = 1024.0;
/// Weights of the frames one and two away where the picture stands still.
const NEIGHBOURS: [f32; REACH] = [0.8, 0.4];
/// The change of the blurred luma at which a weight falls to 1/e; up to it the picture is still.
const STILL: u8 = 6;
/// A bad frame is this far outside its neighbours.
const FAR: u8 = 32;

/// The flicker metric counts pixels whose blurred luma changed by less than this ...
const FLICKER_STILL: u8 = 2;
/// ... this close to the edge of a matte, pixels.
const FLICKER_REACH: usize = 8;

/// How many frames before and after a run have to be pushed too, so that the mattes of the run do
/// not depend on where it was cut out of the video. `step`: every `step`-th frame has an inferred
/// matte, always the same ones of the video.
pub const fn matte_margin(step: usize) -> usize {
    REACH + 2 * step - 1
}

/// One frame for [`MatteFilter::push`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatteInput {
    /// The source frame's time; grows from frame to frame.
    pub time: Time,
    /// The picture, scaled to the size of the matte.
    pub luma: GreyImage,
    /// `None`: not inferred, to be filled.
    pub matte: Option<GreyImage>,
    /// The first frame of a new scene.
    pub cut: bool,
}

/// One frame out of [`MatteFilter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StableMatte {
    pub time: Time,
    pub cut: bool,
    /// `None` when no frame of its scene had an inferred matte.
    pub matte: Option<GreyImage>,
}

#[derive(Debug)]
struct Frame {
    time: Time,
    cut: bool,
    /// Blurred.
    luma: Vec<u8>,
    inferred: Option<Vec<u8>>,
    /// After steps 1 and 2; empty until then.
    matte: Vec<u8>,
}

/// Fills and steadies mattes that are [pushed](Self::push) in frame order. Every frame comes out
/// once, in order, at most [`matte_margin`] frames later or at the end of its scene. It holds five
/// frames when every frame is inferred and never more than [`MAX_MATTE_GAP`] allows (21).
#[derive(Debug)]
pub struct MatteFilter {
    size: Option<(u32, u32)>,
    /// The frames of the current scene that are still needed.
    scene: VecDeque<Frame>,
    /// The first `filled` of them have their `matte`; the last one of those was inferred.
    filled: usize,
    /// The first `done` of them were returned.
    done: usize,
    /// Frames since the last inferred matte.
    gap: usize,
    /// Weight by change of the luma, for one and two frames away.
    weights: [[u32; 256]; REACH],
    sums: Vec<u32>,
    totals: Vec<u32>,
}

impl Default for MatteFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl MatteFilter {
    pub fn new() -> Self {
        let weights = NEIGHBOURS.map(|g| {
            std::array::from_fn(|d| {
                let d = d as f32 / f32::from(STILL);
                (UNIT * g * (-d * d).exp()).round() as u32
            })
        });
        Self {
            size: None,
            scene: VecDeque::new(),
            filled: 0,
            done: 0,
            gap: 0,
            weights,
            sums: Vec::new(),
            totals: Vec::new(),
        }
    }

    /// The next frame; returns those that are finished now. All frames have one size.
    ///
    /// Errors (the frame is not taken, the filter goes on): [`VisionError::InvalidImage`] when a
    /// size does not match, [`VisionError::MatteGap`].
    pub fn push(&mut self, input: MatteInput) -> Result<Vec<StableMatte>, VisionError> {
        let MatteInput {
            time,
            luma,
            matte,
            cut,
        } = input;
        let size = (luma.width, luma.height);
        if self.size.is_some_and(|s| s != size)
            || !valid(&luma)
            || matte
                .as_ref()
                .is_some_and(|m| (m.width, m.height) != size || !valid(m))
        {
            return Err(VisionError::InvalidImage);
        }
        let gap = match (&matte, cut) {
            (Some(_), _) => 0,
            (None, true) => 1,
            (None, false) => self.gap + 1,
        };
        if gap > MAX_MATTE_GAP {
            return Err(VisionError::MatteGap);
        }
        self.gap = gap;
        self.size = Some(size);
        let mut out = if cut { self.end_scene() } else { Vec::new() };
        self.scene.push_back(Frame {
            time,
            cut,
            luma: blurred(&luma),
            inferred: matte.map(|m| m.data),
            matte: Vec::new(),
        });
        self.fill(false);
        self.average(false, &mut out);
        Ok(out)
    }

    /// The frames that are left.
    pub fn finish(mut self) -> Vec<StableMatte> {
        self.end_scene()
    }

    fn end_scene(&mut self) -> Vec<StableMatte> {
        let mut out = Vec::new();
        self.fill(true);
        self.average(true, &mut out);
        // Only a scene without any matte leaves frames here.
        out.extend(self.scene.drain(..).skip(self.done).map(|f| StableMatte {
            time: f.time,
            cut: f.cut,
            matte: None,
        }));
        (self.filled, self.done) = (0, 0);
        out
    }

    /// Steps 1 and 2 as far as the inferred mattes known so far allow.
    fn fill(&mut self, ended: bool) {
        let scene = &mut self.scene;
        let next_inferred = |scene: &VecDeque<Frame>, from| {
            (from..scene.len()).find(|&i| scene[i].inferred.is_some())
        };
        while let Some(at) = next_inferred(scene, self.filled) {
            let after = next_inferred(scene, at + 1);
            if after.is_none() && !ended {
                return;
            }
            let before = self.filled.checked_sub(1);
            scene[at].matte = match before.zip(after) {
                Some((before, after)) => {
                    without_outliers(&scene[before], &scene[at], &scene[after])
                }
                None => scene[at].inferred.clone().unwrap_or_default(),
            };
            for i in self.filled..at {
                scene[i].matte = match before {
                    Some(before) => mixed(&scene[before], &scene[at], scene[i].time),
                    None => scene[at].matte.clone(),
                };
            }
            self.filled = at + 1;
        }
        if ended && self.filled > 0 {
            for i in self.filled..scene.len() {
                scene[i].matte = scene[self.filled - 1].matte.clone();
            }
            self.filled = scene.len();
        }
    }

    /// Step 3 for the frames whose window is complete.
    fn average(&mut self, ended: bool, out: &mut Vec<StableMatte>) {
        while self.done < self.filled && (ended || self.done + REACH < self.filled) {
            let matte = self.averaged(self.done);
            let frame = &self.scene[self.done];
            out.push(StableMatte {
                time: frame.time,
                cut: frame.cut,
                matte: self.size.map(|(width, height)| GreyImage {
                    width,
                    height,
                    data: matte,
                }),
            });
            self.done += 1;
            if self.done > REACH {
                self.scene.pop_front();
                self.done -= 1;
                self.filled -= 1;
            }
        }
    }

    fn averaged(&mut self, at: usize) -> Vec<u8> {
        let frame = &self.scene[at];
        let unit = UNIT as u32;
        self.sums.clear();
        self.sums
            .extend(frame.matte.iter().map(|&m| u32::from(m) * unit));
        self.totals.clear();
        self.totals.resize(frame.matte.len(), unit);
        for i in at.saturating_sub(REACH)..(at + REACH + 1).min(self.filled) {
            if i == at {
                continue;
            }
            let other = &self.scene[i];
            let weights = &self.weights[i.abs_diff(at) - 1];
            let pixels = frame.luma.iter().zip(&other.luma).zip(&other.matte);
            let sums = self.sums.iter_mut().zip(&mut self.totals);
            for (((&here, &there), &matte), (sum, total)) in pixels.zip(sums) {
                let weight = weights[usize::from(here.abs_diff(there))];
                *sum += weight * u32::from(matte);
                *total += weight;
            }
        }
        self.sums
            .iter()
            .zip(&self.totals)
            .map(|(&sum, &total)| (sum as f32 / total as f32 + 0.5) as u8)
            .collect()
    }
}

fn valid(image: &GreyImage) -> bool {
    !image.data.is_empty() && image.data.len() == image.width as usize * image.height as usize
}

/// The inferred matte of `frame`, except where it is far outside those of `before` and `after`
/// although the picture stands still.
fn without_outliers(before: &Frame, frame: &Frame, after: &Frame) -> Vec<u8> {
    let [Some(a), Some(m), Some(b)] = [before, frame, after].map(|f| f.inferred.as_ref()) else {
        return frame.inferred.clone().unwrap_or_default();
    };
    let lumas = before.luma.iter().zip(&frame.luma).zip(&after.luma);
    let mattes = a.iter().zip(m).zip(b);
    lumas
        .zip(mattes)
        .map(|(((la, l), lb), ((&a, &m), &b))| {
            let still = (l.abs_diff(*la) <= STILL) & (l.abs_diff(*lb) <= STILL);
            let outside = (m > a.max(b).saturating_add(FAR)) | (m < a.min(b).saturating_sub(FAR));
            if still & outside { a.midpoint(b) } else { m }
        })
        .collect()
}

/// The matte at `time` between two frames.
fn mixed(before: &Frame, after: &Frame, time: Time) -> Vec<u8> {
    let span = (after.time - before.time).flicks().max(1);
    let part = (time - before.time).flicks().clamp(0, span);
    let part = (part as f64 / span as f64 * 256.0).round() as u32;
    before
        .matte
        .iter()
        .zip(&after.matte)
        .map(|(&a, &b)| ((u32::from(a) * (256 - part) + u32::from(b) * part + 128) >> 8) as u8)
        .collect()
}

/// The mean of the 3 x 3 pixels around each one; the border repeats outwards. `image` is valid.
fn blurred(image: &GreyImage) -> Vec<u8> {
    let (width, height) = (image.width as usize, image.height as usize);
    let row = |y: usize| &image.data[y * width..(y + 1) * width];
    let mut out = Vec::with_capacity(width * height);
    // The sums of three pixels down, with one more column on both sides.
    let mut columns = vec![0u16; width + 2];
    for y in 0..height {
        let rows = row(y.saturating_sub(1))
            .iter()
            .zip(row(y))
            .zip(row((y + 1).min(height - 1)));
        for (sum, ((a, b), c)) in columns[1..=width].iter_mut().zip(rows) {
            *sum = u16::from(*a) + u16::from(*b) + u16::from(*c);
        }
        columns[0] = columns[1];
        columns[width + 1] = columns[width];
        out.extend(
            columns
                .windows(3)
                .map(|w| ((w[0] + w[1] + w[2] + 4) / 9) as u8),
        );
    }
    out
}

/// Two frames that follow each other in one scene, for [`flicker`].
#[derive(Debug, Clone, Copy)]
pub struct FramePair<'a> {
    pub lumas: [&'a GreyImage; 2],
    pub mattes: [&'a GreyImage; 2],
}

/// The flicker of one or more frame pairs; add them up over a video.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flicker {
    /// Sum of the changes, in levels of 255.
    pub change: u64,
    /// How many pixels were compared.
    pub pixels: u64,
}

impl Flicker {
    /// The mean change per pixel in levels of 255; `None` when no pixel counted.
    pub fn mean(&self) -> Option<f64> {
        (self.pixels > 0).then(|| self.change as f64 / self.pixels as f64)
    }
}

impl std::ops::AddAssign for Flicker {
    fn add_assign(&mut self, other: Self) {
        self.change += other.change;
        self.pixels += other.pixels;
    }
}

/// The flicker metric (design §9.1): the change of the matte over the pixels whose blurred luma stayed
/// the same and that lie within 8 pixels of the edge (the 50 % line) of either matte.
pub fn flicker(pair: FramePair<'_>) -> Result<Flicker, VisionError> {
    let FramePair { lumas, mattes } = pair;
    let size = (lumas[0].width, lumas[0].height);
    let images = lumas.iter().chain(&mattes);
    if images
        .into_iter()
        .any(|image| !valid(image) || (image.width, image.height) != size)
    {
        return Err(VisionError::InvalidImage);
    }
    let near = near_edge(mattes);
    let [before, after] = lumas.map(blurred);
    let mut flicker = Flicker::default();
    for (i, near) in near.into_iter().enumerate() {
        if near && before[i].abs_diff(after[i]) < FLICKER_STILL {
            flicker.change += u64::from(mattes[0].data[i].abs_diff(mattes[1].data[i]));
            flicker.pixels += 1;
        }
    }
    Ok(flicker)
}

/// The pixels at most [`FLICKER_REACH`] away (per axis) from the edge of one of the mattes.
fn near_edge(mattes: [&GreyImage; 2]) -> Vec<bool> {
    let (width, height) = (mattes[0].width as usize, mattes[0].height as usize);
    let mut near = vec![false; width * height];
    for matte in mattes {
        let inside = |i: usize| matte.data[i] >= 128;
        for i in 0..width * height {
            let right = i % width + 1 < width && inside(i) != inside(i + 1);
            let below = i + width < width * height && inside(i) != inside(i + width);
            if right || below {
                near[i] = true;
                near[if right { i + 1 } else { i + width }] = true;
                if right && below {
                    near[i + width] = true;
                }
            }
        }
    }
    for y in 0..height {
        spread(&mut near, y * width, 1, width);
    }
    for x in 0..width {
        spread(&mut near, x, width, height);
    }
    near
}

/// Widens the marks of one row or column by [`FLICKER_REACH`] to both sides.
fn spread(marks: &mut [bool], start: usize, stride: usize, count: usize) {
    let line: Vec<bool> = (0..count).map(|i| marks[start + i * stride]).collect();
    for (i, _) in line.iter().enumerate().filter(|(_, marked)| **marked) {
        for j in i.saturating_sub(FLICKER_REACH)..(i + FLICKER_REACH + 1).min(count) {
            marks[start + j * stride] = true;
        }
    }
}

#[cfg(test)]
mod tests;
