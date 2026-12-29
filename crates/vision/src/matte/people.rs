//! Mattes of people (ADR-0017 decision 1): MODNet on several frames at once, results in frame order.
//!
//! [`ModNet`] runs the model; [`PeopleMattes`] is the worker pool and takes any [`PeopleModel`], so
//! its order, limits and cancellation are tested without one. The results go into a
//! [`MatteFilter`](super::MatteFilter).

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use app_core::Time;
use tract_linalg::multithread::Executor;
use tract_onnx::prelude::*;

use super::filter::MatteInput;
use super::net::{Net, tensor};
use super::picture::RgbPicture;
use crate::VisionError;
use crate::region::GreyImage;

/// Every how many frames the model runs; the filter fills the others (ADR-0017, spike S2).
pub const PEOPLE_STEP: usize = 2;
/// Most frames at a time; more workers are slower together (ADR-0017, spike S2).
const MAX_WORKERS: usize = 6;
/// Frames the pool holds per worker, with or without a matte to make.
const HELD_PER_WORKER: usize = 4;
/// Pixels of the model's input: 672 x 384.
const INPUT_PIXELS: f64 = 672.0 * 384.0;
/// The model's input sizes are multiples of this.
const ALIGN: f64 = 32.0;
/// How long a waiting caller goes without looking at its cancel flag.
const POLL: Duration = Duration::from_millis(50);

/// How many frames to work on at the same time on a computer with this many logical processors.
pub fn people_workers(processors: usize) -> usize {
    (processors * 3 / 10).clamp(1, MAX_WORKERS)
}

/// The size of the mattes for a picture of this size: about 672 x 384 pixels in its aspect, in
/// multiples of 32.
pub fn people_matte_size(width: u32, height: u32) -> (u32, u32) {
    let aspect = f64::from(width.max(1)) / f64::from(height.max(1));
    let side = |length: f64| ((length / ALIGN).round().clamp(2.0, 64.0) * ALIGN) as u32;
    (
        side((INPUT_PIXELS * aspect).sqrt()),
        side((INPUT_PIXELS / aspect).sqrt()),
    )
}

/// Makes a matte of the people in one picture.
pub trait PeopleModel: Send + Sync {
    /// The size of the pictures it takes and of the mattes it gives.
    fn size(&self) -> (u32, u32);
    /// The matte of `picture`, which has [`size`](Self::size). May return
    /// [`VisionError::Cancelled`] early once `stop` is set.
    fn matte(&self, picture: &RgbPicture, stop: &AtomicBool) -> Result<GreyImage, VisionError>;
}

/// MODNet, one thread per call.
#[derive(Debug)]
pub struct ModNet {
    net: Net,
    size: (u32, u32),
}

impl ModNet {
    /// Loads the file at `path` for video of `width x height`.
    pub fn load(path: &Path, width: u32, height: u32) -> Result<Self, VisionError> {
        Self::with_size(path, people_matte_size(width, height))
    }

    fn with_size(path: &Path, size: (u32, u32)) -> Result<Self, VisionError> {
        let fact = f32::fact([1, 3, size.1 as usize, size.0 as usize]);
        let inputs = [("input", fact.into())];
        let net = Net::load(path, &inputs, Executor::SingleThread)?;
        Ok(Self { net, size })
    }
}

impl PeopleModel for ModNet {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn matte(&self, picture: &RgbPicture, stop: &AtomicBool) -> Result<GreyImage, VisionError> {
        let (width, height) = self.size;
        if (picture.width(), picture.height()) != self.size {
            return Err(VisionError::InvalidImage);
        }
        let pixels = picture.data().as_chunks::<3>().0;
        let planes: Vec<f32> = (0..3)
            .flat_map(|c| pixels.iter().map(move |p| f32::from(p[c]) / 127.5 - 1.0))
            .collect();
        let input = tensor(&[1, 3, height as usize, width as usize], &planes)?;
        let out = self.net.run(tvec!(input.into()), stop)?;
        let alpha = out.floats("output", pixels.len())?;
        let data = alpha.iter().map(|a| (a * 255.0 + 0.5) as u8).collect();
        GreyImage::new(width, height, data)
    }
}

/// One frame for [`PeopleMattes::push`].
#[derive(Debug)]
pub struct PeopleFrame {
    /// The source frame's time.
    pub time: Time,
    /// Any size; it is scaled to the model's. Up to a few dozen are held, so hand over small ones.
    pub picture: RgbPicture,
    /// Whether the model runs on it; [`PEOPLE_STEP`].
    pub infer: bool,
    /// The first frame of a new scene.
    pub cut: bool,
}

/// One frame out of [`PeopleMattes`].
#[derive(Debug)]
pub struct PeopleResult {
    /// For [`MatteFilter::push`](super::MatteFilter::push). Without a matte when it was not asked
    /// for or failed; the filter fills it.
    pub input: MatteInput,
    /// Why the model failed on this frame.
    pub error: Option<VisionError>,
}

type Task = (usize, PeopleFrame);

/// Makes the mattes of frames that are [pushed](Self::push) in order, on several threads. Every
/// frame comes out once, in order. Dropping it stops the work within a fraction of a second.
#[derive(Debug)]
pub struct PeopleMattes {
    /// `None` once no more frames come.
    tasks: Option<Sender<Task>>,
    results: Receiver<(usize, PeopleResult)>,
    /// The frames that were not returned yet, from number `returned` on.
    held: VecDeque<Option<PeopleResult>>,
    returned: usize,
    stop: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
}

impl PeopleMattes {
    /// Starts `workers` threads ([`people_workers`]); each calls `prepare` first, e.g. to lower its
    /// priority.
    pub fn new(
        model: Arc<dyn PeopleModel>,
        workers: usize,
        prepare: fn(),
    ) -> std::io::Result<Self> {
        let (tasks, queue) = channel();
        let (done, results) = channel();
        let queue = Arc::new(Mutex::new(queue));
        let mut pool = Self {
            tasks: Some(tasks),
            results,
            held: VecDeque::new(),
            returned: 0,
            stop: Arc::default(),
            workers: Vec::new(),
        };
        for i in 0..workers.max(1) {
            let (model, queue) = (Arc::clone(&model), Arc::clone(&queue));
            let (done, stop) = (done.clone(), Arc::clone(&pool.stop));
            let thread = std::thread::Builder::new().name(format!("people-matte-{i}"));
            pool.workers.push(thread.spawn(move || {
                prepare();
                work(&*model, &queue, &done, &stop);
            })?);
        }
        Ok(pool)
    }

    /// The next frame; returns those that are finished now. Waits while the pool is full.
    ///
    /// Fails only with [`VisionError::Cancelled`], soon after `cancel` was set; drop the pool then.
    pub fn push(
        &mut self,
        frame: PeopleFrame,
        cancel: &AtomicBool,
    ) -> Result<Vec<PeopleResult>, VisionError> {
        let number = self.returned + self.held.len();
        self.held.push_back(None);
        if let Some(tasks) = &self.tasks {
            // The workers end only after this sender.
            let _ = tasks.send((number, frame));
        }
        self.collect(HELD_PER_WORKER * self.workers.len() - 1, cancel)
    }

    /// The frames that are left. Fails like [`push`](Self::push).
    pub fn finish(mut self, cancel: &AtomicBool) -> Result<Vec<PeopleResult>, VisionError> {
        self.tasks = None;
        self.collect(0, cancel)
    }

    /// Takes the results that are there, waiting until at most `most` frames are held.
    fn collect(
        &mut self,
        most: usize,
        cancel: &AtomicBool,
    ) -> Result<Vec<PeopleResult>, VisionError> {
        let mut out = Vec::new();
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(VisionError::Cancelled);
            }
            while let Ok(result) = self.results.try_recv() {
                self.keep(result);
            }
            while let Some(result) = self.held.pop_front_if(|r| r.is_some()) {
                out.extend(result);
                self.returned += 1;
            }
            if self.held.len() <= most {
                return Ok(out);
            }
            match self.results.recv_timeout(POLL) {
                Ok(result) => self.keep(result),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(VisionError::Model("the workers ended".into()));
                }
            }
        }
    }

    fn keep(&mut self, (number, result): (usize, PeopleResult)) {
        self.held[number - self.returned] = Some(result);
    }
}

impl Drop for PeopleMattes {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.tasks = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn work(
    model: &dyn PeopleModel,
    queue: &Mutex<Receiver<Task>>,
    done: &Sender<(usize, PeopleResult)>,
    stop: &AtomicBool,
) {
    loop {
        let task = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok((number, frame)) = task else {
            return;
        };
        if stop.load(Ordering::Relaxed) || done.send((number, result(model, frame, stop))).is_err()
        {
            return;
        }
    }
}

fn result(model: &dyn PeopleModel, frame: PeopleFrame, stop: &AtomicBool) -> PeopleResult {
    let size = model.size();
    let picture = frame.picture.scaled(size.0, size.1);
    let run = || {
        let matte = model.matte(&picture, stop)?;
        if (matte.width, matte.height) != size {
            return Err(VisionError::InvalidImage);
        }
        Ok(matte)
    };
    // A panic in one frame must not leave the caller waiting for it.
    let matte = frame.infer.then(|| {
        catch_unwind(AssertUnwindSafe(run))
            .unwrap_or_else(|_| Err(VisionError::Model("the model panicked".into())))
    });
    let (matte, error) = match matte.transpose() {
        Ok(matte) => (matte, None),
        Err(error) => (None, Some(error)),
    };
    PeopleResult {
        input: MatteInput {
            time: frame.time,
            luma: picture.luma(),
            matte,
            cut: frame.cut,
        },
        error,
    }
}

#[cfg(test)]
mod tests;
