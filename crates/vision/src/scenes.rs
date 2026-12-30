//! Hard cuts in a video (F3.41, design `motion-analysis.md` §5.2). Pure, deterministic, no model:
//! every frame is compared with the one before, and a cut is a step that stands out from those around
//! it. Dissolves and fades are not looked for.

use std::collections::VecDeque;

use app_core::{FLICKS_PER_SECOND, Time};

/// Long side of the compared pictures.
const SIDE: usize = 160;
/// The steps this far around a frame set its threshold; also the shortest scene.
const REACH: Time = Time::from_flicks(FLICKS_PER_SECOND / 2);
/// A cut scores at least this.
const FLOOR: f32 = 0.22;
/// ... and this many times the mean step around it.
const FACTOR: f32 = 3.0;
/// Longest flash, frames.
const FLASH: usize = 3;
/// The pictures around a flash are this alike, in parts of its score.
const ALIKE: f32 = 0.4;
/// Levels of each channel in the colour histogram.
const LEVELS: usize = 4;

/// One picture, small, to see how much another one differs.
#[derive(Debug, Clone)]
pub struct Glance {
    rgb: Vec<u8>,
    histogram: [f32; LEVELS * LEVELS * LEVELS],
}

impl Glance {
    /// Of a packed RGB picture; `None` for a buffer that does not match its size.
    pub fn new(rgb: &[u8], width: u32, height: u32) -> Option<Self> {
        let (width, height) = (width as usize, height as usize);
        if width * height == 0 || rgb.len() != width * height * 3 {
            return None;
        }
        let scale = (width.max(height) as f32 / SIDE as f32).max(1.0);
        let (w, h) = (
            ((width as f32 / scale) as usize).max(1),
            ((height as f32 / scale) as usize).max(1),
        );
        let mut small = Vec::with_capacity(w * h * 3);
        let mut histogram = [0.0; LEVELS * LEVELS * LEVELS];
        let part = 1.0 / (w * h) as f32;
        for y in 0..h {
            let rows = y * height / h..((y + 1) * height / h).max(y * height / h + 1);
            for x in 0..w {
                let columns = x * width / w..((x + 1) * width / w).max(x * width / w + 1);
                let mut sum = [0u32; 3];
                for row in rows.clone() {
                    let line =
                        &rgb[(row * width + columns.start) * 3..(row * width + columns.end) * 3];
                    for pixel in line.as_chunks::<3>().0 {
                        for (sum, value) in sum.iter_mut().zip(pixel) {
                            *sum += u32::from(*value);
                        }
                    }
                }
                let count = (rows.len() * columns.len()) as u32;
                let pixel = sum.map(|s| (s / count) as u8);
                let bin = pixel
                    .iter()
                    .fold(0, |bin, v| bin * LEVELS + usize::from(*v) * LEVELS / 256);
                histogram[bin] += part;
                small.extend(pixel);
            }
        }
        Some(Self {
            rgb: small,
            histogram,
        })
    }

    /// How different two pictures are: the mean difference of the pixels plus the part of the picture
    /// that has another colour, 0..=2.
    pub fn distance(&self, other: &Self) -> f32 {
        if self.rgb.len() != other.rgb.len() {
            return 2.0;
        }
        let pixels: u64 = self
            .rgb
            .iter()
            .zip(&other.rgb)
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        let colours: f32 = self
            .histogram
            .iter()
            .zip(&other.histogram)
            .map(|(a, b)| (a - b).abs())
            .sum();
        pixels as f32 / (self.rgb.len() as f32 * 255.0) + colours / 2.0
    }
}

/// One frame of a [`SceneDetector`].
#[derive(Debug)]
struct Look {
    time: Time,
    glance: Glance,
    /// The distance from the frame before.
    step: f32,
}

/// Finds the cuts of a video whose frames are [pushed](Self::push) in order.
#[derive(Debug, Default)]
pub struct SceneDetector {
    /// The frames around the ones still to be judged.
    recent: VecDeque<Look>,
    /// How many of `recent` are judged.
    judged: usize,
    cuts: Vec<Time>,
}

impl SceneDetector {
    pub fn new() -> Self {
        Self::default()
    }

    /// The next frame: packed RGB, shown from `time` on. A buffer that does not match its size is
    /// ignored.
    pub fn push(&mut self, time: Time, rgb: &[u8], width: u32, height: u32) {
        let Some(glance) = Glance::new(rgb, width, height) else {
            return;
        };
        let step = match self.recent.back() {
            Some(before) => glance.distance(&before.glance),
            // There is no step to the first frame.
            None => {
                self.judged = 1;
                0.0
            }
        };
        self.recent.push_back(Look { time, glance, step });
        while self.judged < self.recent.len()
            && time - self.recent[self.judged].time > REACH
            && self.recent.len() - self.judged > FLASH
        {
            self.judge();
        }
        while self.judged > FLASH + 1 && self.recent[self.judged].time - self.recent[0].time > REACH
        {
            self.recent.pop_front();
            self.judged -= 1;
        }
    }

    /// The times of the first frames of all new scenes, in order.
    pub fn finish(mut self) -> Vec<Time> {
        while self.judged < self.recent.len() {
            self.judge();
        }
        self.cuts
    }

    fn judge(&mut self) {
        let index = self.judged;
        self.judged += 1;
        if self.is_cut(index) {
            self.cuts.push(self.recent[index].time);
        }
    }

    fn is_cut(&self, index: usize) -> bool {
        let look = &self.recent[index];
        if look.step < FLOOR {
            return false;
        }
        let (mut sum, mut count) = (0.0, 0);
        for (i, other) in self.recent.iter().enumerate() {
            let apart = Time((other.time - look.time).flicks().abs());
            if i == index || apart > REACH {
                continue;
            }
            // The largest step wins, the first one of equals.
            if other.step > look.step || (other.step == look.step && i < index) {
                return false;
            }
            sum += other.step;
            count += 1;
        }
        if look.step < FACTOR * sum / count.max(1) as f32 {
            return false;
        }
        // A flash: the picture is soon back to what it was, or was the same shortly before.
        let alike = |before: usize, after: usize| {
            index
                .checked_sub(before + 1)
                .and_then(|i| self.recent.get(i))
                .zip(self.recent.get(index + after))
                .is_some_and(|(a, b)| a.glance.distance(&b.glance) < ALIKE * look.step)
        };
        !(1..=FLASH).any(|n| alike(0, n) || alike(n, 0))
    }
}

#[cfg(test)]
mod tests;
