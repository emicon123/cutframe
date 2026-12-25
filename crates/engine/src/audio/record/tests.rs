use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;

use super::*;

const SR: u32 = 48_000;
const MS: u64 = 1_000_000;

fn ms(n: i64) -> Time {
    Time(FLICKS_PER_SECOND / 1000 * n)
}

/// `place_take` (design §5.5.4) on a table of cases.
#[test]
fn takes_are_placed_by_the_capture_time_and_the_first_clock_reading() {
    let p = Time::from_seconds(10);
    // (c0, t1, n1, latency) -> (start, source_in)
    let cases = [
        // The file starts 200 ms before p is audible: the clip starts at p, 200 ms in.
        (0, p, 200 * MS, Time::ZERO, (p, ms(200))),
        // The first reading came 50 ms after p was audible: the lead is still 200 ms.
        (0, p + ms(50), 250 * MS, Time::ZERO, (p, ms(200))),
        // Latency correction: positive moves the take earlier (more of the file skipped).
        (0, p, 200 * MS, ms(30), (p, ms(230))),
        (0, p, 200 * MS, ms(-30), (p, ms(170))),
        // The file starts 100 ms after p was audible: the clip starts 100 ms later.
        (300 * MS, p, 200 * MS, Time::ZERO, (p + ms(100), Time::ZERO)),
    ];
    for (c0, t1, n1, latency, expected) in cases {
        assert_eq!(
            place_take(c0, t1, n1, p, latency, SR),
            expected,
            "c0 {c0} t1 {t1:?} n1 {n1} latency {latency:?}"
        );
    }
    // source_in is a whole number of samples: 10.4 µs rounds to the nearest 48 kHz sample.
    let (_, source_in) = place_take(0, p, 10_400, p, Time::ZERO, SR);
    assert_eq!(source_in, sample_offset(0, SR));
    let (_, source_in) = place_take(0, p, 10_500, p, Time::ZERO, SR);
    assert_eq!(source_in, sample_offset(1, SR));
}

#[test]
fn the_callback_chunks_downmixes_and_counts_lost_frames() {
    let (producer, mut consumer) = rtrb::RingBuffer::new(2);
    let mut callback = InputCallback::new(producer, InputChannel::Mix, 2, SR);
    // 600 stereo frames: left 1.0, right 0.0 -> two chunks (512 + 88).
    let data: Vec<f32> = (0..600).flat_map(|_| [1.0, 0.0]).collect();
    callback.process_at(&data, 1_000);
    let first = consumer.pop().unwrap();
    assert_eq!((first.frames, first.capture_nanos), (512, 1_000));
    assert!(first.samples().iter().all(|&s| s == 0.5));
    let second = consumer.pop().unwrap();
    assert_eq!(second.frames, 88);
    assert_eq!(second.capture_nanos, 1_000 + nanos_of(512, SR));

    // A full ring: the lost frames go to the next chunk that fits.
    callback.process_at(&data[..2 * 100], 0);
    callback.process_at(&data[..2 * 100], 0);
    callback.process_at(&data[..2 * 100], 0);
    assert_eq!(consumer.pop().unwrap().dropped_before, 0);
    assert_eq!(consumer.pop().unwrap().dropped_before, 0);
    callback.process_at(&data[..2 * 10], 0);
    assert_eq!(consumer.pop().unwrap().dropped_before, 100);
}

#[test]
fn input_channels_pick_or_mix() {
    let frame = [0.2f32, 0.6];
    let pick = |channel, data: &[f32], channels| {
        let (producer, mut consumer) = rtrb::RingBuffer::new(1);
        let mut callback = InputCallback::new(producer, channel, channels, SR);
        callback.process_at(data, 0);
        consumer.pop().unwrap().samples[0]
    };
    assert!((pick(InputChannel::Mix, &frame, 2) - 0.4).abs() < 1e-6);
    assert_eq!(pick(InputChannel::First, &frame, 2), 0.2);
    assert_eq!(pick(InputChannel::Second, &frame, 2), 0.6);
    // A mono device: every mode records its only channel.
    assert_eq!(pick(InputChannel::Second, &frame[..1], 1), 0.2);
    assert_eq!(pick(InputChannel::Mix, &frame[..1], 1), 0.2);
    // Integer formats.
    let (producer, mut consumer) = rtrb::RingBuffer::new(1);
    let mut callback = InputCallback::new(producer, InputChannel::First, 1, SR);
    callback.process_at(&[i16::MIN, 0], 0);
    let chunk = consumer.pop().unwrap();
    assert_eq!(&chunk.samples()[..2], &[-1.0, 0.0]);
    assert_eq!(32_768u16.to_f32(), 0.0);
}

#[test]
fn the_first_sample_of_a_take_is_the_first_captured_at_its_start() {
    let chunk = InputChunk {
        capture_nanos: 1_000_000,
        frames: 48,
        ..InputChunk::EMPTY
    };
    assert_eq!(first_sample(&chunk, 0, SR), Some(0));
    // 0.5 ms after the chunk's first sample: 24 samples in.
    assert_eq!(first_sample(&chunk, 1_500_000, SR), Some(24));
    assert_eq!(first_sample(&chunk, 1_500_001, SR), Some(25));
    assert_eq!(first_sample(&chunk, 2_000_000, SR), None);
}

fn temp_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cutframe-record-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

type Events = Arc<Mutex<Vec<RecorderEvent>>>;

fn open(input: SyntheticInput) -> (Recorder, Events) {
    let events: Events = Arc::default();
    let sink = Arc::clone(&events);
    let recorder = Recorder::open(
        Box::new(input),
        None,
        InputChannel::Mix,
        Box::new(move |event| sink.lock().unwrap().push(event)),
    )
    .unwrap();
    (recorder, events)
}

fn synthetic() -> SyntheticInput {
    SyntheticInput {
        sample_rate: SR,
        channels: 2,
        frames: 480,
        value: 0.25,
        lose_after: None,
    }
}

#[test]
fn a_take_is_written_from_its_start_and_kept_on_stop() {
    let (recorder, events) = open(synthetic());
    assert_eq!(recorder.info().sample_rate, SR);
    std::thread::sleep(Duration::from_millis(60));
    let path = temp_path("take.wav");
    let started = monotonic_nanos();
    let reads = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&reads);
    recorder
        .start(StartTake {
            path: path.clone(),
            playhead: Time::from_seconds(2),
            play: true,
            // A timeline that plays at exactly the monotonic clock's pace from 2 s.
            clock: Some(Box::new(move || {
                counted.fetch_add(1, Ordering::Relaxed);
                let now = monotonic_nanos();
                let since = now.checked_sub(started)?;
                // 0.7056 flicks per nanosecond.
                let flicks = i64::try_from(since).ok()? * 7_056 / 10_000;
                Some((Time::from_seconds(2) + Time(flicks), now))
            })),
        })
        .unwrap();
    let accepted = monotonic_nanos();
    assert!(matches!(
        recorder.start(StartTake {
            path: temp_path("other.wav"),
            playhead: Time::ZERO,
            play: false,
            clock: None,
        }),
        Err(RecorderError::Busy)
    ));
    std::thread::sleep(Duration::from_millis(300));
    // A busy CI runner may give the recorder thread few turns in 300 ms: wait for the clock reads
    // the output fit needs.
    let deadline = Instant::now() + Duration::from_secs(20);
    while reads.load(Ordering::Relaxed) < 20 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let take = recorder.stop().unwrap();
    let elapsed = monotonic_nanos() - started;
    assert!(
        take.c0 >= started,
        "nothing before the start is in the file"
    );
    // Within two device buffers of the start, which a busy runner may take its time to accept.
    assert!(take.c0 < accepted + 20 * MS);
    assert!(take.played);
    // The output fit saw the clock run at 1x; the input fit the device's 48 kHz.
    let flicks_per_ns = take.output.slope().expect("the clock was read");
    assert!((flicks_per_ns * 1e9 / FLICKS_PER_SECOND as f64 - 1.0).abs() < 1e-6);
    assert!(take.output.len() > 10);
    let (_, first) = take.output.first().unwrap();
    assert!(first >= Time::from_seconds(2).flicks() as f64);
    let ns_per_sample = take.input.slope().expect("chunks were fitted");
    assert!(
        (ns_per_sample * f64::from(SR) / 1e9 - 1.0).abs() < 0.05,
        "{ns_per_sample} ns per sample"
    );
    assert_eq!(take.input.first(), Some((0.0, take.c0 as f64)));
    // At least the 300 ms slept, and no more than the time the take was open plus two 10 ms
    // device buffers (a slow CI runner oversleeps, so the bound follows the measured time).
    let most = elapsed * u64::from(SR) / 1_000_000_000 + 2 * 480;
    assert!(
        (12_000..=most).contains(&take.frames),
        "{} frames, at most {most}",
        take.frames
    );
    let reader = hound::WavReader::open(&take.path).unwrap();
    assert_eq!(reader.spec().channels, 1);
    assert_eq!(u64::from(reader.duration()), take.frames);
    let samples: Vec<f32> = reader.into_samples().map(Result::unwrap).collect();
    assert!(samples.iter().all(|&s| s == 0.25));
    assert!(matches!(recorder.stop(), Err(RecorderError::NotRecording)));

    let events = events.lock().unwrap();
    let statuses: Vec<RecorderStatus> = events
        .iter()
        .filter_map(|e| match e {
            RecorderEvent::Status(s) => Some(*s),
            RecorderEvent::TakeEnded(_) => None,
        })
        .collect();
    assert!(statuses.iter().any(|s| s.state == RecorderState::Recording));
    assert_eq!(statuses.last().unwrap().state, RecorderState::Monitoring);
    assert!(
        statuses.iter().any(|s| s.peak == 0.25),
        "the input meter runs"
    );
}

#[test]
fn a_discarded_take_is_deleted() {
    let (recorder, _) = open(synthetic());
    let path = temp_path("discarded.wav");
    recorder
        .start(StartTake {
            path: path.clone(),
            playhead: Time::ZERO,
            play: false,
            clock: None,
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    recorder.discard().unwrap();
    assert!(!path.exists());
    assert!(matches!(
        recorder.discard(),
        Err(RecorderError::NotRecording)
    ));
}

#[test]
fn a_lost_device_keeps_the_take_and_closes() {
    let (recorder, events) = open(SyntheticInput {
        lose_after: Some(20),
        ..synthetic()
    });
    let path = temp_path("lost.wav");
    recorder
        .start(StartTake {
            path: path.clone(),
            playhead: Time::ZERO,
            play: false,
            clock: None,
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while recorder.is_open() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!recorder.is_open());
    let events = events.lock().unwrap();
    let take = events
        .iter()
        .find_map(|e| match e {
            RecorderEvent::TakeEnded(take) => Some((**take).clone()),
            RecorderEvent::Status(_) => None,
        })
        .expect("the take was kept");
    assert!(take.frames > 0);
    assert!(path.exists());
    assert_eq!(
        events.last(),
        Some(&RecorderEvent::Status(RecorderStatus {
            state: RecorderState::Closed,
            peak: 0.0,
            recorded: Time::ZERO,
            problem: Some(RecorderProblem::DeviceLost),
        }))
    );
    drop(events);
    assert!(matches!(recorder.stop(), Err(RecorderError::Closed)));
}

#[test]
fn dropped_frames_become_silence_of_the_same_length() {
    let (producer, consumer) = input_ring();
    let events: Events = Arc::default();
    let (_tx, rx) = crossbeam_channel::unbounded();
    let sink = Arc::clone(&events);
    let mut writer = Writer {
        rx,
        consumer,
        error: Arc::new(AtomicBool::new(false)),
        events: Box::new(move |e| sink.lock().unwrap().push(e)),
        sample_rate: SR,
        take: None,
        peak: 0.0,
        problem: None,
        last_status: None,
    };
    let path = temp_path("dropped.wav");
    writer
        .start(StartTake {
            path: path.clone(),
            playhead: Time::ZERO,
            play: false,
            clock: None,
        })
        .unwrap();
    let start = writer.take.as_ref().unwrap().start_nanos;
    let mut callback = InputCallback::new(producer, InputChannel::First, 1, SR);
    callback.process_at(&[0.5f32; 100], start);
    callback.lost = 50;
    callback.process_at(&[0.5f32; 100], start + nanos_of(150, SR));
    writer.drain();
    assert_eq!(writer.problem, Some(RecorderProblem::DroppedAudio));
    let take = writer.finish().unwrap();
    assert_eq!(take.frames, 250);
    let samples: Vec<f32> = hound::WavReader::open(&path)
        .unwrap()
        .into_samples()
        .map(Result::unwrap)
        .collect();
    assert!(samples[..100].iter().all(|&s| s == 0.5));
    assert!(samples[100..150].iter().all(|&s| s == 0.0));
    assert!(samples[150..].iter().all(|&s| s == 0.5));
}
