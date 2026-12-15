//! YuNet face detection (ADR-0013 §1-3): the embedded ONNX model run by `tract-onnx` on the CPU,
//! with our own pre-processing (letterbox into a multiple of 32, BGR `f32` 0-255, NCHW) and
//! post-processing (the 12 stride-8/16/32 heads, score `sqrt(cls * obj)`, NMS), as OpenCV's
//! `FaceDetectorYN` does.

use std::collections::HashMap;
use std::sync::Arc;

use app_core::Vec2;
use serde::{Deserialize, Serialize};
use tract_linalg::multithread::Executor;
use tract_onnx::prelude::*;
use tract_onnx::tract_core::runtime::RunOptions;

use crate::VisionError;

/// The embedded model: `face_detection_yunet_2026may.onnx` from OpenCV Zoo (MIT, `models/`).
pub const MODEL: &[u8] = include_bytes!("../models/face_detection_yunet_2026may.onnx");

/// SHA-256 of [`MODEL`], lower-case hex (the upstream Git LFS object id, `models/SOURCE.md`).
pub const MODEL_SHA256: &str = "ebafce4e3c118d6554634be5c27ab333b4c047a9a8c3faf1d7cf93101c22f0f0";

/// Name of the detector in caches: a different model invalidates cached detections.
pub const DETECTOR_ID: &str = "yunet-2026may";

/// Lowest score [`FaceDetector::detect`] reports. Callers filter higher (`TrackerOptions`); the
/// cache keeps everything down to this so a later threshold change needs no re-analysis.
pub const MIN_REPORTED_SCORE: f32 = 0.3;

/// IoU above which the weaker of two overlapping detections is dropped.
pub const NMS_IOU: f32 = 0.3;

/// The detector's input sizes are multiples of this (the deepest stride).
const ALIGN: u32 = 32;
/// Threads of the detector's private pool. One thread misses the 15 ms budget of a 640 x 384
/// frame by 2.4x on the dev PC; two bring it within 2x and leave the other cores to decoding
/// and the UI (ADR-0013 amendment).
pub const DETECTOR_THREADS: usize = 2;
const STRIDES: [u32; 3] = [8, 16, 32];

/// One detected face in a picture: centre and size as fractions of the picture's width and height
/// (x right, y down; the `privacy-blur` convention), and the detector's confidence in 0..1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Face {
    pub center: Vec2,
    pub size: Vec2,
    pub score: f32,
}

impl Face {
    /// Left, top, right, bottom in picture fractions.
    pub fn bounds(&self) -> [f32; 4] {
        [
            self.center.x - self.size.x / 2.0,
            self.center.y - self.size.y / 2.0,
            self.center.x + self.size.x / 2.0,
            self.center.y + self.size.y / 2.0,
        ]
    }
}

/// Intersection over union of two `[left, top, right, bottom]` boxes.
pub fn iou(a: [f32; 4], b: [f32; 4]) -> f32 {
    let w = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let h = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let inter = w * h;
    let union = (a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - inter;
    if union > 0.0 { inter / union } else { 0.0 }
}

type Plan = Arc<TypedRunnableModel>;

/// The loaded model, with one optimised plan per input size (frames of one clip share one size).
pub struct FaceDetector {
    /// The parsed graph with symbolic height and width; the concrete input fact is set per size
    /// in `plan`.
    model: InferenceModel,
    plans: HashMap<(u32, u32), Plan>,
    /// The private pool every plan runs on.
    executor: Executor,
    /// Reused input tensor buffer (NCHW f32).
    input: Vec<f32>,
}

impl std::fmt::Debug for FaceDetector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FaceDetector")
            .field("sizes", &self.plans.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

/// `n` rounded up to a multiple of [`ALIGN`], at least one block.
fn aligned(n: u32) -> u32 {
    n.max(1).div_ceil(ALIGN) * ALIGN
}

fn tract_err(context: &str, error: impl std::fmt::Debug) -> VisionError {
    VisionError::Model(format!("{context}: {error:?}"))
}

impl FaceDetector {
    /// Parses the embedded model. Plans are built per input size on first use.
    pub fn new() -> Result<Self, VisionError> {
        let model = tract_onnx::onnx()
            .model_for_read(&mut &MODEL[..])
            .map_err(|e| tract_err("parse", e))?;
        Ok(Self {
            model,
            plans: HashMap::new(),
            executor: Executor::multithread_with_name(DETECTOR_THREADS, "face-detect"),
            input: Vec::new(),
        })
    }

    fn plan(&mut self, width: u32, height: u32) -> Result<Plan, VisionError> {
        if let Some(plan) = self.plans.get(&(width, height)) {
            return Ok(plan.clone());
        }
        let fact = f32::fact([1, 3, height as usize, width as usize]);
        let plan = self
            .model
            .clone()
            .with_input_fact(0, fact.into())
            .and_then(|m| m.into_optimized())
            .and_then(|m| {
                m.into_runnable_with_options(&RunOptions {
                    executor: Some(self.executor.clone()),
                    ..RunOptions::default()
                })
            })
            .map_err(|e| tract_err("optimise", e))?;
        self.plans.insert((width, height), plan.clone());
        Ok(plan)
    }

    /// Faces in a tightly packed RGB8 picture of `width x height`, coordinates in 0..1 of that
    /// picture, scores at least [`MIN_REPORTED_SCORE`], overlaps removed, best first.
    pub fn detect(
        &mut self,
        rgb: &[u8],
        width: u32,
        height: u32,
    ) -> Result<Vec<Face>, VisionError> {
        let pixels = width as usize * height as usize;
        if width == 0 || height == 0 || rgb.len() != pixels * 3 {
            return Err(VisionError::InvalidImage);
        }
        let (in_w, in_h) = (aligned(width), aligned(height));
        let plan = self.plan(in_w, in_h)?;
        let plane = in_w as usize * in_h as usize;
        let mut input = std::mem::take(&mut self.input);
        input.clear();
        input.resize(plane * 3, 0.0);
        // BGR planes, 0..255, picture at the top left, zero padding right and bottom.
        for y in 0..height as usize {
            let row = &rgb[y * width as usize * 3..(y + 1) * width as usize * 3];
            let base = y * in_w as usize;
            for (x, px) in row.as_chunks::<3>().0.iter().enumerate() {
                input[base + x] = f32::from(px[2]);
                input[plane + base + x] = f32::from(px[1]);
                input[2 * plane + base + x] = f32::from(px[0]);
            }
        }
        let tensor = Tensor::from_shape(&[1, 3, in_h as usize, in_w as usize], &input)
            .map_err(|e| tract_err("input", e))?;
        self.input = input;
        let outputs = plan
            .run(tvec!(tensor.into()))
            .map_err(|e| tract_err("run", e))?;
        let graph = plan.model();
        let names: Vec<&str> = graph
            .output_outlets()
            .map_err(|e| tract_err("outputs", e))?
            .iter()
            .map(|&o| graph.outlet_label(o).unwrap_or(&graph.node(o.node).name))
            .collect();
        let head = |name: &str| -> Result<&[f32], VisionError> {
            let i = names
                .iter()
                .position(|n| *n == name)
                .ok_or_else(|| VisionError::Model(format!("no output {name}")))?;
            outputs[i]
                .try_as_plain_ram()
                .and_then(|view| view.as_slice::<f32>())
                .map_err(|e| tract_err("output", e))
        };
        let mut faces = Vec::new();
        for stride in STRIDES {
            let cls = head(&format!("cls_{stride}"))?;
            let obj = head(&format!("obj_{stride}"))?;
            let bbox = head(&format!("bbox_{stride}"))?;
            let cols = (in_w / stride) as usize;
            let rows = (in_h / stride) as usize;
            if cls.len() < rows * cols || obj.len() < rows * cols || bbox.len() < rows * cols * 4 {
                return Err(VisionError::Model(format!("head {stride} too small")));
            }
            let s = stride as f32;
            for r in 0..rows {
                for c in 0..cols {
                    let i = r * cols + c;
                    let score = (cls[i].clamp(0.0, 1.0) * obj[i].clamp(0.0, 1.0)).sqrt();
                    if score < MIN_REPORTED_SCORE {
                        continue;
                    }
                    let b = &bbox[i * 4..i * 4 + 4];
                    let cx = (c as f32 + b[0]) * s;
                    let cy = (r as f32 + b[1]) * s;
                    let w = b[2].exp() * s;
                    let h = b[3].exp() * s;
                    if !(cx.is_finite() && cy.is_finite() && w.is_finite() && h.is_finite()) {
                        continue;
                    }
                    faces.push(Face {
                        center: Vec2 {
                            x: cx / width as f32,
                            y: cy / height as f32,
                        },
                        size: Vec2 {
                            x: w / width as f32,
                            y: h / height as f32,
                        },
                        score,
                    });
                }
            }
        }
        Ok(nms(faces, NMS_IOU))
    }
}

/// Greedy non-maximum suppression: best score first, drops boxes overlapping a kept one by more
/// than `threshold` IoU. Ties keep the input order.
fn nms(mut faces: Vec<Face>, threshold: f32) -> Vec<Face> {
    faces.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Face> = Vec::new();
    for face in faces {
        if kept
            .iter()
            .all(|k| iou(k.bounds(), face.bounds()) <= threshold)
        {
            kept.push(face);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(x: f32, y: f32, s: f32, score: f32) -> Face {
        Face {
            center: Vec2 { x, y },
            size: Vec2 { x: s, y: s },
            score,
        }
    }

    #[test]
    fn iou_of_identical_disjoint_and_half_overlap() {
        let a = [0.0, 0.0, 1.0, 1.0];
        assert_eq!(iou(a, a), 1.0);
        assert_eq!(iou(a, [2.0, 2.0, 3.0, 3.0]), 0.0);
        assert!((iou(a, [0.5, 0.0, 1.5, 1.0]) - 1.0 / 3.0).abs() < 1e-6);
    }

    #[test]
    fn nms_keeps_the_best_of_overlapping_boxes() {
        let kept = nms(
            vec![
                face(0.5, 0.5, 0.2, 0.7),
                face(0.51, 0.5, 0.2, 0.9),
                face(0.1, 0.1, 0.1, 0.5),
            ],
            NMS_IOU,
        );
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].score, 0.9);
        assert_eq!(kept[1].score, 0.5);
    }

    #[test]
    fn sizes_align_to_32() {
        assert_eq!(aligned(360), 384);
        assert_eq!(aligned(640), 640);
        assert_eq!(aligned(1), 32);
    }
}
