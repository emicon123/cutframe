//! Making a video twice as large with a small neural network (F4.05, ADR-0019, design
//! `docs/design/video-upscaling.md` §4).
//!
//! - [`UpscaleModel`]: the weights of an SRVGGNetCompact 2x network and their file format.
//! - [`reference`]: the network on the CPU, the definition the shader is held to.
//! - [`Upscaler`]: the network on the GPU, in tiles and short submissions, and after it a filter that keeps
//!   what it adds from flickering.
//!
//! The file around it (decode, encode, timestamps) is `media::upscaled`.

mod detail;
mod gpu;
mod model;
pub mod reference;
#[cfg(test)]
mod safetensors;
#[cfg(test)]
mod tests;

pub use gpu::{MAX_TILE, Upscaler};
pub use model::UpscaleModel;

/// How many times wider and higher the result is.
pub const SCALE: u32 = 2;

/// Why a picture was not enlarged. `String`s are English detail for the log.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpscaleError {
    #[error("cancelled")]
    Cancelled,
    #[error("the model file: {0}")]
    Model(String),
    #[error("the GPU: {0}")]
    Gpu(String),
}
