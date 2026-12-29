//! Proxies end to end (`docs/design/performance.md` §8): made with OpenH264 from the committed
//! fixtures and small generated files, read by the preview's pool on WARP, and never read by
//! anything else.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::AtomicU32;

use app_core::media::MediaPath;
use app_core::{Clip, ClipFields, ClipSource, MediaAsset, Rgba8};
use rsmpeg::avutil::AVRational;
use rsmpeg::error::RsmpegError;

use super::*;
use crate::export::encoders::{
    BFrames, EncoderCandidate, EncoderKind, EncoderSettings, OptionSet, open_encoder,
};
use crate::export::mux::{ColorTags, Muxer};
use crate::export::nv12::{YuvLayout, alloc_video_frame};
use crate::export::plan::VideoCodec;
use crate::media::decode::video_frame_times;
use crate::media::derived::{DerivedFile, DerivedKind, DerivedStore};
use crate::media::proxy::{ProxyError, ProxyObserver, make_proxy};
use crate::render::present::PresentPass;
use crate::render::{
    Compositor, CompositorConfig, NoText, OUTPUT_FORMAT, OfflineOptions, OfflineRenderer,
    OutputFormat, Readback, RenderedFrame, build_plan_with, create_canvas,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("cutframe-proxy-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("temp folder");
        Self(dir)
    }

    fn store(&self) -> DerivedStore {
        DerivedStore::open(&self.0, u64::MAX).expect("store")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn warp() -> Arc<GpuContext> {
    static GPU: OnceLock<Arc<GpuContext>> = OnceLock::new();
    Arc::clone(GPU.get_or_init(|| Arc::new(GpuContext::for_tests().expect("the test GPU"))))
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/media")
        .join(name)
}

fn asset_at(path: &Path) -> MediaAsset {
    let probed = crate::media::probe(path).expect("probe");
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: crate::media::fingerprint(path).expect("fingerprint"),
        info: probed.info,
    }
}

const OPENH264: EncoderCandidate = EncoderCandidate {
    kind: EncoderKind::OpenH264,
    codec: VideoCodec::H264,
    options: OptionSet::Full,
};

/// Writes an H.264 file of `frames` pictures at `fps`; `draw(n, x, y)` is the BT.709 Y'CbCr.
fn write_video(
    path: &Path,
    size: (u32, u32),
    fps: u32,
    frames: i64,
    draw: impl Fn(i64, u32, u32) -> [u8; 3],
) {
    let settings = EncoderSettings {
        width: size.0,
        height: size.1,
        gop: 30,
        b_frames: BFrames::None,
        ..EncoderSettings::PROBE
    };
    let mut encoder = open_encoder(OPENH264, &settings).expect("OpenH264");
    let time_base = AVRational {
        num: 1,
        den: fps as i32,
    };
    let mut muxer =
        Muxer::create_video_only(path, &encoder.context, ColorTags::EXPORT, time_base).unwrap();
    let mut written = 0;
    for n in 0..=frames {
        if n < frames {
            let mut picture = alloc_video_frame(size, YuvLayout::Yuv420p).unwrap();
            for plane in 0..3u32 {
                let shift = u32::from(plane > 0);
                let stride = picture.linesize[plane as usize] as usize;
                for y in 0..size.1 >> shift {
                    for x in 0..size.0 >> shift {
                        let value = draw(n, x << shift, y << shift)[plane as usize];
                        // SAFETY: inside the plane of a picture of `size`, allocated above.
                        unsafe {
                            *picture.data_mut()[plane as usize]
                                .add(y as usize * stride + x as usize) = value;
                        }
                    }
                }
            }
            picture.set_pts(n);
            encoder.context.send_frame(Some(&picture)).unwrap();
        } else {
            encoder.context.send_frame(None).unwrap();
        }
        loop {
            match encoder.context.receive_packet() {
                Ok(packet) => {
                    muxer.write_video_at(packet, written, 1).unwrap();
                    written += 1;
                }
                Err(RsmpegError::EncoderDrainError | RsmpegError::EncoderFlushedError) => break,
                Err(err) => panic!("{err}"),
            }
        }
    }
    assert_eq!(written, frames);
    muxer.finish().unwrap();
}

const RED: [u8; 3] = [63, 102, 240];
const BLUE: [u8; 3] = [32, 240, 118];

#[derive(Default)]
struct Observer {
    cancel: AtomicBool,
    cancel_after: Option<u32>,
    checkpoints: AtomicU32,
    progress: Mutex<f32>,
}

impl ProxyObserver for Observer {
    fn cancel_flag(&self) -> &AtomicBool {
        &self.cancel
    }
    fn progress(&self, done: f32) {
        *self.progress.lock().unwrap() = done;
    }
    fn checkpoint(&self) {
        let n = self.checkpoints.fetch_add(1, Ordering::SeqCst);
        if self.cancel_after.is_some_and(|after| n >= after) {
            self.cancel.store(true, Ordering::SeqCst);
        }
    }
}

fn proxy_of(store: &DerivedStore, asset: &MediaAsset) -> DerivedFile {
    let out = store
        .begin(DerivedKind::Proxy, &asset.fingerprint.hash)
        .unwrap();
    let observer = Observer::default();
    let file = make_proxy(asset, &[OPENH264], out, &observer).expect("a proxy");
    assert!(*observer.progress.lock().unwrap() > 0.5);
    assert!(observer.checkpoints.load(Ordering::SeqCst) > file.meta.frames);
    assert_eq!(
        store.get(DerivedKind::Proxy, &asset.fingerprint.hash),
        Some(file.clone())
    );
    file
}

type Published = Arc<ArcSwap<PreviewSources>>;

fn sources(files: impl IntoIterator<Item = DerivedFile>) -> PreviewSources {
    PreviewSources {
        proxies: files.into_iter().map(|f| (f.hash.clone(), f)).collect(),
        segments: None,
    }
}

fn published(files: impl IntoIterator<Item = DerivedFile>) -> Published {
    Arc::new(ArcSwap::from_pointee(sources(files)))
}

type Events = Arc<Mutex<Vec<ReaderEvent>>>;

fn preview_pool(gpu: Option<Arc<GpuContext>>, sources: &Published) -> (ReaderPool, Events) {
    let events: Events = Arc::default();
    let sink = Arc::clone(&events);
    let pool = ReaderPool::for_preview(
        gpu,
        ReaderOptions::default(),
        Arc::clone(sources),
        move |event| {
            if event != ReaderEvent::FrameReady {
                sink.lock().unwrap().push(event);
            }
        },
    );
    (pool, events)
}

/// A project that shows `asset` from its start, in a canvas of `size`.
fn project_of(asset: &MediaAsset, size: (u32, u32)) -> Project {
    let mut project = Project::new("proxy");
    project.settings.width = size.0;
    project.settings.height = size.1;
    let duration = asset.info.duration.expect("duration");
    project.tracks[0].clips = vec![Clip::from(ClipFields {
        source: ClipSource::media_at(asset.id, Time::ZERO),
        ..Clip::color("V", Time::ZERO, duration, Rgba8::BLACK).into()
    })];
    project.media = vec![asset.clone()];
    project
}

/// Composites `project` at `t` with the frames of `pool`, as RGBA8.
fn render(pool: &mut ReaderPool, project: &Project, t: Time) -> Vec<u8> {
    let gpu = warp();
    let size = (project.settings.width, project.settings.height);
    pool.set_project(project);
    let plan = build_plan_with(project, t, size, &mut NoText, &Default::default());
    let mut compositor = Compositor::with_config(&gpu, CompositorConfig::EXPORT);
    let (_texture, view) = create_canvas(&gpu.device, size);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let outcome = compositor.render(&gpu, &mut encoder, &plan, pool, &view);
    assert_eq!(outcome.missing_layers, 0);
    let mut output = PresentPass::new(&gpu.device, OUTPUT_FORMAT);
    let mut readback = Readback::new(&gpu.device, size);
    output.encode(
        &gpu.device,
        &gpu.queue,
        &mut encoder,
        &view,
        size,
        &readback.view,
        size,
    );
    readback.encode_copy(&mut encoder);
    let submission = gpu.queue.submit([encoder.finish()]);
    readback.read(&gpu, submission).expect("read back").to_vec()
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let sum: f64 = a
        .iter()
        .zip(b)
        .map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2))
        .sum();
    10.0 * (255.0 * 255.0 * a.len() as f64 / sum.max(1e-9)).log10()
}

fn center(rgba: &[u8], size: (u32, u32)) -> [u8; 3] {
    let at = ((size.1 / 2 * size.0 + size.0 / 2) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2]]
}

fn is_red([r, g, b]: [u8; 3]) -> bool {
    r > 200 && g < 60 && b < 60
}

fn is_blue([r, g, b]: [u8; 3]) -> bool {
    b > 200 && r < 60 && g < 60
}

#[test]
fn a_proxy_keeps_every_frame_and_its_time() {
    let dir = TempDir::new("times");
    let store = dir.store();
    let fast = dir.0.join("120fps.mp4");
    write_video(&fast, (64, 48), 120, 60, |n, _, _| {
        [40 + n as u8 * 3, 128, 128]
    });
    for path in [
        fixture("h264-aac.mp4"),
        // Variable frame rate, turned by 90 degrees.
        fixture("hevc-portrait-cw90-vfr.mov"),
        // Starts at 1.4 s.
        fixture("vfr-audio-offset.ts"),
        // B-frames.
        fixture("numbered-gop.mp4"),
        fast,
    ] {
        let asset = asset_at(&path);
        let name = path.display();
        let file = proxy_of(&store, &asset);
        let originals = video_frame_times(&path, &asset.info).unwrap();
        let info = crate::media::probe(&file.path)
            .expect("probe the proxy")
            .info;
        let video = info.video.as_ref().unwrap();
        assert_eq!(video.codec, "h264");
        assert_eq!(video.pixel_format, "yuv420p");
        assert!(info.audio.is_empty());
        let source = asset.info.video.as_ref().unwrap();
        assert_eq!(
            (video.width, video.height),
            (source.width, source.height),
            "{name}: small sources keep their size"
        );
        let times = video_frame_times(&file.path, &info).unwrap();
        assert_eq!(times.len(), originals.len(), "{name}");
        assert_eq!(file.meta.frames as usize, originals.len(), "{name}");
        for (proxy, original) in times.iter().zip(&originals) {
            let off = (*proxy + file.meta.start - *original).flicks().abs();
            assert!(off <= 1, "{name}: {proxy:?} for {original:?}");
        }
    }
}

#[test]
fn the_preview_draws_a_proxy_like_the_original() {
    let dir = TempDir::new("psnr");
    let store = dir.store();
    // Larger than a proxy: scaled down in the file, but not in the picture.
    let large = dir.0.join("large.mp4");
    write_video(&large, (2560, 1440), 30, 4, |n, x, y| {
        let wave = |v: u32, period: f64| (f64::from(v) / period).sin() * 50.0;
        [
            (120.0 + wave(x + n as u32 * 8, 60.0) + wave(y, 45.0)) as u8,
            (128.0 + wave(x, 200.0)) as u8,
            (128.0 + wave(y, 150.0)) as u8,
        ]
    });
    for (path, canvas) in [
        (fixture("h264-aac.mp4"), (128, 128)),
        (fixture("hevc-hlg-dv84.mov"), (128, 128)),
        (fixture("av1-10bit-pq.mp4"), (128, 128)),
        // A wide canvas shows the pillarbox, so another quad would be visible.
        (fixture("hevc-portrait-cw90-vfr.mov"), (256, 128)),
        (large, (640, 360)),
    ] {
        let asset = asset_at(&path);
        let project = project_of(&asset, canvas);
        let file = proxy_of(&store, &asset);
        let (mut proxied, events) = preview_pool(Some(warp()), &published([file.clone()]));
        let mut originals = ReaderPool::new(Some(warp()), ReaderOptions::default(), |_| {});
        for t in [Time::ZERO, ms(70)] {
            let expected = render(&mut originals, &project, t);
            let got = render(&mut proxied, &project, t);
            assert_eq!(proxied.proxy_layers(), 1);
            assert_eq!(originals.proxy_layers(), 0);
            let psnr = psnr(&expected, &got);
            println!("{} at {t:?}: {psnr:.1} dB", path.display());
            assert!(psnr >= 35.0, "{} at {t:?}: {psnr:.1} dB", path.display());
        }
        assert!(events.lock().unwrap().is_empty());
        if canvas == (640, 360) {
            assert_eq!((file.meta.width, file.meta.height), (1920, 1080));
        }
    }
}

fn ms(ms: i64) -> Time {
    Time::from_flicks(ms * app_core::FLICKS_PER_SECOND / 1000)
}

/// A blue video and a red "proxy" stored under its hash.
fn red_proxy_of_blue(dir: &TempDir) -> (MediaAsset, DerivedStore, DerivedFile) {
    let path = dir.0.join("blue.mp4");
    write_video(&path, (64, 64), 30, 30, |_, _, _| BLUE);
    let asset = asset_at(&path);
    let store = dir.store();
    let out = store
        .begin(DerivedKind::Proxy, &asset.fingerprint.hash)
        .unwrap();
    write_video(out.path(), (64, 64), 30, 30, |_, _, _| RED);
    let file = out.commit(Time::ZERO, (64, 64), 30).unwrap();
    (asset, store, file)
}

#[test]
fn only_the_preview_reads_a_proxy() {
    use crate::export::plan::{
        ExportQuality, ExportResolution, StillFormat, VideoExportSettings, plan_still_export,
        plan_video_export,
    };
    use crate::export::run::{ExportObserver, ExportRequest, ExportStage, run_export};
    use crate::export::still::{StillExportRequest, run_still_export};

    struct Quiet;
    impl ExportObserver for Quiet {
        fn cancelled(&self) -> bool {
            false
        }
        fn stage(&self, _: ExportStage) {}
        fn set_total(&self, _: u32) {}
        fn frame_done(&self) {}
        fn playback_active(&self) -> bool {
            false
        }
    }

    let dir = TempDir::new("originals");
    let (asset, _store, file) = red_proxy_of_blue(&dir);
    let size = (64, 64);
    let project = project_of(&asset, size);
    let shared = Arc::new(project.clone());

    // The preview, through its own render thread: red, once the reader has the frame.
    let preview = crate::preview::PreviewHandle::spawn(crate::preview::PreviewSetup {
        sources: sources([file.clone()]),
        ..crate::preview::PreviewSetup::new(Arc::new(ArcSwap::new(Arc::clone(&shared))))
    })
    .expect("preview");
    let show = |want: fn([u8; 3]) -> bool, what: &str| {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let frame = preview
                .render_frame(size.0, size.1, Duration::from_secs(10))
                .expect("a preview frame");
            let shown = center(&frame.rgba, size);
            if want(shown) {
                break;
            }
            assert!(Instant::now() < deadline, "{what}: {shown:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    show(is_red, "the preview reads the proxy");
    preview.set_sources(PreviewSources::default());
    show(is_blue, "proxies turned off");
    preview.set_sources(sources([file.clone()]));
    show(is_red, "proxies turned on");

    // Everything else: blue, while the preview has the proxy open.
    let mut offline = OfflineRenderer::new(warp(), OfflineOptions::default());
    let Ok(RenderedFrame::Rgba8(rgba)) =
        offline.render_frame(&project, 3, size, OutputFormat::Rgba8)
    else {
        panic!("no offline frame");
    };
    assert!(is_blue(center(rgba, size)), "offline renderer");

    let clip = project.tracks[0].clips[0].id;
    let sample = crate::render::sample_clip(warp(), &project, clip);
    let sample = sample.first().expect("a sample");
    assert!(
        is_blue(center(&sample.rgba, (sample.width, sample.height))),
        "colour sampling"
    );

    let blue_file = |path: &Path| {
        let asset = asset_at(path);
        let shown = project_of(
            &MediaAsset {
                info: app_core::media::MediaInfo {
                    duration: Some(Time::from_seconds(1)),
                    ..asset.info.clone()
                },
                ..asset.clone()
            },
            size,
        );
        let mut renderer = OfflineRenderer::new(warp(), OfflineOptions::default());
        match renderer.render_frame(&shown, 0, size, OutputFormat::Rgba8) {
            Ok(RenderedFrame::Rgba8(rgba)) => is_blue(center(rgba, size)),
            other => panic!("{other:?}"),
        }
    };
    let still = dir.0.join("still.png");
    run_still_export(
        warp(),
        StillExportRequest {
            project: Arc::clone(&shared),
            plan: plan_still_export(&project, StillFormat::Png, Time::ZERO).unwrap(),
            fonts: Default::default(),
            catalog: Default::default(),
            luts: Default::default(),
            mattes: Default::default(),
            output: still.clone(),
            overwrite: false,
        },
        &Quiet,
    )
    .expect("still export");
    assert!(blue_file(&still), "still export");

    let video = dir.0.join("export.mp4");
    let settings = VideoExportSettings {
        codec: VideoCodec::H264,
        resolution: ExportResolution::Project,
        frame_rate: None,
        quality: ExportQuality::High,
        encoder: None,
    };
    run_export(
        warp(),
        ExportRequest {
            output_kind: Default::default(),
            project: Arc::clone(&shared),
            plan: plan_video_export(&project, &settings, None).unwrap(),
            candidates: vec![OPENH264],
            explicit_encoder: false,
            output: video.clone(),
            overwrite: false,
            cover: None,
            fonts: Default::default(),
            catalog: Default::default(),
            luts: Default::default(),
            mattes: Default::default(),
        },
        &Quiet,
    )
    .expect("video export");
    assert!(blue_file(&video), "video export");
}

/// A failing proxy is replaced by the original within the lookup, is reported once, and is
/// tried again only after sources without it.
#[test]
fn a_broken_proxy_falls_back_to_the_original() {
    let dir = TempDir::new("broken");
    let (asset, _store, file) = red_proxy_of_blue(&dir);
    let project = project_of(&asset, (64, 64));
    let good = std::fs::read(&file.path).unwrap();
    let published = published([file.clone()]);
    let (mut pool, events) = preview_pool(Some(warp()), &published);
    let failed = [ReaderEvent::DerivedFailed(file.hash.clone())];

    std::fs::write(&file.path, vec![0x5a; good.len()]).unwrap();
    for t in [ms(0), ms(500)] {
        let shown = render(&mut pool, &project, t);
        assert!(is_blue(center(&shown, (64, 64))));
        assert_eq!(pool.proxy_layers(), 0);
        assert_eq!(*events.lock().unwrap(), failed);
    }
    // Repaired, but still published: not tried again.
    std::fs::write(&file.path, &good).unwrap();
    published.store(Arc::new(sources([file.clone()])));
    assert!(is_blue(center(
        &render(&mut pool, &project, ms(0)),
        (64, 64)
    )));
    // Removed and made again: read again.
    published.store(Arc::default());
    render(&mut pool, &project, ms(0));
    published.store(Arc::new(sources([file.clone()])));
    assert!(is_red(center(
        &render(&mut pool, &project, ms(0)),
        (64, 64)
    )));
    assert_eq!(pool.proxy_layers(), 1);
    assert_eq!(events.lock().unwrap().len(), 1);

    // Unpublishing closes the file without another frame, so it can be deleted.
    published.store(Arc::default());
    pool.refresh_sources();
    assert_eq!(pool.reader_count(), 0);
    std::fs::remove_file(&file.path).expect("no reader has it open");

    // A missing file is the proxy's problem, not an offline media, also when only primed.
    published.store(Arc::new(sources([file.clone()])));
    pool.refresh_sources();
    pool.prime(asset.id, ms(200), (0, 0), Pace::NORMAL);
    let deadline = Instant::now() + Duration::from_secs(10);
    while events.lock().unwrap().len() < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
        pool.begin_frame();
    }
    assert_eq!(events.lock().unwrap()[1..], failed);
    assert!(is_blue(center(
        &render(&mut pool, &project, ms(0)),
        (64, 64)
    )));
}

/// What failed for the original's decoder does not decide how its proxy is read.
#[test]
fn the_path_memory_is_per_file() {
    let dir = TempDir::new("memory");
    let (asset, _store, file) = red_proxy_of_blue(&dir);
    let published = published([]);
    let (mut pool, _) = preview_pool(None, &published);
    pool.set_project(&project_of(&asset, (64, 64)));
    let original = pool.bindings[&asset.id].source;
    pool.memory.fall_back(original, DecodePath::Software);
    published.store(Arc::new(sources([file])));
    pool.refresh_sources();
    let proxy = pool.bindings[&asset.id].source;
    assert_ne!(proxy, original);
    assert_eq!(pool.memory.get(proxy), None);
    assert_eq!(pool.memory.get(original), Some(DecodePath::Software));
}

#[test]
fn a_cancelled_or_failed_proxy_leaves_nothing() {
    let dir = TempDir::new("cancel");
    let store = dir.store();
    let asset = asset_at(&fixture("h264-aac.mp4"));
    let hash = &asset.fingerprint.hash;
    let begin = || store.begin(DerivedKind::Proxy, hash).unwrap();
    let left = || {
        std::fs::read_dir(store.dir().join("proxies"))
            .unwrap()
            .count()
    };

    let observer = Observer {
        cancel_after: Some(10),
        ..Observer::default()
    };
    let result = make_proxy(&asset, &[OPENH264], begin(), &observer);
    assert!(matches!(result, Err(ProxyError::Cancelled)), "{result:?}");
    assert_eq!(left(), 0);

    let result = make_proxy(&asset, &[], begin(), &Observer::default());
    assert!(matches!(result, Err(ProxyError::Encoder(_))), "{result:?}");

    let image = asset_at(&fixture("image.png"));
    let result = make_proxy(&image, &[OPENH264], begin(), &Observer::default());
    assert!(matches!(result, Err(ProxyError::NotEligible)), "{result:?}");

    let mut gone = asset.clone();
    gone.path = MediaPath::absolute(dir.0.join("gone.mp4").to_string_lossy());
    let result = make_proxy(&gone, &[OPENH264], begin(), &Observer::default());
    assert!(matches!(result, Err(ProxyError::Media(_))), "{result:?}");
    assert_eq!(left(), 0);

    // An encoder that does not open (AMF without an AMD GPU) is replaced by the next candidate.
    let broken = EncoderCandidate {
        kind: EncoderKind::Amf,
        ..OPENH264
    };
    make_proxy(&asset, &[broken, OPENH264], begin(), &Observer::default()).expect("the next one");
    assert_eq!(left(), 2);
}
