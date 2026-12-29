//! The render cache in the preview on WARP: segments made by the export loop, shown only when
//! they are exactly what the timeline shows. In most tests the segment is **red** and the project
//! **blue**, so a picture from the cache cannot be mistaken for a live one.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use app_core::effects::EffectCatalog;
use app_core::lut::CubeLut;
use app_core::media::MediaPath;
use app_core::{Clip, ClipFields, ClipSource, FrameRate, LutId, MediaAsset, Track, TrackKind};

use super::*;
use crate::export::encoders::{EncoderCandidate, EncoderKind, OptionSet};
use crate::export::plan::{
    ExportQuality, ExportResolution, VideoCodec, VideoExportSettings, plan_segment,
    plan_video_export,
};
use crate::export::run::{ExportObserver, ExportRequest, ExportStage, OutputKind, run_export};
use crate::media::derived::{DerivedFile, DerivedKind, DerivedStore};
use crate::media::readers::SegmentMap;
use crate::media::{fingerprint, probe};
use crate::preview::memory_tests::render_loop;
use crate::render::segments::{Segment, SegmentContext, segments};
use crate::render::{OfflineOptions, OfflineRenderer, OutputFormat, RenderedFrame};
use crate::text::FontSources;

#[cfg(windows)]
#[path = "hardware.rs"]
mod hardware;

const SIZE: (u32, u32) = (320, 180);
const BLUE: Rgba8 = Rgba8::rgb(0, 0, 255);
const RED: Rgba8 = Rgba8::rgb(255, 0, 0);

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

fn coloured(color: Rgba8) -> Project {
    project_of(vec![Clip::color(
        "C",
        Time::ZERO,
        Time::from_seconds(4),
        color,
    )])
}

fn project_of(clips: Vec<Clip>) -> Project {
    let mut project = Project::new("Render cache");
    (project.settings.width, project.settings.height) = SIZE;
    project.settings.frame_rate = FrameRate::FPS_30;
    project.magnetic = false;
    let main = project.main_index().unwrap();
    project.tracks[main].clips = clips;
    project
}

fn segment(name: u8, first_frame: i64, frames: u32) -> Segment {
    Segment {
        hash: format!("{name:02x}").repeat(16),
        first_frame,
        frames,
        media: Vec::new(),
    }
}

fn request(
    project: &Arc<Project>,
    gpu_catalog: &Arc<EffectCatalog>,
    output: PathBuf,
) -> ExportRequest {
    let settings = VideoExportSettings {
        codec: VideoCodec::H264,
        resolution: ExportResolution::Project,
        frame_rate: None,
        quality: ExportQuality::High,
        encoder: None,
    };
    ExportRequest {
        output_kind: OutputKind::Delivery,
        project: Arc::clone(project),
        plan: plan_video_export(project, &settings, None).unwrap(),
        candidates: vec![EncoderCandidate {
            kind: EncoderKind::OpenH264,
            codec: VideoCodec::H264,
            options: OptionSet::Safe,
        }],
        explicit_encoder: false,
        output,
        overwrite: false,
        cover: None,
        fonts: Default::default(),
        catalog: Arc::clone(gpu_catalog),
        luts: Default::default(),
        mattes: Default::default(),
    }
}

fn asset_at(path: &Path) -> MediaAsset {
    let probed = probe(path).unwrap();
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: fingerprint(path).unwrap(),
        info: probed.info,
    }
}

/// A preview without its thread, driven frame by frame, and a store of segments.
struct Fixture {
    dir: PathBuf,
    store: DerivedStore,
    render: RenderLoop,
    messages: Receiver<Message>,
    failed: Arc<Mutex<Vec<String>>>,
    canvas: Option<Canvas>,
    before: Option<Canvas>,
    catalog: Arc<EffectCatalog>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.render.scene = None;
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

impl Fixture {
    fn new(name: &str) -> Self {
        Self::with_catalog(name, Arc::default())
    }

    fn with_catalog(name: &str, catalog: Arc<EffectCatalog>) -> Self {
        let dir =
            std::env::temp_dir().join(format!("cutframe-segments-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let failed = Arc::<Mutex<Vec<String>>>::default();
        let sink = Arc::clone(&failed);
        let setup = PreviewSetup {
            on_derived_failed: Arc::new(move |hash| sink.lock().unwrap().push(hash)),
            catalog: Arc::clone(&catalog),
            ..PreviewSetup::new(Arc::new(ArcSwap::from_pointee(coloured(BLUE))))
        };
        let gpu = GpuContext::for_tests().expect("the test GPU");
        let (mut render, messages) = render_loop(setup, gpu, None, None);
        render.scene();
        Self {
            store: DerivedStore::open(&dir, u64::MAX).unwrap(),
            dir,
            render,
            messages,
            failed,
            canvas: None,
            before: None,
            catalog,
        }
    }

    /// The file of `segment`, rendered from `project`.
    fn file(&self, project: &Arc<Project>, segment: &Segment) -> DerivedFile {
        let out = self
            .store
            .begin(DerivedKind::Render, &segment.hash)
            .unwrap();
        let plan = plan_segment(project, segment.first_frame as u32, segment.frames);
        let request = ExportRequest {
            output_kind: OutputKind::PreviewSegment,
            plan,
            ..request(project, &self.catalog, out.path().to_owned())
        };
        run_export(Arc::clone(&self.render.gpu), request, &Quiet).expect("a segment");
        let size = (plan.width, plan.height);
        out.commit(Time::ZERO, size, plan.frames).unwrap()
    }

    fn publish(&mut self, project: &Arc<Project>, ready: Vec<(Segment, DerivedFile)>) {
        let sources = PreviewSources {
            segments: Some(SegmentMap {
                project: Arc::clone(project),
                luts: self.render.shared.luts.generation(),
                fonts: self.render.shared.fonts.generation(),
                ready,
            }),
            ..PreviewSources::default()
        };
        self.render.shared.sources.store(Arc::new(sources));
    }

    fn scene(&mut self) -> &mut Scene {
        self.render.scene()
    }

    /// Composes `frame` as playback does (`cache`) or as the paused preview does.
    fn compose(
        &mut self,
        project: &Arc<Project>,
        frame: i64,
        cache: bool,
        compare: bool,
    ) -> (Composed, Vec<u8>) {
        let gpu = Arc::clone(&self.render.gpu);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let (mut canvas, mut before) = (self.canvas.take(), self.before.take());
        let composed = self.scene().compose(
            &gpu,
            &mut encoder,
            &mut canvas,
            project,
            Time::from_frames(frame, project.settings.frame_rate),
            SIZE,
            true,
            cache,
            compare.then_some(&mut before),
        );
        let mut output = PresentPass::new(&gpu.device, OUTPUT_FORMAT);
        let mut readback = Readback::new(&gpu.device, SIZE);
        let view = &canvas.as_ref().unwrap().view;
        output.encode(
            &gpu.device,
            &gpu.queue,
            &mut encoder,
            view,
            SIZE,
            &readback.view,
            SIZE,
        );
        readback.encode_copy(&mut encoder);
        let submission = gpu.queue.submit([encoder.finish()]);
        self.scene().compositor.submitted(&gpu);
        let rgba = readback.read(&gpu, submission).unwrap().to_vec();
        (self.canvas, self.before) = (canvas, before);
        (composed, rgba)
    }

    /// Plays `frame` until its reader has it.
    fn play_until_cached(&mut self, project: &Arc<Project>, frame: i64) -> Vec<u8> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let (composed, rgba) = self.compose(project, frame, true, false);
            if composed.cached {
                return rgba;
            }
            assert!(Instant::now() < deadline, "frame {frame} never came");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn center(rgba: &[u8]) -> [u8; 3] {
    let at = ((SIZE.1 / 2 * SIZE.0 + SIZE.0 / 2) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2]]
}

fn is_red([r, g, b]: [u8; 3]) -> bool {
    r > 200 && g < 60 && b < 60
}

fn is_blue([r, g, b]: [u8; 3]) -> bool {
    b > 200 && r < 60 && g < 60
}

#[test]
fn a_segment_is_shown_only_while_playing_exactly_its_timeline() {
    let mut f = Fixture::new("rules");
    let blue = Arc::new(coloured(BLUE));
    let red = Arc::new(coloured(RED));
    let segment = segment(0xa1, 30, 30);
    let file = f.file(&red, &segment);
    f.publish(&blue, vec![(segment, file)]);

    f.scene().readers.set_rate(1);
    // The first look only starts the reader: that frame is drawn live, not left out.
    let (first, shown) = f.compose(&blue, 30, true, false);
    assert!(!first.cached && first.late_layers == 0 && is_blue(center(&shown)));
    for frame in 30..60 {
        assert!(
            is_red(center(&f.play_until_cached(&blue, frame))),
            "{frame}"
        );
        let plan = f.canvas.as_ref().unwrap().plan.as_ref().unwrap();
        assert_eq!(plan.frame, frame);
        assert!(
            matches!(plan.layers[0].content, LayerContent::Color(_)),
            "the live plan"
        );
    }
    for frame in [0, 29, 60, 100] {
        let (composed, shown) = f.compose(&blue, frame, true, false);
        assert!(
            !composed.cached && is_blue(center(&shown)),
            "outside: {frame}"
        );
    }

    let live = |f: &mut Fixture, project: &Arc<Project>, cache, compare, what: &str| {
        for _ in 0..3 {
            let (composed, shown) = f.compose(project, 45, cache, compare);
            assert!(!composed.cached && is_blue(center(&shown)), "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let cached = |f: &mut Fixture, what: &str| {
        assert!(is_red(center(&f.play_until_cached(&blue, 45))), "{what}");
    };
    cached(&mut f, "playing");
    let at = |frame| Time::from_frames(frame, FrameRate::FPS_30);
    assert!(f.scene().has_segment(&blue, at(30)), "preroll waits for it");
    assert!(!f.scene().has_segment(&blue, at(60)));
    live(&mut f, &blue, false, false, "paused");
    live(&mut f, &blue, true, true, "compare");
    for rate in [0, -1, 4, 8] {
        f.scene().readers.set_rate(rate);
        live(&mut f, &blue, true, false, "rate");
    }
    f.scene().readers.set_rate(2);
    cached(&mut f, "2x");
    f.scene().readers.set_rate(1);

    // The same content in another snapshot: an edit may have gone into it.
    let edited = Arc::new(Project::clone(&blue));
    live(&mut f, &edited, true, false, "another snapshot");
    cached(&mut f, "the snapshot is back");

    let luts = f.render.shared.luts.clone();
    luts.insert(LutId::new(), Arc::new(CubeLut::identity(2)));
    live(&mut f, &blue, true, false, "LUTs changed");
    let sources = f.render.shared.sources.load_full();
    f.publish(&blue, sources.segments.as_ref().unwrap().ready.clone());
    cached(&mut f, "analysed again");
    f.render.shared.fonts.reload(&FontSources::default());
    live(&mut f, &blue, true, false, "fonts changed");
    assert!(f.failed.lock().unwrap().is_empty());
}

#[test]
fn a_broken_segment_is_reported_and_drawn_live() {
    let mut f = Fixture::new("broken");
    let blue = Arc::new(coloured(BLUE));
    let segment = segment(0xb2, 0, 30);
    let file = f.file(&blue, &segment);
    let length = std::fs::metadata(&file.path).unwrap().len();
    let good = std::fs::read(&file.path).unwrap();
    std::fs::write(&file.path, vec![0x5a; length as usize]).unwrap();
    f.publish(&blue, vec![(segment.clone(), file.clone())]);
    f.scene().readers.set_rate(1);
    let deadline = Instant::now() + Duration::from_secs(20);
    while f.failed.lock().unwrap().is_empty() {
        let (composed, shown) = f.compose(&blue, 5, true, false);
        assert!(
            !composed.cached && is_blue(center(&shown)),
            "no placeholder"
        );
        assert!(Instant::now() < deadline, "the failure is reported");
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..3 {
        f.compose(&blue, 5, true, false);
    }
    assert_eq!(
        *f.failed.lock().unwrap(),
        std::slice::from_ref(&segment.hash),
        "once"
    );
    // The shell unpublishes and deletes it: nothing has it open.
    f.publish(&blue, Vec::new());
    f.scene().readers.refresh_sources();
    std::fs::remove_file(&file.path).expect("closed");
    // Made again.
    std::fs::write(&file.path, good).unwrap();
    f.publish(&blue, vec![(segment, file)]);
    f.play_until_cached(&blue, 5);
}

/// Export has no way to a segment: the file is blue while the preview shows red.
#[test]
fn an_export_never_reads_a_segment() {
    let mut f = Fixture::new("export");
    let blue = Arc::new(coloured(BLUE));
    let segment = segment(0xc3, 0, 60);
    let file = f.file(&Arc::new(coloured(RED)), &segment);
    f.publish(&blue, vec![(segment, file)]);
    f.scene().readers.set_rate(1);
    assert!(is_red(center(&f.play_until_cached(&blue, 0))));

    let gpu = Arc::clone(&f.render.gpu);
    let mut offline = OfflineRenderer::new(Arc::clone(&gpu), OfflineOptions::default());
    let mut offline_shows = |project: &Project, frame| match offline.render_frame(
        project,
        frame,
        SIZE,
        OutputFormat::Rgba8,
    ) {
        Ok(RenderedFrame::Rgba8(rgba)) => center(rgba),
        other => panic!("{other:?}"),
    };
    assert!(is_blue(offline_shows(&blue, 0)));

    let export = f.dir.join("export.mp4");
    run_export(gpu, request(&blue, &f.catalog, export.clone()), &Quiet).expect("an export");
    let asset = asset_at(&export);
    let mut exported = project_of(vec![Clip::from(ClipFields {
        source: ClipSource::media_at(asset.id, Time::ZERO),
        ..Clip::color("E", Time::ZERO, Time::from_seconds(4), RED).into()
    })]);
    exported.media = vec![asset];
    for frame in [0, 30, 59] {
        assert!(is_blue(offline_shows(&exported, frame)), "{frame}");
    }
    assert!(
        is_red(center(&f.play_until_cached(&blue, 1))),
        "still published"
    );
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/media")
        .join(name)
}

/// 2 s of video, with a glow and a title-like shape for its first second.
fn heavy_video() -> (Project, Arc<EffectCatalog>) {
    use app_core::effects::{EffectInstance, EffectInstanceId, EffectRef, PackageSource};
    let asset = asset_at(&fixture("numbered-gop.mp4"));
    let clip = |start: Time| {
        Clip::from(ClipFields {
            source: ClipSource::media_at(asset.id, start),
            ..Clip::color("V", start, Time::from_seconds(1), Rgba8::BLACK).into()
        })
    };
    let mut glowing = clip(Time::ZERO);
    glowing.effects = vec![EffectInstance::new(
        EffectInstanceId::new(),
        EffectRef {
            id: "glow".parse().unwrap(),
            version: 1,
        },
        &Default::default(),
    )];
    let mut project = project_of(vec![glowing, clip(Time::from_seconds(1))]);
    let mut card = Clip::color(
        "Card",
        Time::ZERO,
        Time::from_seconds(1),
        Rgba8::rgb(230, 180, 40),
    );
    card.visual.as_mut().unwrap().scale =
        app_core::props::Animated::constant(app_core::Vec2 { x: 0.2, y: 0.2 });
    let mut track = Track::new(TrackKind::Video, "Card");
    track.clips = vec![card];
    project.tracks.insert(0, track);
    project.media = vec![asset];
    let mut glow = PackageSource::new(
        "glow",
        include_str!("../../../../../effects/glow/effect.json"),
    );
    glow.shader = Some(include_str!("../../../../../effects/glow/shader.wgsl").into());
    let (catalog, errors) = EffectCatalog::from_packages(vec![glow]);
    assert!(errors.is_empty(), "{errors:?}");
    (project, Arc::new(catalog))
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let square = |(a, b): (&u8, &u8)| (f64::from(*a) - f64::from(*b)).powi(2);
    let sum: f64 = a.iter().zip(b).map(square).sum();
    10.0 * (255.0 * 255.0 * a.len() as f64 / sum.max(1e-9)).log10()
}

/// The whole way: analysis, segment, playback. The picture is the live one but for the encoder,
/// at the right frame, and the readers are open when playback enters and leaves the segment.
#[test]
fn a_segment_looks_like_the_live_timeline() {
    let (project, catalog) = heavy_video();
    let mut f = Fixture::with_catalog("picture", catalog);
    let project = Arc::new(project);
    let found = segments(
        &project,
        &SegmentContext {
            catalog: &f.catalog,
            luts: &f.render.shared.luts,
            mattes: &f.render.shared.mattes,
            fonts: &f.render.shared.fonts.library(),
            large_media: &Default::default(),
            app_version: "test",
        },
        6,
        &|| false,
    )
    .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].first_frame, found[0].frames), (0, 30));
    let file = f.file(&project, &found[0]);

    // Live pictures first, from the exact frames.
    let gpu = Arc::clone(&f.render.gpu);
    let mut offline = OfflineRenderer::new(gpu, OfflineOptions::default());
    offline.set_catalog(Arc::clone(&f.catalog));
    let mut live = |frame| match offline.render_frame(&project, frame, SIZE, OutputFormat::Rgba8) {
        Ok(RenderedFrame::Rgba8(rgba)) => rgba.to_vec(),
        other => panic!("{other:?}"),
    };
    f.publish(&project, vec![(found[0].clone(), file)]);
    f.scene().readers.set_rate(1);
    let mut lowest = f64::MAX;
    for frame in 0..30 {
        let shown = f.play_until_cached(&project, frame);
        lowest = lowest.min(psnr(&shown, &live(frame)));
    }
    println!("cached against live: {lowest:.1} dB at least");
    assert!(lowest >= 38.0, "{lowest:.1} dB");

    // Leaving: the clip that goes on after the segment has a reader at its first frame.
    let ahead = Time::from_seconds(1);
    f.scene().readers.close_all();
    f.scene().readers.prime_segment(&project, 20);
    std::thread::sleep(Duration::from_millis(500));
    assert!(f.compose(&project, 20, true, false).0.cached);
    let prime = |f: &mut Fixture, frame, looping| {
        let time = Time::from_frames(frame, FrameRate::FPS_30);
        f.scene()
            .prime(&project, time, Rate::FORWARD, looping, ahead, &[]);
        std::thread::sleep(Duration::from_millis(500));
    };
    assert_eq!(f.scene().readers.reader_count(), 1, "only the segment");
    prime(&mut f, 20, false);
    assert_eq!(f.scene().readers.reader_count(), 2);
    let (composed, shown) = f.compose(&project, 30, true, false);
    assert_eq!((composed.cached, composed.late_layers), (false, 0));
    assert!(psnr(&shown, &live(30)) >= 38.0);

    // Entering: from the end of a loop, the segment's first frame is there at once.
    f.scene().readers.close_all();
    f.compose(&project, 50, true, false);
    prime(&mut f, 50, true);
    let (composed, _) = f.compose(&project, 0, true, false);
    assert!(composed.cached);
    assert!(
        f.messages.try_iter().count() > 0,
        "readers wake the preview"
    );
}
