//! A Gaussian blur of an alpha mask, approximated by three box blurs in each direction
//! (ADR-0009 §2). Pixels outside the mask are transparent.

/// Box widths (odd) whose three passes approximate a Gaussian of `sigma` (W. Jarosz, "Fast
/// image convolutions"; the widths that make the variance of the passes match).
fn box_widths(sigma: f32) -> [usize; 3] {
    const PASSES: f32 = 3.0;
    let ideal = (12.0 * sigma * sigma / PASSES + 1.0).sqrt();
    let mut lower = ideal.floor() as i64;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let lower = lower.max(1);
    let upper = lower + 2;
    let l = lower as f32;
    let m = ((12.0 * sigma * sigma - PASSES * l * l - 4.0 * PASSES * l - 3.0 * PASSES)
        / (-4.0 * l - 4.0))
        .round();
    let mut widths = [0; 3];
    for (i, w) in widths.iter_mut().enumerate() {
        *w = if (i as f32) < m { lower } else { upper } as usize;
    }
    widths
}

/// One box pass of `radius` along rows (`stride` 1) or columns, from `src` into `dst`.
fn box_pass(src: &[f32], dst: &mut [f32], (w, h): (usize, usize), radius: usize, horizontal: bool) {
    let (lines, len, step, line_step) = if horizontal {
        (h, w, 1, w)
    } else {
        (w, h, w, 1)
    };
    let scale = 1.0 / (2 * radius + 1) as f32;
    for line in 0..lines {
        let base = line * line_step;
        let at = |i: usize| base + i * step;
        let mut sum = 0.0f32;
        for i in 0..radius.min(len) {
            sum += src[at(i)];
        }
        for i in 0..len {
            if i + radius < len {
                sum += src[at(i + radius)];
            }
            dst[at(i)] = sum * scale;
            if i >= radius {
                sum -= src[at(i - radius)];
            }
        }
    }
}

/// Blurs `alpha` (`w x h`, row-major, 0..=1) in place with a Gaussian of `sigma` pixels.
pub fn gaussian_blur(alpha: &mut [f32], size: (usize, usize), sigma: f32) {
    if sigma.is_nan() || sigma < 0.3 || alpha.is_empty() {
        return;
    }
    let mut scratch = vec![0.0; alpha.len()];
    for width in box_widths(sigma) {
        let radius = (width - 1) / 2;
        box_pass(alpha, &mut scratch, size, radius, true);
        box_pass(&scratch, alpha, size, radius, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blur_keeps_the_mass_and_spreads_it_symmetrically() {
        let (w, h) = (41, 41);
        let mut alpha = vec![0.0; w * h];
        alpha[20 * w + 20] = 1.0;
        gaussian_blur(&mut alpha, (w, h), 3.0);
        let total: f32 = alpha.iter().sum();
        assert!((total - 1.0).abs() < 1e-3, "{total}");
        assert!((alpha[20 * w + 17] - alpha[20 * w + 23]).abs() < 1e-6);
        assert!((alpha[17 * w + 20] - alpha[20 * w + 17]).abs() < 1e-6);
        assert!(alpha[20 * w + 20] > alpha[20 * w + 23]);
        // A Gaussian of sigma 3 has about 61 % of the centre value one sigma away.
        let ratio = alpha[20 * w + 23] / alpha[20 * w + 20];
        assert!((0.5..0.72).contains(&ratio), "{ratio}");
    }

    #[test]
    fn tiny_sigmas_change_nothing() {
        let mut alpha = vec![0.0, 1.0, 0.0];
        gaussian_blur(&mut alpha, (3, 1), 0.1);
        assert_eq!(alpha, [0.0, 1.0, 0.0]);
    }
}
