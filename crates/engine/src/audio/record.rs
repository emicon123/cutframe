//! Voiceover recording (design `audio-basics.md` §5.5, F2.78): the input device, the real-time
//! input callback, the `audio-recorder` thread that writes the take, and the sync math.
//!
//! - [`InputCallback`] runs on the device's thread (real time): it reduces each frame to mono by
//!   [`InputChannel`], cuts the buffer into [`InputChunk`]s stamped with their capture time on
//!   [`monotonic_nanos`] (the clock the output uses) and pushes them into a wait-free `rtrb`
//!   ring. A full ring counts the lost frames and hands the count to the next chunk that fits
//!   (`dropped_before`), so the writer inserts silence and keeps sync. No allocation, lock, I/O
//!   or logging (CLAUDE.md rule 4).
//! - [`Recorder`] owns the `audio-recorder` thread: it opens the device through an
//!   [`InputBackend`] (cpal in the app, a fake in tests), creates and drops the stream (not
//!   `Send`), pops the ring every few milliseconds, measures the input peak, writes the take
//!   (mono 32-bit float WAV, header rewritten every second, so a crash leaves a playable file)
//!   and reports [`RecorderStatus`] at most 30 Hz and on every change.
//! - While writing, the thread fits a line to the input's capture times (file sample → ns) and,
//!   for a take that plays the timeline, one to the output clock (ns → audible timeline time):
//!   [`drift::align_take`] places the take from them and corrects the drift between the two
//!   clocks (`audio-polish.md` §5.5); [`place_take`] is the first-reading placement it falls
//!   back to (`audio-basics.md` §5.5.4).

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use app_core::{FLICKS_PER_SECOND, Time};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};

use super::sample_offset;
use super::wav::WavWriter;
use crate::playback::clock::{init_monotonic, monotonic_nanos};
use drift::LineFit;

/// Frames per [`InputChunk`].
pub const INPUT_CHUNK_FRAMES: usize = 512;
/// Ring capacity in chunks: about 11 s at 48 kHz, so the writer may stall on disk for seconds.
pub const INPUT_RING_CHUNKS: usize = 1024;
/// How often the writer wakes up to drain the ring.
const DRAIN_INTERVAL: Duration = Duration::from_millis(5);
/// The shortest gap between two status reports (at most 30 Hz).
const STATUS_INTERVAL: Duration = Duration::from_millis(33);
/// The take's header is rewritten this often.
const FLUSH_INTERVAL: Duration = Duration::from_secs(1);
const NANOS_PER_SECOND: u128 = 1_000_000_000;

pub mod drift;

/// Which input channel becomes the mono recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputChannel {
    /// The average of the first two channels (the only one of a mono device).
    #[default]
    Mix,
    First,
    /// The second channel; the first on a mono device.
    Second,
}

/// Mono input samples of one piece of a device buffer.
#[derive(Clone, Copy)]
pub struct InputChunk {
    /// Monotonic capture time ([`monotonic_nanos`]) of `samples[0]`.
    pub capture_nanos: u64,
    /// `<= INPUT_CHUNK_FRAMES`.
    pub frames: u16,
    /// Frames lost to a full ring just before this chunk.
    pub dropped_before: u32,
    pub samples: [f32; INPUT_CHUNK_FRAMES],
}

impl std::fmt::Debug for InputChunk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputChunk")
            .field("capture_nanos", &self.capture_nanos)
            .field("frames", &self.frames)
            .field("dropped_before", &self.dropped_before)
            .finish_non_exhaustive()
    }
}

impl InputChunk {
    const EMPTY: InputChunk = InputChunk {
        capture_nanos: 0,
        frames: 0,
        dropped_before: 0,
        samples: [0.0; INPUT_CHUNK_FRAMES],
    };

    fn samples(&self) -> &[f32] {
        &self.samples[..usize::from(self.frames)]
    }
}

pub type InputProducer = rtrb::Producer<InputChunk>;
pub type InputConsumer = rtrb::Consumer<InputChunk>;

/// A new input ring.
pub fn input_ring() -> (InputProducer, InputConsumer) {
    rtrb::RingBuffer::new(INPUT_RING_CHUNKS)
}

/// A device sample format the input converts from.
pub trait InputSample: Copy + Send + 'static {
    fn to_f32(self) -> f32;
}

impl InputSample for f32 {
    fn to_f32(self) -> f32 {
        self
    }
}

impl InputSample for i16 {
    fn to_f32(self) -> f32 {
        f32::from(self) / 32_768.0
    }
}

impl InputSample for i32 {
    fn to_f32(self) -> f32 {
        (f64::from(self) / 2_147_483_648.0) as f32
    }
}

impl InputSample for u16 {
    fn to_f32(self) -> f32 {
        (f32::from(self) - 32_768.0) / 32_768.0
    }
}

/// The real-time input callback (see the module docs).
pub struct InputCallback {
    producer: InputProducer,
    channel: InputChannel,
    channels: usize,
    sample_rate: u32,
    /// Frames lost to a full ring since the last chunk that fit.
    lost: u32,
}

impl std::fmt::Debug for InputCallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputCallback")
            .field("channel", &self.channel)
            .field("channels", &self.channels)
            .field("sample_rate", &self.sample_rate)
            .finish_non_exhaustive()
    }
}

impl InputCallback {
    /// A callback for a device with `channels` channels (at least 1) at `sample_rate`.
    pub fn new(
        producer: InputProducer,
        channel: InputChannel,
        channels: usize,
        sample_rate: u32,
    ) -> Self {
        init_monotonic();
        Self {
            producer,
            channel,
            channels: channels.max(1),
            sample_rate: sample_rate.max(1),
            lost: 0,
        }
    }

    /// One device buffer, as the cpal stream calls it: the capture time comes from the
    /// callback's timestamps mirrored onto [`monotonic_nanos`].
    pub fn process<T: InputSample>(&mut self, data: &[T], info: &cpal::InputCallbackInfo) {
        let now = monotonic_nanos();
        let timestamp = info.timestamp();
        let age = timestamp
            .callback
            .checked_duration_since(timestamp.capture)
            .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
        self.process_at(data, now.saturating_sub(age));
    }

    /// One device buffer (interleaved, `channels` per frame) whose first frame was captured at
    /// `capture_nanos`.
    pub fn process_at<T: InputSample>(&mut self, data: &[T], capture_nanos: u64) {
        let channels = self.channels;
        let frames = data.len() / channels;
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(INPUT_CHUNK_FRAMES);
            let offset = (done as u128 * NANOS_PER_SECOND / u128::from(self.sample_rate)) as u64;
            let mut chunk = InputChunk {
                capture_nanos: capture_nanos + offset,
                frames: n as u16,
                dropped_before: self.lost,
                ..InputChunk::EMPTY
            };
            let frames_in = &data[done * channels..(done + n) * channels];
            for (out, frame) in chunk
                .samples
                .iter_mut()
                .zip(frames_in.chunks_exact(channels))
            {
                *out = self.reduce(frame);
            }
            if self.producer.push(chunk).is_ok() {
                self.lost = 0;
            } else {
                self.lost = self.lost.saturating_add(n as u32);
            }
            done += n;
        }
    }

    fn reduce<T: InputSample>(&self, frame: &[T]) -> f32 {
        let first = frame[0].to_f32();
        let second = frame.get(1).map(|s| s.to_f32());
        match (self.channel, second) {
            (InputChannel::Mix, Some(second)) => 0.5 * (first + second),
            (InputChannel::Second, Some(second)) => second,
            _ => first,
        }
    }
}

/// An input device as the device picker lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDevice {
    /// cpal's device id in its `Display` form (stable across runs).
    pub id: String,
    /// The device description for display (OS text).
    pub name: String,
    pub is_default: bool,
    pub channels: u16,
}

/// The input devices of the default host, the default one first.
pub fn list_inputs() -> Result<Vec<InputDevice>, String> {
    let host = cpal::default_host();
    let default_id = host
        .default_input_device()
        .and_then(|device| device.id().ok())
        .map(|id| id.to_string());
    let devices = host
        .input_devices()
        .map_err(|err| format!("cannot list input devices: {err}"))?;
    let mut list: Vec<InputDevice> = devices
        .filter_map(|device| {
            let id = device.id().ok()?.to_string();
            let name = device
                .description()
                .map_or_else(|_| id.clone(), |d| d.name().to_owned());
            let channels = device
                .default_input_config()
                .map_or(0, |config| config.channels());
            Some(InputDevice {
                is_default: default_id.as_deref() == Some(id.as_str()),
                id,
                name,
                channels,
            })
        })
        .collect();
    list.sort_by_key(|device| !device.is_default);
    Ok(list)
}

/// Why an input could not be opened.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
    #[error("no input device")]
    NoDevice,
    #[error("no input device {0}")]
    NotFound(String),
    /// The operating system denied access (Windows privacy setting).
    #[error("microphone access denied: {0}")]
    Blocked(String),
    #[error("{0}")]
    Failed(String),
}

/// An opened input: its description and the guard that keeps the stream running (dropped on the
/// recorder thread).
pub struct OpenedInput {
    pub id: String,
    pub name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub guard: Box<dyn Any>,
}

impl std::fmt::Debug for OpenedInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenedInput")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .finish_non_exhaustive()
    }
}

/// Opens input streams; called on the recorder thread. The stream feeds an [`InputCallback`]
/// built over `producer`, and sets `error` when the device is lost.
pub trait InputBackend: Send + 'static {
    fn open(
        &mut self,
        device: Option<&str>,
        channel: InputChannel,
        producer: InputProducer,
        error: Arc<AtomicBool>,
    ) -> Result<OpenedInput, OpenError>;
}

/// The real devices through cpal (WASAPI shared mode on Windows, CoreAudio on macOS), each with
/// its default input configuration.
#[derive(Debug, Default, Clone, Copy)]
pub struct CpalInput;

fn blocked(err: &cpal::Error) -> bool {
    let text = err.to_string().to_ascii_lowercase();
    err.kind() == cpal::ErrorKind::PermissionDenied
        || text.contains("access is denied")
        || text.contains("0x80070005")
}

fn open_error(context: &str, err: &cpal::Error) -> OpenError {
    if blocked(err) {
        OpenError::Blocked(format!("{context}: {err}"))
    } else {
        OpenError::Failed(format!("{context}: {err}"))
    }
}

impl InputBackend for CpalInput {
    fn open(
        &mut self,
        device: Option<&str>,
        channel: InputChannel,
        producer: InputProducer,
        error: Arc<AtomicBool>,
    ) -> Result<OpenedInput, OpenError> {
        let host = cpal::default_host();
        let device = match device {
            Some(id) => {
                let parsed: cpal::DeviceId =
                    id.parse().map_err(|_| OpenError::NotFound(id.to_owned()))?;
                host.device_by_id(&parsed)
                    .ok_or_else(|| OpenError::NotFound(id.to_owned()))?
            }
            None => host.default_input_device().ok_or(OpenError::NoDevice)?,
        };
        let id = device
            .id()
            .map_or_else(|_| String::new(), |id| id.to_string());
        let name = device
            .description()
            .map_or_else(|_| id.clone(), |d| d.name().to_owned());
        let supported = device
            .default_input_config()
            .map_err(|err| open_error("no input configuration", &err))?;
        let config = supported.config();
        let callback = InputCallback::new(
            producer,
            channel,
            usize::from(config.channels),
            config.sample_rate,
        );
        // Runs on the stream's thread: only an atomic store.
        let on_error = move |err: cpal::Error| {
            use cpal::ErrorKind as K;
            if !matches!(err.kind(), K::Xrun | K::RealtimeDenied) {
                error.store(true, Ordering::Release);
            }
        };
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&device, config, callback, on_error),
            cpal::SampleFormat::I16 => build::<i16>(&device, config, callback, on_error),
            cpal::SampleFormat::I32 => build::<i32>(&device, config, callback, on_error),
            cpal::SampleFormat::U16 => build::<u16>(&device, config, callback, on_error),
            other => {
                return Err(OpenError::Failed(format!(
                    "unsupported input sample format {other:?}"
                )));
            }
        }?;
        stream
            .play()
            .map_err(|err| open_error("cannot start the input", &err))?;
        Ok(OpenedInput {
            id,
            name,
            sample_rate: config.sample_rate,
            channels: config.channels,
            guard: Box::new(stream),
        })
    }
}

fn build<T: InputSample + cpal::SizedSample>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut callback: InputCallback,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, OpenError> {
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], info: &cpal::InputCallbackInfo| callback.process(data, info),
            on_error,
            None,
        )
        .map_err(|err| open_error("cannot open the input", &err))
}

/// Maps a take onto the timeline (design `audio-basics.md` §5.5.4). `c0`: capture time of file
/// sample 0; `(t1, n1)`: the first clock reading of the take's playback (timeline time audible at
/// monotonic `n1`); `p`: the playhead where playback started; `latency`: the user's correction
/// (positive moves the take earlier); `rate`: the file's sample rate. All nanoseconds are
/// [`monotonic_nanos`]. Returns `(clip start, source_in)`: the clip starts at `p` and skips the
/// pre-roll when the file starts before `p` was audible (the normal case), else it starts later
/// with `source_in = 0`. `source_in` is a whole number of file samples.
pub fn place_take(c0: u64, t1: Time, n1: u64, p: Time, latency: Time, rate: u32) -> (Time, Time) {
    let nanos = i128::from(n1) - i128::from(c0);
    let file_at_n1 = nanos * i128::from(FLICKS_PER_SECOND) / NANOS_PER_SECOND as i128;
    let lead = file_at_n1 - i128::from((t1 - p).flicks());
    let source_in = lead + i128::from(latency.flicks());
    let to_time = |flicks: i128| Time(i64::try_from(flicks).unwrap_or(i64::MAX));
    if source_in >= 0 {
        // Rounded to the nearest file sample.
        let rate = i128::from(rate.max(1));
        let fps = i128::from(FLICKS_PER_SECOND);
        let samples = (source_in * rate + fps / 2) / fps;
        let samples = i64::try_from(samples).unwrap_or(i64::MAX);
        (p, sample_offset(samples, rate as u32))
    } else {
        (p + to_time(-source_in), Time::ZERO)
    }
}

/// The recorder's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecorderState {
    Monitoring,
    Recording,
    Closed,
}

/// A problem that stays reported until the next take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecorderProblem {
    /// The input device was removed or failed; an active take was finished and kept.
    DeviceLost,
    /// The take could not be written (disk full, file locked); it ends where writing stopped.
    WriteFailed,
    /// The writer fell more than 11 s behind; silence of the lost length was written in place.
    DroppedAudio,
}

/// What the recorder reports (at most 30 Hz, and on every state change).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecorderStatus {
    pub state: RecorderState,
    /// Input peak since the previous status, linear, mono.
    pub peak: f32,
    /// Length of the take so far (0 while monitoring).
    pub recorded: Time,
    pub problem: Option<RecorderProblem>,
}

/// A finished take: the file and what places it on the timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct Take {
    pub path: PathBuf,
    pub sample_rate: u32,
    /// Frames in the file.
    pub frames: u64,
    /// Capture time of file sample 0 (the start time when nothing was captured).
    pub c0: u64,
    /// When the take started ([`monotonic_nanos`]).
    pub start_nanos: u64,
    /// The playhead where the take started (and its playback, if it played).
    pub playhead: Time,
    /// The take played the timeline (`StartTake::play`).
    pub played: bool,
    /// The input clock: (file sample index of each written chunk, its capture nanoseconds).
    pub input: LineFit,
    /// The output clock while the take played: (monotonic nanoseconds, audible timeline time in
    /// flicks) of every advancing clock reading; empty when it never became audible.
    pub output: LineFit,
}

/// What the recorder thread reports (called on that thread; must not block for long).
#[derive(Debug, Clone, PartialEq)]
pub enum RecorderEvent {
    Status(RecorderStatus),
    /// The device was lost during a take: the take was finished and kept (as if stopped).
    TakeEnded(Box<Take>),
}

/// The audible timeline time now and the [`monotonic_nanos`] it was computed for, or `None`
/// before the take's playback is audible (and for another play session).
pub type ClockProbe = Box<dyn Fn() -> Option<(Time, u64)> + Send>;

/// A take to start.
pub struct StartTake {
    /// Created (truncated) as the take's file.
    pub path: PathBuf,
    /// The playhead (where playback starts when the take plays).
    pub playhead: Time,
    /// The take plays the timeline (`audio-polish.md` §5.4); false: the transport stays paused
    /// and the take goes at the playhead.
    pub play: bool,
    /// Polled every few milliseconds while the take runs (the output fit); `None` without
    /// playback.
    pub clock: Option<ClockProbe>,
}

impl std::fmt::Debug for StartTake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StartTake")
            .field("path", &self.path)
            .field("playhead", &self.playhead)
            .field("play", &self.play)
            .finish_non_exhaustive()
    }
}

/// Why a recorder command failed.
#[derive(Debug, thiserror::Error)]
pub enum RecorderError {
    /// The recorder thread ended (device lost).
    #[error("the recorder is closed")]
    Closed,
    #[error("already recording")]
    Busy,
    #[error("not recording")]
    NotRecording,
    #[error("cannot create the take: {0}")]
    Io(#[from] std::io::Error),
}

enum Msg {
    Start(StartTake, Sender<Result<(), RecorderError>>),
    Stop(Sender<Result<Take, RecorderError>>),
    Discard(Sender<Result<(), RecorderError>>),
    Shutdown,
}

/// The open input, as [`Recorder::info`] describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecorderInfo {
    pub input: String,
    pub name: String,
    pub sample_rate: u32,
    pub channels: u16,
}

/// The `audio-recorder` thread (see the module docs). Dropping it discards an active take and
/// closes the device.
pub struct Recorder {
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
    info: RecorderInfo,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

impl Recorder {
    /// Starts the recorder thread and opens `device` (`None` = the default input) through
    /// `backend`; blocks until the device is open (or failed). `events` is called on the
    /// recorder thread.
    pub fn open(
        mut backend: Box<dyn InputBackend>,
        device: Option<String>,
        channel: InputChannel,
        events: Box<dyn Fn(RecorderEvent) + Send>,
    ) -> Result<Self, OpenError> {
        init_monotonic();
        let (tx, rx) = crossbeam_channel::unbounded();
        let (opened_tx, opened_rx) = crossbeam_channel::bounded(1);
        let thread = std::thread::Builder::new()
            .name("audio-recorder".into())
            .spawn(move || {
                let (producer, consumer) = input_ring();
                let error = Arc::new(AtomicBool::new(false));
                let opened =
                    match backend.open(device.as_deref(), channel, producer, Arc::clone(&error)) {
                        Ok(opened) => opened,
                        Err(err) => {
                            let _ = opened_tx.send(Err(err));
                            return;
                        }
                    };
                let info = RecorderInfo {
                    input: opened.id.clone(),
                    name: opened.name.clone(),
                    sample_rate: opened.sample_rate,
                    channels: opened.channels,
                };
                let _ = opened_tx.send(Ok(info));
                let writer = Writer {
                    rx,
                    consumer,
                    error,
                    events,
                    sample_rate: opened.sample_rate.max(1),
                    take: None,
                    peak: 0.0,
                    problem: None,
                    last_status: None,
                };
                tracing::info!(input = %opened.name, rate = opened.sample_rate, "recorder opened");
                writer.run();
                // The stream stops here, on its own thread.
                drop(opened.guard);
            })
            .map_err(|err| OpenError::Failed(format!("cannot start the recorder: {err}")))?;
        match opened_rx.recv() {
            Ok(Ok(info)) => Ok(Self {
                tx,
                thread: Some(thread),
                info,
            }),
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(err)
            }
            Err(_) => {
                let _ = thread.join();
                Err(OpenError::Failed("the recorder thread ended".into()))
            }
        }
    }

    pub fn info(&self) -> &RecorderInfo {
        &self.info
    }

    fn ask<T>(
        &self,
        msg: impl FnOnce(Sender<Result<T, RecorderError>>) -> Msg,
    ) -> Result<T, RecorderError> {
        let (reply, answer) = crossbeam_channel::bounded(1);
        self.tx
            .send(msg(reply))
            .map_err(|_| RecorderError::Closed)?;
        answer.recv().map_err(|_| RecorderError::Closed)?
    }

    /// Starts a take now: the file is created and writing begins with the samples captured from
    /// now on. Returns once the file exists.
    pub fn start(&self, take: StartTake) -> Result<(), RecorderError> {
        self.ask(|reply| Msg::Start(take, reply))
    }

    /// Ends the take: writes what was captured so far, finishes the file. The recorder keeps
    /// monitoring.
    pub fn stop(&self) -> Result<Take, RecorderError> {
        self.ask(Msg::Stop)
    }

    /// Ends the take and deletes its file.
    pub fn discard(&self) -> Result<(), RecorderError> {
        self.ask(Msg::Discard)
    }

    /// The recorder thread is still running (false after the device was lost).
    pub fn is_open(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("the recorder thread panicked");
        }
    }
}

/// The take being written.
struct Active {
    path: PathBuf,
    writer: Option<WavWriter>,
    start_nanos: u64,
    playhead: Time,
    play: bool,
    clock: Option<ClockProbe>,
    input: LineFit,
    output: LineFit,
    /// The last clock reading's timeline time: only advancing readings are fitted (an underrun
    /// or the end freezes the clock).
    last_reading: Option<Time>,
    /// Capture time of file sample 0, once the first sample is written.
    c0: Option<u64>,
    last_flush: Instant,
}

struct Writer {
    rx: Receiver<Msg>,
    consumer: InputConsumer,
    error: Arc<AtomicBool>,
    events: Box<dyn Fn(RecorderEvent) + Send>,
    sample_rate: u32,
    take: Option<Active>,
    /// Input peak since the last status.
    peak: f32,
    problem: Option<RecorderProblem>,
    last_status: Option<Instant>,
}

impl Writer {
    fn run(mut self) {
        loop {
            match self.rx.recv_timeout(DRAIN_INTERVAL) {
                Ok(Msg::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                    self.discard();
                    return;
                }
                Ok(msg) => self.handle(msg),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.drain();
            if self.error.load(Ordering::Acquire) {
                self.device_lost();
                return;
            }
            self.poll_clock();
            self.flush_if_due();
            let due = self
                .last_status
                .is_none_or(|at| at.elapsed() >= STATUS_INTERVAL);
            if due {
                self.status();
            }
        }
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Start(start, reply) => {
                let result = self.start(start);
                let _ = reply.send(result);
                self.status();
            }
            Msg::Stop(reply) => {
                self.drain();
                let result = self.finish().ok_or(RecorderError::NotRecording);
                let _ = reply.send(result);
                self.status();
            }
            Msg::Discard(reply) => {
                let result = if self.take.is_some() {
                    self.discard();
                    Ok(())
                } else {
                    Err(RecorderError::NotRecording)
                };
                let _ = reply.send(result);
                self.status();
            }
            Msg::Shutdown => {}
        }
    }

    fn start(&mut self, start: StartTake) -> Result<(), RecorderError> {
        if self.take.is_some() {
            return Err(RecorderError::Busy);
        }
        let start_nanos = monotonic_nanos();
        let writer = WavWriter::float_mono(&start.path, self.sample_rate)?;
        self.problem = None;
        self.take = Some(Active {
            path: start.path,
            writer: Some(writer),
            start_nanos,
            playhead: start.playhead,
            play: start.play,
            clock: start.clock,
            // Nominal slopes: ns per file sample, timeline flicks per ns.
            input: LineFit::new(1e9 / f64::from(self.sample_rate.max(1))),
            output: LineFit::new(FLICKS_PER_SECOND as f64 / 1e9),
            last_reading: None,
            c0: None,
            last_flush: Instant::now(),
        });
        tracing::info!("recording started");
        Ok(())
    }

    /// Pops every chunk in the ring: peaks, and the take's samples.
    fn drain(&mut self) {
        while let Ok(chunk) = self.consumer.pop() {
            let samples = chunk.samples();
            self.peak = samples.iter().fold(self.peak, |peak, s| peak.max(s.abs()));
            let rate = self.sample_rate;
            let Some(take) = &mut self.take else {
                continue;
            };
            let Some(writer) = &mut take.writer else {
                continue;
            };
            let (skip, captured) = match take.c0 {
                Some(_) => {
                    if chunk.dropped_before > 0 {
                        self.problem = Some(RecorderProblem::DroppedAudio);
                        if let Err(err) = writer.write_silence(chunk.dropped_before as usize) {
                            tracing::warn!(%err, "cannot write the take");
                            self.problem = Some(RecorderProblem::WriteFailed);
                            take.writer = None;
                            continue;
                        }
                    }
                    (0, chunk.capture_nanos)
                }
                None => {
                    // Samples captured before the take started are not part of it.
                    let Some(skip) = first_sample(&chunk, take.start_nanos, rate) else {
                        continue;
                    };
                    let c0 = chunk.capture_nanos + nanos_of(skip as u64, rate);
                    take.c0 = Some(c0);
                    (skip, c0)
                }
            };
            // Dropped audio was written as silence, so the index stays in step with capture.
            take.input.add(writer.frames() as f64, captured as f64);
            if let Err(err) = writer.write(&samples[skip..]) {
                tracing::warn!(%err, "cannot write the take");
                self.problem = Some(RecorderProblem::WriteFailed);
                take.writer = None;
            }
        }
    }

    fn poll_clock(&mut self) {
        if let Some(take) = &mut self.take {
            take.poll_clock();
        }
    }

    fn flush_if_due(&mut self) {
        let Some(take) = &mut self.take else { return };
        if take.last_flush.elapsed() < FLUSH_INTERVAL {
            return;
        }
        take.last_flush = Instant::now();
        if let Some(writer) = &mut take.writer
            && let Err(err) = writer.flush()
        {
            tracing::warn!(%err, "cannot write the take");
            self.problem = Some(RecorderProblem::WriteFailed);
            take.writer = None;
        }
    }

    /// Finishes the active take (if any) and returns it.
    fn finish(&mut self) -> Option<Take> {
        let mut take = self.take.take()?;
        take.poll_clock();
        let frames = take.writer.as_ref().map_or(0, WavWriter::frames);
        if let Some(writer) = take.writer.take()
            && let Err(err) = writer.finalize()
        {
            tracing::warn!(%err, "cannot finish the take");
            self.problem = Some(RecorderProblem::WriteFailed);
        }
        tracing::info!(frames, path = %take.path.display(), "recording stopped");
        Some(Take {
            frames,
            sample_rate: self.sample_rate,
            c0: take.c0.unwrap_or(take.start_nanos),
            start_nanos: take.start_nanos,
            playhead: take.playhead,
            played: take.play,
            input: take.input,
            output: take.output,
            path: take.path,
        })
    }

    fn discard(&mut self) {
        if let Some(mut take) = self.take.take() {
            drop(take.writer.take());
            if let Err(err) = std::fs::remove_file(&take.path) {
                tracing::warn!(%err, "cannot delete the discarded take");
            }
            tracing::info!("recording discarded");
        }
    }

    fn device_lost(&mut self) {
        tracing::warn!("the input device was lost");
        self.problem = Some(RecorderProblem::DeviceLost);
        if let Some(take) = self.finish() {
            (self.events)(RecorderEvent::TakeEnded(Box::new(take)));
        }
        (self.events)(RecorderEvent::Status(RecorderStatus {
            state: RecorderState::Closed,
            peak: 0.0,
            recorded: Time::ZERO,
            problem: self.problem,
        }));
    }

    fn status(&mut self) {
        self.last_status = Some(Instant::now());
        let (state, frames) = match &self.take {
            Some(take) => (
                RecorderState::Recording,
                take.writer.as_ref().map_or(0, WavWriter::frames),
            ),
            None => (RecorderState::Monitoring, 0),
        };
        let status = RecorderStatus {
            state,
            peak: std::mem::take(&mut self.peak),
            recorded: sample_offset(frames as i64, self.sample_rate),
            problem: self.problem,
        };
        (self.events)(RecorderEvent::Status(status));
    }
}

impl Active {
    /// Adds the clock reading to the output fit if it advanced.
    fn poll_clock(&mut self) {
        let Some(clock) = &self.clock else { return };
        if let Some((time, nanos)) = clock()
            && self.last_reading.is_none_or(|last| time > last)
        {
            self.last_reading = Some(time);
            self.output.add(nanos as f64, time.flicks() as f64);
        }
    }
}

/// Nanoseconds of `samples` samples at `rate`.
fn nanos_of(samples: u64, rate: u32) -> u64 {
    (u128::from(samples) * NANOS_PER_SECOND / u128::from(rate.max(1))) as u64
}

/// The first sample of `chunk` captured at or after `start`, `None` if the whole chunk is
/// earlier.
fn first_sample(chunk: &InputChunk, start: u64, rate: u32) -> Option<usize> {
    let frames = usize::from(chunk.frames);
    if chunk.capture_nanos >= start {
        return (frames > 0).then_some(0);
    }
    let before = u128::from(start - chunk.capture_nanos);
    // ceil(before x rate / 1e9)
    let skip = (before * u128::from(rate)).div_ceil(NANOS_PER_SECOND);
    let skip = usize::try_from(skip).unwrap_or(usize::MAX);
    (skip < frames).then_some(skip)
}

/// Opens nothing: a source of synthetic input for tests and machines without a microphone. Each
/// `open` starts a thread that feeds `chunks` buffers of `frames` frames at `sample_rate` in
/// real time through an [`InputCallback`], with true capture times; the guard stops it.
#[derive(Debug, Clone)]
pub struct SyntheticInput {
    pub sample_rate: u32,
    pub channels: u16,
    /// Frames per device buffer.
    pub frames: usize,
    /// The value of every sample (each channel).
    pub value: f32,
    /// Set to simulate a lost device after this many buffers.
    pub lose_after: Option<usize>,
}

struct StopOnDrop(Arc<AtomicBool>, Option<JoinHandle<()>>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        if let Some(thread) = self.1.take() {
            let _ = thread.join();
        }
    }
}

impl InputBackend for SyntheticInput {
    fn open(
        &mut self,
        device: Option<&str>,
        channel: InputChannel,
        producer: InputProducer,
        error: Arc<AtomicBool>,
    ) -> Result<OpenedInput, OpenError> {
        if let Some(device) = device
            && device != "synthetic"
        {
            return Err(OpenError::NotFound(device.to_owned()));
        }
        let config = self.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            let channels = usize::from(config.channels.max(1));
            let mut callback = InputCallback::new(producer, channel, channels, config.sample_rate);
            let buffer = vec![config.value; config.frames * channels];
            let period = nanos_of(config.frames as u64, config.sample_rate);
            let start = monotonic_nanos();
            let mut index = 0u64;
            while !stopping.load(Ordering::Relaxed) {
                if config.lose_after.is_some_and(|n| index as usize >= n) {
                    error.store(true, Ordering::Release);
                    return;
                }
                let capture = start + index * period;
                let due = capture + period;
                let now = monotonic_nanos();
                if due > now {
                    std::thread::sleep(Duration::from_nanos(due - now));
                }
                callback.process_at(&buffer, capture);
                index += 1;
            }
        });
        Ok(OpenedInput {
            id: "synthetic".into(),
            name: "Synthetic input".into(),
            sample_rate: self.sample_rate,
            channels: self.channels,
            guard: Box::new(StopOnDrop(stop, Some(thread))),
        })
    }
}

/// Deletes `path` if it exists (a take that could not be added).
pub fn remove_take(path: &Path) {
    if let Err(err) = std::fs::remove_file(path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%err, path = %path.display(), "cannot delete the take");
    }
}

#[cfg(test)]
mod tests;
