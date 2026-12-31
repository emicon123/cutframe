//! Generates the library preview strips (`effects/<id>/preview.png`, design `effects.md` §9.2):
//! eight 160 x 90 frames side by side (1280 x 90, RGB), rendered on WARP through
//! `OfflineRenderer`. Filters and effects are drawn at their default parameters over the
//! committed `testsrc2` fixture (FFmpeg's own test pattern, `tests/fixtures/media/README.md`),
//! one frame every 4 project frames. `adjust` is neutral at its defaults and gets no strip.
//! Transitions run from the `testsrc2` clip into the committed `image.png` (colour bars) at their
//! defaults: a 14-frame window sampled every other frame gives progress 0, 1/7, ..., 6/7, and the
//! eighth frame, the first after the window, is progress 1.
//!
//! ```text
//! cargo test -p engine --test effect_previews -- --ignored
//! ```
//!
//! `CUTFRAME_PREVIEWS=<id>,<id>` rewrites only those. Effects that read the clip's matte get a
//! synthetic one (`support/mattes.rs`), and those that read faces show the drawn face of the fixtures.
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
    CanvasBackground, Clip, ClipFields, ClipSource, FrameRate, MediaAsset, MediaId, Project, Rgba8,
    Time, Transition,
};
use engine::media::{fingerprint, probe};
use engine::render::{
    FailedMedia, GpuContext, OfflineOptions, OfflineRenderer, OutputFormat, RenderedFrame,
};

#[path = "support/mattes.rs"]
mod mattes;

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

fn image(name: &str) -> MediaAsset {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/media");
    let path = path.join(name);
    let probed = probe(&path).expect("probe");
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: fingerprint(&path).expect("fingerprint"),
        info: probed.info,
    }
}

/// Project frames of a transition window in a strip, and the cut.
const WINDOW: i64 = 14;
const CUT: i64 = 30;

/// The video for one second, then the image for one second, with `effect` on the cut.
fn transition_project(video: &MediaAsset, image: &MediaAsset, effect: EffectRef) -> Project {
    let mut project = Project::new("Preview");
    project.settings.width = FRAME.0;
    project.settings.height = FRAME.1;
    project.settings.frame_rate = FrameRate::FPS_30;
    project.background = CanvasBackground::Color {
        color: Rgba8::BLACK,
    };
    project.media = vec![video.clone(), image.clone()];
    let fill = |mut clip: Clip| {
        if let Some(visual) = clip.visual.as_mut() {
            visual.fit = FitMode::Fill;
        }
        clip
    };
    let mut left = fill(Clip::from(ClipFields {
        source: ClipSource::media_at(video.id, Time::ZERO),
        ..Clip::color("A", Time::ZERO, Time::from_seconds(1), Rgba8::BLACK).into()
    }));
    left.transition = Some(Transition {
        effect,
        duration: Time::from_frames(WINDOW, FrameRate::FPS_30),
        params: Default::default(),
    });
    let right = fill(Clip::from(ClipFields {
        source: ClipSource::media_at(image.id, Time::ZERO),
        ..Clip::color(
            "B",
            Time::from_seconds(1),
            Time::from_seconds(1),
            Rgba8::BLACK,
        )
        .into()
    }));
    let main = project.main_index().unwrap();
    project.tracks[main].clips = vec![left, right];
    project.validate().expect("valid");
    project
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
    let mut clip = Clip::from(ClipFields {
        source: ClipSource::media_at(video.id, Time::ZERO),
        ..Clip::color("Preview", Time::ZERO, Time::from_seconds(1), Rgba8::BLACK).into()
    });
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
    let face = image("drawn-face.png");
    let image = image("image.png");
    let strip_width = (FRAME.0 * PREVIEW_FRAMES) as usize;
    let only = std::env::var("CUTFRAME_PREVIEWS").ok();
    for package in catalog.packages() {
        let manifest = &package.manifest;
        let wanted = |ids: &String| ids.split(',').any(|id| id.trim() == manifest.id.as_str());
        if !only.as_ref().is_none_or(wanted) {
            continue;
        }
        let effect = EffectRef {
            id: manifest.id.clone(),
            version: manifest.version,
        };
        // The project frame of strip frame `i`.
        let (project, frame_of): (Project, fn(u32) -> i64) = match manifest.kind {
            EffectKind::Effect if manifest.category == "retouch" => (project(&face, effect), |_| 0),
            EffectKind::Filter | EffectKind::Effect => {
                (project(&video, effect), |i| i64::from(i) * 4)
            }
            EffectKind::Transition => (transition_project(&video, &image, effect), |i| {
                CUT - WINDOW / 2 + 2 * i64::from(i)
            }),
            _ => continue,
        };
        let mut renderer = OfflineRenderer::new(
            Arc::clone(&gpu),
            OfflineOptions {
                failed_media: FailedMedia::Error,
                ..OfflineOptions::default()
            },
        );
        renderer.set_catalog(Arc::clone(&catalog));
        renderer.set_mattes(mattes::store(&project, &catalog, &[]));
        let mut rgb = vec![0u8; strip_width * FRAME.1 as usize * 3];
        for i in 0..PREVIEW_FRAMES {
            let rgba =
                match renderer.render_frame(&project, frame_of(i), FRAME, OutputFormat::Rgba8) {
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
