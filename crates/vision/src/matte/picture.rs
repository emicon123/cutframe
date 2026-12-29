//! Packed RGB pictures and their scaling.

use crate::VisionError;
use crate::region::GreyImage;

/// A packed 8-bit RGB picture; its buffer always matches its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbPicture {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

/// A rectangle in pixels of a picture; it may reach out of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Window {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RgbPicture {
    /// Rows without gaps, three bytes per pixel.
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Result<Self, VisionError> {
        if data.is_empty() || data.len() != width as usize * height as usize * 3 {
            return Err(VisionError::InvalidImage);
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// The BT.601 luma.
    pub fn luma(&self) -> GreyImage {
        GreyImage::from_rgb(&self.data, self.width, self.height).expect("the buffer has its size")
    }

    /// The whole picture in another size (not 0).
    pub fn scaled(&self, width: u32, height: u32) -> Self {
        if (width, height) == (self.width, self.height) {
            return self.clone();
        }
        let whole = Window {
            x: 0.0,
            y: 0.0,
            width: self.width as f32,
            height: self.height as f32,
        };
        self.part(whole, width, height, [0; 3])
    }

    /// The part of the picture under `window`, scaled to `width x height`; `outside` is the colour
    /// around the picture.
    pub(super) fn part(&self, window: Window, width: u32, height: u32, outside: [u8; 3]) -> Self {
        let (w, h) = (width as usize, height as usize);
        let columns = axis(window.x, window.width, w, self.width as usize);
        let rows = axis(window.y, window.height, h, self.height as usize);
        let outside = outside.map(f32::from);
        let stride = self.width as usize * 3;
        // Only the rows that are needed, scaled along x.
        let first = rows.iter().map(|r| r.start).min().unwrap_or(0);
        let last = rows.iter().map(|r| r.start + r.weights.len()).max();
        let mut wide = Vec::with_capacity((last.unwrap_or(0) - first) * w * 3);
        for y in first..last.unwrap_or(0) {
            let row = self.data[y * stride..(y + 1) * stride].as_chunks::<3>().0;
            for column in &columns {
                let mut sum = outside.map(|o| o * column.outside);
                for (pixel, weight) in row[column.start..].iter().zip(&column.weights) {
                    for (sum, &value) in sum.iter_mut().zip(pixel) {
                        *sum += weight * f32::from(value);
                    }
                }
                wide.extend(sum);
            }
        }
        let mut data = Vec::with_capacity(w * h * 3);
        let mut line = vec![0.0f32; w * 3];
        for row in &rows {
            for pixel in line.as_chunks_mut::<3>().0 {
                *pixel = outside.map(|o| o * row.outside);
            }
            for (k, weight) in row.weights.iter().enumerate() {
                let from = (row.start + k - first) * w * 3;
                for (sum, value) in line.iter_mut().zip(&wide[from..from + w * 3]) {
                    *sum += weight * value;
                }
            }
            data.extend(line.iter().map(|v| (v + 0.5) as u8));
        }
        Self {
            width,
            height,
            data,
        }
    }
}

/// Which samples make one output sample along one axis.
struct Taps {
    start: usize,
    weights: Vec<f32>,
    /// The share that lies outside of the picture.
    outside: f32,
}

/// Linear interpolation; when shrinking, over all samples an output sample covers. A window that is
/// the whole picture never looks outside.
fn axis(from: f32, length: f32, count: usize, size: usize) -> Vec<Taps> {
    let scale = length / count as f32;
    let reach = scale.max(1.0);
    let whole = from == 0.0 && length == size as f32;
    (0..count)
        .map(|i| {
            let center = from + (i as f32 + 0.5) * scale;
            let at = |k: i64| (1.0 - (k as f32 + 0.5 - center).abs() / reach).max(0.0);
            let first = (center - reach - 0.5).floor() as i64;
            let last = (center + reach + 0.5).ceil() as i64;
            let inside = |k: i64| k.clamp(0, size as i64);
            let (start, end) = (inside(first), inside(last));
            let total: f32 = (first..last).map(at).sum();
            let mut weights: Vec<f32> = (start..end).map(at).collect();
            let found: f32 = weights.iter().sum();
            let all = if whole { found } else { total };
            weights.iter_mut().for_each(|w| *w /= all);
            Taps {
                start: start as usize,
                weights,
                outside: 1.0 - found / all,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(width: u32, height: u32) -> RgbPicture {
        let pixels = (0..height).flat_map(|y| (0..width).map(move |x| [x as u8, y as u8, 7]));
        RgbPicture::new(width, height, pixels.flatten().collect()).unwrap()
    }

    #[test]
    fn a_buffer_of_another_size_is_refused() {
        assert!(RgbPicture::new(2, 2, vec![0; 11]).is_err());
        assert!(RgbPicture::new(0, 2, Vec::new()).is_err());
    }

    #[test]
    fn scaling_keeps_places_and_colours() {
        let picture = ramp(200, 100);
        assert_eq!(picture.scaled(200, 100), picture);
        for (w, h) in [(100, 50), (50, 50), (400, 300)] {
            let out = picture.scaled(w, h);
            assert_eq!((out.width(), out.height()), (w, h));
            for (i, p) in out.data().as_chunks::<3>().0.iter().enumerate() {
                let (x, y) = (i as u32 % w, i as u32 / w);
                // Away from the border, where the ramp ends.
                if x * 20 < w || x * 20 > 19 * w || y * 10 < h || y * 10 > 9 * h {
                    continue;
                }
                let want = [
                    (x as f32 + 0.5) * 200.0 / w as f32 - 0.5,
                    (y as f32 + 0.5) * 100.0 / h as f32 - 0.5,
                ];
                assert!(
                    (f32::from(p[0]) - want[0]).abs() <= 0.6,
                    "{w}x{h} at {x},{y}: {p:?}"
                );
                assert!(
                    (f32::from(p[1]) - want[1]).abs() <= 0.6,
                    "{w}x{h} at {x},{y}: {p:?}"
                );
                assert_eq!(p[2], 7);
            }
        }
    }

    #[test]
    fn a_part_that_reaches_out_is_padded() {
        let picture = ramp(40, 40);
        let window = Window {
            x: -20.0,
            y: 10.0,
            width: 40.0,
            height: 40.0,
        };
        let out = picture.part(window, 40, 40, [100, 101, 102]);
        let at = |x: usize, y: usize| out.data().as_chunks::<3>().0[y * 40 + x];
        assert_eq!(at(5, 5), [100, 101, 102], "left of the picture");
        assert_eq!(at(25, 5), [5, 15, 7]);
        assert_eq!(at(25, 35), [100, 101, 102], "below the picture");
        let away = Window { x: 500.0, ..window };
        let out = picture.part(away, 8, 8, [1, 2, 3]);
        assert!(
            out.data()
                .as_chunks::<3>()
                .0
                .iter()
                .all(|p| *p == [1, 2, 3])
        );
    }
}
