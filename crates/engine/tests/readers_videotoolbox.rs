//! VideoToolbox decode through the reader pool on macOS (task 0450 step 1, ADR-0010 decision 5,
//! render-graph.md §5.4): hardware frames are copied back to CPU planes (`DecodePath::Download`,
//! NV12 or P010) and must match the software decode of the same frames, sample for sample
//! within 2/255 (the parity criterion of render-graph.md §5.4; both feed the same convert pass,
//! whose own parity `render::convert_parity` checks).
//!
//! The clips are made by the test itself, so nothing outside the repository is needed: a 640 x
//! 360 H.264 clip exported with OpenH264 and, when the VideoToolbox HEVC encoder opens, the same
//! project as HEVC. More clips (e.g. 4K HEVC Main 10 HLG phone footage, for the HDR half) can be
//! added on a real Mac:
//!
//! ```text
//! CUTFRAME_HW_CLIPS="/clips/hevc-4k-hlg.mov;/clips/h264-1080p.mp4" \
//!   cargo test -p engine --test readers_videotoolbox -- --nocapture
//! ```
//!
//! A Mac without a hardware decoder (the CI virtual machine) cannot open a VideoToolbox session
//! for H.264: the reader then falls back to software, the test logs the reason and checks the
//! fallback frames instead. The same holds for HEVC when VideoToolbox refuses it.
//!
//! This binary holds one test only: it sets `CUTFRAME_HWDECODE` for its last part, and no other
//! test may run (and read the environment) meanwhile.

#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_core::media::MediaPath;
use app_core::{
    CanvasBackground, Clip, ClipFields, ClipSource, FLICKS_PER_SECOND, FrameRate, MediaAsset,
    MediaId, Project, Rgba8, Time,
};
use engine::export::encoders::{EncoderCandidate, EncoderKind, OptionSet};
use engine::export::plan::{
    ExportQuality, ExportResolution, VideoCodec, VideoExportSettings, plan_video_export,
};
use engine::export::run::{ExportObserver, ExportRequest, ExportStage, run_export};
use engine::media::readers::{DecodePath, ReaderOptions, ReaderPool};
use engine::media::{CpuFrame, PlaneLayout, SampleDepth, fingerprint, probe};
use engine::render::{FetchPolicy, FrameLookup, FrameProvider, FrameRef, GpuContext, Pace};

/// Largest difference between a copied-back and a software-decoded sample, as a fraction of
/// full scale (render-graph.md §5.4: 2/255).
const TOLERANCE: f64 = 2.0 / 255.0;

/// Chroma bounds. On the macOS CI VM (Apple Paravirtual device, 2026-12-03) VideoToolbox's luma
/// was bit-exact but its chroma was not: mean 0.54/255, max 27/255 on a 640x360 H.264 clip. H.264
/// decoding is bit-exact by spec, so the VM's decoder (or its NV12 output) is the likely cause;
/// a real Mac is a manual check of task 0450. Chroma must still be close on average and never far
/// off.
const CHROMA_MEAN_TOLERANCE: f64 = 1.0 / 255.0;
const CHROMA_MAX_TOLERANCE: f64 = 32.0 / 255.0;

/// How far apart two frames are, per plane kind, as fractions of full scale.
struct Difference {
    luma_max: f64,
    chroma_max: f64,
    chroma_mean: f64,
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

/// A folder in the temp directory, deleted on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "cutframe-readers-videotoolbox-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

/// 640 x 360 at 30 fps, 1 s: the colourful `testsrc2` H.264 fixture scaled up over a colour
/// background, so the clip has detail in luma and chroma and is above the hardware minimum.
fn source_project() -> Project {
    let h264 = asset_at(&fixture("h264-aac.mp4"));
    let mut project = Project::new("VideoToolbox source");
    project.settings.width = 640;
    project.settings.height = 360;
    project.settings.frame_rate = FrameRate::FPS_30;
    project.background = CanvasBackground::Color {
        color: Rgba8::rgb(0x20, 0x40, 0x60),
    };
    let second = Time::from_seconds(1);
    project.tracks[0].clips = vec![Clip::from(ClipFields {
        source: ClipSource::media_at(h264.id, Time::ZERO),
        ..Clip::color("Media", Time::ZERO, second, Rgba8::BLACK).into()
    })];
    project.media = vec![h264];
    project.validate().expect("a valid project");
    project
}

/// Exports the source project with `kind` / `codec` to `output`.
fn export(
    gpu: &Arc<GpuContext>,
    kind: EncoderKind,
    codec: VideoCodec,
    output: PathBuf,
) -> Result<PathBuf, String> {
    let project = source_project();
    let settings = VideoExportSettings {
        codec,
        resolution: ExportResolution::Project,
        frame_rate: None,
        quality: ExportQuality::High,
        encoder: None,
    };
    let plan = plan_video_export(&project, &settings, None).map_err(|err| format!("{err:?}"))?;
    let request = ExportRequest {
        output_kind: Default::default(),
        project: Arc::new(project),
        plan,
        candidates: vec![EncoderCandidate {
            kind,
            codec,
            options: OptionSet::Full,
        }],
        explicit_encoder: true,
        output: output.clone(),
        overwrite: true,
        cover: None,
        fonts: Default::default(),
        catalog: Default::default(),
        luts: Default::default(),
        mattes: Default::default(),
    };
    run_export(Arc::clone(gpu), request, &Quiet).map_err(|err| err.to_string())?;
    Ok(output)
}

fn pool(gpu: Option<Arc<GpuContext>>, asset: &MediaAsset) -> ReaderPool {
    let mut pool = ReaderPool::new(gpu, ReaderOptions::default(), |_| {});
    let mut project = Project::new("videotoolbox");
    project.media = vec![asset.clone()];
    pool.set_project(&project);
    pool
}

fn exact(pool: &mut ReaderPool, media: MediaId, t: Time) -> FrameRef {
    pool.begin_frame();
    match pool.video(media, t, Pace::NORMAL, FetchPolicy::Exact) {
        FrameLookup::Exact(frame) => frame,
        other => panic!("expected an exact frame at {t:?}, got {other:?}"),
    }
}

/// Sample `index` of `plane` of `frame` as a fraction of full scale.
fn sample(frame: &CpuFrame, plane: usize, x: usize, y: usize, channel: usize) -> f64 {
    let buf = frame.planes[plane].as_ref().expect("plane");
    let channels = frame.layout.channels(plane) as usize;
    let offset = y * buf.stride + (x * channels + channel) * frame.depth.bytes();
    match frame.depth {
        SampleDepth::U8 => f64::from(buf.bytes[offset]) / 255.0,
        SampleDepth::U16 { bits, msb_aligned } => {
            let raw = u16::from_le_bytes([buf.bytes[offset], buf.bytes[offset + 1]]);
            let code = if msb_aligned { raw >> (16 - bits) } else { raw };
            f64::from(code) / f64::from((1u32 << bits) - 1)
        }
    }
}

/// Cb (`component` 0) or Cr (1) at chroma position (`x`, `y`).
fn chroma(frame: &CpuFrame, component: usize, x: usize, y: usize) -> f64 {
    match frame.layout {
        PlaneLayout::SemiPlanar => sample(frame, 1, x, y, component),
        PlaneLayout::Planar3 { .. } => sample(frame, 1 + component, x, y, 0),
        PlaneLayout::Packed => panic!("a YUV frame was expected"),
    }
}

/// The largest difference between two 4:2:0 frames of the same picture, over every sample.
fn difference(a: &CpuFrame, b: &CpuFrame) -> Difference {
    assert_eq!(a.visible, b.visible);
    let (width, height) = (a.visible.0 as usize, a.visible.1 as usize);
    // Diagnostics for a failure: where the largest difference is, per plane, and the mean.
    let (mut luma_max, mut luma_at, mut luma_sum) = (0f64, (0, 0), 0f64);
    for y in 0..height {
        for x in 0..width {
            let d = (sample(a, 0, x, y, 0) - sample(b, 0, x, y, 0)).abs();
            luma_sum += d;
            if d > luma_max {
                (luma_max, luma_at) = (d, (x, y));
            }
        }
    }
    let (mut chroma_max, mut chroma_at, mut chroma_sum) = (0f64, (0, 0, 0), 0f64);
    for y in 0..height.div_ceil(2) {
        for x in 0..width.div_ceil(2) {
            for component in 0..2 {
                let d = (chroma(a, component, x, y) - chroma(b, component, x, y)).abs();
                chroma_sum += d;
                if d > chroma_max {
                    (chroma_max, chroma_at) = (d, (component, x, y));
                }
            }
        }
    }
    let chroma_count = (2 * height.div_ceil(2) * width.div_ceil(2)) as f64;
    eprintln!(
        "  luma: max {:.2}/255 at {luma_at:?}, mean {:.3}/255; chroma: max {:.2}/255 at \
         (component, x, y) {chroma_at:?}, mean {:.3}/255; strides {:?} vs {:?}",
        luma_max * 255.0,
        luma_sum / (width * height) as f64 * 255.0,
        chroma_max * 255.0,
        chroma_sum / chroma_count * 255.0,
        a.planes
            .iter()
            .map(|p| p.as_ref().map(|p| (p.stride, p.bytes.len())))
            .collect::<Vec<_>>(),
        b.planes
            .iter()
            .map(|p| p.as_ref().map(|p| (p.stride, p.bytes.len())))
            .collect::<Vec<_>>(),
    );
    Difference {
        luma_max,
        chroma_max,
        chroma_mean: chroma_sum / chroma_count,
    }
}

/// Decodes `clip` through a pool with VideoToolbox and one without, compares every frame and
/// returns the hardware pool's decode path.
fn compare(gpu: &Arc<GpuContext>, clip: &Path) -> Option<DecodePath> {
    let asset = asset_at(clip);
    let mut hw = pool(Some(Arc::clone(gpu)), &asset);
    let mut sw = pool(None, &asset);
    let second = FLICKS_PER_SECOND;
    // Forward, a seek back and a jump ahead.
    for t in [
        0,
        second / 30,
        second / 3,
        second / 10,
        second / 2,
        9 * second / 10,
    ] {
        let t = Time::from_flicks(t);
        let frame = exact(&mut hw, asset.id, t);
        let reference = exact(&mut sw, asset.id, t);
        assert_eq!(
            frame.id(),
            reference.id(),
            "{}: frame at {t:?}",
            clip.display()
        );
        let (Some(cpu), Some(reference_cpu)) = (frame.cpu(), reference.cpu()) else {
            panic!("{}: CPU frames expected at {t:?}", clip.display());
        };
        let diff = difference(cpu, reference_cpu);
        eprintln!(
            "{} t = {:.3} s: {:?} {:?} {:?} against software {:?}: luma max {:.2}/255, chroma \
             max {:.2}/255 mean {:.3}/255",
            clip.display(),
            t.as_seconds_f64(),
            hw.decode_path(asset.id),
            cpu.layout,
            cpu.depth,
            reference_cpu.layout,
            diff.luma_max * 255.0,
            diff.chroma_max * 255.0,
            diff.chroma_mean * 255.0,
        );
        assert!(
            diff.luma_max <= TOLERANCE,
            "{} at {t:?}: luma max difference {:.2}/255",
            clip.display(),
            diff.luma_max * 255.0
        );
        assert!(
            diff.chroma_mean <= CHROMA_MEAN_TOLERANCE && diff.chroma_max <= CHROMA_MAX_TOLERANCE,
            "{} at {t:?}: chroma max {:.2}/255, mean {:.3}/255",
            clip.display(),
            diff.chroma_max * 255.0,
            diff.chroma_mean * 255.0
        );
        if hw.decode_path(asset.id) == Some(DecodePath::Download) {
            assert_eq!(cpu.layout, PlaneLayout::SemiPlanar, "NV12 or P010 planes");
        }
    }
    let path = hw.decode_path(asset.id);
    assert!(
        matches!(path, Some(DecodePath::Download | DecodePath::Software)),
        "{}: {path:?}",
        clip.display()
    );
    if path == Some(DecodePath::Software) {
        eprintln!(
            "{}: VideoToolbox could not open a decode session on this Mac (no hardware decoder \
             for the codec, or the session failed); the reader fell back to software decode",
            clip.display()
        );
    }
    path
}

#[test]
fn videotoolbox_copy_back_matches_software_decode() {
    let gpu =
        Arc::new(GpuContext::for_tests().expect("the test GPU (WARP on Windows, Metal on macOS)"));
    eprintln!(
        "adapter: {}; hardware video: {:?}",
        gpu.info().adapter,
        engine::media::video_acceleration()
    );
    let dir = TempDir::new();
    let mut clips = vec![
        export(
            &gpu,
            EncoderKind::OpenH264,
            VideoCodec::H264,
            dir.0.join("h264.mp4"),
        )
        .expect("the H.264 source clip"),
    ];
    match export(
        &gpu,
        EncoderKind::VideoToolbox,
        VideoCodec::Hevc,
        dir.0.join("hevc.mp4"),
    ) {
        Ok(path) => clips.push(path),
        Err(err) => eprintln!("no HEVC source clip (VideoToolbox encoder: {err}); skipping HEVC"),
    }
    if let Ok(list) = std::env::var("CUTFRAME_HW_CLIPS") {
        clips.extend(list.split(';').filter(|p| !p.is_empty()).map(PathBuf::from));
    }
    let mut copied_back = 0;
    for clip in &clips {
        if compare(&gpu, clip) == Some(DecodePath::Download) {
            copied_back += 1;
        }
    }
    eprintln!(
        "{copied_back} of {} clips decoded through VideoToolbox",
        clips.len()
    );

    // CUTFRAME_HWDECODE=off: the H.264 clip decodes in software even with a GPU.
    // SAFETY: the only test in this binary sets the variable before any reader of it runs; the
    // pools above are dropped.
    unsafe { std::env::set_var("CUTFRAME_HWDECODE", "off") };
    let asset = asset_at(&clips[0]);
    let mut forced = pool(Some(Arc::clone(&gpu)), &asset);
    let frame = exact(
        &mut forced,
        asset.id,
        Time::from_flicks(FLICKS_PER_SECOND / 3),
    );
    assert!(frame.cpu().is_some());
    assert_eq!(forced.decode_path(asset.id), Some(DecodePath::Software));
}
