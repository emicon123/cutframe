//! Audio-only and still-frame exports (task 0400, `engine::export::run::run_audio_export`,
//! `engine::export::still`): real exports of small test projects, decoded back with FFmpeg.
//!
//! - **Audio:** WAV (`pcm_s16le`), MP3 (`libmp3lame`, 320 kbps CBR) and M4A (AAC-LC 256 kbps,
//!   `ipod` muxer) of a project with the 1 kHz sine fixture at volume 0.5: one stereo stream at
//!   the project rate whose decoded length is the plan's sample count (exact for WAV, within
//!   one codec frame for MP3 and AAC), the tone peaks at the clip volume and is at 1 kHz; the
//!   M4A has `moov` before `mdat`. Cancel and offline media leave no file. A ranged WAV (task
//!   0650) has the exact sample count and its samples are those of the whole-timeline WAV from
//!   the range's first sample.
//! - **JPEG still:** decodes to the canvas size, `yuvj444p`, with colours close to the
//!   `Rgba8` render (PSNR). The PNG still is checked against its golden reference in
//!   `tests/golden.rs`.
//!
//! Output files go to a per-test temp folder that is deleted afterwards.

use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use app_core::media::MediaPath;
use app_core::model::ClipId;
use app_core::{
    Animated, AudioProps, CanvasBackground, Clip, ClipFields, ClipSource, FLICKS_PER_SECOND,
    FrameRate, MediaAsset, MediaId, Project, Rgba8, Time, Track, TrackKind,
};
use engine::audio::loudness::normalize_timeline;
use engine::export::plan::{
    AudioFormat, ExportRange, StillFormat, plan_audio_export, plan_still_export,
};
use engine::export::run::{
    AudioExportRequest, ExportError, ExportErrorKind, ExportObserver, ExportStage, run_audio_export,
};
use engine::export::still::{StillExportRequest, run_still_export};
use engine::media::{fingerprint, probe};
use engine::render::{GpuContext, OfflineOptions, OfflineRenderer, OutputFormat, RenderedFrame};
use rsmpeg::avcodec::{AVCodec, AVCodecContext};
use rsmpeg::avformat::AVFormatContextInput;
use rsmpeg::avutil::AVFrame;
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

/// WARP, shared by the tests of this binary.
fn warp() -> Arc<GpuContext> {
    static GPU: OnceLock<Arc<GpuContext>> = OnceLock::new();
    Arc::clone(GPU.get_or_init(|| {
        Arc::new(GpuContext::for_tests().expect("the test GPU (WARP on Windows, Metal on macOS)"))
    }))
}

/// Exports run one at a time.
fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/media")
        .join(name)
}

fn asset_at(path: &Path) -> MediaAsset {
    let probed = probe(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: fingerprint(path).expect("fingerprint"),
        info: probed.info,
    }
}

fn ms(milliseconds: i64) -> Time {
    Time(milliseconds * FLICKS_PER_SECOND / 1000)
}

/// A folder in the temp directory, deleted on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "cutframe-export-extras-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn listing(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Some(keep) = std::env::var_os("CUTFRAME_EXPORT_TEST_KEEP") {
            for name in self.listing() {
                let _ = std::fs::copy(self.0.join(&name), Path::new(&keep).join(&name));
            }
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Records the stages and progress; cancels once `cancel_after` steps were done.
#[derive(Default)]
struct Observer {
    stages: Mutex<Vec<ExportStage>>,
    total: AtomicU32,
    done: AtomicU32,
    cancel_after: Option<u32>,
}

impl Observer {
    fn stages(&self) -> Vec<ExportStage> {
        let mut stages = self.stages.lock().unwrap().clone();
        stages.dedup();
        stages
    }
}

impl ExportObserver for Observer {
    fn cancelled(&self) -> bool {
        self.cancel_after
            .is_some_and(|n| self.done.load(Ordering::SeqCst) >= n)
    }

    fn stage(&self, stage: ExportStage) {
        self.stages.lock().unwrap().push(stage);
    }

    fn set_total(&self, steps: u32) {
        self.total.store(steps, Ordering::SeqCst);
    }

    fn frame_done(&self) {
        self.done.fetch_add(1, Ordering::SeqCst);
    }

    fn playback_active(&self) -> bool {
        false
    }
}

/// 0.9 s plus 7 flicks (not on the sample grid) at `sample_rate`: a colour clip for the whole
/// length and the 1 kHz full-scale sine at volume 0.5 for the first 0.9 s.
fn sine_project(sample_rate: u32) -> Project {
    let sine = asset_at(&fixture("sine-1k-48k.flac"));
    let mut project = Project::new("Audio export");
    project.settings.width = 160;
    project.settings.height = 90;
    project.settings.frame_rate = FrameRate::FPS_30;
    project.settings.sample_rate = sample_rate;
    project.tracks[0].clips = vec![Clip::color(
        "Card",
        Time::ZERO,
        ms(900) + Time(7),
        Rgba8::rgb(0x40, 0x80, 0xc0),
    )];
    project.tracks[1].clips = vec![Clip::from(ClipFields {
        color: None,
        markers: Vec::new(),
        id: ClipId::new(),
        name: "Sine".into(),
        start: Time::ZERO,
        duration: ms(900),
        source: ClipSource::media_at(sine.id, Time::ZERO),
        link: None,
        group: None,
        visual: None,
        audio: Some(AudioProps {
            volume: Animated::constant(0.5),
            ..AudioProps::default()
        }),
        animations: app_core::effects::ClipAnimations::default(),
        effects: Vec::new(),
        transition: None,
    })];
    project.media.push(sine);
    project.validate().expect("a valid project");
    project
}

fn audio_request(project: Project, format: AudioFormat, output: PathBuf) -> AudioExportRequest {
    let plan = plan_audio_export(&project, format, None).expect("a plan");
    AudioExportRequest {
        project: Arc::new(project),
        plan,
        output,
        overwrite: false,
    }
}

/// What the decoded audio of a file looks like.
#[derive(Debug)]
struct DecodedAudio {
    codec_id: ffi::AVCodecID,
    sample_rate: i32,
    channels: i32,
    /// Left channel, as `f32`.
    left: Vec<f32>,
}

/// Decodes the only stream of `path` with FFmpeg's software decoders.
fn decode_audio(path: &Path) -> DecodedAudio {
    let name = CString::new(path.to_str().unwrap()).unwrap();
    let mut input = AVFormatContextInput::open(&name).expect("open the export");
    assert_eq!(input.streams().len(), 1, "one stream");
    let (codec_id, mut decoder) = {
        let stream = &input.streams()[0];
        let par = stream.codecpar();
        let codec = AVCodec::find_decoder(par.codec_id).expect("a decoder");
        let mut decoder = AVCodecContext::new(&codec);
        decoder.apply_codecpar(&par).unwrap();
        decoder.set_pkt_timebase(stream.time_base);
        (par.codec_id, decoder)
    };
    decoder.open(None).unwrap();
    let mut frames: Vec<AVFrame> = Vec::new();
    let mut receive = |decoder: &mut AVCodecContext| loop {
        match decoder.receive_frame() {
            Ok(frame) => frames.push(frame),
            Err(RsmpegError::DecoderDrainError | RsmpegError::DecoderFlushedError) => break,
            Err(err) => panic!("decode: {err}"),
        }
    };
    while let Some(packet) = input.read_packet().unwrap() {
        decoder.send_packet(Some(&packet)).unwrap();
        receive(&mut decoder);
    }
    decoder.send_packet(None).unwrap();
    receive(&mut decoder);
    let mut left = Vec::new();
    for frame in &frames {
        let n = frame.nb_samples as usize;
        // SAFETY: a decoded audio frame holds `nb_samples` samples per channel in its format:
        // planar formats in `data[0]` (left), interleaved stereo as pairs in `data[0]`.
        unsafe {
            match frame.format {
                f if f == ffi::AV_SAMPLE_FMT_FLTP => left
                    .extend_from_slice(std::slice::from_raw_parts(frame.data[0].cast::<f32>(), n)),
                f if f == ffi::AV_SAMPLE_FMT_S16 => left.extend(
                    std::slice::from_raw_parts(frame.data[0].cast::<i16>(), 2 * n)
                        .iter()
                        .step_by(2)
                        .map(|&s| f32::from(s) / 32768.0),
                ),
                f if f == ffi::AV_SAMPLE_FMT_S16P => left.extend(
                    std::slice::from_raw_parts(frame.data[0].cast::<i16>(), n)
                        .iter()
                        .map(|&s| f32::from(s) / 32768.0),
                ),
                other => panic!("sample format {other}"),
            }
        }
    }
    DecodedAudio {
        codec_id,
        sample_rate: decoder.sample_rate,
        channels: decoder.ch_layout.nb_channels,
        left,
    }
}

/// Top-level MP4 box types in file order.
fn top_level_boxes(path: &Path) -> Vec<String> {
    let bytes = std::fs::read(path).unwrap();
    let mut boxes = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= bytes.len() {
        let size = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as u64;
        let kind = String::from_utf8_lossy(&bytes[pos + 4..pos + 8]).into_owned();
        let size = match size {
            0 => (bytes.len() - pos) as u64,
            1 => u64::from_be_bytes(bytes[pos + 8..pos + 16].try_into().unwrap()),
            size => size,
        };
        boxes.push(kind);
        pos += size as usize;
    }
    boxes
}

/// Frequency of `samples` at `rate` from the rising zero crossings.
fn frequency(samples: &[f32], rate: f64) -> f64 {
    let rising: Vec<usize> = samples
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0)
        .map(|(i, _)| i)
        .collect();
    let (first, last) = (rising[0], rising[rising.len() - 1]);
    (rising.len() - 1) as f64 * rate / (last - first) as f64
}

/// Exports `format` at `sample_rate` and checks the decoded file; returns the file's size.
fn check_audio_export(format: AudioFormat, sample_rate: u32) -> u64 {
    let _serial = serial();
    let dir = TempDir::new(&format!("{format:?}-{sample_rate}"));
    let target = dir.file(&format!("mix.{}", format.extension()));
    let req = audio_request(sine_project(sample_rate), format, target.clone());
    let plan = req.plan;
    // 0.9 s + 7 flicks: the last, partly covered sample is included.
    assert_eq!(plan.samples, u64::from(sample_rate) * 9 / 10 + 1);
    let obs = Observer::default();
    let summary = run_audio_export(req, &obs).expect("the export");
    assert_eq!(summary.path, target);
    assert_eq!(summary.encoder, None);
    // The sound handed to the encoder was measured (audio-polish.md §5.2.3).
    let loudness = summary.loudness.expect("an audio export is measured");
    assert!(loudness.integrated.is_some(), "{loudness:?}");
    assert!(
        loudness.true_peak.is_some_and(|tp| tp <= 0.0),
        "{loudness:?}"
    );
    assert_eq!(summary.bytes, std::fs::metadata(&target).unwrap().len());
    assert_eq!(dir.listing(), [format!("mix.{}", format.extension())]);
    assert_eq!(
        obs.stages(),
        [
            ExportStage::Preparing,
            ExportStage::Encoding,
            ExportStage::Finalizing
        ]
    );
    let (total, done) = (
        obs.total.load(Ordering::SeqCst),
        obs.done.load(Ordering::SeqCst),
    );
    assert!(total > 0 && done == total, "progress {done}/{total}");

    let audio = decode_audio(&target);
    let (codec, frame) = match format {
        AudioFormat::Wav => (ffi::AV_CODEC_ID_PCM_S16LE, 0),
        AudioFormat::Mp3 => (ffi::AV_CODEC_ID_MP3, 1152),
        AudioFormat::Aac => (ffi::AV_CODEC_ID_AAC, 1024),
    };
    assert_eq!(audio.codec_id, codec);
    assert_eq!(
        (audio.sample_rate, audio.channels),
        (sample_rate as i32, 2),
        "stereo at the project rate"
    );
    let decoded = audio.left.len() as u64;
    println!(
        "{format:?} at {sample_rate} Hz: {decoded} decoded samples (plan {}), {} bytes \
         (estimate {})",
        plan.samples, summary.bytes, plan.estimated_bytes
    );
    assert!(
        decoded.abs_diff(plan.samples) <= frame,
        "{decoded} decoded samples, plan {}",
        plan.samples
    );
    // The tone: peak at the clip volume and 1 kHz, away from the encoders' edges.
    let rate = f64::from(sample_rate);
    let middle = &audio.left[(rate * 0.1) as usize..(rate * 0.8) as usize];
    let peak = middle.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let hz = frequency(middle, rate);
    println!("{format:?}: peak {peak:.4}, {hz:.2} Hz");
    assert!((peak - 0.5).abs() <= 0.02, "peak {peak}");
    assert!((hz - 1000.0).abs() <= 2.0, "{hz} Hz");
    summary.bytes
}

#[test]
fn a_wav_export_is_16_bit_pcm_of_the_exact_length() {
    let bytes = check_audio_export(AudioFormat::Wav, 48_000);
    // Plus the RIFF header (and FFmpeg's LIST/INFO chunk).
    assert!(bytes >= 43_201 * 4 + 44, "{bytes}");
}

#[test]
fn a_wav_export_at_44_1_khz_resamples_the_48_khz_source() {
    check_audio_export(AudioFormat::Wav, 44_100);
}

#[test]
fn an_mp3_export_is_320_kbps_cbr() {
    let bytes = check_audio_export(AudioFormat::Mp3, 48_000);
    // 320 kbps for 0.9 s is 36,000 bytes of frames.
    assert!((35_000..40_000).contains(&bytes), "{bytes}");
}

#[test]
fn an_m4a_export_is_aac_lc_with_moov_first() {
    let _ = check_audio_export(AudioFormat::Aac, 48_000);
    let _serial = serial();
    let dir = TempDir::new("m4a-boxes");
    let target = dir.file("mix.m4a");
    run_audio_export(
        audio_request(sine_project(48_000), AudioFormat::Aac, target.clone()),
        &Observer::default(),
    )
    .unwrap();
    let boxes = top_level_boxes(&target);
    let moov = boxes.iter().position(|b| b == "moov").expect("moov");
    let mdat = boxes.iter().position(|b| b == "mdat").expect("mdat");
    assert!(moov < mdat, "faststart: {boxes:?}");
    // AAC-LC.
    let name = CString::new(target.to_str().unwrap()).unwrap();
    let input = AVFormatContextInput::open(&name).unwrap();
    assert_eq!(
        input.streams()[0].codecpar().profile,
        ffi::AV_PROFILE_AAC_LOW as i32
    );
}

#[test]
fn a_cancelled_audio_export_leaves_no_file() {
    let _serial = serial();
    let dir = TempDir::new("audio-cancel");
    let obs = Observer {
        cancel_after: Some(5),
        ..Observer::default()
    };
    let result = run_audio_export(
        audio_request(sine_project(48_000), AudioFormat::Mp3, dir.file("mix.mp3")),
        &obs,
    );
    assert_eq!(result, Err(ExportError::Cancelled));
    assert!(dir.listing().is_empty(), "{:?}", dir.listing());
}

#[test]
fn an_audio_export_with_offline_media_fails_with_its_id() {
    let _serial = serial();
    let dir = TempDir::new("audio-offline");
    let copy = dir.file("sine-copy.flac");
    std::fs::copy(fixture("sine-1k-48k.flac"), &copy).unwrap();
    let mut project = sine_project(48_000);
    let asset = asset_at(&copy);
    let id = asset.id;
    project.tracks[1].clips[0].source = ClipSource::media_at(id, Time::ZERO);
    project.media = vec![asset];
    project.validate().unwrap();
    std::fs::remove_file(&copy).unwrap();
    let result = run_audio_export(
        audio_request(project, AudioFormat::Wav, dir.file("mix.wav")),
        &Observer::default(),
    );
    match result {
        Err(ExportError::Failed(failure)) => {
            assert_eq!(failure.kind, ExportErrorKind::MediaOffline);
            assert_eq!(failure.media, Some(id));
        }
        other => panic!("{other:?}"),
    }
    assert!(dir.listing().is_empty(), "{:?}", dir.listing());
}

/// The golden scene `image_alpha_over_colour` of `tests/golden.rs`: a PNG with alpha over a
/// colour clip, 128 x 96, 1 s.
fn image_project() -> Project {
    let image = asset_at(&fixture("image-alpha.png"));
    let mut project = Project::new("Still");
    project.settings.width = 128;
    project.settings.height = 96;
    project.settings.frame_rate = FrameRate::FPS_30;
    project.background = CanvasBackground::Color {
        color: Rgba8::rgb(0x20, 0x40, 0x60),
    };
    project.tracks[0].clips = vec![Clip::color(
        "Colour",
        Time::ZERO,
        ms(1000),
        Rgba8::rgb(20, 120, 200),
    )];
    let mut overlay = Track::new(TrackKind::Video, "Overlay");
    overlay.clips = vec![Clip::from(ClipFields {
        source: ClipSource::media_at(image.id, Time::ZERO),
        ..Clip::color("Image", Time::ZERO, ms(1000), Rgba8::BLACK).into()
    })];
    project.tracks.insert(0, overlay);
    project.media = vec![image];
    project.validate().expect("a valid project");
    project
}

/// Full-range BT.601 Y'CbCr back to R'G'B' (JFIF).
fn ycbcr_to_rgb(y: u8, cb: u8, cr: u8) -> [f64; 3] {
    let (y, cb, cr) = (f64::from(y), f64::from(cb) - 128.0, f64::from(cr) - 128.0);
    [
        y + 1.402 * cr,
        y - 0.344_136 * cb - 0.714_136 * cr,
        y + 1.772 * cb,
    ]
    .map(|v| v.clamp(0.0, 255.0))
}

#[test]
fn a_jpeg_still_decodes_at_the_canvas_size_with_close_colours() {
    let _serial = serial();
    let dir = TempDir::new("jpeg");
    let target = dir.file("frame.jpg");
    let project = image_project();
    let plan = plan_still_export(&project, StillFormat::Jpeg, ms(500)).unwrap();
    assert_eq!(plan.frame, 15);
    let project = Arc::new(project);
    let obs = Observer::default();
    let summary = run_still_export(
        warp(),
        StillExportRequest {
            project: Arc::clone(&project),
            plan,
            fonts: Default::default(),
            catalog: Default::default(),
            luts: Default::default(),
            mattes: Default::default(),
            output: target.clone(),
            overwrite: false,
        },
        &obs,
    )
    .expect("the still");
    assert_eq!((summary.frames, summary.encoder), (1, None));
    assert_eq!(summary.loudness, None, "a still has no sound");
    assert_eq!(dir.listing(), ["frame.jpg"]);
    assert_eq!(
        obs.stages(),
        [
            ExportStage::Preparing,
            ExportStage::Encoding,
            ExportStage::Finalizing
        ]
    );
    let bytes = std::fs::read(&target).unwrap();
    assert_eq!(&bytes[..2], &[0xff, 0xd8], "a JPEG (SOI)");

    let reference = match OfflineRenderer::new(warp(), OfflineOptions::default()).render_frame(
        &project,
        15,
        (128, 96),
        OutputFormat::Rgba8,
    ) {
        Ok(RenderedFrame::Rgba8(rgba)) => rgba.to_vec(),
        other => panic!("{other:?}"),
    };

    let name = CString::new(target.to_str().unwrap()).unwrap();
    let mut input = AVFormatContextInput::open(&name).expect("open the JPEG");
    let mut decoder = {
        let par = input.streams()[0].codecpar();
        let codec = AVCodec::find_decoder(par.codec_id).expect("a decoder");
        assert_eq!(par.codec_id, ffi::AV_CODEC_ID_MJPEG);
        let mut decoder = AVCodecContext::new(&codec);
        decoder.apply_codecpar(&par).unwrap();
        decoder
    };
    decoder.open(None).unwrap();
    let packet = input.read_packet().unwrap().expect("one packet");
    decoder.send_packet(Some(&packet)).unwrap();
    let frame = decoder.receive_frame().expect("a frame");
    assert_eq!((frame.width, frame.height), (128, 96), "the canvas size");
    assert!(
        frame.format == ffi::AV_PIX_FMT_YUVJ444P || frame.format == ffi::AV_PIX_FMT_YUV444P,
        "4:4:4, got {}",
        frame.format
    );
    let mut squared = 0.0;
    let mut worst = 0.0f64;
    for y in 0..96usize {
        for x in 0..128usize {
            let at = |p: usize| {
                // SAFETY: a decoded 4:4:4 frame has 96 rows of `linesize[p] >= 128` bytes.
                unsafe { *frame.data[p].add(y * frame.linesize[p] as usize + x) }
            };
            let rgb = ycbcr_to_rgb(at(0), at(1), at(2));
            let i = (y * 128 + x) * 4;
            for c in 0..3 {
                let d = rgb[c] - f64::from(reference[i + c]);
                squared += d * d;
                worst = worst.max(d.abs());
            }
        }
    }
    let mse = squared / (128.0 * 96.0 * 3.0);
    let psnr = 10.0 * (255.0 * 255.0 / mse.max(1e-9)).log10();
    println!(
        "JPEG still: {} bytes, PSNR {psnr:.1} dB, worst {worst:.1}",
        bytes.len()
    );
    assert!(psnr >= 40.0, "PSNR {psnr:.1} dB");
}

#[test]
fn a_still_past_the_end_shows_the_last_frame_and_an_empty_timeline_has_none() {
    let project = image_project();
    let plan = plan_still_export(&project, StillFormat::Png, ms(5000)).unwrap();
    assert_eq!(plan.frame, 29);
    assert_eq!(plan.time, Time::from_frames(29, FrameRate::FPS_30));
    let before = plan_still_export(&project, StillFormat::Png, Time(-1)).unwrap();
    assert_eq!(before.frame, 0);
    assert!(plan_still_export(&Project::new("Empty"), StillFormat::Png, Time::ZERO).is_err());
    assert!(plan_audio_export(&Project::new("Empty"), AudioFormat::Wav, None).is_err());
}

#[test]
fn a_ranged_wav_is_exact_to_the_sample_and_starts_with_the_mix_at_its_start() {
    let _serial = serial();
    let dir = TempDir::new("ranged-wav");
    let whole_path = dir.file("whole.wav");
    run_audio_export(
        audio_request(sine_project(48_000), AudioFormat::Wav, whole_path.clone()),
        &Observer::default(),
    )
    .expect("the whole export");
    let whole = decode_audio(&whole_path).left;

    let project = sine_project(48_000);
    // 0.25 s .. 0.5 s plus a part of a sample: samples 12,000 ..= 24,000.
    let range = ExportRange {
        start: ms(250),
        end: ms(500) + Time(5),
    };
    let plan = plan_audio_export(&project, AudioFormat::Wav, Some(range)).expect("a plan");
    assert_eq!((plan.first_sample, plan.samples), (12_000, 12_001));
    let ranged_path = dir.file("ranged.wav");
    run_audio_export(
        AudioExportRequest {
            project: Arc::new(project),
            plan,
            output: ranged_path.clone(),
            overwrite: false,
        },
        &Observer::default(),
    )
    .expect("the ranged export");
    let ranged = decode_audio(&ranged_path).left;
    assert_eq!(ranged.len(), 12_001, "exact sample count");
    let expected = &whole[12_000..24_001];
    let worst = ranged
        .iter()
        .zip(expected)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    println!("ranged WAV against the whole mix: worst difference {worst}");
    assert!(worst <= 1.0 / 32768.0, "worst difference {worst}");
    assert!(
        ranged[..100].iter().any(|s| s.abs() > 0.01),
        "the tone starts at once"
    );
}

/// Two seconds of the full-scale sine at `volume`, normalised to `target` and exported to WAV:
/// the loudness of the file (task 0730, `pro-audio.md` §4.4).
fn normalized_export_loudness(volume: f32, target: f32) -> f32 {
    let mut project = sine_project(48_000);
    let first = &mut project.tracks[1].clips[0];
    first.audio.as_mut().unwrap().volume = Animated::constant(volume);
    let mut second = first.clone();
    second.id = ClipId::new();
    second.start = first.end();
    project.tracks[1].clips.push(second);
    project.validate().expect("a valid project");

    let found = normalize_timeline(&project, target, &mut |_, _| {}, &AtomicBool::new(false))
        .expect("not cancelled")
        .expect("not silent");
    project.master_volume = found.master_volume;
    let dir = TempDir::new(&format!("normalized-{volume}"));
    let request = audio_request(project, AudioFormat::Wav, dir.file("mix.wav"));
    let summary = run_audio_export(request, &Observer::default()).expect("the export");
    let loudness = summary.loudness.expect("measured");
    loudness.integrated.expect("audible")
}

#[test]
fn the_export_of_a_normalized_timeline_is_within_1_lu_of_the_target() {
    let _serial = serial();
    // Turned up, turned down, and up into the limiter.
    for (volume, target) in [(0.05, -23.0), (1.0, -14.0), (0.1, -7.0)] {
        let integrated = normalized_export_loudness(volume, target);
        assert!(
            (integrated - target).abs() <= 1.0,
            "volume {volume}: {integrated} LUFS for {target}"
        );
    }
}
