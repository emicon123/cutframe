//! Golden-frame tests of the render graph (render-graph.md §12, review F44).
//!
//! Every scene is a small project built on the committed media fixtures
//! (`tests/fixtures/media/`), rendered by `OfflineRenderer` (`FetchPolicy::Exact`,
//! `OutputFormat::Rgba8`) on WARP, the D3D12 software adapter: it ships with Windows, so every
//! machine and CI give the same pixels, and a missing adapter fails the tests instead of
//! skipping them. Each frame is compared with `tests/golden/<name>.png`: it passes when no
//! channel differs by more than 2/255 and at most 0.1 % of the pixels differ by more than
//! 1/255. On a mismatch the test writes `target/golden/<name>.actual.png` and
//! `<name>.diff.png` (differences x 32).
//!
//! ```text
//! CUTFRAME_UPDATE_GOLDEN=1 cargo test -p engine --test golden   # rewrite the references
//! ```
//!
//! Review the rewritten PNGs in the diff, like insta snapshots. Some scenes also assert
//! properties that do not depend on the references (exact colours, frame identities, the tone
//! map's look).
//!
//! The PNG still export (task 0400) of a golden scene is checked against that scene's reference
//! with the same tolerance (`a_png_still_export_matches_the_golden_frame`).
//!
//! The ignored test at the end runs on the hardware GPU (`--ignored`, local only).

use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use app_core::command::{Command, StabilizeClip};
use app_core::media::MediaPath;
use app_core::motion::{MotionPath, MotionStep, StabilizeLevel};
use app_core::props::{Animated, CropInsets, FitMode, Flip, Vec2, VisualProps};
use app_core::removal::{ObjectRemoval, ObjectRemovalId, TilePath, TileStep};
use app_core::text::{SpanStyle, TextAlign, TextSpan};
use app_core::tracking::TrackedRegionId;
use app_core::upscale::{Upscale, UpscaleId};
use app_core::{
    CanvasBackground, Clip, ClipFields, ClipSource, FrameFx, FrameInterpolation, FrameRate,
    MediaAsset, MediaId, Project, Rgba8, ShapeKind, ShapeStroke, ShapeStyle, Speed, TextStyle,
    Time, Track, TrackKind,
};
use engine::media::patch::{PatchWriter, stored_frames};
use engine::media::{fingerprint, probe};
use engine::render::{
    FailedMedia, GpuContext, OfflineOptions, OfflineRenderer, OutputFormat, RenderError,
    RenderedFrame,
};
use engine::text::{FontLibraryHandle, FontSources};

/// The references are rendered on WARP. The macOS runner's Metal device evaluates some shader
/// math with less precision (`pow`/`exp2` in `adjust`, rotated sampling), so a frame can land up
/// to a few levels away on many pixels (task 0495: `adjust-brightness` max 5/255 on 21 % of the
/// pixels). On macOS the references stay shared, with a looser limit that still catches a broken
/// shader, and every frame beyond the WARP limit is logged and kept for the CI artifact
/// (ADR-0010 decision 10).
const METAL: bool = cfg!(target_os = "macos");
/// Largest per-channel difference of a passing frame.
const MAX_DIFF: u8 = if METAL { 16 } else { 2 };
/// Share of pixels allowed to differ by more than 1/255.
const MAX_OFF_BY_MORE_THAN_ONE: f64 = if METAL { 1.0 } else { 0.001 };

const UPDATE_ENV: &str = "CUTFRAME_UPDATE_GOLDEN";

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> PathBuf {
    manifest().join("tests/fixtures/media").join(name)
}

/// WARP, shared by the tests of this binary. On macOS (no software adapter) the Metal device,
/// compared with the same WARP references and tolerances (ADR-0010 decision 10).
fn warp() -> Arc<GpuContext> {
    static GPU: OnceLock<Arc<GpuContext>> = OnceLock::new();
    Arc::clone(GPU.get_or_init(|| {
        let gpu = GpuContext::for_tests().expect("the test GPU (WARP on Windows, Metal on macOS)");
        let info = gpu.info();
        eprintln!(
            "golden scenes render on {} ({})",
            info.adapter, info.backend
        );
        if cfg!(target_os = "macos") {
            assert_eq!(info.backend, "Metal", "{info:?}");
        } else {
            assert!(info.software, "not the software adapter: {info:?}");
            assert_eq!(info.backend, "Dx12", "{info:?}");
        }
        Arc::new(gpu)
    }))
}

/// The GPU the scenes render on: WARP, unless the ignored hardware test replaced it.
fn scene_gpu() -> Arc<GpuContext> {
    let replaced = HARDWARE_GPU
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    replaced.unwrap_or_else(warp)
}

/// Set by [`hardware_decode_matches_software_and_every_scene_renders_without_it`] only.
static HARDWARE_GPU: Mutex<Option<Arc<GpuContext>>> = Mutex::new(None);

/// Golden scenes render one at a time: the tests share one device, and rendering them in
/// parallel on WARP only competes for the same CPU cores.
fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn asset(name: &str) -> MediaAsset {
    let path = fixture(name);
    let probed = probe(&path).unwrap_or_else(|err| panic!("{name}: {err}"));
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: fingerprint(&path).expect("fingerprint"),
        info: probed.info,
    }
}

fn ms(milliseconds: i64) -> Time {
    Time(milliseconds * app_core::FLICKS_PER_SECOND / 1000)
}

fn color_clip(start: Time, duration: Time, color: Rgba8) -> Clip {
    Clip::color("Colour", start, duration, color)
}

fn media_clip(asset: &MediaAsset, start: Time, duration: Time, source_in: Time) -> Clip {
    Clip::from(ClipFields {
        source: ClipSource::media_at(asset.id, source_in),
        ..Clip::color("Media", start, duration, Rgba8::BLACK).into()
    })
}

/// A looping sticker clip (design `stickers-shapes.md` §3.2): `loop_len` repeats for its length.
fn loop_clip(asset: &MediaAsset, start: Time, duration: Time, loop_len: Time) -> Clip {
    Clip::from(ClipFields {
        source: ClipSource::Media {
            media: asset.id,
            source_in: Time::ZERO,
            speed: Speed::NORMAL,
            reverse: false,
            loop_len: Some(loop_len),
            curve: None,
        },
        ..Clip::color("Loop", start, duration, Rgba8::BLACK).into()
    })
}

/// A shape clip at the project start, long enough for every frame a golden checks.
fn shape_clip(kind: ShapeKind, style: ShapeStyle) -> Clip {
    Clip::shape(kind.name(), Time::ZERO, ms(2000), style)
}

/// A project of `width` x `height` at 30 fps: `main` on the main track and `overlays` above it
/// (bottom to top), each `(clips, hidden)`.
fn project(
    (width, height): (u32, u32),
    media: Vec<MediaAsset>,
    main: Vec<Clip>,
    overlays: Vec<(Vec<Clip>, bool)>,
) -> Project {
    let mut project = Project::new("Golden");
    project.settings.width = width;
    project.settings.height = height;
    project.settings.frame_rate = FrameRate::FPS_30;
    project.background = CanvasBackground::Color {
        color: Rgba8::rgb(0x20, 0x40, 0x60),
    };
    project.media = media;
    project.tracks[0].clips = main;
    for (clips, hidden) in overlays {
        let mut track = Track::new(TrackKind::Video, "Overlay");
        track.clips = clips;
        track.hidden = hidden;
        project.tracks.insert(0, track);
    }
    project.validate().expect("a valid project");
    project
}

/// The bundled fonts plus the OFL test subsets, never system fonts (ADR-0009 §8).
fn test_fonts() -> FontLibraryHandle {
    static FONTS: OnceLock<FontLibraryHandle> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            FontLibraryHandle::load(&FontSources {
                bundled: Some(manifest().join("../../fonts")),
                imported: None,
                system: false,
                extra: vec![manifest().join("tests/fixtures/fonts")],
            })
        })
        .clone()
}

fn renderer(gpu: Arc<GpuContext>, failed_media: FailedMedia) -> OfflineRenderer {
    let mut renderer = OfflineRenderer::new(
        gpu,
        OfflineOptions {
            failed_media,
            ..OfflineOptions::default()
        },
    );
    renderer.set_fonts(test_fonts());
    renderer
}

/// Renders frame `n` of `project` at `size` as tight RGBA8.
fn render_with(
    renderer: &mut OfflineRenderer,
    project: &Project,
    n: i64,
    size: (u32, u32),
) -> Vec<u8> {
    match renderer.render_frame(project, n, size, OutputFormat::Rgba8) {
        Ok(RenderedFrame::Rgba8(rgba)) => rgba.to_vec(),
        Ok(RenderedFrame::Gpu(_)) => panic!("asked for Rgba8"),
        Err(err) => panic!("frame {n}: {err}"),
    }
}

/// Renders frame `n` of `project` at its canvas size on WARP.
fn render(project: &Project, n: i64) -> Vec<u8> {
    let size = (project.settings.width, project.settings.height);
    render_with(
        &mut renderer(scene_gpu(), FailedMedia::Placeholder),
        project,
        n,
        size,
    )
}

/// An RGBA8 picture.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Picture {
    size: (u32, u32),
    rgba: Vec<u8>,
}

impl Picture {
    fn new(size: (u32, u32), rgba: Vec<u8>) -> Self {
        assert_eq!(rgba.len(), size.0 as usize * size.1 as usize * 4);
        Self { size, rgba }
    }

    fn pixels(&self) -> impl Iterator<Item = &[u8; 4]> {
        self.rgba.as_chunks::<4>().0.iter()
    }

    fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.size.0 as usize + x as usize) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    /// Half the size, each pixel the mean of 2 x 2.
    fn halved(&self) -> Self {
        let size = (self.size.0 / 2, self.size.1 / 2);
        let mut rgba = Vec::with_capacity(size.0 as usize * size.1 as usize * 4);
        for y in 0..size.1 {
            for x in 0..size.0 {
                let four = [(0, 0), (1, 0), (0, 1), (1, 1)]
                    .map(|(dx, dy)| self.pixel(2 * x + dx, 2 * y + dy));
                rgba.extend((0..4).map(|channel| {
                    let sum: u16 = four.iter().map(|pixel| u16::from(pixel[channel])).sum();
                    ((sum + 2) / 4) as u8
                }));
            }
        }
        Self::new(size, rgba)
    }

    fn pixels_in(
        &self,
        (x0, y0, x1, y1): (u32, u32, u32, u32),
    ) -> impl Iterator<Item = [u8; 4]> + '_ {
        (y0..y1).flat_map(move |y| (x0..x1).map(move |x| self.pixel(x, y)))
    }
}

fn write_png(path: &Path, picture: &Picture) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).expect("create the PNG folder");
    }
    let file = File::create(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    let mut encoder = png::Encoder::new(BufWriter::new(file), picture.size.0, picture.size.1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    let mut writer = encoder.write_header().expect("PNG header");
    writer
        .write_image_data(&picture.rgba)
        .expect("PNG image data");
}

fn read_png(path: &Path) -> Picture {
    let file = File::open(path).unwrap_or_else(|err| {
        panic!(
            "{}: {err}. Create the reference with {UPDATE_ENV}=1 cargo test -p engine --test golden",
            path.display()
        )
    });
    let mut reader = png::Decoder::new(BufReader::new(file))
        .read_info()
        .expect("PNG header");
    let mut rgba = vec![0; reader.output_buffer_size().expect("PNG size")];
    let info = reader.next_frame(&mut rgba).expect("PNG data");
    assert_eq!(
        (info.color_type, info.bit_depth),
        (png::ColorType::Rgba, png::BitDepth::Eight),
        "{}",
        path.display()
    );
    rgba.truncate(info.buffer_size());
    Picture::new((info.width, info.height), rgba)
}

/// How far `actual` is from `reference`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Diff {
    max: u8,
    /// Where `max` is (the first such pixel).
    at: (u32, u32),
    /// Pixels with a channel that differs by more than 1/255.
    off_by_more_than_one: usize,
    /// Pixels with a channel that differs by more than 2/255.
    off_by_more_than_two: usize,
    pixels: usize,
}

impl Diff {
    fn of(reference: &Picture, actual: &Picture) -> Self {
        let mut max = 0;
        let mut at = 0;
        let mut off = 0;
        let mut off_two = 0;
        for (index, (a, b)) in reference.pixels().zip(actual.pixels()).enumerate() {
            let worst = a
                .iter()
                .zip(b)
                .map(|(x, y)| x.abs_diff(*y))
                .max()
                .unwrap_or(0);
            if worst > max {
                max = worst;
                at = index;
            }
            off += usize::from(worst > 1);
            off_two += usize::from(worst > 2);
        }
        let width = reference.size.0.max(1) as usize;
        Self {
            max,
            at: ((at % width) as u32, (at / width) as u32),
            off_by_more_than_one: off,
            off_by_more_than_two: off_two,
            pixels: reference.rgba.len() / 4,
        }
    }

    fn passes(&self) -> bool {
        self.max <= MAX_DIFF
            && self.off_by_more_than_one as f64 <= self.pixels as f64 * MAX_OFF_BY_MORE_THAN_ONE
    }
}

/// Compares `actual` with the reference `name`, or rewrites the reference when
/// [`UPDATE_ENV`] is `1`.
fn check(name: &str, actual: &Picture) {
    let reference_path = manifest().join("tests/golden").join(format!("{name}.png"));
    if std::env::var(UPDATE_ENV).is_ok_and(|v| v == "1") {
        write_png(&reference_path, actual);
        eprintln!("updated {}", reference_path.display());
        return;
    }
    let reference = read_png(&reference_path);
    assert_eq!(reference.size, actual.size, "{name}: size");
    let diff = Diff::of(&reference, actual);
    let out = manifest().join("../../target/golden");
    if diff.passes() {
        if METAL && diff.max > 2 {
            eprintln!("Metal drift beyond the WARP limit: {name} {diff:?}");
            write_png(&out.join(format!("{name}.actual.png")), actual);
        }
        return;
    }
    write_png(&out.join(format!("{name}.actual.png")), actual);
    let amplified = reference
        .pixels()
        .zip(actual.pixels())
        .flat_map(|(a, b)| {
            let d = |i: usize| a[i].abs_diff(b[i]).saturating_mul(32);
            [d(0), d(1), d(2), 255]
        })
        .collect();
    write_png(
        &out.join(format!("{name}.diff.png")),
        &Picture::new(actual.size, amplified),
    );
    panic!(
        "{name} differs from its reference: {diff:?} (allowed: max {MAX_DIFF}, at most {:.1} % \
         off by more than 1). See {}",
        MAX_OFF_BY_MORE_THAN_ONE * 100.0,
        out.display()
    );
}

/// Renders frame `n` at the canvas size and checks it against the reference `name`.
fn golden(name: &str, project: &Project, n: i64) -> Picture {
    let size = (project.settings.width, project.settings.height);
    let picture = Picture::new(size, render(project, n));
    check(name, &picture);
    picture
}

/// Like [`golden`] for pictures that follow a motion found in the video, compared at half size. Where
/// a sharp thing uncovers what is behind it, single pixels can belong to either, and the rounding
/// of the adapter moves them by a few steps. Returns the picture at full size.
fn golden_in_motion(name: &str, project: &Project, n: i64) -> Picture {
    let size = (project.settings.width, project.settings.height);
    let picture = Picture::new(size, render(project, n));
    check(name, &picture.halved());
    picture
}

/// Like [`golden`], with the effect catalogue the render plan resolves clip animations against
/// (task 0580).
fn golden_with_catalog(
    name: &str,
    project: &Project,
    n: i64,
    catalog: Arc<app_core::effects::EffectCatalog>,
) -> Picture {
    let size = (project.settings.width, project.settings.height);
    let mut renderer = renderer(scene_gpu(), FailedMedia::Placeholder);
    renderer.set_catalog(catalog);
    let picture = Picture::new(size, render_with(&mut renderer, project, n, size));
    check(name, &picture);
    picture
}

/// Rec.709 luma of an R'G'B' pixel, 0..=1.
fn luma([r, g, b, _]: [u8; 4]) -> f64 {
    (0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)) / 255.0
}

const SMALL: (u32, u32) = (64, 36);
const WIDE: (u32, u32) = (128, 72);
/// Where a square 64 x 64 video lands in a [`WIDE`] canvas with fit: 72 x 72 at x = 28.
const SQUARE_IN_WIDE: (u32, u32, u32, u32) = (28, 0, 100, 72);

#[test]
fn colour_background_and_colour_clips() {
    let _serial = serial();
    let project = project(
        SMALL,
        Vec::new(),
        vec![color_clip(Time::ZERO, ms(1000), Rgba8::rgb(200, 40, 10))],
        vec![(
            vec![Clip::from(ClipFields {
                visual: Some(app_core::props::VisualProps {
                    opacity: app_core::props::Animated::constant(0.5),
                    ..Default::default()
                }),
                ..color_clip(ms(1000), ms(1000), Rgba8::rgb(255, 255, 255)).into()
            })],
            false,
        )],
    );
    let clip = golden("colour_clip", &project, 0);
    assert!(
        clip.pixels_in((0, 0, 64, 36))
            .all(|p| p == [200, 40, 10, 255])
    );
    let background = golden("colour_background", &project, 75);
    assert!(
        background
            .pixels_in((0, 0, 64, 36))
            .all(|p| p == [0x20, 0x40, 0x60, 255])
    );
    // Half-transparent white over the background: (white + background) / 2.
    let half = golden("colour_half_opacity", &project, 45);
    let expected = [143.5, 159.5, 175.5];
    for p in half.pixels_in((0, 0, 64, 36)) {
        for c in 0..3 {
            assert!((f64::from(p[c]) - expected[c]).abs() <= 1.0, "{p:?}");
        }
    }
}

fn sdr_project() -> Project {
    let video = asset("h264-aac.mp4");
    let main = vec![media_clip(&video, Time::ZERO, ms(1000), Time::ZERO)];
    project(WIDE, vec![video], main, Vec::new())
}

#[test]
fn sdr_h264_frames_by_pts() {
    let _serial = serial();
    let project = sdr_project();
    let frames: Vec<Picture> = [0, 10, 29]
        .into_iter()
        .map(|n| golden(&format!("sdr_h264_f{n:02}"), &project, n))
        .collect();
    // Three different source frames; the pillarbox is the background.
    assert_ne!(frames[0], frames[1]);
    assert_ne!(frames[1], frames[2]);
    for frame in &frames {
        assert_eq!(frame.pixel(2, 36), [0x20, 0x40, 0x60, 255]);
        assert_eq!(frame.pixel(125, 36), [0x20, 0x40, 0x60, 255]);
    }
}

#[test]
fn sdr_h264_at_half_render_size() {
    let _serial = serial();
    let project = sdr_project();
    let rgba = render_with(
        &mut renderer(scene_gpu(), FailedMedia::Placeholder),
        &project,
        10,
        (64, 36),
    );
    check("sdr_h264_half", &Picture::new((64, 36), rgba));
}

#[test]
fn portrait_hevc_is_upright() {
    let _serial = serial();
    let video = asset("hevc-portrait-cw90-vfr.mov");
    let main = vec![media_clip(&video, Time::ZERO, ms(2000), Time::ZERO)];
    let project = project(WIDE, vec![video], main, Vec::new());
    golden("portrait_hevc_cw90", &project, 15);
}

/// Takes "an object" out of `project`'s first clip, which shows `media[0]`: a tile of 32 x 24 pixels
/// that moves by two pixels per frame, from `start` of the video on. `change` gives its new brightness.
fn patched(
    project: &Project,
    dir: &Path,
    (start, end): (Time, Time),
    change: fn(u16) -> u16,
) -> Project {
    const TILE: (usize, usize) = (32, 24);
    let mut project = project.clone();
    let video = project.media[0].clone();
    let info = video.info.video.clone().expect("a video");
    let file = dir.join(format!("{}.mov", MediaId::new()));
    let mut writer: Option<PatchWriter> = None;
    let mut steps: Vec<TileStep> = Vec::new();
    let from = Path::new(&video.path.absolute);
    stored_frames(
        from,
        &video,
        start..end,
        &AtomicBool::new(false),
        &mut |frame| {
            let time = (frame.time - start).max(Time::ZERO);
            let (x, y) = (16 + 2 * (steps.len() % 8), 8);
            steps.push(TileStep {
                time,
                x: x as u32,
                y: y as u32,
            });
            let step = |n: usize| if n == 0 { 1 } else { 2 };
            let planes = [0, 1, 2].map(|n| {
                let (s, row) = (step(n), frame.size.0.div_ceil(step(n)));
                let samples = (y / s..(y + TILE.1) / s)
                    .flat_map(|v| &frame.planes[n][v * row + x / s..v * row + (x + TILE.0) / s]);
                samples
                    .map(|v| if n == 0 { change(*v) } else { *v })
                    .collect::<Vec<u16>>()
            });
            let writer = writer.get_or_insert_with(|| {
                PatchWriter::create(&file, &info, TILE, frame.time_base).expect("create the patch")
            });
            writer
                .write(time, frame.until - frame.time, &planes)
                .expect("write the patch");
            ControlFlow::Continue(())
        },
    )
    .expect("read the video");
    writer.expect("frames").finish().expect("finish the patch");
    let probed = probe(&file).expect("probe the patch");
    let patch = MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(file.to_string_lossy()),
        fingerprint: fingerprint(&file).expect("fingerprint"),
        info: probed.info,
    };
    let removal = ObjectRemoval {
        id: ObjectRemovalId::new(),
        media: video.id,
        source_hash: video.fingerprint.hash.clone(),
        region: TrackedRegionId::new(),
        name: None,
        number: 1,
        patch: patch.id,
        start,
        end,
        picture: (info.width, info.height),
        tile: (TILE.0 as u32, TILE.1 as u32),
        path: Arc::new(TilePath(steps)),
    };
    let main = project.main_index().expect("the main track");
    let visual = project.tracks[main].clips[0].visual.get_or_insert_default();
    visual.removals = vec![removal.id];
    project.media.push(patch);
    project.object_removals.push(removal);
    project.validate().expect("a valid project");
    project
}

/// F4.03: the new pixels of a removed object land exactly on the old ones, frame by frame, also for a
/// rotated, trimmed and sped up video, and nothing around them changes.
#[test]
fn a_patch_covers_its_own_pixels_only() {
    let _serial = serial();
    let dir = std::env::temp_dir().join(format!("cutframe-golden-{}", MediaId::new()));
    std::fs::create_dir_all(&dir).expect("a folder for the patches");
    for (name, percent, source_in, frames) in [
        ("h264-aac.mp4", 100, 200, [0, 4, 7]),
        ("numbered-gop.mp4", 200, 200, [0, 4, 7]),
        ("hevc-portrait-cw90-vfr.mov", 100, 200, [0, 4, 7]),
        ("grey-ramp-10bit.mkv", 100, 0, [0, 1, 2]),
    ] {
        let video = asset(name);
        let info = video.info.video.clone().expect("a video");
        let turned = info.rotation.swaps_axes();
        let stored = (info.width, info.height);
        let canvas = if turned { (stored.1, stored.0) } else { stored };
        let mut clip = media_clip(&video, Time::ZERO, ms(300), ms(source_in));
        if let ClipSource::Media { speed, .. } = &mut clip.source {
            *speed = Speed::new(percent).expect("speed");
        }
        let plain = project(canvas, vec![video], vec![clip], Vec::new());
        let range = (ms(source_in / 2), ms(1000));
        let same = patched(&plain, &dir, range, |v| v);
        let other = patched(
            &plain,
            &dir,
            range,
            |v| if v < 128 { v + 60 } else { v - 60 },
        );
        for n in frames {
            let before = Picture::new(canvas, render(&plain, n));
            let diff = Diff::of(&before, &Picture::new(canvas, render(&same, n)));
            assert!(diff.passes(), "{name} frame {n}: {diff:?}");

            let after = Picture::new(canvas, render(&other, n));
            let changed: Vec<(u32, u32)> = (0..canvas.1)
                .flat_map(|y| (0..canvas.0).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    let (a, b) = (before.pixel(x, y), after.pixel(x, y));
                    (0..3).any(|c| a[c].abs_diff(b[c]) > MAX_DIFF)
                })
                .collect();
            let wide = changed.iter().map(|p| p.0).max().unwrap_or(0) + 1
                - changed.iter().map(|p| p.0).min().unwrap_or(0);
            let high = changed.iter().map(|p| p.1).max().unwrap_or(0) + 1
                - changed.iter().map(|p| p.1).min().unwrap_or(0);
            let tile = if turned { (24, 32) } else { (32, 24) };
            assert!(
                (tile.0 - 4..=tile.0 + 2).contains(&wide)
                    && (tile.1 - 4..=tile.1 + 2).contains(&high),
                "{name} frame {n}: {wide} x {high} pixels changed"
            );
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Gives `project`'s first clip, which shows `media[0]`, a picture twice as large: the video with fine
/// columns, `STRIPES` brighter and darker, which the video itself cannot have.
fn enlarged(project: &Project, dir: &Path, (start, end): (Time, Time)) -> Project {
    let mut project = project.clone();
    let video = project.media[0].clone();
    let info = video.info.video.clone().expect("a video");
    let size = (info.width as usize * 2, info.height as usize * 2);
    let file = dir.join(format!("{}.mov", MediaId::new()));
    let mut writer: Option<PatchWriter> = None;
    let from = Path::new(&video.path.absolute);
    let stop = AtomicBool::new(false);
    stored_frames(from, &video, start..end, &stop, &mut |frame| {
        let planes = [0, 1, 2].map(|n| {
            let step = if n == 0 { 1 } else { 2 };
            let (width, height) = (size.0 / step, size.1 / step);
            let row = frame.size.0.div_ceil(step);
            let at = |i: usize| {
                let (x, y) = (i % width, i / width);
                let value = frame.planes[n][y / 2 * row + x / 2];
                match (n, x % 2) {
                    (0, 0) => (value + STRIPES).min(255),
                    (0, _) => value.saturating_sub(STRIPES),
                    _ => value,
                }
            };
            (0..width * height).map(at).collect::<Vec<u16>>()
        });
        let writer = writer.get_or_insert_with(|| {
            PatchWriter::create(&file, &info, size, frame.time_base).expect("create the file")
        });
        let time = (frame.time - start).max(Time::ZERO);
        writer
            .write(time, frame.until - frame.time, &planes)
            .expect("write the file");
        ControlFlow::Continue(())
    })
    .expect("read the video");
    writer.expect("frames").finish().expect("finish the file");
    let probed = probe(&file).expect("probe the file");
    let enhanced = MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(file.to_string_lossy()),
        fingerprint: fingerprint(&file).expect("fingerprint"),
        info: probed.info,
    };
    let upscale = Upscale {
        id: UpscaleId::new(),
        media: video.id,
        source_hash: video.fingerprint.hash.clone(),
        enhanced: enhanced.id,
        start,
        end,
        picture: (info.width, info.height),
        output: (size.0 as u32, size.1 as u32),
    };
    let main = project.main_index().expect("the main track");
    let visual = project.tracks[main].clips[0].visual.get_or_insert_default();
    visual.upscale = Some(upscale.id);
    project.media.push(enhanced);
    project.upscales.push(upscale);
    project.validate().expect("a valid project");
    project
}

const STRIPES: u16 = 24;

/// F4.05: a clip shows its larger picture with all its pixels, frame by frame, also turned, trimmed and
/// sped up; outside the stretch that has one, and without the file, it shows the video.
#[test]
fn an_upscaled_clip_uses_the_larger_picture() {
    let _serial = serial();
    let dir = std::env::temp_dir().join(format!("cutframe-golden-{}", MediaId::new()));
    std::fs::create_dir_all(&dir).expect("a folder for the files");
    // The mean step between neighbours across the stripes.
    let step = |picture: &Picture, turned: bool| {
        let (width, height) = picture.size;
        let (dx, dy) = if turned { (0, 1) } else { (1, 0) };
        let mut sum = 0u64;
        for y in 0..height - 1 {
            for x in 0..width - 1 {
                let (a, b) = (picture.pixel(x, y), picture.pixel(x + dx, y + dy));
                sum += u64::from(a[1].abs_diff(b[1]));
            }
        }
        sum as f64 / f64::from((width - 1) * (height - 1))
    };
    let mean_diff = |a: &Picture, b: &Picture| {
        let sum: u64 = a
            .rgba
            .iter()
            .zip(&b.rgba)
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        sum as f64 / a.rgba.len() as f64
    };
    for (name, percent, source_in, frames) in [
        ("h264-aac.mp4", 100, 200, [0, 4, 7]),
        ("numbered-gop.mp4", 200, 200, [0, 4, 7]),
        ("hevc-portrait-cw90-vfr.mov", 100, 200, [0, 4, 7]),
    ] {
        let video = asset(name);
        let info = video.info.video.clone().expect("a video");
        let turned = info.rotation.swaps_axes();
        let mut clip = media_clip(&video, Time::ZERO, ms(300), ms(source_in));
        if let ClipSource::Media { speed, .. } = &mut clip.source {
            *speed = Speed::new(percent).expect("speed");
        }
        let small = info.display_size();
        let large = (small.0 * 2, small.1 * 2);
        let plain = project(small, vec![video], vec![clip], Vec::new());
        let upscaled = enlarged(&plain, &dir, (ms(source_in / 2), ms(1000)));
        let draw = |project: &Project, n, size| {
            let renderer = &mut renderer(scene_gpu(), FailedMedia::Placeholder);
            Picture::new(size, render_with(renderer, project, n, size))
        };
        for n in frames {
            let more =
                step(&draw(&upscaled, n, large), turned) - step(&draw(&plain, n, large), turned);
            assert!(more > 20.0, "{name} frame {n}: {more}");
            // The columns cancel out in a small picture: it is the same frame.
            let off = mean_diff(&draw(&upscaled, n, small), &draw(&plain, n, small));
            assert!(off < 6.0, "{name} frame {n}: {off}");
        }

        let mut elsewhere = upscaled.clone();
        elsewhere.upscales[0].start = ms(5000);
        elsewhere.upscales[0].end = ms(6000);
        assert_eq!(draw(&elsewhere, 4, large), draw(&plain, 4, large), "{name}");

        let mut gone = upscaled.clone();
        gone.media[1].path = MediaPath::absolute(dir.join("gone.mov").to_string_lossy());
        assert_eq!(draw(&gone, 4, large), draw(&plain, 4, large), "{name}");
        let mut strict = renderer(scene_gpu(), FailedMedia::Error);
        assert!(
            strict
                .render_frame(&gone, 4, large, OutputFormat::Rgba8)
                .is_err(),
            "{name}: an export must not go on without the file"
        );

        // A removed object is drawn on top.
        let patched = patched(&plain, &dir, (ms(source_in / 2), ms(1000)), |v| {
            if v < 128 { v + 60 } else { v - 60 }
        });
        let both = enlarged(&patched, &dir, (ms(source_in / 2), ms(1000)));
        let (both, only) = (draw(&both, 4, large), draw(&upscaled, 4, large));
        let (new, old) = (both.rgba.as_chunks::<4>().0, only.rgba.as_chunks::<4>().0);
        let changed = new
            .iter()
            .zip(old)
            .filter(|(a, b)| a[1].abs_diff(b[1]) > 8)
            .count();
        let tile = 4 * 32 * 24;
        assert!(
            (tile / 2..=tile * 5 / 4).contains(&changed),
            "{name}: {changed}"
        );
        assert!(
            step(&both, turned) > 15.0,
            "{name}: larger around the object"
        );

        // Frame effects mix frames of the larger picture.
        let mut blurred = upscaled.clone();
        let main = blurred.main_index().expect("the main track");
        let visual = blurred.tracks[main].clips[0]
            .visual
            .as_mut()
            .expect("visual");
        visual.frame_fx = FrameFx {
            motion_blur: 0.5,
            ..FrameFx::default()
        };
        let more = step(&draw(&blurred, 4, large), turned);
        assert!(more > 10.0, "{name}: {more}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn anamorphic_mpeg2_has_its_display_shape() {
    let _serial = serial();
    let video = asset("mpeg2-anamorphic.mpg");
    let main = vec![media_clip(&video, Time::ZERO, ms(300), Time::ZERO)];
    // 144 x 108 with 4:3 pixels is 192 x 108 on screen: it fills a 192 x 108 canvas.
    let project = project((192, 108), vec![video], main, Vec::new());
    let picture = golden("anamorphic_mpeg2", &project, 5);
    let background = [0x20, 0x40, 0x60, 255];
    assert!(
        picture.pixels_in((0, 0, 1, 108)).all(|p| p != background)
            && picture
                .pixels_in((191, 0, 192, 108))
                .all(|p| p != background),
        "no pillarbox: the picture is 192 pixels wide"
    );
}

#[test]
fn png_with_alpha_over_a_colour_clip() {
    let _serial = serial();
    let image = asset("image-alpha.png");
    let colour = Rgba8::rgb(20, 120, 200);
    let project = project(
        (128, 96),
        vec![image.clone()],
        vec![color_clip(Time::ZERO, ms(1000), colour)],
        vec![(
            vec![media_clip(&image, Time::ZERO, ms(1000), Time::ZERO)],
            false,
        )],
    );
    let picture = golden("image_alpha_over_colour", &project, 0);
    // Alpha 0 in the left column: the colour clip shows through.
    for y in 0..96 {
        let p = picture.pixel(0, y);
        assert!(
            p[..3]
                .iter()
                .zip([colour.r, colour.g, colour.b])
                .all(|(a, b)| a.abs_diff(b) <= 2),
            "{p:?}"
        );
    }
}

#[test]
fn jpeg_with_exif_orientation_is_upright() {
    let _serial = serial();
    let image = asset("exif-orientation-6.jpg");
    let main = vec![media_clip(&image, Time::ZERO, ms(1000), Time::ZERO)];
    let project = project(WIDE, vec![image], main, Vec::new());
    let picture = golden("jpeg_exif_orientation_6", &project, 0);
    // 48 x 64 upright: 54 x 72 in the middle, the background left and right of it.
    assert_eq!(picture.pixel(30, 36), [0x20, 0x40, 0x60, 255]);
    assert_ne!(picture.pixel(64, 36), [0x20, 0x40, 0x60, 255]);
}

/// The mean luma (0..=255) of each 16-pixel column of `picture`: what the eye sees of a dithered
/// gradient.
fn column_means(picture: &Picture) -> Vec<f64> {
    let (width, height) = picture.size;
    (0..width / 16)
        .map(|i| {
            let column = (i * 16, 0, (i + 1) * 16, height);
            picture.pixels_in(column).map(luma).sum::<f64>() * 255.0 / f64::from(16 * height)
        })
        .collect()
}

/// Task 0750 "done when": a graded 10-bit source shows no banding that the 8-bit path shows
/// (ADR-0014). The same slow grey ramp from a 10-bit and an 8-bit file, as it is, through a strong
/// `adjust`, through a steep curve, and through HSL (task 0760; tinted first, greys have no hue).
#[test]
fn a_10_bit_ramp_stays_smooth_where_8_bits_band() {
    let _serial = serial();
    let size = (512, 64);
    let steps = |name: &str, grade: &app_core::effects::EffectInstance| -> Vec<f64> {
        let ramp = asset(name);
        let mut clip = media_clip(&ramp, Time::ZERO, ms(300), Time::ZERO);
        clip.effects = vec![grade.clone()];
        let project = project(size, vec![ramp], vec![clip], Vec::new());
        let mut renderer = renderer(scene_gpu(), FailedMedia::Placeholder);
        renderer.set_catalog(effects::bundled());
        let picture = Picture::new(size, render_with(&mut renderer, &project, 0, size));
        let means = column_means(&picture);
        means.windows(2).map(|w| w[1] - w[0]).collect()
    };
    let flat = |steps: &[f64]| steps.iter().filter(|s| s.abs() < 0.05).count();
    let largest = |steps: &[f64]| steps.iter().copied().fold(0.0, f64::max);
    let strong = effects::adjust(&[
        ("exposure", 0.2),
        ("contrast", 1.0),
        ("whites", 1.0),
        ("blacks", -1.0),
    ]);
    let curve = compounds::effect("adjust", &[("curveMaster", grading::steep_curve())]);
    let hsl = effects::adjust(&[
        ("temperature", 1.0),
        ("hslOrangeSat", 1.0),
        ("hslOrangeLum", 1.0),
        ("hslYellowSat", 1.0),
        ("hslYellowLum", 1.0),
    ]);
    for (grade, least) in [
        (&effects::adjust(&[]), 0.2),
        (&strong, 1.0),
        (&curve, 1.0),
        (&hsl, 0.2),
    ] {
        let fine = steps("grey-ramp-10bit.mkv", grade);
        let coarse = steps("grey-ramp-8bit.mkv", grade);
        eprintln!("10-bit steps {fine:.2?}\n8-bit steps {coarse:.2?}");
        // 8 bits: flat bands with a jump between them.
        assert!(flat(&coarse) >= 10);
        assert!(largest(&coarse) > 1.3 * largest(&fine));
        // 10 bits: every column is brighter than the one before, also where the ramp is slower
        // than one 8-bit code per column (that is the dither of the output pass).
        assert!(fine.iter().all(|&s| s > least), "{fine:.2?}");
    }
}

/// The tone map is wired (render-graph.md §5.2): the HDR picture is neither washed out to grey
/// nor clipped, and its mid-tones are close to the SDR version of the same test pattern.
fn assert_natural_hdr(name: &str, hdr: &Picture, sdr: &Picture) {
    let pixels: Vec<[u8; 4]> = hdr.pixels_in(SQUARE_IN_WIDE).collect();
    let mean = pixels.iter().copied().map(luma).sum::<f64>() / pixels.len() as f64;
    let sdr_mean = sdr.pixels_in(SQUARE_IN_WIDE).map(luma).sum::<f64>() / pixels.len() as f64;
    let saturated = pixels
        .iter()
        .filter(|p| {
            let max = p[..3].iter().max().copied().unwrap_or(0);
            let min = p[..3].iter().min().copied().unwrap_or(0);
            max - min >= 100
        })
        .count() as f64
        / pixels.len() as f64;
    let clipped = pixels
        .iter()
        .filter(|p| p[..3].iter().all(|&c| c >= 254))
        .count() as f64
        / pixels.len() as f64;
    eprintln!(
        "{name}: mean luma {mean:.3} (SDR {sdr_mean:.3}), saturated {:.1} %, clipped white {:.1} %",
        saturated * 100.0,
        clipped * 100.0
    );
    assert!(
        (0.2..=0.8).contains(&mean) && (mean - sdr_mean).abs() < 0.2,
        "{name}: mean luma {mean:.3} against SDR {sdr_mean:.3}"
    );
    assert!(
        saturated > 0.2,
        "{name}: grey-washed ({saturated:.3} saturated)"
    );
    assert!(clipped < 0.1, "{name}: clipped ({clipped:.3} white)");
}

#[test]
fn hdr_hlg_and_pq_are_tone_mapped() {
    let _serial = serial();
    // The HDR fixtures are 0.3 s long: frame 5 of each, against frame 5 of the SDR fixture
    // (the same test pattern).
    let sdr = Picture::new(WIDE, render(&sdr_project(), 5));
    for (name, file) in [
        ("hdr_hlg_hevc", "hevc-hlg-dv84.mov"),
        ("hdr_pq_av1_10bit", "av1-10bit-pq.mp4"),
    ] {
        let video = asset(file);
        let main = vec![media_clip(&video, Time::ZERO, ms(300), Time::ZERO)];
        let project = project(WIDE, vec![video], main, Vec::new());
        let picture = golden(name, &project, 5);
        assert_natural_hdr(name, &picture, &sdr);
    }
}

#[test]
fn overlays_draw_above_main_and_hidden_tracks_not_at_all() {
    let _serial = serial();
    let video = asset("h264-aac.mp4");
    let image = asset("image-alpha.png");
    let hidden = Rgba8::rgb(255, 0, 255);
    let project = project(
        WIDE,
        vec![video.clone(), image.clone()],
        vec![media_clip(&video, Time::ZERO, ms(1000), Time::ZERO)],
        vec![
            (
                vec![media_clip(&image, Time::ZERO, ms(1000), Time::ZERO)],
                false,
            ),
            (vec![color_clip(Time::ZERO, ms(1000), hidden)], true),
        ],
    );
    let picture = golden("overlay_order", &project, 10);
    assert!(
        picture
            .pixels_in((0, 0, 128, 72))
            .all(|p| p != [255, 0, 255, 255])
    );
    // The 4:3 image (96 x 72 at x = 16) is drawn over the video's pillarbox (x >= 100).
    let under = Picture::new(WIDE, render(&sdr_project(), 10));
    assert_eq!(under.pixel(108, 36), [0x20, 0x40, 0x60, 255]);
    assert_ne!(picture.pixel(108, 36), under.pixel(108, 36));
}

#[test]
fn a_cut_point_shows_the_next_clip() {
    let _serial = serial();
    let video = asset("h264-aac.mp4");
    // Two clips of the same file, both from its start: at 0.5 s the second clip's first frame
    // shows, not frame 15 of the first clip.
    let main = vec![
        media_clip(&video, Time::ZERO, ms(500), Time::ZERO),
        media_clip(&video, ms(500), ms(500), Time::ZERO),
    ];
    let project = project(WIDE, vec![video], main, Vec::new());
    let cut = golden("cut_point", &project, 15);
    let first = Picture::new(WIDE, render(&sdr_project(), 0));
    assert_eq!(cut, first, "the next clip's first frame");
}

// ---- Speed, reverse and freeze frames (`clip-speed-audio.md` §9) ----------------------------

/// The canvas of the numbered fixture: 64 x 32, the picture fills it.
const NUMBERED: (u32, u32) = (64, 32);

/// The source frame a render of `numbered-gop.mp4` shows: bit b is the bar at x = 8b..8b+7.
fn shown_frame(picture: &Picture) -> u32 {
    (0..8)
        .filter(|&bit| luma(picture.pixel(8 * bit + 4, 16)) > 0.5)
        .map(|bit| 1 << bit)
        .sum()
}

/// A media clip of `asset` at `percent` speed, `reverse`d or not.
fn paced_clip(
    asset: &MediaAsset,
    start: Time,
    duration: Time,
    source_in: Time,
    percent: u16,
    reverse: bool,
) -> Clip {
    Clip::from(ClipFields {
        source: ClipSource::Media {
            media: asset.id,
            source_in,
            speed: Speed::new(percent).expect("speed"),
            reverse,
            loop_len: None,
            curve: None,
        },
        ..media_clip(asset, start, duration, source_in).into()
    })
}

fn numbered_project(main: Vec<Clip>, video: MediaAsset) -> Project {
    project(NUMBERED, vec![video], main, Vec::new())
}

#[test]
fn speed_2x_and_half_speed_show_the_mapped_source_frames() {
    let _serial = serial();
    let video = asset("numbered-gop.mp4");
    // 2x over source 0..2 s: project frame n covers source frames 2n and 2n + 1 and shows the
    // one at its centre, 2n + 1.
    let fast = numbered_project(
        vec![paced_clip(
            &video,
            Time::ZERO,
            ms(1000),
            Time::ZERO,
            200,
            false,
        )],
        video.clone(),
    );
    let picture = golden("speed_2x", &fast, 10);
    assert_eq!(shown_frame(&picture), 21);
    let mut offline = renderer(scene_gpu(), FailedMedia::Error);
    for n in [0, 5, 12, 29] {
        let picture = Picture::new(NUMBERED, render_with(&mut offline, &fast, n, NUMBERED));
        assert_eq!(shown_frame(&picture), 2 * n as u32 + 1, "2x frame {n}");
    }
    // 0.5x from source 0.5 s: every source frame for two project frames.
    let slow = numbered_project(
        vec![paced_clip(&video, Time::ZERO, ms(2000), ms(500), 50, false)],
        video,
    );
    let picture = golden("speed_half", &slow, 7);
    assert_eq!(shown_frame(&picture), 18);
    let mut offline = renderer(scene_gpu(), FailedMedia::Error);
    let shown: Vec<u32> = (0..12)
        .map(|n| {
            shown_frame(&Picture::new(
                NUMBERED,
                render_with(&mut offline, &slow, n, NUMBERED),
            ))
        })
        .collect();
    assert_eq!(shown, [15, 15, 16, 16, 17, 17, 18, 18, 19, 19, 20, 20]);
}

/// Export renders a reversed clip exactly: every frame equals the forward render of the source
/// frame it maps to, across every GOP boundary (keyframes at 0, 12, 21, 30, 39, 48, 57).
#[test]
fn a_reversed_clip_plays_the_source_backwards_exactly() {
    let _serial = serial();
    let video = asset("numbered-gop.mp4");
    let reversed = numbered_project(
        vec![paced_clip(
            &video,
            Time::ZERO,
            ms(2000),
            Time::ZERO,
            100,
            true,
        )],
        video.clone(),
    );
    let forward = numbered_project(
        vec![media_clip(&video, Time::ZERO, ms(2000), Time::ZERO)],
        video,
    );
    let first = golden("reverse_f00", &reversed, 0);
    assert_eq!(shown_frame(&first), 59, "the end of the range first");
    let across = golden("reverse_f03", &reversed, 3);
    assert_eq!(shown_frame(&across), 56, "below the keyframe at 57");
    let mut backwards = renderer(scene_gpu(), FailedMedia::Error);
    let mut ahead = renderer(scene_gpu(), FailedMedia::Error);
    for n in 0..60 {
        let back = render_with(&mut backwards, &reversed, n, NUMBERED);
        let fwd = render_with(&mut ahead, &forward, 59 - n, NUMBERED);
        assert!(
            back == fwd,
            "reversed frame {n} differs from forward frame {}",
            59 - n
        );
        assert_eq!(shown_frame(&Picture::new(NUMBERED, back)), 59 - n as u32);
    }
}

/// A freeze frame inserted at the playhead shows the frame the clip showed there, held.
#[test]
fn a_freeze_frame_holds_the_frame_under_the_playhead() {
    let _serial = serial();
    let video = asset("numbered-gop.mp4");
    let frame = FrameRate::FPS_30.frame_duration();
    let original = media_clip(&video, Time::ZERO, ms(2000), Time::ZERO);
    // The playhead at project frame 20 (InsertFreezeFrame samples like the render plan).
    let at = Time(20 * frame.flicks());
    let source_time = original
        .frame_sample_time(at, frame)
        .expect("inside the clip");
    let before = Picture::new(
        NUMBERED,
        render(&numbered_project(vec![original], video.clone()), 20),
    );
    let left = media_clip(&video, Time::ZERO, at, Time::ZERO);
    let freeze = Clip::from(ClipFields {
        source: ClipSource::Freeze {
            media: video.id,
            source_time,
        },
        ..Clip::color("Freeze", at, ms(1000), Rgba8::BLACK).into()
    });
    let right = media_clip(&video, at + ms(1000), ms(1000), at);
    let project = numbered_project(vec![left, freeze, right], video);
    let held = golden("freeze_frame", &project, 20);
    assert_eq!(held, before, "the frame the clip showed");
    assert_eq!(shown_frame(&held), 20);
    let mut offline = renderer(scene_gpu(), FailedMedia::Error);
    for n in [19, 20, 35, 49, 50] {
        let picture = Picture::new(NUMBERED, render_with(&mut offline, &project, n, NUMBERED));
        let expected = match n {
            ..20 => n,
            20..50 => 20,
            _ => n - 30,
        };
        assert_eq!(shown_frame(&picture), expected as u32, "frame {n}");
    }
}

// ---- Clip properties and canvas backgrounds (task 0350) -------------------------------------

const BACKGROUND: [u8; 4] = [0x20, 0x40, 0x60, 255];

/// `clip` with `edit` applied to its visual props.
fn with_visual(mut clip: Clip, edit: impl FnOnce(&mut VisualProps)) -> Clip {
    edit(clip.visual.as_mut().expect("a visual clip"));
    clip
}

/// The 64 x 64 SDR test pattern on the main track of a [`WIDE`] canvas, with `edit`.
fn transformed(edit: impl FnOnce(&mut VisualProps)) -> Project {
    let video = asset("h264-aac.mp4");
    let clip = with_visual(media_clip(&video, Time::ZERO, ms(1000), Time::ZERO), edit);
    project(WIDE, vec![video], vec![clip], Vec::new())
}

fn is_background(p: [u8; 4]) -> bool {
    p == BACKGROUND
}

#[test]
fn position_and_scale_move_and_resize_the_picture() {
    let _serial = serial();
    // Half size (36 x 36), centre moved by a quarter canvas width right and a fifth up:
    // (64 + 32, 36 - 14.4) = (96, 21.6).
    let project = transformed(|v| {
        v.scale.value = Vec2 { x: 0.5, y: 0.5 };
        v.position.value = Vec2 { x: 0.25, y: -0.2 };
    });
    let picture = golden("transform_position_scale", &project, 10);
    assert!(!is_background(picture.pixel(96, 21)));
    assert!(is_background(picture.pixel(64, 36)), "the old centre");
    assert!(is_background(picture.pixel(76, 21)), "left of the picture");
    assert!(is_background(picture.pixel(96, 42)), "below the picture");
}

#[test]
fn rotation_turns_the_picture_clockwise_about_its_centre() {
    let _serial = serial();
    let picture = golden(
        "transform_rotation_30",
        &transformed(|v| v.rotation.value = 30.0),
        10,
    );
    // The 72 x 72 square turned clockwise by 30 degrees has its vertices at (50.8, -13.2),
    // (113.2, 22.8), (77.2, 85.2) and (14.8, 49.2).
    for inside in [(28, 36), (100, 36), (64, 2), (108, 22)] {
        assert!(
            !is_background(picture.pixel(inside.0, inside.1)),
            "{inside:?}"
        );
    }
    // (108, 50) would be inside after a counter-clockwise turn.
    for outside in [(20, 5), (120, 60), (108, 50)] {
        assert!(
            is_background(picture.pixel(outside.0, outside.1)),
            "{outside:?}"
        );
    }
    // A quarter turn of a square equals the source rotated, so it differs from the upright one.
    let quarter = render(&transformed(|v| v.rotation.value = 90.0), 10);
    assert_ne!(quarter, render(&sdr_project(), 10));
}

#[test]
fn non_uniform_scale_stretches_one_axis() {
    let _serial = serial();
    // 1.5 x 0.5: 108 x 36, centred.
    let picture = golden(
        "transform_non_uniform_scale",
        &transformed(|v| v.scale.value = Vec2 { x: 1.5, y: 0.5 }),
        10,
    );
    assert!(!is_background(picture.pixel(12, 36)));
    assert!(!is_background(picture.pixel(115, 36)));
    assert!(is_background(picture.pixel(64, 10)));
    assert!(is_background(picture.pixel(64, 62)));
}

/// `picture` mirrored left to right.
fn mirrored(picture: &Picture) -> Picture {
    let (w, h) = picture.size;
    let rgba = (0..h)
        .flat_map(|y| (0..w).rev().flat_map(move |x| picture.pixel(x, y)))
        .collect();
    Picture::new(picture.size, rgba)
}

#[test]
fn flip_mirrors_the_picture() {
    let _serial = serial();
    let upright = Picture::new(WIDE, render(&sdr_project(), 10));
    let flip = |horizontal, vertical| Flip {
        horizontal,
        vertical,
    };
    let horizontal = golden(
        "transform_flip_horizontal",
        &transformed(|v| v.flip = flip(true, false)),
        10,
    );
    // Each picture is dithered by at most one code, with a pattern that does not mirror.
    let diff = Diff::of(&mirrored(&upright), &horizontal);
    assert!(
        diff.max <= 2,
        "a horizontal flip is the mirror image: {diff:?}"
    );
    let vertical = golden(
        "transform_flip_vertical",
        &transformed(|v| v.flip = flip(false, true)),
        10,
    );
    assert_ne!(vertical, upright);
    // Both flips are a half turn.
    let both = render(&transformed(|v| v.flip = flip(true, true)), 10);
    let half_turn = render(&transformed(|v| v.rotation.value = 180.0), 10);
    let diff = Diff::of(&Picture::new(WIDE, both), &Picture::new(WIDE, half_turn));
    assert!(diff.max <= 2, "{diff:?}");
}

#[test]
fn crop_cuts_the_source_and_fits_what_is_left() {
    let _serial = serial();
    // The middle half (32 x 64) of the square, fitted: 36 x 72 at x = 46.
    let project = transformed(|v| {
        v.crop.value = CropInsets {
            left: 0.25,
            top: 0.0,
            right: 0.25,
            bottom: 0.0,
        }
    });
    let picture = golden("transform_crop", &project, 10);
    assert!(is_background(picture.pixel(44, 36)));
    assert!(!is_background(picture.pixel(47, 36)));
    assert!(!is_background(picture.pixel(80, 36)));
    assert!(is_background(picture.pixel(83, 36)));
    // The middle column of the source stays in the middle.
    let upright = Picture::new(WIDE, render(&sdr_project(), 10));
    let diff = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max();
    assert!(diff(picture.pixel(64, 36), upright.pixel(64, 36)) <= Some(24));
}

/// [`sdr_project`] with a camera that jumps to and fro, stabilised.
fn stabilised(edit: impl FnOnce(&mut VisualProps)) -> Project {
    let mut project = transformed(edit);
    let clip = &mut project.tracks[0].clips[0];
    let id = clip.id;
    let media = project.media[0].id;
    let steps: Vec<(Time, MotionStep)> = (0..30)
        .map(|n| {
            let jump = if n % 2 == 0 { 0.04 } else { -0.04 };
            let step = MotionStep {
                dx: jump,
                dy: -jump / 2.0,
                angle: jump,
                ln_scale: 0.0,
            };
            (ms(n * 1000 / 30), step)
        })
        .collect();
    let path = MotionPath::new(media, ms(1000), &steps).expect("a path");
    let mut stabilize = StabilizeClip::new(id, StabilizeLevel::Medium, Some(path));
    stabilize.apply(&mut project).expect("stabilised");
    project
}

#[test]
fn a_stabilised_frame_is_moved_inside_its_own_picture() {
    let _serial = serial();
    let picture = golden("stabilize", &stabilised(|_| {}), 10);
    let plain = Picture::new(WIDE, render(&sdr_project(), 10));
    assert!(Diff::of(&plain, &picture).max > 30, "the picture has moved");
    // The layer keeps its place: 72 x 72 at x = 28, and shows no border of the source.
    assert!(is_background(picture.pixel(27, 36)));
    assert!(!is_background(picture.pixel(28, 36)));
    assert!(!is_background(picture.pixel(99, 36)));
    assert!(is_background(picture.pixel(100, 36)));

    // Crop and flip apply to the steady picture.
    let turned = |v: &mut VisualProps| {
        v.crop.value = CropInsets {
            left: 0.25,
            top: 0.0,
            right: 0.125,
            bottom: 0.125,
        };
        v.flip = Flip {
            horizontal: true,
            vertical: false,
        };
    };
    golden("stabilize_crop_flip", &stabilised(turned), 10);

    let mut blurred = stabilised(|_| {});
    blurred.background = CanvasBackground::Blur { amount: 0.5 };
    golden("stabilize_blur_background", &blurred, 10);
}

#[test]
fn opacity_blends_the_picture_over_the_background() {
    let _serial = serial();
    let picture = golden(
        "transform_opacity",
        &transformed(|v| v.opacity.value = 0.25),
        10,
    );
    let upright = Picture::new(WIDE, render(&sdr_project(), 10));
    // A quarter of the picture plus three quarters of the background.
    for (x, y) in [(40, 20), (64, 36), (90, 60)] {
        let (p, q) = (picture.pixel(x, y), upright.pixel(x, y));
        for c in 0..3 {
            let expected = 0.25 * f64::from(q[c]) + 0.75 * f64::from(BACKGROUND[c]);
            assert!(
                (f64::from(p[c]) - expected).abs() <= 1.5,
                "({x}, {y}): {p:?} against {expected}"
            );
        }
    }
}

/// Keyframed position (linear) and opacity (ease-in-out) at the first, a middle and the last
/// keyed frame (task 0520). A keyed frame renders exactly like the same values set statically.
#[test]
fn keyframed_position_and_opacity_animate_per_frame() {
    use app_core::{Easing, Keyframe};
    let _serial = serial();
    let animate = |v: &mut VisualProps| {
        v.scale.value = Vec2 { x: 0.5, y: 0.5 };
        v.position.keyframes = vec![
            Keyframe {
                time: Time::ZERO,
                value: Vec2 { x: -0.25, y: 0.0 },
                easing: Easing::Linear,
            },
            Keyframe {
                time: ms(900),
                value: Vec2 { x: 0.25, y: 0.0 },
                easing: Easing::Linear,
            },
        ];
        v.opacity.keyframes = vec![
            Keyframe {
                time: Time::ZERO,
                value: 0.25,
                easing: Easing::EaseInOut,
            },
            Keyframe {
                time: ms(900),
                value: 1.0,
                easing: Easing::Linear,
            },
        ];
    };
    let project = transformed(animate);
    let first = golden("keyframes_frame_0", &project, 0);
    let middle = golden("keyframes_frame_15", &project, 15);
    let last = golden("keyframes_frame_27", &project, 27);
    // The half-size picture (36 x 36) moves from x = 32 to x = 96 (centres).
    assert!(!is_background(first.pixel(32, 36)) && is_background(first.pixel(96, 36)));
    assert!(!is_background(last.pixel(96, 36)) && is_background(last.pixel(32, 36)));
    assert!(!is_background(middle.pixel(67, 36)));
    // Frame 0 equals the static values of its first keyframes.
    let still = transformed(|v| {
        v.scale.value = Vec2 { x: 0.5, y: 0.5 };
        v.position.value = Vec2 { x: -0.25, y: 0.0 };
        v.opacity.value = 0.25;
    });
    assert_eq!(
        first.rgba,
        render(&still, 0),
        "keyed frame 0 == static values"
    );
}

/// The bundled manifest of `id` (the golden tests build a catalogue from the real packages).
fn animation_manifest(id: &str) -> &'static str {
    match id {
        "fade-in" => include_str!("../../../effects/fade-in/effect.json"),
        "zoom-in" => include_str!("../../../effects/zoom-in/effect.json"),
        "typewriter" => include_str!("../../../effects/typewriter/effect.json"),
        "letters-fade-in" => include_str!("../../../effects/letters-fade-in/effect.json"),
        other => panic!("no bundled animation {other}"),
    }
}

fn animation_catalog(ids: &[&str]) -> Arc<app_core::effects::EffectCatalog> {
    let sources = ids
        .iter()
        .map(|id| app_core::effects::PackageSource::new(*id, animation_manifest(id)))
        .collect();
    let (catalog, errors) = app_core::effects::EffectCatalog::from_packages(sources);
    assert!(errors.is_empty(), "{errors:?}");
    Arc::new(catalog)
}

fn clip_animation(id: &str, duration: Time) -> app_core::effects::ClipAnimation {
    app_core::effects::ClipAnimation {
        effect: app_core::effects::EffectRef {
            id: id.parse().unwrap(),
            version: 1,
        },
        duration,
    }
}

/// A `WIDE` video clip with `edit` applied to the clip, for animation scenes.
fn animated(edit: impl FnOnce(&mut Clip)) -> Project {
    let video = asset("h264-aac.mp4");
    let mut clip = media_clip(&video, Time::ZERO, ms(1000), Time::ZERO);
    edit(&mut clip);
    project(WIDE, vec![video], vec![clip], Vec::new())
}

/// The bundled `fade-in` (task 0580) at its middle: frame 15 (500 ms) is exactly the static
/// half opacity of the same frame.
#[test]
fn animation_fade_in_mid() {
    let _serial = serial();
    let project = animated(|clip| {
        clip.animations.r#in = Some(clip_animation("fade-in", ms(1000)));
    });
    let picture = golden_with_catalog(
        "animation_fade_in_mid",
        &project,
        15,
        animation_catalog(&["fade-in"]),
    );
    let still = transformed(|v| v.opacity.value = 0.5);
    assert_eq!(picture.rgba, render(&still, 15), "half opacity at mid");
}

/// The bundled `zoom-in` at frame 9 (300 ms of 600): scale 0.8, exactly the static value.
#[test]
fn animation_zoom_in_mid() {
    let _serial = serial();
    let project = animated(|clip| {
        clip.animations.r#in = Some(clip_animation("zoom-in", ms(600)));
    });
    let picture = golden_with_catalog(
        "animation_zoom_in_mid",
        &project,
        9,
        animation_catalog(&["zoom-in"]),
    );
    let still = transformed(|v| v.scale.value = Vec2 { x: 0.8, y: 0.8 });
    assert_eq!(picture.rgba, render(&still, 9), "80% scale at mid");
}

#[test]
fn fill_and_stretch_cover_the_canvas() {
    let _serial = serial();
    for (name, fit) in [
        ("fit_fill", FitMode::Fill),
        ("fit_stretch", FitMode::Stretch),
    ] {
        let picture = golden(name, &transformed(|v| v.fit = fit), 10);
        assert!(
            picture.pixels().all(|p| !is_background(*p)),
            "{name}: no pillarbox"
        );
    }
}

#[test]
fn blur_background_fills_the_pillarbox_with_the_blurred_picture() {
    let _serial = serial();
    let mut project = sdr_project();
    project.background = CanvasBackground::Blur { amount: 1.0 };
    let picture = golden("background_blur", &project, 10);
    // The picture itself is unchanged.
    let upright = Picture::new(WIDE, render(&sdr_project(), 10));
    assert_eq!(
        picture.pixels_in(SQUARE_IN_WIDE).collect::<Vec<_>>(),
        upright.pixels_in(SQUARE_IN_WIDE).collect::<Vec<_>>()
    );
    // The pillarbox shows coloured, smooth content: not the colour background, not black.
    let pillar: Vec<[u8; 4]> = picture.pixels_in((0, 0, 28, 72)).collect();
    assert!(
        pillar
            .iter()
            .all(|&p| p != BACKGROUND && p != [0, 0, 0, 255])
    );
    let steps = (1..28)
        .map(|x| luma(picture.pixel(x, 36)) - luma(picture.pixel(x - 1, 36)))
        .fold(0.0_f64, |m, d| m.max(d.abs()));
    assert!(steps < 0.15, "blurred: largest step {steps:.3}");
    // A weaker blur is closer to the sharp fill.
    project.background = CanvasBackground::Blur { amount: 0.2 };
    golden("background_blur_weak", &project, 10);

    // After the main clip ends, only an overlay: the blurred background is black.
    let video = asset("h264-aac.mp4");
    let mut project = project_with_overlay_after_main(&video);
    project.background = CanvasBackground::Blur { amount: 1.0 };
    let picture = Picture::new(WIDE, render(&project, 45));
    assert!(
        picture
            .pixels_in((0, 0, 20, 72))
            .all(|p| p == [0, 0, 0, 255])
    );
}

/// The SDR clip for 1 s on the main track, a half-size colour overlay for 2 s above it.
fn project_with_overlay_after_main(video: &MediaAsset) -> Project {
    let overlay = with_visual(
        color_clip(Time::ZERO, ms(2000), Rgba8::rgb(250, 250, 250)),
        |v| v.scale.value = Vec2 { x: 0.5, y: 0.5 },
    );
    project(
        WIDE,
        vec![video.clone()],
        vec![media_clip(video, Time::ZERO, ms(1000), Time::ZERO)],
        vec![(vec![overlay], false)],
    )
}

#[test]
fn image_background_is_drawn_with_fill() {
    let _serial = serial();
    let video = asset("h264-aac.mp4");
    let image = asset("image.png");
    let mut project = project(
        WIDE,
        vec![video.clone(), image.clone()],
        vec![media_clip(&video, Time::ZERO, ms(1000), Time::ZERO)],
        Vec::new(),
    );
    project.background = CanvasBackground::Image { media: image.id };
    project.validate().expect("valid");
    let picture = golden("background_image", &project, 10);
    let upright = Picture::new(WIDE, render(&sdr_project(), 10));
    assert_eq!(
        picture.pixels_in(SQUARE_IN_WIDE).collect::<Vec<_>>(),
        upright.pixels_in(SQUARE_IN_WIDE).collect::<Vec<_>>()
    );
    assert!(
        picture
            .pixels_in((0, 0, 28, 72))
            .all(|p| p != BACKGROUND && p != [0, 0, 0, 255])
    );
    // The image alone (main track empty) fills the canvas: 64 x 48 at 128 x 96, cut top and
    // bottom.
    project.tracks[0].clips.clear();
    let alone = golden("background_image_alone", &project, 10);
    assert!(alone.pixels().all(|p| !is_background(*p)));

    // An offline background image: the placeholder in the preview and in golden tests, an
    // error in export.
    let offline = moved(&image, &fixture("does-not-exist.png"));
    project.media.push(offline.clone());
    project.background = CanvasBackground::Image { media: offline.id };
    let stripes = Picture::new(WIDE, render(&project, 10));
    let mut colours: Vec<[u8; 4]> = stripes.pixels().copied().collect();
    colours.sort_unstable();
    colours.dedup();
    assert_eq!(colours.len(), 2, "two stripe colours");
    let mut strict = renderer(scene_gpu(), FailedMedia::Error);
    match strict.render_frame(&project, 10, WIDE, OutputFormat::Rgba8) {
        Err(err) => assert_eq!(err, RenderError::MediaOffline(offline.id)),
        Ok(_) => panic!("rendered without an error"),
    }
}

/// A copy of `asset` whose file is `path`.
fn moved(asset: &MediaAsset, path: &Path) -> MediaAsset {
    MediaAsset {
        id: MediaId::new(),
        path: MediaPath::absolute(path.to_string_lossy()),
        ..asset.clone()
    }
}

#[test]
fn offline_and_undecodable_media_show_placeholders() {
    let _serial = serial();
    let video = asset("h264-aac.mp4");
    let offline = moved(&video, &fixture("does-not-exist.mp4"));
    let broken = moved(&video, &fixture("random-bytes.mp4"));
    // The placeholder covers the layer's rectangle: the 64 x 64 video fitted into 64 x 36.
    let colours = |picture: &Picture| {
        let mut colours: Vec<[u8; 4]> = picture.pixels_in((14, 0, 50, 36)).collect();
        colours.sort_unstable();
        colours.dedup();
        colours
    };
    for (name, asset, error) in [
        (
            "placeholder_offline",
            &offline,
            RenderError::MediaOffline(offline.id),
        ),
        (
            "placeholder_decode_error",
            &broken,
            RenderError::Decode(broken.id),
        ),
    ] {
        let main = vec![media_clip(asset, Time::ZERO, ms(1000), Time::ZERO)];
        let project = project(SMALL, vec![asset.clone()], main, Vec::new());
        let picture = golden(name, &project, 0);
        assert_eq!(colours(&picture).len(), 2, "{name}: two stripe colours");
        // Export fails instead (render-graph.md §4.5).
        let mut strict = renderer(scene_gpu(), FailedMedia::Error);
        match strict.render_frame(&project, 0, SMALL, OutputFormat::Rgba8) {
            Err(err) => assert_eq!(err, error, "{name}"),
            Ok(_) => panic!("{name}: rendered without an error"),
        }
    }
    let offline_main = vec![media_clip(&offline, Time::ZERO, ms(1000), Time::ZERO)];
    let broken_main = vec![media_clip(&broken, Time::ZERO, ms(1000), Time::ZERO)];
    let a = render(
        &project(SMALL, vec![offline.clone()], offline_main, Vec::new()),
        0,
    );
    let b = render(
        &project(SMALL, vec![broken.clone()], broken_main, Vec::new()),
        0,
    );
    assert_ne!(
        colours(&Picture::new(SMALL, a)),
        colours(&Picture::new(SMALL, b)),
        "offline and decode error use different colours"
    );
}

/// Consecutive frames reuse the canvas and read-back targets (review F48) and give the same
/// pixels as fresh renderers.
#[test]
fn one_renderer_renders_a_sequence() {
    let _serial = serial();
    let project = sdr_project();
    let mut sequence = renderer(scene_gpu(), FailedMedia::Placeholder);
    for n in [0, 1, 2, 10, 10, 29] {
        let reused = render_with(&mut sequence, &project, n, WIDE);
        assert_eq!(reused, render(&project, n), "frame {n}");
    }
}

/// An observer of a still export that never cancels.
struct StillObserver;

impl engine::export::run::ExportObserver for StillObserver {
    fn cancelled(&self) -> bool {
        false
    }
    fn stage(&self, _: engine::export::run::ExportStage) {}
    fn set_total(&self, _: u32) {}
    fn frame_done(&self) {}
    fn playback_active(&self) -> bool {
        false
    }
}

/// The PNG still export (task 0400) of a golden scene matches the scene's reference within the
/// golden tolerance: same renderer path, RGB24 PNG, the frame that contains the requested time.
#[test]
fn a_png_still_export_matches_the_golden_frame() {
    use engine::export::plan::{StillFormat, plan_still_export};
    use engine::export::still::{StillExportRequest, run_still_export};

    let _serial = serial();
    let project = sdr_project();
    // 345 ms is inside frame 10 (333.3 ... 366.7 ms at 30 fps).
    let plan = plan_still_export(&project, StillFormat::Png, ms(345)).expect("a plan");
    assert_eq!(plan.frame, 10);
    let dir = std::env::temp_dir().join(format!("cutframe-golden-still-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("frame.png");
    let _ = std::fs::remove_file(&target);
    let summary = run_still_export(
        scene_gpu(),
        StillExportRequest {
            project: Arc::new(project),
            plan,
            fonts: test_fonts(),
            catalog: Default::default(),
            luts: Default::default(),
            mattes: Default::default(),
            output: target.clone(),
            overwrite: false,
        },
        &StillObserver,
    )
    .expect("the still");
    assert_eq!(summary.path, target);

    let mut reader = png::Decoder::new(BufReader::new(File::open(&target).unwrap()))
        .read_info()
        .expect("PNG header");
    let mut rgb = vec![0; reader.output_buffer_size().expect("PNG size")];
    let info = reader.next_frame(&mut rgb).expect("PNG data");
    assert_eq!(
        (info.color_type, info.bit_depth),
        (png::ColorType::Rgb, png::BitDepth::Eight),
        "RGB24"
    );
    rgb.truncate(info.buffer_size());
    drop(reader);
    std::fs::remove_dir_all(&dir).ok();
    let rgba = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, 255])
        .collect();
    let actual = Picture::new((info.width, info.height), rgba);
    let reference = read_png(&manifest().join("tests/golden/sdr_h264_f10.png"));
    assert_eq!(actual.size, reference.size);
    let diff = Diff::of(&reference, &actual);
    assert!(
        diff.passes(),
        "the still differs from sdr_h264_f10: {diff:?}"
    );
}

/// Hardware decode (render-graph.md §12 "Hardware tests"), local only, on the hardware GPU
/// (`CUTFRAME_GPU=integrated|discrete` picks it):
///
/// 1. Every clip in `CUTFRAME_HW_CLIPS` (paths separated by `;`, e.g. 4K HEVC Main 10 HLG and
///    4K H.264 phone clips) renders through the zero-copy path like the same frames decoded in
///    software (`CUTFRAME_HWDECODE=off`), at the canvas size and at 1920 x 1080: no pixel more
///    than 8/255 off and at most 1 in 100,000 more than 2/255 (see the comment at the check).
/// 2. With `CUTFRAME_HWDECODE=off`, every golden scene renders on the hardware GPU; each is
///    compared with its WARP reference and the result is printed (filtering on a hardware GPU
///    may differ from WARP in the last bit).
///
/// ```text
/// CUTFRAME_HW_CLIPS="C:\clips\hevc.mp4;C:\clips\h264.mp4" \
///   cargo test -p engine --release --test golden -- --ignored --nocapture
/// ```
///
/// Run it alone (`--ignored`, not `--include-ignored`): it sets `CUTFRAME_HWDECODE` while it
/// runs.
#[test]
#[ignore = "needs a GPU with D3D12 video decode; run locally with --ignored"]
fn hardware_decode_matches_software_and_every_scene_renders_without_it() {
    let gpu = Arc::new(GpuContext::new().expect("GPU"));
    let info = gpu.info();
    eprintln!("adapter: {} ({:?})", info.adapter, info.device_type);
    assert!(!info.software, "needs a hardware adapter");

    let clips: Vec<PathBuf> = std::env::var("CUTFRAME_HW_CLIPS")
        .map(|list| {
            list.split(';')
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default();
    if clips.is_empty() {
        eprintln!("CUTFRAME_HW_CLIPS is not set: skipping the zero-copy comparison");
    }
    let frames = [0, 1, 15, 45, 90];
    // (clip, project, size, hardware frames, decode path)
    let mut zero_copy = Vec::new();
    for clip in &clips {
        let video = {
            let probed = probe(clip).unwrap_or_else(|err| panic!("{}: {err}", clip.display()));
            MediaAsset {
                id: MediaId::new(),
                kind: probed.kind,
                path: MediaPath::absolute(clip.to_string_lossy()),
                fingerprint: fingerprint(clip).expect("fingerprint"),
                info: probed.info,
            }
        };
        let display = video.info.video.as_ref().expect("a video").display_size();
        let duration = video.info.duration.expect("a duration");
        let main = vec![media_clip(&video, Time::ZERO, duration, Time::ZERO)];
        let project = project(display, vec![video.clone()], main, Vec::new());
        // The canvas size (1:1, the usual export) and 1080p (a 2x downscale with 2 x 2 taps).
        for size in [display, (1920, 1080)] {
            let mut hw = renderer(Arc::clone(&gpu), FailedMedia::Error);
            let rendered: Vec<Vec<u8>> = frames
                .iter()
                .map(|&n| render_with(&mut hw, &project, n, size))
                .collect();
            let path = hw.decode_path(video.id);
            zero_copy.push((clip.clone(), project.clone(), size, rendered, path));
        }
    }

    // SAFETY: this ignored test runs alone (see the doc comment): no other thread reads the
    // environment meanwhile; the hardware renderers above are idle.
    unsafe { std::env::set_var("CUTFRAME_HWDECODE", "off") };
    let mut mismatches = Vec::new();
    for (clip, project, size, rendered, path) in zero_copy {
        let mut sw = renderer(Arc::clone(&gpu), FailedMedia::Error);
        for (&n, hw_rgba) in frames.iter().zip(&rendered) {
            let sw_picture = Picture::new(size, render_with(&mut sw, &project, n, size));
            let hw_picture = Picture::new(size, hw_rgba.clone());
            let diff = Diff::of(&sw_picture, &hw_picture);
            eprintln!(
                "{} {}x{} frame {n}: {path:?} against software: {diff:?}",
                clip.display(),
                size.0,
                size.1
            );
            // A few pixels whose darkest channel sits at the gamut clip after the HDR tone map
            // may differ by a little more: the BT.1886 encode (L^(1/2.4)) has an infinite slope
            // at 0 and turns f32 rounding (P010 against LSB-aligned 10-bit planes) into a few
            // code values. Allowed: none above 8/255, at most 1 in 100,000 above 2/255.
            let ok = diff.max <= 8 && diff.off_by_more_than_two * 100_000 <= diff.pixels;
            if !ok {
                let stem = clip.file_stem().unwrap_or_default().to_string_lossy();
                let out = manifest().join("../../target/golden");
                write_png(&out.join(format!("{stem}_{n}.hardware.png")), &hw_picture);
                write_png(&out.join(format!("{stem}_{n}.software.png")), &sw_picture);
                mismatches.push(format!("{} {size:?} frame {n}: {diff:?}", clip.display()));
            }
        }
        assert_eq!(
            path,
            Some(engine::media::readers::DecodePath::ZeroCopy),
            "{}",
            clip.display()
        );
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");

    *HARDWARE_GPU
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Arc::clone(&gpu));
    let scenes: [(&str, fn()); 14] = [
        ("colour", colour_background_and_colour_clips),
        ("sdr frames", sdr_h264_frames_by_pts),
        ("sdr half", sdr_h264_at_half_render_size),
        ("portrait", portrait_hevc_is_upright),
        ("anamorphic", anamorphic_mpeg2_has_its_display_shape),
        ("png alpha", png_with_alpha_over_a_colour_clip),
        ("jpeg exif", jpeg_with_exif_orientation_is_upright),
        ("hdr", hdr_hlg_and_pq_are_tone_mapped),
        (
            "overlays",
            overlays_draw_above_main_and_hidden_tracks_not_at_all,
        ),
        ("cut point", a_cut_point_shows_the_next_clip),
        (
            "placeholders",
            offline_and_undecodable_media_show_placeholders,
        ),
        (
            "speed",
            speed_2x_and_half_speed_show_the_mapped_source_frames,
        ),
        (
            "reverse",
            a_reversed_clip_plays_the_source_backwards_exactly,
        ),
        ("freeze", a_freeze_frame_holds_the_frame_under_the_playhead),
    ];
    let mut failed = Vec::new();
    for (name, scene) in scenes {
        match std::panic::catch_unwind(scene) {
            Ok(()) => eprintln!("software decode on {}: {name} matches WARP", info.adapter),
            Err(_) => failed.push(name),
        }
    }
    *HARDWARE_GPU
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    assert!(
        failed.is_empty(),
        "scenes that differ from WARP on {}: {failed:?} (see target/golden)",
        info.adapter
    );
}

// ---- Text (task 0510, design `text.md` §9) ---------------------------------------------------

/// The canvas of the text scenes.
const TEXT_CANVAS: (u32, u32) = (640, 360);

/// Titles (content, style, visual props) over the canvas background, bottom to top.
fn text_project(titles: Vec<(&str, TextStyle, VisualProps)>) -> Project {
    let mut project = project(TEXT_CANVAS, vec![], vec![], vec![]);
    for (content, style, visual) in titles {
        let mut track = Track::new(TrackKind::Text, "Text");
        track.clips = vec![Clip::from(ClipFields {
            source: ClipSource::Text {
                content: content.into(),
                style,
                words: Vec::new(),
                spans: Vec::new(),
            },
            visual: Some(visual),
            ..Clip::text("Title", Time::ZERO, ms(1000), "").into()
        })];
        project.tracks.insert(0, track);
    }
    project.validate().expect("a valid project");
    project
}

fn style(edit: impl FnOnce(&mut TextStyle)) -> TextStyle {
    let mut style = TextStyle::default();
    edit(&mut style);
    style
}

/// Pixels that differ from the canvas background.
fn inked(picture: &Picture) -> usize {
    picture
        .pixels()
        .filter(|p| p[..3] != [0x20, 0x40, 0x60])
        .count()
}

#[test]
fn text_polish_diacritics_bold_and_stroke() {
    let _serial = serial();
    let project = text_project(vec![(
        "Zażółć gęślą jaźń\nŹDŹBŁO ĄĘ",
        style(|s| {
            s.size = 0.12;
            s.font.weight = 700;
            s.stroke.enabled = true;
            s.stroke.color = Rgba8::rgb(0xd0, 0x20, 0x20);
        }),
        VisualProps::default(),
    )]);
    let picture = golden("text_polish", &project, 0);
    assert!(inked(&picture) > 5000);
    // Red stroke and white fill are both there.
    assert!(picture.pixels().any(|p| p[0] > 180 && p[1] < 80));
    assert!(
        picture
            .pixels()
            .any(|p| p[0] > 240 && p[1] > 240 && p[2] > 240)
    );
}

/// The karaoke highlight (design `captions.md` §9): a caption track whose second word is spoken
/// at frame 0, drawn in the highlight colour over the highlight box, with a stroke.
#[test]
fn text_karaoke() {
    use app_core::captions::CaptionWord;

    let _serial = serial();
    let content = "Zażółć gęślą jaźń";
    let word = |start: i64, end: i64, text: &str| {
        let at = content.find(text).expect("a word") as u32;
        CaptionWord {
            start: ms(start),
            end: ms(end),
            byte_start: at,
            byte_end: at + text.len() as u32,
        }
    };
    let mut project = text_project(vec![(
        content,
        style(|s| {
            s.size = 0.12;
            s.stroke.enabled = true;
            s.highlight.enabled = true;
            s.highlight.box_enabled = true;
        }),
        VisualProps::default(),
    )]);
    project.tracks[0].kind = TrackKind::Caption;
    if let ClipSource::Text { words, .. } = &mut project.tracks[0].clips[0].source {
        *words = vec![
            word(0, 0, "Zażółć"),
            word(0, 500, "gęślą"),
            word(500, 1000, "jaźń"),
        ];
    }
    project.validate().expect("a valid project");
    let picture = golden("text_karaoke", &project, 0);
    // The yellow word and the magenta box are both there, in the middle third only.
    let yellow = |p: &[u8]| p[0] > 230 && p[1] > 190 && p[2] < 60;
    let boxed = |p: &[u8]| p[0] > 200 && p[1] < 60 && p[2] > 70 && p[2] < 120;
    let width = TEXT_CANVAS.0 as usize;
    let columns = |test: &dyn Fn(&[u8]) -> bool| -> Vec<usize> {
        picture
            .pixels()
            .enumerate()
            .filter(|(_, p)| test(&p[..]))
            .map(|(i, _)| i % width)
            .collect()
    };
    let (yellow, boxed) = (columns(&yellow), columns(&boxed));
    assert!(
        yellow.len() > 300 && boxed.len() > 1000,
        "{} {}",
        yellow.len(),
        boxed.len()
    );
    for x in yellow.iter().chain(&boxed) {
        assert!((width / 4..width * 3 / 4).contains(x), "x = {x}");
    }
}

#[test]
fn text_colour_emoji_with_a_shadow() {
    let _serial = serial();
    let project = text_project(vec![(
        "Hi 😀👋🎉",
        style(|s| {
            s.size = 0.2;
            s.shadow.enabled = true;
            s.shadow.distance = 0.1;
        }),
        VisualProps::default(),
    )]);
    let picture = golden("text_emoji", &project, 0);
    // The emoji keep their own colours (yellow faces and hands).
    let yellow = picture
        .pixels()
        .filter(|p| p[0] > 200 && p[1] > 150 && p[2] < 90)
        .count();
    assert!(yellow > 500, "{yellow} yellow pixels");
}

#[test]
fn text_cjk() {
    let _serial = serial();
    let project = text_project(vec![(
        "你好世界\nこんにちは カタカナ\n안녕하세요",
        style(|s| s.size = 0.1),
        VisualProps::default(),
    )]);
    let picture = golden("text_cjk", &project, 0);
    assert!(inked(&picture) > 5000);
}

#[test]
fn text_rtl_hebrew_arabic_and_mixed() {
    let _serial = serial();
    let project = text_project(vec![(
        "שלום עולם\nمرحبا بالعالم\nHello مرحبا 123",
        style(|s| s.size = 0.1),
        VisualProps::default(),
    )]);
    let picture = golden("text_rtl", &project, 0);
    assert!(inked(&picture) > 5000);
}

#[test]
fn text_styles() {
    let _serial = serial();
    let project = text_project(vec![(
        "Gradient, glow and a box\nwith a long second line that wraps around",
        style(|s| {
            s.size = 0.09;
            s.fill.gradient.enabled = true;
            s.fill.gradient.angle = 0.0;
            s.background.enabled = true;
            s.background.corner_radius = 0.6;
            s.glow.enabled = true;
            s.glow.color = Rgba8 {
                r: 0x40,
                g: 0xa0,
                b: 0xff,
                a: 0xcc,
            };
            s.underline = true;
            s.align = TextAlign::Right;
            s.letter_spacing = 0.05;
            s.line_spacing = 1.5;
            s.wrap_width = 0.6;
            s.font.family = "Montserrat".into();
        }),
        VisualProps::default(),
    )]);
    let picture = golden("text_styles", &project, 0);
    assert!(inked(&picture) > 20_000);
}

#[test]
fn text_scaled_and_rotated_stays_sharp() {
    let _serial = serial();
    let mut visual = VisualProps::default();
    visual.scale.value = Vec2 { x: 2.0, y: 2.0 };
    visual.rotation.value = 15.0;
    let project = text_project(vec![(
        "Big",
        style(|s| {
            s.size = 0.1;
            s.font.family = "Anton".into();
        }),
        visual,
    )]);
    let picture = golden("text_transform", &project, 0);
    // Rastered at the on-canvas scale, so the glyph interiors are solid white.
    let full = picture
        .pixels()
        .filter(|p| p[..3] == [255, 255, 255])
        .count();
    assert!(full > 3000, "{full} fully white pixels");
}

/// Half the render size draws the same title at half the size: layout does not depend on the
/// render size (ADR-0009 §1).
#[test]
fn text_at_half_render_size_matches_the_full_size_layout() {
    let _serial = serial();
    let project = text_project(vec![(
        "Same layout",
        style(|s| s.size = 0.15),
        VisualProps::default(),
    )]);
    let full = Picture::new(TEXT_CANVAS, render(&project, 0));
    let half_size = (TEXT_CANVAS.0 / 2, TEXT_CANVAS.1 / 2);
    let half = Picture::new(
        half_size,
        render_with(
            &mut renderer(scene_gpu(), FailedMedia::Placeholder),
            &project,
            0,
            half_size,
        ),
    );
    let bounds = |p: &Picture| {
        let (w, h) = p.size;
        let ink: Vec<u32> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|&(x, y)| p.pixel(x, y)[0] > 200)
            .map(|(x, _)| x)
            .collect();
        (*ink.iter().min().unwrap(), *ink.iter().max().unwrap())
    };
    let (f0, f1) = bounds(&full);
    let (h0, h1) = bounds(&half);
    assert!(
        (f64::from(f0) / 2.0 - f64::from(h0)).abs() <= 1.5,
        "{f0} {h0}"
    );
    assert!(
        (f64::from(f1) / 2.0 - f64::from(h1)).abs() <= 1.5,
        "{f1} {h1}"
    );
}

/// Animated stickers loop and keep their alpha (design `stickers-shapes.md` §9, F2.73/F2.74).
#[test]
fn stickers_keep_alpha_and_loop() {
    let _serial = serial();
    let gif = asset("animated.gif");
    let loop_len = gif.info.duration.expect("a duration");
    let colour = Rgba8::rgb(20, 120, 200);
    let project = project(
        (640, 360),
        vec![gif.clone()],
        vec![color_clip(Time::ZERO, ms(2000), colour)],
        vec![(vec![loop_clip(&gif, Time::ZERO, ms(1200), loop_len)], false)],
    );
    // The disc's transparent corners leave the colour clip untouched: no black fringe.
    let picture = golden("sticker_alpha", &project, 0);
    let corner = picture.pixel(0, 0);
    assert!(
        corner[..3]
            .iter()
            .zip([colour.r, colour.g, colour.b])
            .all(|(a, b)| a.abs_diff(b) <= 2),
        "{corner:?}"
    );
    // One loop later (0.6 s at 30 fps) the frame is identical.
    let looped = Picture::new(
        (project.settings.width, project.settings.height),
        render(&project, 18),
    );
    assert_eq!(looped, picture);
    golden("sticker_loop", &project, 3);
}

/// Vector shapes: fill, stroke, corner radius and the raster scale bucket (F2.75).
#[test]
fn shapes_render_fill_and_stroke() {
    let _serial = serial();
    let style = |kind, fill, stroke| ShapeStyle {
        kind,
        size: kind.default_size(),
        corner_radius: 0.0,
        fill,
        stroke,
    };
    let rect = ShapeStyle {
        corner_radius: 0.08,
        ..style(
            ShapeKind::Rectangle,
            Some(Rgba8::rgb(255, 196, 0)),
            Some(ShapeStroke {
                color: Rgba8::BLACK,
                width: 0.01,
            }),
        )
    };
    let scene = |clip: Clip| {
        project(
            (640, 360),
            Vec::new(),
            Vec::new(),
            vec![(vec![clip], false)],
        )
    };
    golden(
        "shape_rect",
        &scene(shape_clip(ShapeKind::Rectangle, rect)),
        0,
    );

    let ellipse = style(ShapeKind::Ellipse, Some(Rgba8::rgb(0, 200, 180)), None);
    golden(
        "shape_ellipse",
        &scene(shape_clip(ShapeKind::Ellipse, ellipse)),
        0,
    );

    let arrow = style(
        ShapeKind::Arrow,
        Some(Rgba8::rgb(255, 120, 0)),
        Some(ShapeStroke {
            color: Rgba8::rgb(40, 40, 40),
            width: 0.008,
        }),
    );
    golden(
        "shape_arrow",
        &scene(shape_clip(ShapeKind::Arrow, arrow)),
        0,
    );

    // A line scaled 2x and rotated 30 degrees: checks the raster's scale bucket and rotation.
    let line = style(ShapeKind::Line, Some(Rgba8::rgb(255, 255, 255)), None);
    let rotated = Clip::from(ClipFields {
        visual: Some(VisualProps {
            rotation: Animated::constant(30.0),
            scale: Animated::constant(Vec2 { x: 2.0, y: 2.0 }),
            ..Default::default()
        }),
        ..shape_clip(ShapeKind::Line, line).into()
    });
    golden("shape_line_rotated", &scene(rotated), 0);

    // Two half-transparent shapes over the background: premultiplied blending.
    let mut red = style(
        ShapeKind::Rectangle,
        Some(Rgba8 {
            r: 255,
            g: 40,
            b: 40,
            a: 128,
        }),
        None,
    );
    red.size = Vec2 { x: 0.5, y: 0.3 };
    let mut green = style(
        ShapeKind::Ellipse,
        Some(Rgba8 {
            r: 40,
            g: 255,
            b: 40,
            a: 128,
        }),
        None,
    );
    green.size = Vec2 { x: 0.4, y: 0.4 };
    let layered = project(
        (640, 360),
        Vec::new(),
        Vec::new(),
        vec![
            (vec![shape_clip(ShapeKind::Rectangle, red)], false),
            (vec![shape_clip(ShapeKind::Ellipse, green)], false),
        ],
    );
    golden("shape_alpha_overlay", &layered, 0);
}

/// Filters, `adjust`, LUTs and adjustment layers (task 0540).
#[path = "golden_effects/scenes.rs"]
mod effects;

#[path = "golden_effects/transitions.rs"]
mod transitions;

/// Blend modes, masks, chroma key and alpha video (task 0560).
#[path = "golden_effects/compositing.rs"]
mod compositing;

/// The video effects library, effect stacks, region blur and effect segments (task 0570).
#[path = "golden_effects/video_effects.rs"]
mod video_effects;

/// Cutouts and the effects that follow the person (task 0930).
#[path = "golden_effects/cutouts.rs"]
mod cutouts;

#[path = "golden_effects/faces.rs"]
mod faces;

/// Synthetic mattes.
#[path = "support/mattes.rs"]
mod mattes;

/// Compound clips (task 0640).
#[path = "golden_effects/compounds.rs"]
mod compounds;

/// Curves and HSL (task 0760).
#[path = "golden_effects/grading.rs"]
mod grading;

// ---- Rich text, curved text, reveals (task 0590, design `text-advanced.md` §9) ---------------

/// One title with rich-text `spans` (byte ranges found by text) on the text canvas.
fn rich_project(content: &str, style: TextStyle, spans: &[(&str, SpanStyle)]) -> Project {
    let mut project = text_project(vec![(content, style, VisualProps::default())]);
    if let ClipSource::Text { spans: stored, .. } = &mut project.tracks[0].clips[0].source {
        *stored = spans
            .iter()
            .map(|(text, style)| {
                let at = content.find(text).expect("a span text") as u32;
                TextSpan {
                    start: at,
                    end: at + text.len() as u32,
                    style: *style,
                }
            })
            .collect();
    }
    project.validate().expect("a valid project");
    project
}

/// Bold, italic, underline, a colour and size 1.5 in one line (F2.14).
#[test]
fn text_rich_spans() {
    let _serial = serial();
    let span = |edit: fn(&mut SpanStyle)| {
        let mut style = SpanStyle::default();
        edit(&mut style);
        style
    };
    let project = rich_project(
        "Bold italic under red BIG",
        style(|s| s.size = 0.09),
        &[
            ("Bold", span(|s| s.weight = Some(700))),
            ("italic", span(|s| s.italic = Some(true))),
            ("under", span(|s| s.underline = Some(true))),
            (
                "red",
                span(|s| s.color = Some(Rgba8::rgb(0xe0, 0x20, 0x20))),
            ),
            ("BIG", span(|s| s.size = Some(1.5))),
        ],
    );
    let picture = golden("text_rich_spans", &project, 0);
    assert!(inked(&picture) > 3000);
    let red = picture
        .pixels()
        .filter(|p| p[0] > 180 && p[1] < 80 && p[2] < 80)
        .count();
    assert!(red > 100, "{red} red pixels");
}

/// A single line bent into an arch with a stroke (F2.15).
#[test]
fn text_curve_arch() {
    let _serial = serial();
    let project = text_project(vec![(
        "CURVED ARCH TITLE",
        style(|s| {
            s.size = 0.1;
            s.font.weight = 700;
            s.curve = 0.6;
            s.stroke.enabled = true;
            s.stroke.color = Rgba8::rgb(0xd0, 0x20, 0x20);
        }),
        VisualProps::default(),
    )]);
    let picture = golden("text_curve_arch", &project, 0);
    // An arch: the ink of the middle columns sits higher than that of the outer columns.
    let (w, h) = TEXT_CANVAS;
    let top_ink = |x0: u32, x1: u32| -> u32 {
        (0..h)
            .find(|&y| (x0..x1).any(|x| picture.pixel(x, y)[..3] != [0x20, 0x40, 0x60]))
            .unwrap_or(h)
    };
    let (left, middle) = (top_ink(w / 8, w / 4), top_ink(w * 7 / 16, w * 9 / 16));
    assert!(
        middle + 15 < left,
        "middle {middle} above the left end {left}"
    );
}

/// Two lines bent into a smile around one centre, over a background box (F2.15).
#[test]
fn text_curve_multiline() {
    let _serial = serial();
    let project = text_project(vec![(
        "Smile along a curve\nsecond line",
        style(|s| {
            s.size = 0.08;
            s.curve = -0.4;
            s.background.enabled = true;
        }),
        VisualProps::default(),
    )]);
    let picture = golden("text_curve_multiline", &project, 0);
    assert!(inked(&picture) > 5000);
}

/// The bundled `typewriter` half-way through its window: frame 15 of a 1 s in-animation shows
/// the first half of the chars, the rest is hidden (F2.20).
#[test]
fn text_typewriter_mid() {
    let _serial = serial();
    let mut project = text_project(vec![(
        "Typewriter text",
        style(|s| s.size = 0.12),
        VisualProps::default(),
    )]);
    project.tracks[0].clips[0].animations.r#in = Some(clip_animation("typewriter", ms(1000)));
    let picture = golden_with_catalog(
        "text_typewriter_mid",
        &project,
        15,
        animation_catalog(&["typewriter"]),
    );
    // The full title reaches further right than the typed half.
    let full = text_project(vec![(
        "Typewriter text",
        style(|s| s.size = 0.12),
        VisualProps::default(),
    )]);
    let full = Picture::new(TEXT_CANVAS, render(&full, 15));
    let right_ink = |p: &Picture| -> u32 {
        let (w, h) = TEXT_CANVAS;
        (0..w)
            .rev()
            .find(|&x| (0..h).any(|y| p.pixel(x, y)[..3] != [0x20, 0x40, 0x60]))
            .unwrap_or(0)
    };
    assert!(inked(&picture) > 500);
    assert!(
        right_ink(&picture) + 80 < right_ink(&full),
        "{} vs {}",
        right_ink(&picture),
        right_ink(&full)
    );
}

/// The bundled `letters-fade-in` (soft 3) half-way, with a shadow: the first letters are solid,
/// the next ones fade, the last are hidden (F2.20).
#[test]
fn text_letters_fade_mid() {
    let _serial = serial();
    let mut project = text_project(vec![(
        "Letters fade in",
        style(|s| {
            s.size = 0.12;
            s.shadow.enabled = true;
            s.shadow.distance = 0.08;
        }),
        VisualProps::default(),
    )]);
    project.tracks[0].clips[0].animations.r#in = Some(clip_animation("letters-fade-in", ms(1000)));
    let picture = golden_with_catalog(
        "text_letters_fade_mid",
        &project,
        15,
        animation_catalog(&["letters-fade-in"]),
    );
    assert!(inked(&picture) > 500);
    // Some letters are partly transparent: grey between the white fill and the background.
    let partial = picture
        .pixels()
        .filter(|p| p[0] > 100 && p[0] < 200 && p[0].abs_diff(p[1]) < 30)
        .count();
    assert!(partial > 50, "{partial} faded pixels");
}

/// A project showing `asset` at its own size at `percent` speed with the frame effects `fx`.
fn retimed(asset: &MediaAsset, percent: u16, length: Time, fx: FrameFx) -> Project {
    let info = asset.info.video.as_ref().expect("a video");
    let size = info.display_size();
    let clip = paced_clip(asset, Time::ZERO, length, Time::ZERO, percent, false);
    let clip = with_visual(clip, |v| v.frame_fx = fx);
    project(size, vec![asset.clone()], vec![clip], Vec::new())
}

/// The x of the middle of the bright disc of `moving-disc.mkv` and how many pixels it has. In
/// source frame n it is at 60 + 8n.
fn disc(picture: &Picture) -> (f64, usize) {
    let (width, _) = picture.size;
    let bright: Vec<f64> = picture
        .pixels()
        .enumerate()
        .filter(|(_, p)| luma(**p) > 0.68)
        .map(|(index, _)| f64::from(index as u32 % width))
        .collect();
    let mean = bright.iter().sum::<f64>() / bright.len().max(1) as f64;
    (mean, bright.len())
}

/// Mean squared difference of two pictures in 8-bit steps, inside `area` (x, y, width, height).
fn difference(a: &Picture, b: &Picture, area: (u32, u32, u32, u32)) -> f64 {
    let (x0, y0, w, h) = area;
    let mut sum = 0.0;
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            for (p, q) in a.pixel(x, y).iter().zip(b.pixel(x, y)) {
                sum += (f64::from(*p) - f64::from(q)).powi(2);
            }
        }
    }
    sum / f64::from(w * h * 4)
}

/// Quarter speed with optical flow (F3.35): the disc and the background move on between the
/// source frames, both at their own speed, without a second copy of anything.
#[test]
fn retime_flow_makes_the_frames_in_between() {
    let _serial = serial();
    let video = asset("moving-disc.mkv");
    let fx = |interpolation| FrameFx {
        interpolation,
        ..FrameFx::default()
    };
    let flow = retimed(&video, 25, ms(1800), fx(FrameInterpolation::Flow));
    // Project frame 22 is source time 5.5.
    let middle = golden_in_motion("retime_flow", &flow, 22);
    let mut offline = renderer(scene_gpu(), FailedMedia::Error);
    let size = middle.size;
    let mut show =
        |project: &Project, n| Picture::new(size, render_with(&mut offline, project, n, size));
    let whole = disc(&show(&flow, 20)).1 as f64;
    for n in 20..=32 {
        let (x, pixels) = disc(&show(&flow, n));
        let expected = 60.0 + 2.0 * n as f64;
        assert!(
            (x - expected).abs() < 0.75,
            "frame {n}: disc at {x}, not {expected}"
        );
        assert!(
            (pixels as f64 / whole - 1.0).abs() < 0.05,
            "frame {n}: {pixels} of {whole}"
        );
    }
    // Where project and source frames coincide the source frame itself shows.
    let plain = retimed(&video, 25, ms(1800), FrameFx::default());
    assert_eq!(show(&flow, 20), show(&plain, 20));

    // Blending shows both frames at half strength instead.
    let blend = retimed(&video, 25, ms(1800), fx(FrameInterpolation::Blend));
    let mixed = golden("retime_blend", &blend, 22);
    let (a, b) = (show(&plain, 20), show(&plain, 24));
    for (x, y) in [(20, 30), (90, 90), (200, 150), (104, 100)] {
        let [p, q, m] = [&a, &b, &mixed].map(|picture| f64::from(picture.pixel(x, y)[1]));
        assert!(
            (m - (p + q) / 2.0).abs() <= 1.5,
            "({x}, {y}): {m} of {p} and {q}"
        );
    }
    assert!(disc(&mixed).1 < disc(&middle).1, "two pale discs, not one");

    // The same source time at another speed is the same picture.
    let double = retimed(&video, 50, ms(900), fx(FrameInterpolation::Flow));
    let again = show(&double, 11);
    assert!(difference(&again, &middle, (0, 0, size.0, size.1)) < 0.5);
}

/// Four times as fast with frame blending (F3.36): every frame that passed is in the picture.
#[test]
fn retime_average_mixes_the_frames_that_passed() {
    let _serial = serial();
    let video = asset("moving-disc.mkv");
    let fx = FrameFx {
        interpolation: FrameInterpolation::Blend,
        ..FrameFx::default()
    };
    let fast = retimed(&video, 400, ms(100), fx);
    let mixed = golden("retime_average", &fast, 1);
    // Source frames 4 to 7.
    let plain = retimed(&video, 100, ms(500), FrameFx::default());
    let mut offline = renderer(scene_gpu(), FailedMedia::Error);
    let frames = [4, 5, 6, 7]
        .map(|n| Picture::new(mixed.size, render_with(&mut offline, &plain, n, mixed.size)));
    for (x, y) in [
        (20, 30),
        (70, 90),
        (84, 90),
        (120, 90),
        (140, 90),
        (300, 10),
    ] {
        let mean = frames
            .iter()
            .map(|f| f64::from(f.pixel(x, y)[0]))
            .sum::<f64>()
            / 4.0;
        let got = f64::from(mixed.pixel(x, y)[0]);
        assert!((got - mean).abs() <= 1.5, "({x}, {y}): {got}, not {mean}");
    }
}

/// Motion blur (F3.37): the edges of the disc are drawn out along its way, not across it.
#[test]
fn motion_blur_follows_the_motion() {
    let _serial = serial();
    let video = asset("moving-disc.mkv");
    let blur = |motion_blur| {
        let fx = FrameFx {
            motion_blur,
            ..FrameFx::default()
        };
        retimed(&video, 100, ms(566), fx)
    };
    let picture = golden_in_motion("motion_blur", &blur(1.0), 5);
    let sharp = Picture::new(picture.size, render(&blur(0.0), 5));
    // How many pixels of a line lie between the brightness of the background and of the disc.
    let soft = |picture: &Picture, across: bool| {
        let line: Vec<f64> = (0..180)
            .map(|i| {
                let (x, y) = if across { (100, i) } else { (10 + i, 90) };
                luma(picture.pixel(x, y))
            })
            .collect();
        line.iter().filter(|&&l| (0.58..0.68).contains(&l)).count()
    };
    assert!(soft(&picture, false) >= soft(&sharp, false) + 4, "along");
    assert!(soft(&picture, true) <= soft(&sharp, true) + 3, "across");
    // Both edges move by the same amount: the disc stays where it is.
    assert!((disc(&picture).0 - 100.0).abs() < 1.5);
    // The last source frame has no next one and is blurred along the motion before it.
    let size = picture.size;
    let last = Picture::new(size, render(&blur(1.0), 16));
    let sharp = Picture::new(size, render(&blur(0.0), 16));
    assert!(difference(&last, &sharp, (150, 60, 70, 60)) > 20.0);
}

/// Noise reduction (F3.42): closer to the clean picture, with its edges kept.
#[test]
fn denoise_removes_noise_and_keeps_edges() {
    let _serial = serial();
    let noisy = asset("moving-disc-noisy.mkv");
    let clean = asset("moving-disc.mkv");
    let fx = |denoise| FrameFx {
        denoise,
        ..FrameFx::default()
    };
    let shown = golden_in_motion("denoise", &retimed(&noisy, 100, ms(200), fx(1.0)), 3);
    let before = Picture::new(
        shown.size,
        render(&retimed(&noisy, 100, ms(200), fx(0.0)), 3),
    );
    let whole = Picture::new(
        (320, 180),
        render(&retimed(&clean, 100, ms(500), fx(0.0)), 3),
    );
    let mut wanted = shown.clone();
    for y in 0..90 {
        for x in 0..160 {
            let at = (y * 160 + x) as usize * 4;
            wanted.rgba[at..at + 4].copy_from_slice(&whole.pixel(x, y + 45));
        }
    }
    let area = (4, 4, 152, 82);
    let (was, is) = (
        difference(&before, &wanted, area),
        difference(&shown, &wanted, area),
    );
    assert!(is < was / 2.5, "noise {was} became {is}");
}

/// Frame effects work inside a compound and with a blurred background: the compound shows what the
/// clip shows.
#[test]
fn frame_effects_inside_a_compound() {
    let _serial = serial();
    let video = asset("moving-disc.mkv");
    let fx = FrameFx {
        interpolation: FrameInterpolation::Flow,
        motion_blur: 0.5,
        denoise: 0.5,
    };
    let mut single = retimed(&video, 25, ms(1800), fx);
    single.background = CanvasBackground::Blur { amount: 0.5 };
    let mut nested = single.clone();
    let clip = nested.tracks[0].clips[0].clone();
    let mut track = Track::new(TrackKind::Video, "Inside");
    track.clips = vec![clip];
    let inside = app_core::Timeline {
        main_track: track.id,
        tracks: vec![track],
        magnetic: false,
        markers: Vec::new(),
    };
    nested.tracks[0].clips = vec![Clip::from(ClipFields {
        source: ClipSource::Compound {
            timeline: Box::new(inside),
            source_in: Time::ZERO,
            speed: Speed::NORMAL,
            reverse: false,
            curve: None,
        },
        ..Clip::color("Compound", Time::ZERO, ms(1800), Rgba8::BLACK).into()
    })];
    let size = (320, 180);
    let a = Picture::new(size, render(&single, 22));
    let b = Picture::new(size, render(&nested, 22));
    assert!(difference(&a, &b, (0, 0, 320, 180)) < 0.5);
}
