//! SlimSAM-77-uniform (ADR-0017 decision 2): an encoder for the picture and a decoder for the points.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use app_core::Vec2;
use tract_linalg::multithread::Executor;
use tract_onnx::prelude::*;

use super::{Candidate, MASK_SIDE, OBJECT_CROP_SIDE, ObjectModel, PromptPoint};
use crate::VisionError;
use crate::matte::net::{Net, tensor};
use crate::matte::picture::RgbPicture;

/// Threads of the model (ADR-0017, spike S5: more gain nearly nothing).
pub const OBJECT_THREADS: usize = 6;

/// Masks per run.
const MASKS: usize = 3;
const SIDE: usize = OBJECT_CROP_SIDE as usize;
/// Of the channels the encoder was trained with, for values 0..1.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const SPREAD: [f32; 3] = [0.229, 0.224, 0.225];

/// The object model. The decoder is prepared once per number of points: the label -10, which the export
/// offers for padding, still changes the masks (ADR-0017 "Spike outcome").
#[derive(Debug)]
pub struct SlimSam {
    encoder: Net,
    decoder_file: PathBuf,
    decoders: HashMap<usize, Net>,
    executor: Executor,
}

impl SlimSam {
    /// Loads the two files. `prepare` runs first on each of the [`OBJECT_THREADS`] threads, e.g. to
    /// lower its priority.
    pub fn load(encoder: &Path, decoder: &Path, prepare: fn()) -> Result<Self, VisionError> {
        let executor = Executor::multithread_with_name(OBJECT_THREADS, "object-matte");
        if let Executor::MultiThread(pool) = &executor {
            pool.broadcast(|_| prepare());
        }
        let picture = [("pixel_values", f32::fact([1, 3, SIDE, SIDE]).into())];
        let mut model = Self {
            encoder: Net::load(encoder, &picture, executor.clone())?,
            decoder_file: decoder.to_owned(),
            decoders: HashMap::new(),
            executor,
        };
        // Finds a bad file now. Most prompts have nine points.
        model.decoder(9)?;
        Ok(model)
    }

    /// The decoder for this number of points.
    fn decoder(&mut self, points: usize) -> Result<&Net, VisionError> {
        match self.decoders.entry(points) {
            Entry::Occupied(entry) => Ok(entry.into_mut()),
            Entry::Vacant(entry) => {
                let embedding = f32::fact([1, 256, 64, 64]);
                let inputs = [
                    ("input_points", f32::fact([1, 1, points, 2]).into()),
                    ("input_labels", i64::fact([1, 1, points]).into()),
                    ("image_embeddings", embedding.clone().into()),
                    ("image_positional_embeddings", embedding.into()),
                ];
                let net = Net::load(&self.decoder_file, &inputs, self.executor.clone())?;
                Ok(entry.insert(net))
            }
        }
    }

    /// What the decoder needs to know about the picture: its embeddings.
    fn encoded(&self, crop: &RgbPicture, stop: &AtomicBool) -> Result<[TValue; 2], VisionError> {
        if (crop.width(), crop.height()) != (OBJECT_CROP_SIDE, OBJECT_CROP_SIDE) {
            return Err(VisionError::InvalidImage);
        }
        let pixels = crop.data().as_chunks::<3>().0;
        let planes: Vec<f32> = (0..3)
            .flat_map(|c| {
                let normal = move |p: &[u8; 3]| (f32::from(p[c]) / 255.0 - MEAN[c]) / SPREAD[c];
                pixels.iter().map(normal)
            })
            .collect();
        let input = tensor(&[1, 3, SIDE, SIDE], &planes)?;
        let out = self.encoder.run(tvec!(input.into()), stop)?;
        Ok([
            out.value("image_embeddings")?.clone(),
            out.value("image_positional_embeddings")?.clone(),
        ])
    }

    /// The masks for `points`, each with its label.
    fn decoded(
        &mut self,
        [picture, places]: &[TValue; 2],
        points: &[(Vec2, i64)],
        stop: &AtomicBool,
    ) -> Result<Vec<Candidate>, VisionError> {
        let count = points.len();
        let at: Vec<f32> = points
            .iter()
            .flat_map(|(at, _)| [at.x * SIDE as f32, at.y * SIDE as f32])
            .collect();
        let labels: Vec<i64> = points.iter().map(|(_, label)| *label).collect();
        let inputs = tvec!(
            tensor(&[1, 1, count, 2], &at)?.into(),
            tensor(&[1, 1, count], &labels)?.into(),
            picture.clone(),
            places.clone(),
        );
        let out = self.decoder(count)?.run(inputs, stop)?;
        let ious = out.floats("iou_scores", MASKS)?;
        let masks = out.floats("pred_masks", MASKS * MASK_SIDE * MASK_SIDE)?;
        let candidates = ious
            .iter()
            .zip(masks.as_chunks::<{ MASK_SIDE * MASK_SIDE }>().0);
        Ok(candidates
            .map(|(&iou, logits)| Candidate {
                iou,
                logits: logits.to_vec(),
            })
            .collect())
    }
}

impl ObjectModel for SlimSam {
    fn candidates(
        &mut self,
        crop: &RgbPicture,
        prompts: &[Vec<PromptPoint>],
        cancel: &AtomicBool,
    ) -> Result<Vec<Candidate>, VisionError> {
        let picture = self.encoded(crop, cancel)?;
        let label = |p: &PromptPoint| (p.at, i64::from(p.keep));
        let mut out = Vec::new();
        for prompt in prompts {
            let points: Vec<_> = prompt.iter().map(label).collect();
            out.extend(self.decoded(&picture, &points, cancel)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
