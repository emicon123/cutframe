//! Dropped frames of a heavy section with and without the render cache, in a real window on a
//! hardware GPU. About a minute, plus the time to render the segments:
//!
//! ```text
//! CUTFRAME_GPU=integrated CUTFRAME_TEST_MEDIA=D:\cutframe-testmedia \
//!   cargo test -p engine --release --lib render_cache::tests::hardware -- --ignored --nocapture
//! ```

use app_core::effects::{EffectInstance, EffectInstanceId, EffectRef, PackageSource};

use super::*;
use crate::budget::{BudgetInputs, budgets};
use crate::export::encoders::{EncoderFilter, ProbeReport};
use crate::media::derived::DerivedStore;
use crate::preview::memory_tests::hardware::TestWindow;
use crate::render::plan::NoText;
use crate::render::segments::{frame_cost, large_media};

const WINDOW: (u32, u32) = (1920, 1080);
const SECONDS: i64 = 10;
const LOOKS: [&str; 3] = ["glow", "gaussian-blur", "vhs"];

fn effects() -> EffectCatalog {
    let package = |id: &str| {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../effects");
        let read = |name: &str| std::fs::read_to_string(folder.join(id).join(name)).unwrap();
        let mut source = PackageSource::new(id, read("effect.json"));
        source.shader = Some(read("shader.wgsl"));
        source
    };
    let packages = LOOKS.map(package).to_vec();
    let (catalog, errors) = EffectCatalog::from_packages(packages);
    assert!(errors.is_empty(), "{errors:?}");
    catalog
}

/// `layers` 4K HEVC phone clips (HLG, PQ, 60 fps in turn) over each other for [`SECONDS`] at
/// 60 fps, each with the first `looks` of [`LOOKS`].
fn project(folder: &Path, catalog: &EffectCatalog, layers: usize, looks: usize) -> Project {
    let assets = [
        "phone-iphone-4k-hevc-hlg-dv84-30s.mov",
        "phone-android-4k-hevc-hdr10-pq-20s.mp4",
        "phone-android-4k60-hevc-30s.mp4",
    ]
    .map(|name| asset_at(&folder.join(name)));
    let look = |name: &&str| {
        let id = name.parse().unwrap();
        let version = catalog.get(&id).unwrap().version;
        EffectInstance::new(
            EffectInstanceId::new(),
            EffectRef { id, version },
            &Default::default(),
        )
    };
    let mut project = Project::new("Heavy");
    (project.settings.width, project.settings.height) = (1920, 1080);
    project.settings.frame_rate = FrameRate::FPS_60;
    project.magnetic = false;
    for n in 0..layers {
        // The same file again starts elsewhere, so it needs a decoder of its own.
        let from = Time::from_seconds((n / assets.len()) as i64 * 8);
        let mut clip = Clip::color("V", Time::ZERO, Time::from_seconds(SECONDS), Rgba8::BLACK);
        clip.source = ClipSource::media_at(assets[n % assets.len()].id, from);
        let visual = clip.visual.as_mut().unwrap();
        let scale = 1.0 - n as f32 * 0.1;
        visual.opacity.value = 0.8;
        visual.scale = app_core::props::Animated::constant(app_core::Vec2 { x: scale, y: scale });
        clip.effects = LOOKS[..looks].iter().map(look).collect();
        if n == 0 {
            let main = project.main_index().unwrap();
            project.tracks[main].clips = vec![clip];
        } else {
            let mut track = Track::new(TrackKind::Video, "Overlay");
            track.clips = vec![clip];
            project.tracks.insert(0, track);
        }
    }
    project.media = assets.to_vec();
    project.validate().expect("valid");
    project
}

#[test]
#[ignore = "hardware GPU, CUTFRAME_TEST_MEDIA; opens a window for about a minute; use --release"]
fn dropped_frames_with_and_without_the_cache() {
    let Some(folder) = std::env::var_os("CUTFRAME_TEST_MEDIA").map(PathBuf::from) else {
        eprintln!("CUTFRAME_TEST_MEDIA is not set");
        return;
    };
    tracing_subscriber::fmt()
        .with_env_filter("engine::preview=debug")
        .with_test_writer()
        .try_init()
        .ok();
    let catalog = Arc::new(effects());
    let encoders = ProbeReport::run(&EncoderFilter::from_env()).candidates(VideoCodec::H264, None);
    let dir = std::env::temp_dir().join(format!("cutframe-cache-hw-{}", std::process::id()));
    let store = DerivedStore::open(&dir, u64::MAX).unwrap();
    let window = TestWindow::new(WINDOW);
    let frame_rate = FrameRate::FPS_60;
    for (layers, looks) in [(2, 1), (3, 3), (5, 3)] {
        let project = Arc::new(project(&folder, &catalog, layers, looks));
        let setup = PreviewSetup {
            catalog: Arc::clone(&catalog),
            on_derived_failed: Arc::new(|hash| panic!("segment {hash} failed")),
            ..PreviewSetup::new(Arc::new(ArcSwap::new(Arc::clone(&project))))
        };
        let (fonts, luts) = (setup.fonts.clone(), setup.luts.clone());
        let preview = PreviewHandle::spawn_inner(setup, Some(window.native())).expect("a preview");
        preview.resize(WINDOW.0, WINDOW.1);
        preview.set_visible(true);
        let gpu = preview.gpu().expect("a GPU");
        let info = gpu.adapter.get_info();
        let large = large_media(&project, &Default::default());
        let plan = build_plan_with(&project, Time::ZERO, WINDOW, &mut NoText, &catalog);
        eprintln!(
            "\n{}: {layers} layers of 4K HEVC with {looks} looks each at 60 fps, cost {}",
            info.name,
            frame_cost(&plan, &catalog, &large)
        );

        let play = |what: &str| {
            let run = |for_: Duration| {
                let start = Instant::now();
                while start.elapsed() < for_ {
                    window.pump();
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            preview.playback().seek(Time::ZERO, SeekMode::Exact);
            run(Duration::from_secs(1));
            let before = preview.presented_frames();
            preview.playback().toggle();
            let (mut dropped, mut when) = (0, Vec::new());
            for tenth in 0..(SECONDS - 1) * 10 {
                run(Duration::from_millis(100));
                let now = preview.playback().status().dropped_frames;
                if now > dropped && when.len() < 12 {
                    when.push(tenth as f32 / 10.0);
                }
                dropped = now;
            }
            let presented = preview.presented_frames() - before;
            run(Duration::from_secs(2));
            eprintln!(
                "{what}: {presented} presents in the first {} s, {dropped} of {} frames \
                 dropped, first at {when:?} s",
                SECONDS - 1,
                (SECONDS - 1) * 60,
            );
        };
        play("live");

        let started = Instant::now();
        let context = SegmentContext {
            catalog: &catalog,
            luts: &luts,
            mattes: &Default::default(),
            fonts: &fonts.library(),
            large_media: &large,
            app_version: "harness",
        };
        let threshold = budgets(&BudgetInputs {
            device: info.device_type.into(),
            vram: None,
            ram_total: None,
        })
        .heavy_threshold;
        let found = segments(&project, &context, threshold, &|| false).unwrap();
        let frames: u32 = found.iter().map(|s| s.frames).sum();
        assert_eq!(
            i64::from(frames),
            project.duration().to_frames(frame_rate),
            "all heavy"
        );
        let mut bytes = 0;
        let ready = found
            .into_iter()
            .map(|segment| {
                let out = store.begin(DerivedKind::Render, &segment.hash).unwrap();
                let plan = plan_segment(&project, segment.first_frame as u32, segment.frames);
                let request = ExportRequest {
                    output_kind: OutputKind::PreviewSegment,
                    plan,
                    candidates: encoders.clone(),
                    fonts: fonts.clone(),
                    luts: luts.clone(),
                    mattes: Default::default(),
                    ..request(&project, &catalog, out.path().to_owned())
                };
                let summary = run_export(Arc::clone(&gpu), request, &Quiet).expect("a segment");
                bytes += summary.bytes;
                let size = (plan.width, plan.height);
                (segment, out.commit(Time::ZERO, size, plan.frames).unwrap())
            })
            .collect::<Vec<_>>();
        let elapsed = started.elapsed().as_secs_f64();
        eprintln!(
            "rendered {} segments, {frames} frames in {elapsed:.1} s ({:.1} fps), {} MB, {:?}",
            ready.len(),
            f64::from(frames) / elapsed,
            bytes >> 20,
            encoders[0],
        );
        preview.set_sources(PreviewSources {
            segments: Some(SegmentMap {
                project: Arc::clone(&project),
                luts: luts.generation(),
                fonts: fonts.generation(),
                ready,
            }),
            ..PreviewSources::default()
        });
        play("from the cache");
        preview.set_sources(PreviewSources::default());
        play("live again");
    }
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}
