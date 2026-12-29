//! An ONNX file run by `tract-onnx` with fixed input sizes, stoppable between its operations.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tract_linalg::multithread::Executor;
use tract_onnx::prelude::*;
use tract_onnx::tract_core::plan;
use tract_onnx::tract_core::runtime::RunOptions;

use crate::VisionError;

/// A loaded model. Several threads may [run](Self::run) one at the same time: they share the
/// weights and each has its own working memory.
#[derive(Debug)]
pub(super) struct Net {
    plan: Arc<TypedRunnableModel>,
}

fn failed(what: &str, error: impl std::fmt::Debug) -> VisionError {
    VisionError::Model(format!("{what}: {error:?}"))
}

/// A tensor of the model's input.
pub(super) fn tensor<T: Datum + Copy>(shape: &[usize], data: &[T]) -> Result<Tensor, VisionError> {
    Tensor::from_shape(shape, data).map_err(|e| failed("input", e))
}

impl Net {
    /// Reads the file at `path` and prepares it for inputs of exactly these types and shapes, by
    /// name.
    pub fn load(
        path: &Path,
        inputs: &[(&str, InferenceFact)],
        executor: Executor,
    ) -> Result<Self, VisionError> {
        let options = RunOptions {
            executor: Some(executor),
            ..RunOptions::default()
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let load = || {
            let mut model = tract_onnx::onnx().model_for_path(path)?;
            model.set_input_names(inputs.iter().map(|(name, _)| *name))?;
            for (i, (_, fact)) in inputs.iter().enumerate() {
                model.set_input_fact(i, fact.clone())?;
            }
            model.into_optimized()?.into_runnable_with_options(&options)
        };
        let plan = load().map_err(|e| failed(&name, e))?;
        Ok(Self { plan })
    }

    /// Runs the model on `inputs` (in the order of [`load`](Self::load)). Returns
    /// [`VisionError::Cancelled`] soon after `stop` was set.
    pub fn run(&self, inputs: TVec<TValue>, stop: &AtomicBool) -> Result<Outputs, VisionError> {
        let mut state = self.plan.spawn().map_err(|e| failed("start", e))?;
        let values = state.run_plan_with_eval(inputs, |context, state, node, inputs| {
            if stop.load(Ordering::Relaxed) {
                return Err(TractError::msg("stopped"));
            }
            plan::eval(context, state, node, inputs)
        });
        match values {
            Ok(values) => Ok(Outputs {
                names: self.output_names()?,
                values,
            }),
            Err(_) if stop.load(Ordering::Relaxed) => Err(VisionError::Cancelled),
            Err(e) => Err(failed("run", e)),
        }
    }

    fn output_names(&self) -> Result<Vec<String>, VisionError> {
        let graph = self.plan.model();
        let outlets = graph.output_outlets().map_err(|e| failed("outputs", e))?;
        let name = |&o: &OutletId| graph.outlet_label(o).unwrap_or(&graph.node(o.node).name);
        Ok(outlets.iter().map(|o| name(o).to_owned()).collect())
    }
}

/// What a run gave, by name.
pub(super) struct Outputs {
    names: Vec<String>,
    values: TVec<TValue>,
}

impl Outputs {
    pub fn value(&self, name: &str) -> Result<&TValue, VisionError> {
        let i = self.names.iter().position(|n| n == name);
        i.map(|i| &self.values[i])
            .ok_or_else(|| VisionError::Model(format!("no output {name} in {:?}", self.names)))
    }

    /// The `count` numbers of an output.
    pub fn floats(&self, name: &str, count: usize) -> Result<&[f32], VisionError> {
        let view = self.value(name)?.try_as_plain_ram();
        let floats = view
            .and_then(|view| view.as_slice::<f32>())
            .map_err(|e| failed(name, e))?;
        if floats.len() != count {
            let found = floats.len();
            return Err(VisionError::Model(format!("{name}: {found} numbers")));
        }
        Ok(floats)
    }
}
