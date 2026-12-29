//! Cutout models for tests and the e2e build: they need no files and are quick. People are an ellipse
//! in the middle of every picture, an object fills its box with one.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use vision::{
    Candidate, GreyImage, MASK_SIDE, ObjectModel, PeopleModel, PromptPoint, RgbPicture,
    VisionError, people_matte_size,
};

use super::CutoutModels;
use crate::ipc::IpcError;
use crate::ipc::types::CutoutModel;
use crate::models::ModelState;

/// Always there, unless a test says that they have to be downloaded.
#[derive(Debug, Default, Clone)]
pub struct FakeModels {
    pub absent: Arc<AtomicBool>,
}

impl CutoutModels for FakeModels {
    fn state(&self, _: CutoutModel) -> ModelState {
        ModelState {
            downloaded: !self.absent.load(Ordering::Relaxed),
            partial: None,
        }
    }

    fn download(
        &self,
        _: CutoutModel,
        _: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), IpcError> {
        self.absent.store(false, Ordering::Relaxed);
        progress(1, 1);
        Ok(())
    }

    fn people(&self, width: u32, height: u32) -> Result<Arc<dyn PeopleModel>, VisionError> {
        Ok(Arc::new(FakePeople(people_matte_size(width, height))))
    }

    fn object(&self) -> Result<Box<dyn ObjectModel>, VisionError> {
        Ok(Box::new(FakeObject))
    }
}

/// An ellipse around the middle of `width x height` with these radii, in shares of the picture:
/// `inside` in it and `outside` around it, row by row.
fn ellipse<T: Copy>(width: u32, height: u32, radii: [f32; 2], inside: T, outside: T) -> Vec<T> {
    let away = |at: u32, side: u32, radius: f32| ((at as f32 + 0.5) / side as f32 - 0.5) / radius;
    let pixel = |at: u32| {
        let x = away(at % width, width, radii[0]);
        let y = away(at / width, height, radii[1]);
        if x.hypot(y) < 1.0 { inside } else { outside }
    };
    (0..width * height).map(pixel).collect()
}

struct FakePeople((u32, u32));

impl PeopleModel for FakePeople {
    fn size(&self) -> (u32, u32) {
        self.0
    }

    fn matte(&self, _: &RgbPicture, _: &AtomicBool) -> Result<GreyImage, VisionError> {
        let (width, height) = self.0;
        GreyImage::new(width, height, ellipse(width, height, [0.25, 0.4], 255, 0))
    }
}

struct FakeObject;

impl ObjectModel for FakeObject {
    fn candidates(
        &mut self,
        _: &RgbPicture,
        prompts: &[Vec<PromptPoint>],
        _: &AtomicBool,
    ) -> Result<Vec<Candidate>, VisionError> {
        // The points of the second question that belong to the object span half of its box.
        let points = prompts.get(1).or(prompts.first());
        let mut radii = [0.05_f32; 2];
        for point in points.into_iter().flatten().filter(|point| point.keep) {
            for (radius, at) in radii.iter_mut().zip([point.at.x, point.at.y]) {
                *radius = radius.max((at - 0.5).abs() * 2.0);
            }
        }
        let side = MASK_SIDE as u32;
        Ok(vec![Candidate {
            iou: 0.95,
            logits: ellipse(side, side, radii, 10.0, -10.0),
        }])
    }
}
