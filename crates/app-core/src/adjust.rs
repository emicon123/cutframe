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
//!
//! [`auto`] analyses one small frame of a clip (task 0540 §C).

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
pub const AUTO_WHITE_BALANCE_LIMIT: f32 = 0.6;
/// Largest |exposure| auto adjust sets (one stop).
pub const AUTO_EXPOSURE_LIMIT: f32 = 0.5;
/// Largest |blacks| and |whites| auto adjust sets.
pub const AUTO_LEVELS_LIMIT: f32 = 0.6;
/// The share of pixels clipped at each end by auto levels.
pub const AUTO_LEVELS_PERCENTILE: f32 = 0.005;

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

/// Auto adjust (task 0540 §C) of one RGBA8 frame (`width` x `height`, straight alpha, rows top
/// to bottom): the `temperature`, `tint`, `exposure`, `blacks` and `whites` that
///
/// 1. balance the grey world of the mid-tone pixels (linear luminance 0.15..=0.85): red and blue
///    meet, green meets them (each clamped to ±[`AUTO_WHITE_BALANCE_LIMIT`]);
/// 2. put the median display luma at [`AUTO_MEDIAN_LUMA`] (±[`AUTO_EXPOSURE_LIMIT`]);
/// 3. map the 0.5 % / 99.5 % display luma percentiles of the corrected picture to 0 / 1
///    (`blacks` -0.6..=0, `whites` 0..=0.6).
///
/// Transparent pixels are ignored; an empty frame gives zeros.
pub fn auto(rgba: &[u8], width: u32, height: u32) -> BTreeMap<String, f32> {
    let count = (width as usize * height as usize).min(rgba.len() / 4);
    let pixels: Vec<[f32; 3]> = rgba[..count * 4]
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] > 0)
        .map(|p| [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0))
        .collect();
    let mut values = BTreeMap::new();
    for key in ["temperature", "tint", "exposure", "blacks", "whites"] {
        values.insert(key.to_owned(), 0.0);
    }
    if pixels.is_empty() {
        return values;
    }

    // 1. Grey world over the mid-tones, in linear light.
    let mut sum = [0.0f64; 3];
    let mut n = 0usize;
    for p in &pixels {
        let linear = p.map(to_linear);
        let y = luma(linear);
        if (0.15..=0.85).contains(&y) {
            for i in 0..3 {
                sum[i] += f64::from(linear[i]);
            }
            n += 1;
        }
    }
    let (mut temperature, mut tint) = (0.0f32, 0.0f32);
    if n > 0 {
        let [r, g, b] = sum.map(|s| (s / n as f64) as f32);
        if r + b > 1e-6 {
            temperature = ((b - r) / (WHITE_BALANCE_GAIN * (r + b)))
                .clamp(-AUTO_WHITE_BALANCE_LIMIT, AUTO_WHITE_BALANCE_LIMIT);
        }
        let target = r * (1.0 + WHITE_BALANCE_GAIN * temperature);
        if g > 1e-6 {
            tint = ((1.0 - target / g) / WHITE_BALANCE_GAIN)
                .clamp(-AUTO_WHITE_BALANCE_LIMIT, AUTO_WHITE_BALANCE_LIMIT);
        }
    }

    // 2. Exposure from the median display luma after white balance.
    let balanced: Vec<f32> = pixels
        .iter()
        .map(|&p| luma(basic(p, temperature, tint, 0.0, 0.0, 0.0)))
        .collect();
    let median = percentile(&balanced, 0.5);
    let exposure = if median > 1e-4 {
        // display x 2^(2 e / 2.2) = target  =>  e = 2.2 / 2 x log2(target / median)
        (GAMMA / EXPOSURE_STOPS * (AUTO_MEDIAN_LUMA / median).log2())
            .clamp(-AUTO_EXPOSURE_LIMIT, AUTO_EXPOSURE_LIMIT)
    } else {
        AUTO_EXPOSURE_LIMIT
    };

    // 3. Levels from the corrected picture's luma percentiles.
    let corrected: Vec<f32> = pixels
        .iter()
        .map(|&p| luma(basic(p, temperature, tint, exposure, 0.0, 0.0)))
        .collect();
    let low = percentile(&corrected, AUTO_LEVELS_PERCENTILE);
    let high = percentile(&corrected, 1.0 - AUTO_LEVELS_PERCENTILE);
    let blacks = (-low / LEVELS_RANGE).clamp(-AUTO_LEVELS_LIMIT, 0.0);
    let whites = ((1.0 - high) / LEVELS_RANGE).clamp(0.0, AUTO_LEVELS_LIMIT);

    let round = |v: f32| (v * 1000.0).round() / 1000.0 + 0.0;
    values.insert("temperature".to_owned(), round(temperature));
    values.insert("tint".to_owned(), round(tint));
    values.insert("exposure".to_owned(), round(exposure));
    values.insert("blacks".to_owned(), round(blacks));
    values.insert("whites".to_owned(), round(whites));
    values
}

/// The `q` quantile (nearest rank) of `values`.
fn percentile(values: &[f32], q: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    let rank = ((q.clamp(0.0, 1.0) * (sorted.len() - 1) as f32).round()) as usize;
    sorted[rank.min(sorted.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `w` x `h` frame whose pixel `i` (row-major) is `color(i)`.
    fn frame(w: u32, h: u32, color: impl Fn(usize) -> [u8; 3]) -> Vec<u8> {
        (0..(w * h) as usize)
            .flat_map(|i| {
                let [r, g, b] = color(i);
                [r, g, b, 255]
            })
            .collect()
    }

    /// A neutral frame: a ramp over every grey whose median display luma is about `median`.
    fn neutral_ramp(median: f32) -> Vec<u8> {
        // Piecewise linear ramp: 0..0.5 of the pixels go 0..median, the rest median..1.
        frame(256, 64, |i| {
            let s = i as f32 / (256.0 * 64.0 - 1.0);
            let v = if s < 0.5 {
                s * 2.0 * median
            } else {
                median + (s - 0.5) * 2.0 * (1.0 - median)
            };
            let c = (v * 255.0).round() as u8;
            [c, c, c]
        })
    }

    fn get(values: &BTreeMap<String, f32>, key: &str) -> f32 {
        values[key]
    }

    #[test]
    fn a_well_exposed_neutral_frame_needs_nothing() {
        let values = auto(&neutral_ramp(AUTO_MEDIAN_LUMA), 256, 64);
        for (key, value) in &values {
            assert!(value.abs() < 0.05, "{key} = {value}");
        }
        assert_eq!(values.len(), 5);
    }

    #[test]
    fn a_dark_frame_gets_more_exposure() {
        let values = auto(&neutral_ramp(0.2), 256, 64);
        assert!(get(&values, "exposure") > 0.2, "{values:?}");
        let values = auto(&neutral_ramp(0.7), 256, 64);
        assert!(get(&values, "exposure") < -0.2, "{values:?}");
    }

    #[test]
    fn a_blue_cast_warms_and_a_green_cast_adds_magenta() {
        let ramp = |tint: [f32; 3]| {
            frame(128, 32, move |i| {
                let v = 0.3 + 0.5 * (i % 128) as f32 / 127.0;
                [0, 1, 2].map(|c| ((v * tint[c]).min(1.0) * 255.0).round() as u8)
            })
        };
        let blue = auto(&ramp([0.85, 0.95, 1.1]), 128, 32);
        assert!(get(&blue, "temperature") > 0.05, "{blue:?}");
        let green = auto(&ramp([0.95, 1.12, 0.95]), 128, 32);
        assert!(get(&green, "tint") > 0.05, "{green:?}");
        assert!(get(&green, "temperature").abs() < 0.05, "{green:?}");
    }

    #[test]
    fn the_clamps_hold() {
        // Pitch black: exposure at its limit, nothing else to measure.
        let black = auto(&frame(16, 16, |_| [0, 0, 0]), 16, 16);
        assert_eq!(get(&black, "exposure"), AUTO_EXPOSURE_LIMIT);
        // An extreme cast and a flat grey: every value within its range.
        let red = auto(&frame(16, 16, |_| [250, 80, 10]), 16, 16);
        let flat = auto(&frame(16, 16, |_| [128, 128, 128]), 16, 16);
        for values in [red, flat] {
            assert!(get(&values, "temperature").abs() <= AUTO_WHITE_BALANCE_LIMIT);
            assert!(get(&values, "tint").abs() <= AUTO_WHITE_BALANCE_LIMIT);
            assert!(get(&values, "exposure").abs() <= AUTO_EXPOSURE_LIMIT);
            assert!((-AUTO_LEVELS_LIMIT..=0.0).contains(&get(&values, "blacks")));
            assert!((0.0..=AUTO_LEVELS_LIMIT).contains(&get(&values, "whites")));
        }
        assert!(auto(&[], 0, 0).values().all(|v| *v == 0.0));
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
}
