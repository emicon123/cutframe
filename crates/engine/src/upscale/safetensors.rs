//! The converter (ADR-0019 §2): the published `.safetensors` file to our own format. Not part of the
//! app. To make `crates/engine/models/upscale/*.bin` again:
//!
//! ```text
//! CUTFRAME_UPSCALE_SOURCE=<file.safetensors> CUTFRAME_UPSCALE_TARGET=<file.bin>
//!     cargo test -p engine --lib -- --ignored convert_the_model_file
//! ```

use std::collections::BTreeMap;

use serde::Deserialize;

use super::model::{Layer, shapes};
use super::{UpscaleError, UpscaleModel};

const FEATURES: usize = 64;
const BODY: usize = 16;

#[derive(Debug, Deserialize)]
struct Tensor {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: (usize, usize),
}

/// Reads an SRVGGNetCompact file of `features` and `body` convolutions with 32-bit floats. Any other
/// name, shape or type is an error.
fn from_safetensors(
    bytes: &[u8],
    features: usize,
    body: usize,
) -> Result<UpscaleModel, UpscaleError> {
    let invalid = |what: String| UpscaleError::Model(what);
    let (length, rest) = bytes
        .split_first_chunk::<8>()
        .ok_or_else(|| invalid("no header".into()))?;
    let length = usize::try_from(u64::from_le_bytes(*length)).unwrap_or(usize::MAX);
    let (header, data) = rest
        .split_at_checked(length)
        .ok_or_else(|| invalid("the header is cut off".into()))?;
    let mut tensors: BTreeMap<String, serde_json::Value> =
        serde_json::from_slice(header).map_err(|err| invalid(err.to_string()))?;
    tensors.remove("__metadata__");
    let mut take = |name: String, shape: &[usize]| -> Result<Vec<f32>, UpscaleError> {
        let value = tensors
            .remove(&name)
            .ok_or_else(|| invalid(format!("no {name}")))?;
        let tensor: Tensor =
            serde_json::from_value(value).map_err(|err| invalid(format!("{name}: {err}")))?;
        let (from, to) = tensor.data_offsets;
        let count: usize = shape.iter().product();
        match data.get(from..to) {
            Some(part)
                if tensor.dtype == "F32" && tensor.shape == shape && part.len() == count * 4 =>
            {
                Ok(part
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect())
            }
            _ => Err(invalid(format!("{name}: {tensor:?}"))),
        }
    };
    let shapes = shapes(features, body);
    let last = shapes.len() - 1;
    let mut layers = Vec::new();
    for (n, &(inputs, outputs)) in shapes.iter().enumerate() {
        // Convolutions are the even entries, PReLUs the odd ones.
        layers.push(Layer {
            inputs,
            outputs,
            weights: take(format!("body.{}.weight", 2 * n), &[outputs, inputs, 3, 3])?,
            bias: take(format!("body.{}.bias", 2 * n), &[outputs])?,
            slopes: if n < last {
                take(format!("body.{}.weight", 2 * n + 1), &[outputs])?
            } else {
                vec![1.0; outputs]
            },
        });
    }
    if let Some(name) = tensors.keys().next() {
        return Err(invalid(format!("unknown {name}")));
    }
    UpscaleModel::from_layers(features, layers)
}

/// `model` as a safetensors file, with one more tensor when `extra`.
fn to_safetensors(model: &UpscaleModel, extra: bool) -> Vec<u8> {
    let mut data = Vec::new();
    let mut header = serde_json::Map::new();
    let mut put = |name: String, shape: &[usize], values: &[f32]| {
        let from = data.len();
        data.extend(values.iter().flat_map(|v| v.to_le_bytes()));
        header.insert(
            name,
            serde_json::json!({"dtype": "F32", "shape": shape, "data_offsets": [from, data.len()]}),
        );
    };
    let last = model.layers().len() - 1;
    for (n, layer) in model.layers().iter().enumerate() {
        let shape = [layer.outputs, layer.inputs, 3, 3];
        put(format!("body.{}.weight", 2 * n), &shape, &layer.weights);
        put(
            format!("body.{}.bias", 2 * n),
            &[layer.outputs],
            &layer.bias,
        );
        if n < last {
            let name = format!("body.{}.weight", 2 * n + 1);
            put(name, &[layer.outputs], &layer.slopes);
        }
    }
    if extra {
        put("body.99.weight".into(), &[1], &[0.0]);
    }
    let header = serde_json::to_vec(&header).unwrap();
    let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
    bytes.extend(header);
    bytes.extend(data);
    bytes
}

#[test]
fn converts_the_published_layout() {
    let model = UpscaleModel::synthetic(16, 2, 1);
    let file = to_safetensors(&model, false);
    let read = from_safetensors(&file, 16, 2).unwrap();
    assert_eq!(read, model);
    assert_eq!(UpscaleModel::from_bytes(&read.to_bytes()).unwrap(), model);
}

#[test]
fn refuses_files_of_another_network() {
    let model = UpscaleModel::synthetic(16, 2, 1);
    let file = to_safetensors(&model, false);
    for (what, result) in [
        ("more layers", from_safetensors(&file, 16, 3)),
        ("fewer layers", from_safetensors(&file, 16, 1)),
        ("features", from_safetensors(&file, 32, 2)),
        (
            "an extra tensor",
            from_safetensors(&to_safetensors(&model, true), 16, 2),
        ),
        ("cut off", from_safetensors(&file[..file.len() - 4], 16, 2)),
        ("no data", from_safetensors(&file[..4], 16, 2)),
    ] {
        assert!(matches!(result, Err(UpscaleError::Model(_))), "{what}");
    }
}

#[test]
#[ignore = "a tool: converts the file in CUTFRAME_UPSCALE_SOURCE"]
fn convert_the_model_file() {
    let source = std::env::var("CUTFRAME_UPSCALE_SOURCE").expect("CUTFRAME_UPSCALE_SOURCE");
    let target = std::env::var("CUTFRAME_UPSCALE_TARGET").expect("CUTFRAME_UPSCALE_TARGET");
    let model = from_safetensors(&std::fs::read(source).unwrap(), FEATURES, BODY).unwrap();
    std::fs::write(target, model.to_bytes()).unwrap();
}
