//! `.cube` 3D LUT parser (F2.36; design `effects.md`, task 0540 §B). Pure: parses text, reads no
//! file. The shell reads the file off the main thread and keeps the parsed tables in its LUT
//! store; the engine uploads them as 3D textures.
//!
//! Accepted: `TITLE`, `#` comments and blank lines, `LUT_3D_SIZE` 2..=65, `DOMAIN_MIN 0 0 0` and
//! `DOMAIN_MAX 1 1 1`, `LUT_3D_INPUT_RANGE 0 1`, then exactly `size³` rows of three finite numbers
//! with red changing fastest. Rejected: 1D LUTs (`LUT_1D_SIZE`), any other domain or input range,
//! a wrong row count, non-finite values and unknown keywords. Rare in creative LUTs (YAGNI).

/// Smallest and largest `LUT_3D_SIZE`.
pub const LUT_SIZE_RANGE: std::ops::RangeInclusive<u32> = 2..=65;

/// A parsed 3D LUT: `size³` output colours, red fastest, then green, then blue.
#[derive(Debug, Clone, PartialEq)]
pub struct CubeLut {
    pub size: u32,
    pub data: Vec<[f32; 3]>,
}

impl CubeLut {
    /// The identity LUT of `size` (tests, the engine's default texture).
    pub fn identity(size: u32) -> Self {
        let n = size.max(2);
        let scale = 1.0 / (n - 1) as f32;
        let mut data = Vec::with_capacity((n * n * n) as usize);
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    data.push([r as f32 * scale, g as f32 * scale, b as f32 * scale]);
                }
            }
        }
        Self { size: n, data }
    }

    /// The colour at lattice point `(r, g, b)`.
    pub fn at(&self, r: u32, g: u32, b: u32) -> [f32; 3] {
        let n = self.size as usize;
        self.data[(b as usize * n + g as usize) * n + r as usize]
    }
}

/// Why a `.cube` file was rejected. `line` is 1-based; 0 when the problem is the file as a whole.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {message}")]
pub struct LutError {
    pub line: usize,
    pub message: String,
}

impl LutError {
    fn at(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

/// Parses a `.cube` file (module docs).
pub fn parse_cube(text: &str) -> Result<CubeLut, LutError> {
    let mut size: Option<u32> = None;
    let mut data: Vec<[f32; 3]> = Vec::new();
    let mut last_line = 0;
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        last_line = line;
        let content = raw.split('#').next().unwrap_or("").trim();
        if content.is_empty() {
            continue;
        }
        let mut words = content.split_whitespace();
        let first = words.next().unwrap_or("");
        let numbers = |words: std::str::SplitWhitespace<'_>| -> Result<Vec<f32>, LutError> {
            words
                .map(|w| {
                    w.parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| {
                            LutError::at(line, format!("\"{w}\" is not a finite number"))
                        })
                })
                .collect()
        };
        match first {
            "TITLE" => {
                if !data.is_empty() {
                    return Err(LutError::at(line, "TITLE after the table"));
                }
            }
            "LUT_1D_SIZE" => return Err(LutError::at(line, "1D LUTs are not supported")),
            "LUT_3D_SIZE" => {
                if size.is_some() || !data.is_empty() {
                    return Err(LutError::at(
                        line,
                        "LUT_3D_SIZE must come once, before the table",
                    ));
                }
                let value = words
                    .next()
                    .and_then(|w| w.parse::<u32>().ok())
                    .filter(|n| LUT_SIZE_RANGE.contains(n))
                    .ok_or_else(|| {
                        LutError::at(line, "LUT_3D_SIZE must be a whole number from 2 to 65")
                    })?;
                if words.next().is_some() {
                    return Err(LutError::at(line, "LUT_3D_SIZE takes one number"));
                }
                size = Some(value);
            }
            "DOMAIN_MIN" | "DOMAIN_MAX" | "LUT_3D_INPUT_RANGE" => {
                let values = numbers(words)?;
                let expected: &[f32] = match first {
                    "DOMAIN_MIN" => &[0.0, 0.0, 0.0],
                    "DOMAIN_MAX" => &[1.0, 1.0, 1.0],
                    _ => &[0.0, 1.0],
                };
                if values != expected {
                    return Err(LutError::at(
                        line,
                        format!("{first} other than {expected:?} is not supported"),
                    ));
                }
            }
            word if word.starts_with(|c: char| c.is_ascii_alphabetic()) => {
                return Err(LutError::at(line, format!("unknown keyword \"{word}\"")));
            }
            _ => {
                let Some(n) = size else {
                    return Err(LutError::at(line, "a table row before LUT_3D_SIZE"));
                };
                let values = numbers(content.split_whitespace())?;
                let [r, g, b] = values[..] else {
                    return Err(LutError::at(line, "a table row needs three numbers"));
                };
                if data.len() as u64 >= u64::from(n).pow(3) {
                    return Err(LutError::at(
                        line,
                        format!("more than {} table rows", u64::from(n).pow(3)),
                    ));
                }
                data.push([r, g, b]);
            }
        }
    }
    let size = size.ok_or_else(|| LutError::at(0, "no LUT_3D_SIZE"))?;
    let expected = (size as usize).pow(3);
    if data.len() != expected {
        return Err(LutError::at(
            last_line,
            format!("{} table rows, expected {expected}", data.len()),
        ));
    }
    Ok(CubeLut { size, data })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The identity of `size` written as a `.cube` file.
    fn identity_text(size: u32, header: &str) -> String {
        let lut = CubeLut::identity(size);
        let mut text = format!("{header}LUT_3D_SIZE {size}\n");
        for [r, g, b] in &lut.data {
            text.push_str(&format!("{r:.6} {g:.6} {b:.6}\n"));
        }
        text
    }

    #[test]
    fn valid_sizes_2_17_and_65_parse() {
        for size in [2, 17, 65] {
            let lut = parse_cube(&identity_text(size, "")).unwrap();
            assert_eq!(lut.size, size);
            assert_eq!(lut.data.len(), (size as usize).pow(3));
            let last = (size - 1) as f32 / (size - 1) as f32;
            assert_eq!(lut.at(size - 1, 0, 0), [last, 0.0, 0.0], "red is fastest");
            assert_eq!(lut.at(0, 0, size - 1), [0.0, 0.0, 1.0]);
        }
    }

    #[test]
    fn titles_comments_blank_lines_and_the_default_domain_are_accepted() {
        let header = "TITLE \"My look\"\n# a comment\n\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1.0 1.0 1.0\nLUT_3D_INPUT_RANGE 0 1\n";
        let mut text = identity_text(2, header);
        text.push_str("# trailing comment\n");
        let lut = parse_cube(&text).unwrap();
        assert_eq!(lut, CubeLut::identity(2));
    }

    #[test]
    fn one_d_luts_are_rejected() {
        let err = parse_cube("LUT_1D_SIZE 4\n0 0 0\n").unwrap_err();
        assert_eq!(err.line, 1);
        assert!(err.message.contains("1D"), "{err}");
    }

    #[test]
    fn another_domain_or_input_range_is_rejected() {
        let err = parse_cube(&identity_text(2, "DOMAIN_MAX 2 2 2\n")).unwrap_err();
        assert_eq!(err.line, 1);
        let err = parse_cube(&identity_text(2, "LUT_3D_INPUT_RANGE 0 4\n")).unwrap_err();
        assert_eq!(err.line, 1);
    }

    #[test]
    fn a_wrong_row_count_is_rejected() {
        let mut text = identity_text(2, "");
        text.push_str("0 0 0\n");
        assert!(parse_cube(&text).is_err(), "one row too many");
        let text = identity_text(3, "");
        let short: String = text.lines().take(10).map(|l| format!("{l}\n")).collect();
        let err = parse_cube(&short).unwrap_err();
        assert!(err.message.contains("expected 27"), "{err}");
        assert!(parse_cube("TITLE \"x\"\n").is_err(), "no size");
        assert!(parse_cube("LUT_3D_SIZE 66\n").is_err());
        assert!(parse_cube("LUT_3D_SIZE 1\n").is_err());
    }

    #[test]
    fn non_finite_values_name_their_line() {
        let text = "LUT_3D_SIZE 2\n0 0 0\n1 0 NaN\n";
        let err = parse_cube(text).unwrap_err();
        assert_eq!(err.line, 3);
        let err = parse_cube("LUT_3D_SIZE 2\n0 0 inf\n").unwrap_err();
        assert_eq!(err.line, 2);
        let err = parse_cube("LUT_3D_SIZE 2\n0 0\n").unwrap_err();
        assert_eq!(err.line, 2);
    }
}
