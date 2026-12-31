use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use app_core::MediaId;
use app_core::media::{ColorInfo, MediaPath};

use super::*;
use crate::export::encoders::EncoderKind;
use crate::media::patch::stored_frames;
use crate::media::{fingerprint, probe};

const OPENH264: EncoderCandidate = EncoderCandidate {
    codec: VideoCodec::H264,
    kind: EncoderKind::OpenH264,
    options: OptionSet::Safe,
};

#[derive(Default)]
struct Observer {
    cancel: AtomicBool,
    /// Cancels in front of this frame.
    stop_at: Option<usize>,
    seen: std::sync::Mutex<Vec<f32>>,
}

impl ProxyObserver for Observer {
    fn cancel_flag(&self) -> &AtomicBool {
        &self.cancel
    }

    fn progress(&self, done: f32) {
        self.seen.lock().unwrap().push(done);
    }

    fn checkpoint(&self) {
        if self.stop_at == Some(self.seen.lock().unwrap().len()) {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("cutframe-upscaled-{}", MediaId::new()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn asset(path: &Path) -> MediaAsset {
    let probed = probe(path).unwrap();
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: fingerprint(path).unwrap(),
        info: probed.info,
    }
}

fn fixture(name: &str) -> MediaAsset {
    asset(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/media")
            .join(name),
    )
}

fn ms(ms: i64) -> Time {
    Time::from_flicks(ms * app_core::FLICKS_PER_SECOND / 1000)
}

/// A network that adds nothing: the result is the smooth enlargement.
fn plain() -> UpscaleModel {
    let mut bytes = UpscaleModel::synthetic(16, 1, 1).to_bytes();
    bytes[16..].fill(0);
    UpscaleModel::from_bytes(&bytes).unwrap()
}

/// Times and planes of the frames of `asset` in `range`.
type Frames = Vec<(Time, (usize, usize), [Vec<u16>; 3])>;

fn frames(asset: &MediaAsset, range: Range<Time>) -> Frames {
    let mut frames = Vec::new();
    let path = Path::new(&asset.path.absolute);
    let cancel = AtomicBool::new(false);
    stored_frames(path, asset, range, &cancel, &mut |frame| {
        frames.push((frame.time, frame.size, frame.planes.clone()));
        ControlFlow::Continue(())
    })
    .unwrap();
    frames
}

fn mean(values: impl ExactSizeIterator<Item = f64>) -> f64 {
    let count = values.len() as f64;
    values.sum::<f64>() / count
}

#[test]
fn the_file_has_the_same_frames_at_the_same_times_in_the_same_colours() {
    let gpu = Arc::new(GpuContext::for_tests().unwrap());
    let folder = Folder::new();
    let range = ms(200)..ms(600);
    // BT.601 by its height; turned, with a variable frame rate; full range.
    for name in ["h264-aac.mp4", "hevc-portrait-cw90-vfr.mov", "mjpeg.avi"] {
        let source = fixture(name);
        let video = source.info.video.clone().unwrap();
        let path = folder.0.join(format!("{name}.mp4"));
        let observer = Observer::default();
        let made = make_upscaled(
            &gpu,
            &plain(),
            &source,
            range.clone(),
            &[OPENH264],
            &path,
            &observer,
        )
        .unwrap();
        let result = asset(&path);
        let info = result.info.video.clone().unwrap();
        assert_eq!((info.width, info.height), made.size, "{name}");
        assert_eq!(made.size, (video.width * 2, video.height * 2), "{name}");
        assert_eq!(info.rotation, Rotation::None, "{name}: as stored");
        assert_eq!(matrix(&info), matrix(&video), "{name}");
        assert!(info.color.matrix.is_some(), "{name}: not left to a guess");
        let codes = |v: &VideoStreamInfo| {
            ColorRange::from_tag(v.color.range.as_deref(), &v.pixel_format, false)
        };
        assert_eq!(codes(&info), codes(&video), "{name}");
        assert!(result.info.audio.is_empty());

        let before = frames(&source, range.clone());
        let after = frames(&result, Time::ZERO..Time::from_seconds(60));
        assert_eq!(before.len(), after.len(), "{name}");
        assert_eq!(made.frames as usize, after.len(), "{name}");
        assert_eq!((made.start, made.end), (before[0].0, range.end), "{name}");
        for (n, (a, b)) in before.iter().zip(&after).enumerate() {
            let off = (a.0 - made.start - b.0).as_seconds_f64().abs();
            assert!(off < 0.0011, "{name} frame {n}: {off} s off");
            for plane in 0..3 {
                let average = |p: &Vec<u16>| mean(p.iter().map(|v| f64::from(*v)));
                let off = average(&a.2[plane]) - average(&b.2[plane]);
                assert!(off.abs() < 1.0, "{name} frame {n} plane {plane}: {off}");
            }
            // Pixel by pixel, made small again.
            let (width, height) = a.1;
            let small = |x: usize, y: usize| {
                let at = |i, j| f64::from(b.2[0][(2 * y + j) * 2 * width + 2 * x + i]);
                (at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) / 4.0
            };
            let off = mean(
                (0..width * height)
                    .map(|i| (small(i % width, i / width) - f64::from(a.2[0][i])).abs()),
            );
            assert!(off < 6.0, "{name} frame {n}: {off}");
        }
        let seen = observer.seen.lock().unwrap();
        assert!(
            seen.is_sorted() && seen.last() == Some(&1.0),
            "{name}: {seen:?}"
        );
    }
}

#[test]
fn a_failing_encoder_is_replaced_and_a_cancel_stops() {
    let gpu = Arc::new(GpuContext::for_tests().unwrap());
    let folder = Folder::new();
    let path = folder.0.join("a.mp4");
    let source = fixture("h264-aac.mp4");
    let model = UpscaleModel::synthetic(16, 1, 1);
    let make = |encoders: &[EncoderCandidate], observer: &Observer| {
        let range = Time::ZERO..ms(200);
        make_upscaled(&gpu, &model, &source, range, encoders, &path, observer)
    };
    // The other platform's encoder: not in this one's FFmpeg.
    let missing = EncoderCandidate {
        kind: if cfg!(target_os = "macos") {
            EncoderKind::MfSoftware
        } else {
            EncoderKind::VideoToolbox
        },
        ..OPENH264
    };
    let made = make(&[missing, OPENH264], &Observer::default()).unwrap();
    assert_eq!(made.start, Time::ZERO);
    for encoders in [&[][..], &[missing]] {
        let none = make(encoders, &Observer::default());
        assert!(matches!(none, Err(UpscaledError::Encoder(_))), "{none:?}");
    }
    let observer = Observer {
        stop_at: Some(2),
        ..Observer::default()
    };
    let stopped = make(&[OPENH264], &observer);
    assert!(matches!(stopped, Err(UpscaledError::Cancelled)));
    assert_eq!(observer.seen.lock().unwrap().len(), 2);
}

#[test]
fn what_can_be_made_larger() {
    type Change<'a> = &'a dyn Fn(&mut MediaInfo, &mut VideoStreamInfo);
    let info = |change: Change<'_>| {
        let mut info = fixture("h264-aac.mp4").info;
        let mut video = info.video.take().unwrap();
        (video.width, video.height) = (1280, 720);
        video.frame_rate = Rational::new(30, 1).ok();
        video.color = ColorInfo::default();
        change(&mut info, &mut video);
        info.video = Some(video);
        info
    };
    let good = offer(&info(&|_, _| ())).unwrap();
    assert_eq!(good.size, (2560, 1440));
    assert_eq!(good.bytes_per_minute, 533_332_500, "71 Mb/s");
    for (size, rate, kbps) in [
        ((640, 360), 30, 17_778),
        ((1920, 1080), 30, 150_000),
        ((320, 180), 30, 10_000),
        ((640, 360), 60, 29_899),
    ] {
        let info = info(&|_, v| {
            (v.width, v.height) = size;
            v.frame_rate = Rational::new(rate, 1).ok();
        });
        assert_eq!(video_kbps(&info.video.unwrap()), kbps, "{size:?} {rate}");
    }
    let changes: [(&str, Change<'_>); 7] = [
        ("large", &|_, v| v.height = 1922),
        ("empty", &|_, v| v.width = 0),
        ("deep", &|_, v| v.bit_depth = 10),
        ("rgb", &|_, v| v.pixel_format = "gbrp".into()),
        ("alpha", &|_, v| v.pixel_format = "yuva420p".into()),
        ("animated", &|i, _| i.animated = true),
        ("a picture", &|i, _| i.duration = None),
    ];
    for (what, change) in changes {
        assert_eq!(offer(&info(change)), None, "{what}");
    }
    assert_eq!(offer(&fixture("hevc-hlg-dv84.mov").info), None, "HDR");
    assert_eq!(offer(&fixture("sine-1k-48k.flac").info), None);
}

/// A tool (S3 to S6, S10 of ADR-0019): makes the video in `CUTFRAME_UPSCALE_INPUT` larger, from its start
/// for `CUTFRAME_UPSCALE_SECONDS`, on the hardware GPU with its encoder, and writes it to
/// `CUTFRAME_UPSCALE_OUTPUT`.
///
/// `cargo test --release -p engine --lib upscale_a_real_file -- --ignored --nocapture`
#[test]
#[ignore = "a tool: enlarges the video in CUTFRAME_UPSCALE_INPUT on the hardware GPU"]
fn upscale_a_real_file() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let source = asset(Path::new(&var("CUTFRAME_UPSCALE_INPUT")));
    let output = PathBuf::from(var("CUTFRAME_UPSCALE_OUTPUT"));
    let seconds: f64 = var("CUTFRAME_UPSCALE_SECONDS").parse().unwrap();
    let range = Time::ZERO..ms((seconds * 1000.0) as i64);
    let gpu = Arc::new(GpuContext::new().unwrap());
    assert!(!gpu.info().software, "{:?}", gpu.info());
    let model = UpscaleModel::embedded().unwrap();
    let report = crate::export::encoders::ProbeReport::run(&Default::default());
    let encoders = report.candidates(VideoCodec::H264, None);
    let observer = Observer::default();
    let started = Instant::now();
    let made = make_upscaled(
        &gpu,
        &model,
        &source,
        range.clone(),
        &encoders,
        &output,
        &observer,
    )
    .unwrap();
    let elapsed = started.elapsed().as_secs_f64();
    let bytes = std::fs::metadata(&output).unwrap().len();
    println!(
        "{} with {:?}: {} frames of {:?} in {elapsed:.1} s, {:.2} frames/s, {:.1} Mb/s",
        gpu.info().adapter,
        encoders[0].kind,
        made.frames,
        made.size,
        f64::from(made.frames) / elapsed,
        bytes as f64 * 8e-6 / (made.end - made.start).as_seconds_f64(),
    );
    if let Some(report) = gpu.device.generate_allocator_report() {
        println!(
            "GPU memory reserved: {} MB",
            report.total_reserved_bytes >> 20
        );
    }

    // The file against what went into the encoder.
    let result = asset(&output);
    let written = frames(&result, Time::ZERO..made.end - made.start);
    let video = source.info.video.as_ref().unwrap();
    let mut enlarger = Enlarger::new(&gpu, &model, video).unwrap();
    let mut picture =
        crate::export::nv12::alloc_video_frame(made.size, crate::export::nv12::YuvLayout::Nv12)
            .unwrap();
    let (mut n, mut squares) = (0, 0.0);
    let from = Path::new(&source.path.absolute);
    shown_frames(from, &source, range, &observer.cancel, &mut |shown| {
        enlarger.draw(shown.frame, &observer, &mut picture).unwrap();
        let (width, height) = (made.size.0 as usize, made.size.1 as usize);
        let stride = picture.linesize[0] as usize;
        // SAFETY: the Y' plane of an allocated frame of this size.
        let luma = unsafe { std::slice::from_raw_parts(picture.data[0], stride * height) };
        let sum: f64 = (0..height)
            .flat_map(|y| {
                luma[y * stride..][..width]
                    .iter()
                    .zip(&written[n].2[0][y * width..][..width])
            })
            .map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2))
            .sum();
        squares += sum / (width * height) as f64;
        n += 1;
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(n, written.len());
    let psnr = 10.0 * (255.0 * 255.0 / (squares / n as f64)).log10();
    println!(
        "file against network: {psnr:.1} dB (Y'); longest submission {:?}",
        enlarger.upscaler.longest_submission()
    );
}
