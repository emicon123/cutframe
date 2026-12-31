//! The weights of the network and their file format (design `video-upscaling.md` §4.1).
//!
//! The file: `CFUP`, then the format version, the feature count and the number of body convolutions as
//! little-endian `u32`, then every value as a little-endian 16-bit float in layer order: weights
//! (`[output][input][row][column]`), biases and, for all layers but the last, one PReLU slope per output.

use half::f16;

use super::{SCALE, UpscaleError};

const MAGIC: &[u8; 4] = b"CFUP";
const VERSION: u32 = 1;
const HEADER: usize = 16;

/// The converted model file; `models/upscale/SOURCE.md` says where it comes from (ADR-0019 §2).
pub(super) const EMBEDDED: &[u8] =
    include_bytes!("../../models/upscale/2xNomosUni_compact_multijpg_ldl.f16.bin");

/// One 3 x 3 convolution, with the PReLU after it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Layer {
    pub inputs: usize,
    pub outputs: usize,
    /// `[output][input][row][column]`.
    pub weights: Vec<f32>,
    pub bias: Vec<f32>,
    /// One per output; 1 (no effect) for the last layer.
    pub slopes: Vec<f32>,
}

/// An SRVGGNetCompact network: a convolution to `features` channels, the body, and one to the
/// `3 * SCALE * SCALE` values that are added to the enlarged input.
#[derive(Debug, Clone, PartialEq)]
pub struct UpscaleModel {
    features: usize,
    layers: Vec<Layer>,
}

fn invalid(what: impl Into<String>) -> UpscaleError {
    UpscaleError::Model(what.into())
}

/// Inputs and outputs of every layer.
pub(super) fn shapes(features: usize, body: usize) -> Vec<(usize, usize)> {
    let last = 3 * (SCALE * SCALE) as usize;
    let mut shapes = vec![(3, features)];
    shapes.extend(std::iter::repeat_n((features, features), body));
    shapes.push((features, last));
    shapes
}

fn check_counts(features: usize, body: usize) -> Result<(), UpscaleError> {
    // The shader computes 16 outputs at a time.
    if features == 0 || features > 128 || !features.is_multiple_of(16) || body > 64 {
        return Err(invalid(format!("{features} features, {body} layers")));
    }
    Ok(())
}

impl UpscaleModel {
    /// The model of the product.
    pub fn embedded() -> Result<Self, UpscaleError> {
        Self::from_bytes(EMBEDDED)
    }

    /// Reads a model file.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, UpscaleError> {
        let (header, values) = bytes
            .split_at_checked(HEADER)
            .filter(|(header, _)| header.starts_with(MAGIC))
            .ok_or_else(|| invalid("not a model file"))?;
        let fields: Vec<u32> = header
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        if fields[1] != VERSION {
            return Err(invalid(format!("format version {}", fields[1])));
        }
        let (features, body) = (fields[2] as usize, fields[3] as usize);
        check_counts(features, body)?;
        let shapes = shapes(features, body);
        let last = shapes.len() - 1;
        let count: usize = shapes
            .iter()
            .enumerate()
            .map(|(n, (i, o))| i * o * 9 + o + if n < last { *o } else { 0 })
            .sum();
        if values.len() != count * 2 {
            return Err(invalid(format!(
                "{} bytes of values instead of {}",
                values.len(),
                count * 2
            )));
        }
        let mut values = values
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f16::from_le_bytes(*b).to_f32());
        let mut take = |n: usize| -> Result<Vec<f32>, UpscaleError> {
            let part: Vec<f32> = values.by_ref().take(n).collect();
            if part.iter().all(|v| v.is_finite()) {
                Ok(part)
            } else {
                Err(invalid("a value that is not a number"))
            }
        };
        let layers = shapes
            .iter()
            .enumerate()
            .map(|(n, &(inputs, outputs))| {
                Ok(Layer {
                    inputs,
                    outputs,
                    weights: take(inputs * outputs * 9)?,
                    bias: take(outputs)?,
                    slopes: if n < last {
                        take(outputs)?
                    } else {
                        vec![1.0; outputs]
                    },
                })
            })
            .collect::<Result<_, UpscaleError>>()?;
        Ok(Self { features, layers })
    }

    /// The model file with this model, as [`Self::from_bytes`] reads it.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        let body = self.layers.len() - 2;
        for value in [VERSION, self.features as u32, body as u32] {
            bytes.extend(value.to_le_bytes());
        }
        for (n, layer) in self.layers.iter().enumerate() {
            let slopes: &[f32] = if n + 1 < self.layers.len() {
                &layer.slopes
            } else {
                &[]
            };
            for value in layer.weights.iter().chain(&layer.bias).chain(slopes) {
                bytes.extend(f16::from_f32(*value).to_le_bytes());
            }
        }
        bytes
    }

    /// A network with random weights that adds faint noise to the enlarged picture, for tests and the
    /// e2e build. The same arguments always give the same model.
    ///
    /// # Panics
    /// When `features` is not a multiple of 16 up to 128, or there are more than 64 `layers`.
    pub fn synthetic(features: usize, layers: usize, seed: u64) -> Self {
        check_counts(features, layers).expect("the counts of a synthetic model");
        // SplitMix64, as numbers from -1 to 1.
        let mut state = seed;
        let mut random = || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            (z >> 40) as f32 / (1u32 << 23) as f32 - 1.0
        };
        // As if read from a file.
        let mut fill = |count: usize, scale: f32, middle: f32| -> Vec<f32> {
            (0..count)
                .map(|_| f16::from_f32(middle + scale * random()).to_f32())
                .collect()
        };
        let shapes = shapes(features, layers);
        let last = shapes.len() - 1;
        let layers = shapes
            .iter()
            .enumerate()
            .map(|(n, &(inputs, outputs))| {
                // Keeps the size of the values about the same from layer to layer.
                let gain = 2.2 / (9.0 * inputs as f32).sqrt() * if n == last { 0.2 } else { 1.0 };
                Layer {
                    inputs,
                    outputs,
                    weights: fill(inputs * outputs * 9, gain, 0.0),
                    bias: fill(outputs, 0.02, 0.0),
                    slopes: if n < last {
                        fill(outputs, 0.2, 0.2)
                    } else {
                        vec![1.0; outputs]
                    },
                }
            })
            .collect();
        Self { features, layers }
    }

    /// A model from layers of the right shapes, rounded to what the file keeps (the converter).
    #[cfg(test)]
    pub(super) fn from_layers(features: usize, layers: Vec<Layer>) -> Result<Self, UpscaleError> {
        Self::from_bytes(&Self { features, layers }.to_bytes())
    }

    pub fn features(&self) -> usize {
        self.features
    }

    pub(super) fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// How far, in input pixels, one output pixel looks: one pixel per convolution.
    pub fn radius(&self) -> u32 {
        self.layers.len() as u32
    }
}
