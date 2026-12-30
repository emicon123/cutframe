//! Which frames of a video make a good cover (F4.21, design `auto-enhance-cover.md` §3). Pure,
//! deterministic, no model of its own: [`look`] measures one frame (sharpness, faces, light,
//! colour), [`rate`] scores them, [`choose`] picks the best few that are apart in time.

use crate::{Face, TrackerOptions, VisionError};

/// Frames are measured per tile of this grid, so a sharp subject before a blurred background
/// counts as sharp.
const TILES: usize = 6;
/// The share of tiles less sharp than the one that speaks for a frame without a face.
const TILE_RANK: f32 = 0.85;
/// Below this share of its contrast in single-pixel detail a frame is blurred.
const MIN_DETAIL: f32 = 0.012;
/// Contrast (luma variance) that is noise, not a picture.
const NOISE: f32 = 12.0;
/// A frame less sharp than this part of the sharp frames of the video is blurred next to them.
const MIN_RELATIVE_SHARPNESS: f32 = 0.12;
/// A frame is black when this part of it is darker than [`BLACK`].
const BLACK_PART: f32 = 0.9;
const BLACK: f32 = 24.0;
/// A frame whose luma varies less than this (standard deviation) is empty.
const EMPTY: f32 = 5.0;
/// Colourfulness (Hasler and Süsstrunk) of a colourful picture.
const COLOURFUL: f32 = 60.0;
/// A face this tall, as a part of the frame, is as good as a taller one.
const BIG_FACE: f32 = 0.35;

/// What [`look`] saw in one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverLook {
    /// Fine detail (the variance of the luma's second differences, along the axis that has less
    /// of it): in the best face, else in the sharp tiles.
    pub sharpness: f32,
    /// How well the best face is shown, `0..=1`; `None` without a face.
    pub face: Option<f32>,
    /// Exposure and contrast, `0..=1`.
    pub light: f32,
    /// Colourfulness, `0..=1`.
    pub colour: f32,
    /// Not black, not empty and not blurred.
    pub usable: bool,
}

/// A rectangle of pixels, end exclusive.
#[derive(Clone, Copy)]
struct Area {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

/// Luma of one frame.
struct Luma {
    width: usize,
    data: Vec<f32>,
}

impl Luma {
    /// Fine detail and contrast (luma variance) inside `area`, whose pixels all have neighbours.
    /// The detail is that of the Laplacian, but per axis, and the smaller one counts: a moving
    /// camera or head blurs along its way only.
    fn detail(&self, area: Area) -> (f32, f32) {
        let (mut across, mut down) = (Moments::default(), Moments::default());
        let mut luma = Moments::default();
        for y in area.y0..area.y1 {
            for x in area.x0..area.x1 {
                let i = y * self.width + x;
                let twice = 2.0 * self.data[i];
                across.add(self.data[i - 1] + self.data[i + 1] - twice);
                down.add(self.data[i - self.width] + self.data[i + self.width] - twice);
                luma.add(self.data[i]);
            }
        }
        (
            2.0 * across.variance().min(down.variance()),
            luma.variance(),
        )
    }
}

#[derive(Default)]
struct Moments {
    n: f64,
    sum: f64,
    squares: f64,
}

impl Moments {
    fn add(&mut self, value: f32) {
        let value = f64::from(value);
        self.n += 1.0;
        self.sum += value;
        self.squares += value * value;
    }

    fn mean(&self) -> f32 {
        (self.sum / self.n.max(1.0)) as f32
    }

    fn variance(&self) -> f32 {
        let n = self.n.max(1.0);
        (self.squares / n - (self.sum / n).powi(2)).max(0.0) as f32
    }
}

/// Measures a packed RGB8 frame of `width x height` in which `faces` were found.
pub fn look(rgb: &[u8], width: u32, height: u32, faces: &[Face]) -> Result<CoverLook, VisionError> {
    let (w, h) = (width as usize, height as usize);
    if w < 3 * TILES || h < 3 * TILES || rgb.len() != w * h * 3 {
        return Err(VisionError::InvalidImage);
    }
    let pixels = rgb.as_chunks::<3>().0;
    let luma = Luma {
        width: w,
        data: pixels
            .iter()
            .map(|&[r, g, b]| 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b))
            .collect(),
    };

    let tiles: Vec<(f32, f32)> = (0..TILES * TILES)
        .map(|i| {
            let (tx, ty) = (i % TILES, i / TILES);
            luma.detail(Area {
                x0: (tx * w / TILES).max(1),
                y0: (ty * h / TILES).max(1),
                x1: ((tx + 1) * w / TILES).min(w - 1),
                y1: ((ty + 1) * h / TILES).min(h - 1),
            })
        })
        .collect();
    let best_face = faces
        .iter()
        .filter(|face| face.score >= TrackerOptions::default().min_score)
        .map(|face| (face, face_quality(face)))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let (sharpness, contrast) = best_face
        .and_then(|(face, _)| face_area(face, w, h))
        .map_or_else(
            || {
                let rank = |values: Vec<f32>| quantile(values, TILE_RANK);
                (
                    rank(tiles.iter().map(|t| t.0).collect()),
                    rank(tiles.iter().map(|t| t.1).collect()),
                )
            },
            |area| luma.detail(area),
        );

    let mut whole = Moments::default();
    for &l in &luma.data {
        whole.add(l);
    }
    let part = |test: &dyn Fn(f32) -> bool| {
        luma.data.iter().filter(|&&l| test(l)).count() as f32 / luma.data.len() as f32
    };
    let black = part(&|l| l < BLACK) >= BLACK_PART;
    let empty = whole.variance().sqrt() < EMPTY;
    let blurred = sharpness < MIN_DETAIL * (contrast + NOISE);
    Ok(CoverLook {
        sharpness,
        face: best_face.map(|(_, quality)| quality),
        light: light(&luma.data, part(&|l| l > 250.0)),
        colour: (colourfulness(pixels) / COLOURFUL).min(1.0),
        usable: !black && !empty && !blurred,
    })
}

/// `0..=1`: large, wholly inside the frame, near its middle or upper middle, and surely a face.
fn face_quality(face: &Face) -> f32 {
    let [left, top, right, bottom] = face.bounds();
    let size = (face.size.y / BIG_FACE).clamp(0.0, 1.0).sqrt();
    let inside = |from: f32, to: f32| {
        ((to.min(1.0) - from.max(0.0)) / (to - from).max(1e-6)).clamp(0.0, 1.0)
    };
    let whole = inside(left, right) * inside(top, bottom);
    let off_centre = (face.center.x - 0.5).abs() + 0.7 * (face.center.y - 0.42).abs();
    size * whole * whole * (1.0 - 0.5 * off_centre).clamp(0.0, 1.0) * (0.5 + 0.5 * face.score)
}

/// The pixels of `face`, `None` when it is too small to judge.
fn face_area(face: &Face, w: usize, h: usize) -> Option<Area> {
    let [left, top, right, bottom] = face.bounds();
    let pixel = |at: f32, n: usize| ((at * n as f32).max(1.0) as usize).min(n - 1);
    let area = Area {
        x0: pixel(left, w),
        y0: pixel(top, h),
        x1: pixel(right, w),
        y1: pixel(bottom, h),
    };
    (area.x1 >= area.x0 + 12 && area.y1 >= area.y0 + 12).then_some(area)
}

/// `0..=1`: mid-tones in the middle, a wide range, little burnt out (`white`: the part that is).
fn light(luma: &[f32], white: f32) -> f32 {
    let at = |q| quantile(luma.to_vec(), q) / 255.0;
    let median = at(0.5);
    let middle = if median < 0.45 {
        median / 0.45
    } else {
        1.0 - (median - 0.45) / 0.8
    };
    let range = ((at(0.95) - at(0.05)) / 0.7).min(1.0);
    middle.clamp(0.0, 1.0) * (0.4 + 0.6 * range) * (1.0 - 1.5 * white).max(0.0)
}

/// Hasler and Süsstrunk's measure of how colourful a picture looks (0 grey, about 60 colourful).
fn colourfulness(pixels: &[[u8; 3]]) -> f32 {
    let (mut rg, mut yb) = (Moments::default(), Moments::default());
    for p in pixels {
        let [r, g, b] = p.map(f32::from);
        rg.add(r - g);
        yb.add(0.5 * (r + g) - b);
    }
    (rg.variance() + yb.variance()).sqrt() + 0.3 * rg.mean().hypot(yb.mean())
}

fn quantile(mut values: Vec<f32>, q: f32) -> f32 {
    let Some(last) = values.len().checked_sub(1) else {
        return 0.0;
    };
    let rank = ((q * last as f32).round() as usize).min(last);
    *values.select_nth_unstable_by(rank, f32::total_cmp).1
}

/// How good each of `looks`, frames of one video, is as a picture: `0..=1`, comparable within one
/// call. `None` for a frame that is not usable, or blurred next to the sharp ones of the video.
pub fn rate(looks: &[CoverLook]) -> Vec<Option<f32>> {
    // Sharpness in a face and in a whole frame are different scales.
    let sharp = |with_face: bool| {
        let values = looks
            .iter()
            .filter(|l| l.usable && l.face.is_some() == with_face)
            .map(|l| l.sharpness)
            .collect();
        quantile(values, 0.9).max(1e-6)
    };
    let (sharp_face, sharp_frame) = (sharp(true), sharp(false));
    looks
        .iter()
        .map(|l| {
            let sharp = if l.face.is_some() {
                sharp_face
            } else {
                sharp_frame
            };
            let relative = (l.sharpness / sharp).min(1.0);
            (l.usable && relative >= MIN_RELATIVE_SHARPNESS).then(|| {
                0.4 * relative.sqrt()
                    + 0.35 * l.face.unwrap_or(0.0)
                    + 0.15 * l.light
                    + 0.1 * l.colour
            })
        })
        .collect()
}

/// The indices of the best `count` frames of `looks` (in the order of time), best first. Frames
/// without a [rating](rate) are never chosen, so there may be fewer. The chosen ones lie apart in time as
/// far as the good frames allow: a quarter of the frames at first, then less.
pub fn choose(looks: &[CoverLook], count: usize) -> Vec<usize> {
    let mut ranked: Vec<(usize, f32)> = rate(looks)
        .into_iter()
        .enumerate()
        .filter_map(|(i, rating)| Some((i, rating?)))
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));

    let mut chosen: Vec<usize> = Vec::new();
    let mut gap = looks.len().div_ceil(4).max(1);
    loop {
        for &(i, _) in &ranked {
            if chosen.len() >= count {
                break;
            }
            if chosen.iter().all(|&c| c.abs_diff(i) >= gap) {
                chosen.push(i);
            }
        }
        if chosen.len() >= count || gap == 1 {
            return chosen;
        }
        gap /= 2;
    }
}

#[cfg(test)]
mod tests {
    use app_core::Vec2;

    use super::*;

    const W: usize = 160;
    const H: usize = 120;

    fn picture(pixel: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        (0..W * H).flat_map(|i| pixel(i % W, i / W)).collect()
    }

    fn checks(cell: usize) -> impl Fn(usize, usize) -> [u8; 3] {
        move |x, y| {
            if (x / cell + y / cell).is_multiple_of(2) {
                [200, 150, 60]
            } else {
                [40, 70, 120]
            }
        }
    }

    fn see(rgb: &[u8]) -> CoverLook {
        look(rgb, W as u32, H as u32, &[]).unwrap()
    }

    fn face(x: f32, y: f32, size: f32) -> Face {
        Face {
            center: Vec2 { x, y },
            size: Vec2 { x: size, y: size },
            score: 0.9,
        }
    }

    #[test]
    fn black_empty_and_smooth_frames_are_not_usable() {
        assert!(see(&picture(checks(8))).usable);
        assert!(!see(&picture(|_, _| [0; 3])).usable, "black");
        assert!(!see(&picture(|_, _| [130, 90, 200])).usable, "one colour");
        // Only a small light in the dark.
        let lamp = picture(|x, y| if x < 20 && y < 20 { [255; 3] } else { [3; 3] });
        assert!(!see(&lamp).usable, "nearly black");
        // A wide gradient: contrast without any detail, as in a blurred frame.
        let smooth = picture(|x, _| [(x * 255 / W) as u8; 3]);
        assert!(!see(&smooth).usable, "blurred");
        // Every line smeared along its length, as by a fast pan.
        let panned = picture(|_, y| [(y * 7919 % 200) as u8 + 30; 3]);
        assert!(!see(&panned).usable, "blurred by motion");
    }

    #[test]
    fn a_large_whole_centred_face_is_better() {
        let best = face_quality(&face(0.5, 0.42, 0.4));
        for (worse, what) in [
            (face(0.5, 0.42, 0.08), "small"),
            (face(0.95, 0.42, 0.4), "cut off"),
            (face(0.25, 0.42, 0.4), "at the side"),
        ] {
            assert!(face_quality(&worse) < best, "{what}");
        }
    }

    #[test]
    fn a_wrong_buffer_is_refused() {
        assert!(look(&[0; 10], 160, 120, &[]).is_err());
        assert!(look(&[], 0, 0, &[]).is_err());
    }

    fn seen(sharpness: f32, face: Option<f32>) -> CoverLook {
        CoverLook {
            sharpness,
            face,
            light: 0.8,
            colour: 0.5,
            usable: true,
        }
    }

    #[test]
    fn a_sharp_face_comes_first_and_the_rest_are_apart() {
        let mut looks = vec![seen(100.0, Some(0.5)); 20];
        looks[7] = seen(300.0, Some(0.9));
        looks[8] = seen(290.0, Some(0.9));
        looks[3] = seen(900.0, None);
        looks[12].sharpness = 5.0;
        let chosen = choose(&looks, 3);
        assert_eq!(chosen[0], 7);
        assert_eq!(chosen.len(), 3);
        for (i, a) in chosen.iter().enumerate() {
            assert!(
                chosen[..i].iter().all(|b| a.abs_diff(*b) >= 5),
                "{chosen:?}"
            );
        }
        assert!(!chosen.contains(&12), "blurred next to the others");
    }

    #[test]
    fn a_rating_is_for_usable_frames_that_are_sharp_next_to_the_others() {
        let mut looks = vec![seen(100.0, None); 6];
        looks[1].usable = false;
        looks[2].sharpness = 5.0;
        looks[3] = seen(100.0, Some(0.8));
        let ratings = rate(&looks);
        assert_eq!((ratings[1], ratings[2]), (None, None));
        assert!(ratings[3] > ratings[0] && ratings[0] == ratings[4]);
        assert!(ratings.iter().flatten().all(|r| (0.0..=1.0).contains(r)));
        assert_eq!(rate(&[]), []);
    }

    #[test]
    fn unusable_frames_are_never_chosen_and_few_frames_give_few() {
        let bad = CoverLook {
            usable: false,
            ..seen(500.0, Some(1.0))
        };
        assert_eq!(choose(&[bad; 8], 3), [0usize; 0]);
        assert_eq!(choose(&[], 3), [0usize; 0]);
        let mut looks = [bad; 8];
        looks[4] = seen(100.0, None);
        looks[5] = seen(120.0, None);
        assert_eq!(choose(&looks, 3), [5, 4]);
    }
}
