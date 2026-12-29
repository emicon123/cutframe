//! The CPU half of the `adjust` package (F2.29-F2.32; design `effects.md`, task 0540 §A, §C).
//!
//! White balance, exposure and levels are written here exactly as `effects/adjust/shader.wgsl`
//! computes them, so auto adjust can solve for them and a golden test can use them as the oracle
//! of the GPU result. The constants are the contract between the two:
//!
//! - Working values are display-referred R'G'B' `0..=1` (render-graph §5.1). Linear light is
//!   `c^2.2` ([`to_linear`]), back with `c^(1/2.2)` ([`to_display`]).
//! - **White balance** (linear gains): `r *= 1 + 0.3 t`, `b *= 1 - 0.3 t`, `g *= 1 - 0.3 k` for
//!   `temperature` t and `tint` k (positive tint = magenta).
//! - **Exposure** (linear): `x 2^(2 e)`, so `exposure` ±1 is ±2 stops.
//! - **Levels** (display): white point `1 - 0.2 whites`, black point `-0.2 blacks`,
//!   `(c - black) / (white - black)`.
//! - **HSL and hue curves** (display, task 0760, design `curves-hsl.md` §5): [`hue`], [`hsl_at`]
//!   and [`shift_colour`].
//!
//! - **Contrast** (S-curve), **brightness** (mid-tone gamma) and **vibrance** (display, in this
//!   order after levels): [`grade`].
//!
//! [`auto`] analyses a few small frames of a clip (design `auto-enhance-cover.md` §2, task 0950).

use std::collections::BTreeMap;

/// Gain per unit of `temperature` / `tint`.
pub const WHITE_BALANCE_GAIN: f32 = 0.3;
/// Stops per unit of `exposure`.
pub const EXPOSURE_STOPS: f32 = 2.0;
/// White / black point shift per unit of `whites` / `blacks`.
pub const LEVELS_RANGE: f32 = 0.2;
/// The power of the working transfer (an sRGB-like 2.2 gamma).
pub const GAMMA: f32 = 2.2;

/// The median display luma auto adjust aims for.
pub const AUTO_MEDIAN_LUMA: f32 = 0.42;
/// Largest |temperature| and |tint| auto adjust sets.
pub const AUTO_WHITE_BALANCE_LIMIT: f32 = 0.3;
/// Largest exposure auto adjust adds (one stop).
pub const AUTO_EXPOSURE_LIMIT: f32 = 0.5;
/// Largest exposure auto adjust takes away (half a stop): snow and white rooms are meant to be
/// bright.
pub const AUTO_DARKEN_LIMIT: f32 = 0.25;
/// Largest |blacks| and |whites| auto adjust sets.
pub const AUTO_LEVELS_LIMIT: f32 = 0.8;
/// The share of pixels clipped at each end by auto levels.
pub const AUTO_LEVELS_PERCENTILE: f32 = 0.005;
/// Largest contrast auto adjust sets.
pub const AUTO_CONTRAST_LIMIT: f32 = 0.25;
/// Largest brightness (mid-tone lift) auto adjust sets.
pub const AUTO_BRIGHTNESS_LIMIT: f32 = 0.4;
/// Largest vibrance auto adjust sets.
pub const AUTO_VIBRANCE_LIMIT: f32 = 0.25;
/// Largest vibrance on a clip with faces: skin gets colourful quickly.
pub const AUTO_VIBRANCE_LIMIT_FACES: f32 = 0.12;
/// The parameters [`auto`] sets.
pub const AUTO_PARAMS: [&str; 8] = [
    "temperature",
    "tint",
    "exposure",
    "blacks",
    "whites",
    "contrast",
    "brightness",
    "vibrance",
];

/// How much of a measured colour cast is taken out: some of it is the light of the scene.
const AUTO_WHITE_BALANCE_STRENGTH: f32 = 0.85;
/// How far a dark clip is lifted in all, in units of `exposure`: what exposure may not do is left
/// to brightness.
const AUTO_LIFT_LIMIT: f32 = 0.7;
/// How much of the way to [`AUTO_MEDIAN_LUMA`] a dark or a bright clip goes, so an evening stays
/// an evening.
const AUTO_BRIGHTEN_STRENGTH: f32 = 0.75;
const AUTO_DARKEN_STRENGTH: f32 = 0.5;
/// Pixels more saturated than this say nothing about the colour of the light.
const NEUTRAL_SATURATION: f32 = 0.5;
/// The mean neutral weight from which the measured cast is trusted fully.
const NEUTRAL_TRUST: f32 = 0.15;
/// More exposure keeps the 99th percentile of the brightest channel below this.
const HIGHLIGHT_CEILING: f32 = 0.97;
/// The luma range between the 10th and 90th percentile below which contrast is added.
const FULL_SPREAD: f32 = 0.5;
/// The mean chroma below which vibrance is added.
const FULL_CHROMA: f32 = 0.22;
/// A frame whose 95th luma percentile is below this is a fade or a covered lens: not measured
/// unless every frame is like that.
const DARK_FRAME: f32 = 0.06;

/// Display value to linear light.
pub fn to_linear(c: f32) -> f32 {
    c.max(0.0).powf(GAMMA)
}

/// Linear light to a display value.
pub fn to_display(c: f32) -> f32 {
    c.max(0.0).powf(1.0 / GAMMA)
}

/// Rec.709 luma weights (on R'G'B' for display luma, on RGB for linear luminance).
pub fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The linear gains of white balance `temperature`, `tint`.
pub fn white_balance_gains(temperature: f32, tint: f32) -> [f32; 3] {
    [
        1.0 + WHITE_BALANCE_GAIN * temperature,
        1.0 - WHITE_BALANCE_GAIN * tint,
        1.0 - WHITE_BALANCE_GAIN * temperature,
    ]
}

/// White balance, exposure and levels of one display colour, in the shader's order.
pub fn basic(
    rgb: [f32; 3],
    temperature: f32,
    tint: f32,
    exposure: f32,
    whites: f32,
    blacks: f32,
) -> [f32; 3] {
    let gains = white_balance_gains(temperature, tint);
    let exposure = 2f32.powf(EXPOSURE_STOPS * exposure);
    let white = 1.0 - LEVELS_RANGE * whites;
    let black = -LEVELS_RANGE * blacks;
    let mut out = [0.0; 3];
    for i in 0..3 {
        let display = to_display(to_linear(rgb[i]) * gains[i] * exposure);
        out[i] = ((display - black) / (white - black)).clamp(0.0, 1.0);
    }
    out
}

/// [`basic`], then contrast, brightness and vibrance of one display colour, in the shader's order,
/// with the values `values` holds (0 when absent). Other parameters are not evaluated.
pub fn grade(rgb: [f32; 3], values: &BTreeMap<String, f32>) -> [f32; 3] {
    let get = |key: &str| values.get(key).copied().unwrap_or(0.0);
    let rgb = basic(
        rgb,
        get("temperature"),
        get("tint"),
        get("exposure"),
        get("whites"),
        get("blacks"),
    )
    .map(|c| with_brightness(with_contrast(c, get("contrast")), get("brightness")));
    with_vibrance(rgb, get("vibrance"))
}

/// An S-curve around 0.5 (+) or towards flat grey (-).
fn with_contrast(c: f32, contrast: f32) -> f32 {
    let target = if contrast > 0.0 {
        c * c * (3.0 - 2.0 * c)
    } else {
        0.5
    };
    c + (target - c) * contrast.abs()
}

/// A mid-tone gamma; 0 and 1 stay where they are.
fn with_brightness(c: f32, brightness: f32) -> f32 {
    if brightness == 0.0 {
        return c;
    }
    c.max(1e-6).powf(2f32.powf(-brightness))
}

/// Saturation weighted towards dull pixels.
fn with_vibrance(rgb: [f32; 3], vibrance: f32) -> [f32; 3] {
    let l = luma(rgb);
    let amount = 1.0 + vibrance * (1.0 - chroma(rgb).clamp(0.0, 1.0));
    rgb.map(|c| (l + (c - l) * amount).clamp(0.0, 1.0))
}

fn chroma([r, g, b]: [f32; 3]) -> f32 {
    r.max(g).max(b) - r.min(g).min(b)
}

/// The hue bands of the HSL sliders, in the order of the hue circle: the name in a parameter id
/// (`hsl<Band>Hue`, `hsl<Band>Sat`, `hsl<Band>Lum`) and the centre in degrees.
pub const HSL_BANDS: [(&str, f32); 8] = [
    ("Red", 0.0),
    ("Orange", 30.0),
    ("Yellow", 60.0),
    ("Green", 120.0),
    ("Aqua", 180.0),
    ("Blue", 240.0),
    ("Purple", 270.0),
    ("Magenta", 300.0),
];
/// Turns of the hue circle per unit of a band's hue slider (30 degrees).
pub const HSL_HUE_RANGE: f32 = 1.0 / 12.0;
/// Turns of the hue circle at the top of the hue-vs-hue curve (60 degrees).
pub const CURVE_HUE_RANGE: f32 = 1.0 / 6.0;
/// Lightness change per unit of lightness slider or curve, as a share of the pixel's chroma, so
/// greys stay as they are.
pub const LIGHTNESS_RANGE: f32 = 0.5;

/// The hue of an R'G'B' colour in turns (0 = red, 1/3 = green), 0 for greys.
pub fn hue([r, g, b]: [f32; 3]) -> f32 {
    let max = r.max(g).max(b);
    let chroma = max - r.min(g).min(b);
    if chroma <= 0.0 {
        return 0.0;
    }
    let sixths = if max == r {
        (g - b) / chroma
    } else if max == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    (sixths / 6.0).rem_euclid(1.0)
}

/// The HSL values (hue, saturation, lightness) at `hue`: a smooth blend of the two nearest bands,
/// so the weights always add up to 1.
pub fn hsl_at(bands: &[[f32; 3]; 8], hue: f32) -> [f32; 3] {
    let degrees = hue * 360.0;
    let i = HSL_BANDS
        .iter()
        .rposition(|(_, centre)| *centre <= degrees)
        .unwrap_or(0);
    let start = HSL_BANDS[i].1;
    let end = HSL_BANDS.get(i + 1).map_or(360.0, |(_, centre)| *centre);
    let t = ((degrees - start) / (end - start)).clamp(0.0, 1.0);
    let w = t * t * (3.0 - 2.0 * t);
    let (a, b) = (bands[i], bands[(i + 1) % 8]);
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * w)
}

/// One display colour with its hue turned by `turn` turns, its saturation multiplied by
/// `saturation` and its lightness changed by `lightness`: the last step of the HSL sliders and the
/// hue curves. Turning the hue keeps the luma.
pub fn shift_colour(rgb: [f32; 3], turn: f32, saturation: f32, lightness: f32) -> [f32; 3] {
    let max = rgb[0].max(rgb[1]).max(rgb[2]);
    let min = rgb[0].min(rgb[1]).min(rgb[2]);
    let target = luma(rgb);
    // The pure hue scaled back to the colour's own chroma and floor.
    let h = (hue(rgb) + turn).rem_euclid(1.0) * 6.0;
    let turned = [
        (h - 3.0).abs() - 1.0,
        2.0 - (h - 2.0).abs(),
        2.0 - (h - 4.0).abs(),
    ]
    .map(|c| min + (max - min) * c.clamp(0.0, 1.0));
    let own = luma(turned);
    let lift = lightness * LIGHTNESS_RANGE * (max - min);
    turned.map(|c| (target + (c - own) * saturation + lift).clamp(0.0, 1.0))
}

/// One frame [`auto`] measures: RGBA8, `width` x `height`, straight alpha, rows top to bottom.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AutoFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Faces as left, top, right, bottom in fractions of the frame. Their skin is not taken for a
    /// colour cast.
    pub faces: Vec<[f32; 4]>,
}

/// A pixel [`auto`] measures: display colour, and whether it belongs to a face.
#[derive(Clone, Copy)]
struct Sample {
    rgb: [f32; 3],
    face: bool,
}

impl AutoFrame {
    fn samples(&self) -> Vec<Sample> {
        let width = self.width.max(1) as usize;
        let count = (width * self.height as usize).min(self.rgba.len() / 4);
        self.rgba[..count * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, p)| p[3] > 0)
            .map(|(i, p)| {
                let x = ((i % width) as f32 + 0.5) / width as f32;
                let y = ((i / width) as f32 + 0.5) / self.height as f32;
                Sample {
                    rgb: [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0),
                    face: self
                        .faces
                        .iter()
                        .any(|&[l, t, r, b]| (l..r).contains(&x) && (t..b).contains(&y)),
                }
            })
            .collect()
    }
}

/// Auto adjust (design `auto-enhance-cover.md` §2) of frames spread over one clip, measured
/// together so the result suits the whole clip: the [`AUTO_PARAMS`] that
///
/// 1. take most of the colour cast out of the near-neutral mid-tones outside faces
///    (±[`AUTO_WHITE_BALANCE_LIMIT`]; little when hardly anything is near-neutral);
/// 2. move the median display luma towards [`AUTO_MEDIAN_LUMA`]
///    (-[`AUTO_DARKEN_LIMIT`]..=[`AUTO_EXPOSURE_LIMIT`]) without pushing highlights to white;
/// 3. stretch the levels to black and white (±[`AUTO_LEVELS_LIMIT`]);
/// 4. add contrast to a flat picture;
/// 5. lift the mid-tones, ends fixed, where exposure could not do enough;
/// 6. add vibrance to a dull picture (never to a black-and-white one).
///
/// Transparent pixels are ignored; without a pixel every value is 0.
pub fn auto(frames: &[AutoFrame]) -> BTreeMap<String, f32> {
    let mut values: BTreeMap<String, f32> =
        AUTO_PARAMS.iter().map(|k| ((*k).to_owned(), 0.0)).collect();
    let (dark, lit): (Vec<_>, Vec<_>) = frames
        .iter()
        .map(AutoFrame::samples)
        .filter(|samples| !samples.is_empty())
        .partition(|samples| {
            percentile(samples.iter().map(|s| luma(s.rgb)).collect(), 0.95) < DARK_FRAME
        });
    let samples = if lit.is_empty() { dark } else { lit }.concat();
    if samples.is_empty() {
        return values;
    }
    let mut set = |key: &str, value: f32| {
        // `+ 0.0` turns -0 into 0.
        let value = (value * 1000.0).round() / 1000.0 + 0.0;
        values.insert(key.to_owned(), value);
        value
    };

    // 1. White balance.
    let (temperature, tint) = cast(&samples);
    let temperature = set("temperature", temperature);
    let tint = set("tint", tint);
    let balanced: Vec<[f32; 3]> = samples
        .iter()
        .map(|s| basic(s.rgb, temperature, tint, 0.0, 0.0, 0.0))
        .collect();
    let lumas = |pixels: &[[f32; 3]]| pixels.iter().map(|&p| luma(p)).collect::<Vec<_>>();
    let brightest = |pixels: &[[f32; 3]]| pixels.iter().map(|p| p[0].max(p[1]).max(p[2])).collect();

    // 2. Exposure. Display x 2^(2 e / 2.2) = target  =>  e = 2.2 / 2 x log2(target / median).
    let exposure_to = |from: f32, to: f32| GAMMA / EXPOSURE_STOPS * (to / from.max(1e-4)).log2();
    let median = percentile(lumas(&balanced), 0.5);
    let missing = exposure_to(median, AUTO_MEDIAN_LUMA);
    let wanted = if missing > 0.0 {
        (AUTO_BRIGHTEN_STRENGTH * missing).min(AUTO_LIFT_LIMIT)
    } else {
        (AUTO_DARKEN_STRENGTH * missing).max(-AUTO_DARKEN_LIMIT)
    };
    let room = exposure_to(percentile(brightest(&balanced), 0.99), HIGHLIGHT_CEILING).max(0.0);
    let exposure = set("exposure", wanted.min(room).min(AUTO_EXPOSURE_LIMIT));
    let goal = median * 2f32.powf(EXPOSURE_STOPS * wanted / GAMMA);

    // 3. Levels: black by luma, white by the brightest channel, so no channel clips.
    let exposed: Vec<[f32; 3]> = samples
        .iter()
        .map(|s| basic(s.rgb, temperature, tint, exposure, 0.0, 0.0))
        .collect();
    let low = percentile(lumas(&exposed), AUTO_LEVELS_PERCENTILE);
    let high = percentile(brightest(&exposed), 1.0 - AUTO_LEVELS_PERCENTILE);
    // A single colour has no range to stretch.
    let flat = high - low < 0.02;
    if flat {
        return values;
    }
    let blacks = set(
        "blacks",
        (-low / LEVELS_RANGE).clamp(-AUTO_LEVELS_LIMIT, 0.0),
    );
    let whites = set(
        "whites",
        ((1.0 - high) / LEVELS_RANGE).clamp(0.0, AUTO_LEVELS_LIMIT),
    );

    // 4. Contrast.
    let mut graded: Vec<[f32; 3]> = samples
        .iter()
        .map(|s| basic(s.rgb, temperature, tint, exposure, whites, blacks))
        .collect();
    let levelled = lumas(&graded);
    let spread = percentile(levelled.clone(), 0.9) - percentile(levelled, 0.1);
    let contrast = set(
        "contrast",
        (0.8 * (FULL_SPREAD - spread)).clamp(0.0, AUTO_CONTRAST_LIMIT),
    );
    for p in &mut graded {
        *p = p.map(|c| with_contrast(c, contrast));
    }

    // 5. Brightness: median^(2^-b) = goal  =>  b = -log2(ln goal / ln median).
    let median = percentile(lumas(&graded), 0.5);
    let brightness = if median > 1e-3 && goal < 1.0 && goal > median {
        -(goal.ln() / median.ln()).log2()
    } else {
        0.0
    };
    let brightness = set("brightness", brightness.clamp(0.0, AUTO_BRIGHTNESS_LIMIT));

    // 6. Vibrance, from the mid-tones: noise in the dark is not colour.
    let chromas: Vec<f32> = graded
        .iter()
        .map(|p| p.map(|c| with_brightness(c, brightness)))
        .filter(|&p| (0.1..=0.95).contains(&luma(p)))
        .map(chroma)
        .collect();
    let mean = chromas.iter().sum::<f32>() / chromas.len().max(1) as f32;
    let limit = if samples.iter().any(|s| s.face) {
        AUTO_VIBRANCE_LIMIT_FACES
    } else {
        AUTO_VIBRANCE_LIMIT
    };
    // A black-and-white picture stays one.
    if mean > 0.015 {
        set("vibrance", (1.5 * (FULL_CHROMA - mean)).clamp(0.0, limit));
    }
    values
}

/// The `temperature` and `tint` that take the colour cast out of `samples`: a grey world over the
/// mid-tones outside faces, each pixel weighted by how neutral it is once corrected (three
/// rounds, so a cast does not hide the greys).
fn cast(samples: &[Sample]) -> (f32, f32) {
    let linear: Vec<[f32; 3]> = samples
        .iter()
        .filter(|s| !s.face)
        .map(|s| s.rgb)
        .filter(|&p| (0.12..=0.92).contains(&luma(p)) && p.iter().all(|&c| c < 0.98))
        .map(|p| p.map(to_linear))
        .collect();
    let (mut temperature, mut tint, mut trust) = (0.0f32, 0.0f32, 0.0f32);
    for _ in 0..3 {
        let gains = white_balance_gains(temperature, tint);
        let mut sum = [0.0f64; 3];
        let mut weights = 0.0f64;
        for p in &linear {
            let shown: [f32; 3] = std::array::from_fn(|i| to_display(p[i] * gains[i]));
            let max = shown[0].max(shown[1]).max(shown[2]);
            let saturation = chroma(shown) / max.max(1e-6);
            let weight = f64::from((1.0 - saturation / NEUTRAL_SATURATION).max(0.0).powi(2));
            for i in 0..3 {
                sum[i] += weight * f64::from(p[i]);
            }
            weights += weight;
        }
        if weights <= 0.0 {
            return (0.0, 0.0);
        }
        // Few such pixels, or few mid-tones at all: a weak hint.
        trust = (weights as f32 / samples.len() as f32 / NEUTRAL_TRUST).min(1.0);
        let [r, g, b] = sum.map(|s| (s / weights) as f32);
        temperature = ((b - r) / (WHITE_BALANCE_GAIN * (r + b))).clamp(-1.0, 1.0);
        let target = r * (1.0 + WHITE_BALANCE_GAIN * temperature);
        tint = ((1.0 - target / g) / WHITE_BALANCE_GAIN).clamp(-1.0, 1.0);
    }
    [temperature, tint]
        .map(|v| {
            (AUTO_WHITE_BALANCE_STRENGTH * trust * v)
                .clamp(-AUTO_WHITE_BALANCE_LIMIT, AUTO_WHITE_BALANCE_LIMIT)
        })
        .into()
}

/// The `q` quantile (nearest rank) of `values`.
fn percentile(mut values: Vec<f32>, q: f32) -> f32 {
    let Some(last) = values.len().checked_sub(1) else {
        return 0.0;
    };
    let rank = ((q.clamp(0.0, 1.0) * last as f32).round() as usize).min(last);
    *values.select_nth_unstable_by(rank, f32::total_cmp).1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `w` x `h` frame whose pixel `i` (row-major) is `color(i)`, display values.
    fn frame(w: u32, h: u32, color: impl Fn(usize) -> [f32; 3]) -> AutoFrame {
        AutoFrame {
            width: w,
            height: h,
            rgba: (0..(w * h) as usize)
                .flat_map(|i| {
                    let [r, g, b] = color(i).map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
                    [r, g, b, 255]
                })
                .collect(),
            faces: Vec::new(),
        }
    }

    /// A neutral frame from `low` to `high` whose median display luma is about `median`.
    fn neutral_ramp(low: f32, median: f32, high: f32) -> AutoFrame {
        frame(256, 64, |i| {
            let s = i as f32 / (256.0 * 64.0 - 1.0);
            let v = if s < 0.5 {
                low + s * 2.0 * (median - low)
            } else {
                median + (s - 0.5) * 2.0 * (high - median)
            };
            [v; 3]
        })
    }

    fn get(values: &BTreeMap<String, f32>, key: &str) -> f32 {
        values[key]
    }

    /// `frame` graded with `values`: its luma percentiles at `q`.
    fn graded_luma(frame: &AutoFrame, values: &BTreeMap<String, f32>, q: f32) -> f32 {
        percentile(
            frame
                .samples()
                .iter()
                .map(|s| luma(grade(s.rgb, values)))
                .collect(),
            q,
        )
    }

    #[test]
    fn a_well_exposed_neutral_frame_needs_nothing() {
        let values = auto(&[neutral_ramp(0.0, AUTO_MEDIAN_LUMA, 1.0)]);
        for (key, value) in &values {
            assert!(value.abs() < 0.05, "{key} = {value}");
        }
        assert_eq!(values.len(), AUTO_PARAMS.len());
    }

    #[test]
    fn a_dark_clip_gets_brighter_without_clipping() {
        let dark = neutral_ramp(0.02, 0.15, 0.6);
        let values = auto(std::slice::from_ref(&dark));
        assert!(get(&values, "exposure") > 0.2, "{values:?}");
        assert!(graded_luma(&dark, &values, 0.5) > 0.22, "{values:?}");
        assert!(graded_luma(&dark, &values, 0.98) < 0.995, "{values:?}");
    }

    #[test]
    fn highlights_that_are_white_already_stay_and_the_mid_tones_are_lifted_instead() {
        let backlit = neutral_ramp(0.0, 0.2, 1.0);
        let values = auto(std::slice::from_ref(&backlit));
        assert_eq!(get(&values, "exposure"), 0.0, "{values:?}");
        assert!(get(&values, "brightness") > 0.2, "{values:?}");
        assert!(graded_luma(&backlit, &values, 0.5) > 0.27);
        assert!(graded_luma(&backlit, &values, 0.95) < 0.98);
    }

    #[test]
    fn a_flat_clip_gets_its_range_back() {
        let flat = neutral_ramp(0.3, 0.45, 0.62);
        let values = auto(std::slice::from_ref(&flat));
        assert!(get(&values, "contrast") > 0.05, "{values:?}");
        let range = |values| graded_luma(&flat, values, 0.95) - graded_luma(&flat, values, 0.05);
        assert!(range(&values) > 1.4 * range(&BTreeMap::new()), "{values:?}");
    }

    #[test]
    fn a_bright_scene_stays_bright() {
        let snow = neutral_ramp(0.2, 0.85, 1.0);
        let values = auto(std::slice::from_ref(&snow));
        assert!(get(&values, "exposure") >= -AUTO_DARKEN_LIMIT);
        assert!(graded_luma(&snow, &values, 0.5) > 0.6, "{values:?}");
    }

    #[test]
    fn a_blue_cast_warms_and_a_green_cast_adds_magenta() {
        let ramp = |tint: [f32; 3]| {
            frame(128, 32, move |i| {
                let v = 0.3 + 0.5 * (i % 128) as f32 / 127.0;
                tint.map(|c| v * c)
            })
        };
        let blue = auto(&[ramp([0.85, 0.95, 1.1])]);
        assert!(get(&blue, "temperature") > 0.05, "{blue:?}");
        let green = auto(&[ramp([0.95, 1.12, 0.95])]);
        assert!(get(&green, "tint") > 0.05, "{green:?}");
        assert!(get(&green, "temperature").abs() < 0.05, "{green:?}");
    }

    /// A grey room with a face in its middle; `skin` fills the face.
    fn portrait(skin: [f32; 3], light: f32) -> AutoFrame {
        let mut portrait = frame(100, 100, |i| {
            let (x, y) = (i % 100, i / 100);
            if (30..70).contains(&x) && (20..80).contains(&y) {
                skin.map(|c| c * light)
            } else {
                [(0.1 + 0.8 * x as f32 / 99.0) * light; 3]
            }
        });
        portrait.faces = vec![[0.3, 0.2, 0.7, 0.8]];
        portrait
    }

    #[test]
    fn skin_keeps_its_hue_and_is_not_taken_for_a_cast() {
        for skin in [[0.85, 0.65, 0.55], [0.6, 0.42, 0.33], [0.36, 0.24, 0.18]] {
            for light in [1.0, 0.45] {
                let picture = portrait(skin, light);
                let values = auto(std::slice::from_ref(&picture));
                assert!(get(&values, "temperature").abs() < 0.02, "{values:?}");
                assert!(get(&values, "tint").abs() < 0.02, "{values:?}");
                let before = skin.map(|c| c * light);
                let after = grade(before, &values);
                let turn = (hue(after) - hue(before)).abs() * 360.0;
                assert!(turn < 6.0, "{skin:?} x {light}: {turn} degrees, {values:?}");
                let saturation = |p: [f32; 3]| chroma(p) / p[0].max(p[1]).max(p[2]);
                assert!(
                    saturation(after) < 1.45 * saturation(before),
                    "{skin:?} x {light}: {after:?}"
                );
            }
        }
    }

    #[test]
    fn a_picture_with_hardly_a_grey_keeps_its_colours() {
        let meadow = frame(64, 64, |i| {
            let v = 0.3 + 0.5 * (i % 64) as f32 / 63.0;
            [0.45 * v, v, 0.25 * v]
        });
        let values = auto(&[meadow]);
        assert!(get(&values, "temperature").abs() < 0.05, "{values:?}");
        assert!(get(&values, "tint").abs() < 0.05, "{values:?}");
    }

    #[test]
    fn dull_colours_get_vibrance_and_black_and_white_does_not() {
        let dull = frame(64, 64, |i| {
            let v = i as f32 / 4095.0;
            if (i / 8) % 2 == 0 {
                [v + 0.04, v, v - 0.04]
            } else {
                [v - 0.04, v, v + 0.04]
            }
        });
        assert!(get(&auto(&[dull]), "vibrance") > 0.05);
        assert_eq!(get(&auto(&[neutral_ramp(0.0, 0.4, 1.0)]), "vibrance"), 0.0);
    }

    #[test]
    fn a_fade_to_black_does_not_count() {
        let normal = neutral_ramp(0.0, 0.3, 0.9);
        let black = frame(256, 64, |_| [0.0; 3]);
        assert_eq!(
            auto(&[black.clone(), normal.clone(), black]),
            auto(&[normal])
        );
    }

    #[test]
    fn the_clamps_hold() {
        // Pitch black: exposure at its limit, nothing else to measure.
        let black = auto(&[frame(16, 16, |_| [0.0; 3])]);
        assert_eq!(get(&black, "exposure"), AUTO_EXPOSURE_LIMIT);
        assert!(black.iter().all(|(k, v)| k == "exposure" || *v == 0.0));
        // An extreme cast, a flat grey and two hard halves: every value within its range.
        let red = frame(16, 16, |_| [0.98, 0.3, 0.04]);
        let grey = frame(16, 16, |_| [0.5; 3]);
        let halves = frame(16, 16, |i| [(i % 2) as f32; 3]);
        for values in [red, grey, halves].map(|f| auto(&[f])) {
            assert!(get(&values, "temperature").abs() <= AUTO_WHITE_BALANCE_LIMIT);
            assert!(get(&values, "tint").abs() <= AUTO_WHITE_BALANCE_LIMIT);
            assert!((-AUTO_DARKEN_LIMIT..=AUTO_EXPOSURE_LIMIT).contains(&get(&values, "exposure")));
            assert!((-AUTO_LEVELS_LIMIT..=0.0).contains(&get(&values, "blacks")));
            assert!((0.0..=AUTO_LEVELS_LIMIT).contains(&get(&values, "whites")));
            assert!((0.0..=AUTO_CONTRAST_LIMIT).contains(&get(&values, "contrast")));
            assert!((0.0..=AUTO_BRIGHTNESS_LIMIT).contains(&get(&values, "brightness")));
            assert!((0.0..=AUTO_VIBRANCE_LIMIT).contains(&get(&values, "vibrance")));
        }
        assert!(auto(&[]).values().all(|v| *v == 0.0));
        assert!(auto(&[AutoFrame::default()]).values().all(|v| *v == 0.0));
    }

    #[test]
    fn the_basic_formulas_are_neutral_at_zero_and_follow_the_contract() {
        let grey = [0.5, 0.25, 0.75];
        let same = basic(grey, 0.0, 0.0, 0.0, 0.0, 0.0);
        for i in 0..3 {
            assert!((same[i] - grey[i]).abs() < 1e-5);
        }
        // +1 exposure is two stops: linear x4.
        let up = basic([0.25, 0.25, 0.25], 0.0, 0.0, 0.5, 0.0, 0.0);
        let expected = to_display(to_linear(0.25) * 2.0);
        assert!((up[0] - expected).abs() < 1e-5);
        // Whites +1 maps 0.8 to white; blacks +1 lifts black to 0.2 / 1.2.
        assert!((basic([0.8; 3], 0.0, 0.0, 0.0, 1.0, 0.0)[0] - 1.0).abs() < 1e-5);
        assert!((basic([0.0; 3], 0.0, 0.0, 0.0, 0.0, 1.0)[0] - 0.2 / 1.2).abs() < 1e-5);
        // Warm: more red, less blue.
        let warm = basic([0.5; 3], 0.5, 0.0, 0.0, 0.0, 0.0);
        assert!(warm[0] > 0.5 && warm[2] < 0.5 && (warm[1] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn hue_and_a_neutral_shift() {
        assert_eq!(hue([0.5; 3]), 0.0);
        for (rgb, turns) in [
            ([1.0, 0.0, 0.0], 0.0),
            ([1.0, 1.0, 0.0], 1.0 / 6.0),
            ([0.0, 0.5, 0.0], 1.0 / 3.0),
            ([0.2, 0.2, 0.9], 2.0 / 3.0),
            ([1.0, 0.0, 1.0], 5.0 / 6.0),
        ] {
            assert!((hue(rgb) - turns).abs() < 1e-6, "{rgb:?}");
        }
        for rgb in [
            [0.9, 0.2, 0.1],
            [0.3, 0.31, 0.8],
            [0.4; 3],
            [0.0, 0.7, 0.65],
        ] {
            let same = shift_colour(rgb, 0.0, 1.0, 0.0);
            assert!((0..3).all(|i| (same[i] - rgb[i]).abs() < 1e-6), "{rgb:?}");
        }
    }

    #[test]
    fn a_shift_keeps_luma_and_leaves_greys_alone() {
        let rgb = [0.6, 0.35, 0.3];
        let turned = shift_colour(rgb, 1.0 / 3.0, 1.0, 0.0);
        assert!((luma(turned) - luma(rgb)).abs() < 1e-5);
        assert!((hue(turned) - hue(rgb) - 1.0 / 3.0).abs() < 1e-4);
        assert!(luma(shift_colour(rgb, 0.0, 1.0, 1.0)) > luma(rgb));
        let grey = shift_colour([0.4; 3], 0.2, 2.0, 1.0);
        assert!(grey.iter().all(|c| (c - 0.4).abs() < 1e-6));
        let drained = shift_colour(rgb, 0.0, 0.0, 0.0);
        assert!(drained.iter().all(|c| (c - luma(rgb)).abs() < 1e-6));
    }

    #[test]
    fn a_band_has_its_full_weight_at_its_centre_only() {
        for (i, (name, centre)) in HSL_BANDS.iter().enumerate() {
            let mut bands = [[0.0; 3]; 8];
            bands[i] = [1.0, 0.5, -1.0];
            assert_eq!(hsl_at(&bands, centre / 360.0), [1.0, 0.5, -1.0], "{name}");
            let next = HSL_BANDS[(i + 1) % 8].1 / 360.0;
            assert_eq!(hsl_at(&bands, next), [0.0; 3], "{name}");
        }
        let all = [[0.3, -0.2, 0.1]; 8];
        for step in 0..100 {
            let at = hsl_at(&all, step as f32 / 100.0);
            assert!((at[0] - 0.3).abs() < 1e-6 && (at[1] + 0.2).abs() < 1e-6);
        }
    }
}
