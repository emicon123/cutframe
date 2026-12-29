//! Pictures and descriptions as vectors in one space (ADR-0017, design `content-search.md` §3):
//! SigLIP 2 run by `tract-onnx` on the CPU. A picture and a text about it point in a similar
//! direction, so searching is a dot product ([`ContentIndex`]).
//!
//! The models are files the app downloads (`src-tauri::content_search`), not part of this crate.

mod index;
mod tokenizer;

use std::path::Path;
use std::sync::Arc;

use tract_linalg::multithread::Executor;
use tract_onnx::prelude::*;
use tract_onnx::tract_core::floats::FloatPrecisionTranslator;
use tract_onnx::tract_core::ops::array::Gather;
use tract_onnx::tract_core::runtime::RunOptions;
use tract_onnx::tract_core::transform::ModelTransform;

use crate::VisionError;

pub use index::{ContentIndex, Moment, MomentLimits, best_moments};
pub use tokenizer::Tokenizer;

/// Numbers in one embedding.
pub const EMBEDDING_LEN: usize = 768;
/// Side of the square picture [`ImageEncoder::embed`] takes. The picture is squeezed into it
/// whatever its shape, as in the model's training.
pub const PICTURE_SIDE: u32 = 256;
/// Tokens of a text, end mark and padding included.
const TEXT_LEN: usize = 64;
/// Threads of each encoder's private pool, like the face detector's (ADR-0013 amendment).
const THREADS: usize = 2;
/// Tables larger than this (the word pieces: 256 000 x 768) stay at half precision in memory:
/// only 64 rows are read per text.
const LARGE_TABLE: usize = 10_000_000;

/// A direction: [`EMBEDDING_LEN`] numbers with length 1.
pub type Embedding = Vec<f32>;

type Plan = Arc<TypedRunnableModel>;

fn tract_err(context: &str, error: impl std::fmt::Debug) -> VisionError {
    VisionError::Model(format!("{context}: {error:?}"))
}

/// Loads a half-precision ONNX model for one input shape. CPUs without half-precision arithmetic
/// run it five times slower, so it computes in single precision.
fn load(path: &Path, input: TypedFact, thread_name: &str) -> Result<Plan, VisionError> {
    // The files name their free dimensions; the one input shape says more.
    let model = tract_onnx::onnx()
        .with_ignore_value_info(true)
        .with_ignore_output_shapes(true)
        .model_for_path(path)
        .and_then(|m| m.with_outputs_by_name(["pooler_output"]))
        .and_then(|m| m.with_input_fact(0, input.into()))
        .and_then(|m| m.into_typed());
    let mut model = model.map_err(|e| tract_err("parse", e))?;
    let mut kept = Vec::new();
    for node in model.nodes().iter().filter(|n| n.op_is::<Gather>()) {
        let table = node.inputs[0];
        let fact = model
            .outlet_fact(table)
            .map_err(|e| tract_err("inspect", e))?;
        if fact.konst.as_ref().is_some_and(|t| t.len() > LARGE_TABLE) {
            kept.extend([node.id, table.node]);
        }
    }
    FloatPrecisionTranslator::with_filter(DatumType::F16, DatumType::F32, move |node| {
        !kept.contains(&node.id)
    })
    .transform(&mut model)
    .map_err(|e| tract_err("convert", e))?;
    let options = RunOptions {
        executor: Some(Executor::multithread_with_name(THREADS, thread_name)),
        ..RunOptions::default()
    };
    model
        .into_optimized()
        .and_then(|m| m.into_runnable_with_options(&options))
        .map_err(|e| tract_err("optimise", e))
}

fn run(plan: &Plan, input: Tensor) -> Result<Embedding, VisionError> {
    let output = plan
        .run(tvec!(input.into()))
        .map_err(|e| tract_err("run", e))?;
    let output = output[0]
        .cast_to::<f32>()
        .map_err(|e| tract_err("output", e))?;
    let view = output
        .to_plain_array_view::<f32>()
        .map_err(|e| tract_err("output", e))?;
    let mut values: Embedding = view.iter().copied().collect();
    let length = values.iter().map(|v| v * v).sum::<f32>().sqrt();
    if values.len() != EMBEDDING_LEN || !length.is_finite() || length <= 0.0 {
        return Err(VisionError::Model("the embedding is not usable".into()));
    }
    for value in &mut values {
        *value /= length;
    }
    Ok(values)
}

/// Turns pictures into embeddings.
pub struct ImageEncoder {
    plan: Plan,
}

impl std::fmt::Debug for ImageEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageEncoder").finish_non_exhaustive()
    }
}

impl ImageEncoder {
    pub fn load(model: &Path) -> Result<Self, VisionError> {
        let side = PICTURE_SIDE as usize;
        let plan = load(model, f32::fact([1, 3, side, side]), "embed-image")?;
        Ok(Self { plan })
    }

    /// `rgb`: a tightly packed RGB8 picture of [`PICTURE_SIDE`] x [`PICTURE_SIDE`].
    pub fn embed(&self, rgb: &[u8]) -> Result<Embedding, VisionError> {
        let side = PICTURE_SIDE as usize;
        if rgb.len() != side * side * 3 {
            return Err(VisionError::InvalidImage);
        }
        // Channels first, -1..=1.
        let planes: Vec<f32> = (0..3)
            .flat_map(|channel| rgb.iter().skip(channel).step_by(3))
            .map(|&v| f32::from(v) / 127.5 - 1.0)
            .collect();
        let input =
            Tensor::from_shape(&[1, 3, side, side], &planes).map_err(|e| tract_err("input", e))?;
        run(&self.plan, input)
    }
}

/// Turns descriptions, in any of the model's languages (Polish and English among them), into
/// embeddings.
pub struct TextEncoder {
    plan: Plan,
    tokenizer: Tokenizer,
}

impl std::fmt::Debug for TextEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextEncoder").finish_non_exhaustive()
    }
}

impl TextEncoder {
    pub fn load(model: &Path, tokenizer: &Path) -> Result<Self, VisionError> {
        let bytes = std::fs::read(tokenizer).map_err(|e| tract_err("tokenizer", e))?;
        Ok(Self {
            tokenizer: Tokenizer::parse(&bytes)?,
            plan: load(model, i64::fact([1, TEXT_LEN]), "embed-text")?,
        })
    }

    /// The words that do not fit into the model's 64 tokens are left out.
    pub fn embed(&self, text: &str) -> Result<Embedding, VisionError> {
        let ids = self.tokenizer.padded(text, TEXT_LEN);
        let input = Tensor::from_shape(&[1, TEXT_LEN], &ids).map_err(|e| tract_err("input", e))?;
        run(&self.plan, input)
    }
}
