//! Generates the library preview strips (`effects/<id>/preview.png`, design `effects.md` §9.2):
//! eight 160 x 90 frames side by side (1280 x 90, RGB), rendered on WARP through
//! `OfflineRenderer`. Filters and effects are drawn at their default parameters over the
//! committed `testsrc2` fixture (FFmpeg's own test pattern, `tests/fixtures/media/README.md`),
//! one frame every 4 project frames. `adjust` is neutral at its defaults and gets no strip.
//!
//! ```text
//! cargo test -p engine --test effect_previews -- --ignored
//! ```
//!
//! Review the rewritten PNGs, then commit them.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_core::effects::{
    EffectCatalog, EffectInstance, EffectInstanceId, EffectKind, EffectRef, EffectSettings,
    PREVIEW_FRAMES, PackageSource,
};
use app_core::media::MediaPath;
use app_core::props::FitMode;
use app_core::{
    CanvasBackground, Clip, ClipSource, FrameRate, MediaAsset, MediaId, Project, Rgba8, Time,
};
use engine::media::{fingerprint, probe};
use engine::render::{
    FailedMedia, GpuContext, OfflineOptions, OfflineRenderer, OutputFormat, RenderedFrame,
};

const FRAME: (u32, u32) = (160, 90);

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn catalog() -> EffectCatalog {
    let dir = root().join("effects");
    let mut folders: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("the effects folder")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join("effect.json").is_file())
        .collect();
    folders.sort();
    let sources = folders
        .iter()
        .map(|folder| {
            let mut source = PackageSource::new(
                folder.file_name().unwrap().to_string_lossy(),
                std::fs::read_to_string(folder.join("effect.json")).unwrap(),
            );
            source.shader = std::fs::read_to_string(folder.join("shader.wgsl")).ok();
            source
        })
        .collect();
    let (catalog, errors) = EffectCatalog::from_packages(sources);
    assert!(errors.is_empty(), "{errors:?}");
    catalog
}

fn video() -> MediaAsset {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/media/h264-aac.mp4");
    let probed = probe(&path).expect("probe");
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: fingerprint(&path).expect("fingerprint"),
        info: probed.info,
    }
}

fn project(video: &MediaAsset, effect: EffectRef) -> Project {
    let mut project = Project::new("Preview");
    project.settings.width = FRAME.0;
    project.settings.height = FRAME.1;
    project.settings.frame_rate = FrameRate::FPS_30;
    project.background = CanvasBackground::Color {
        color: Rgba8::BLACK,
    };
    project.media = vec![video.clone()];
    let mut clip = Clip {
        source: ClipSource::media_at(video.id, Time::ZERO),
        ..Clip::color("Preview", Time::ZERO, Time::from_seconds(1), Rgba8::BLACK)
    };
    if let Some(visual) = clip.visual.as_mut() {
        visual.fit = FitMode::Fill;
    }
    clip.effects = vec![EffectInstance::new(
        EffectInstanceId::new(),
        effect,
        &EffectSettings::default(),
    )];
    let main = project.main_index().unwrap();
    project.tracks[main].clips = vec![clip];
    project.validate().expect("valid");
    project
}

fn write_strip(path: &Path, rgb: &[u8]) {
    let file = File::create(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    let mut encoder = png::Encoder::new(BufWriter::new(file), FRAME.0 * PREVIEW_FRAMES, FRAME.1);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    let mut writer = encoder.write_header().expect("PNG header");
    writer.write_image_data(rgb).expect("PNG data");
}

#[test]
#[ignore = "generator: rewrites effects/<id>/preview.png"]
fn generate_preview_strips() {
    let gpu = Arc::new(GpuContext::for_tests().expect("the test GPU"));
    let catalog = Arc::new(catalog());
    let video = video();
    let strip_width = (FRAME.0 * PREVIEW_FRAMES) as usize;
    for package in catalog.packages() {
        let manifest = &package.manifest;
        if !matches!(manifest.kind, EffectKind::Filter | EffectKind::Effect) {
            continue;
        }
        let project = project(
            &video,
            EffectRef {
                id: manifest.id.clone(),
                version: manifest.version,
            },
        );
        let mut renderer = OfflineRenderer::new(
            Arc::clone(&gpu),
            OfflineOptions {
                failed_media: FailedMedia::Error,
                ..OfflineOptions::default()
            },
        );
        renderer.set_catalog(Arc::clone(&catalog));
        let mut rgb = vec![0u8; strip_width * FRAME.1 as usize * 3];
        for i in 0..PREVIEW_FRAMES {
            let rgba =
                match renderer.render_frame(&project, i64::from(i) * 4, FRAME, OutputFormat::Rgba8)
                {
                    Ok(RenderedFrame::Rgba8(rgba)) => rgba.to_vec(),
                    other => panic!("{}: {other:?}", manifest.id),
                };
            for y in 0..FRAME.1 as usize {
                for x in 0..FRAME.0 as usize {
                    let from = (y * FRAME.0 as usize + x) * 4;
                    let to = (y * strip_width + i as usize * FRAME.0 as usize + x) * 3;
                    rgb[to..to + 3].copy_from_slice(&rgba[from..from + 3]);
                }
            }
        }
        let path = root()
            .join("effects")
            .join(manifest.id.as_str())
            .join("preview.png");
        write_strip(&path, &rgb);
        eprintln!("wrote {}", path.display());
    }
}
