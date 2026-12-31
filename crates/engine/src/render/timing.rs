//! Timing of the render graph against the budget of render-graph.md §13. Ignored: it needs a
//! hardware GPU, a release build and (for the convert and decode rows) a 4K HEVC Main 10 clip:
//!
//! ```text
//! CUTFRAME_GPU=integrated CUTFRAME_TIMING_CLIP=C:\clips\hevc-4k60-main10-hlg.mp4 \
//!   cargo test -p engine --release --lib render::timing -- --ignored --nocapture --test-threads 1
//! ```
//!
//! GPU times come from timestamp queries written into the encoder around the measured work
//! (`TIMESTAMP_QUERY_INSIDE_ENCODERS`); adapters without them report wall time around submit and
//! wait instead (the output says which).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::media::{MediaId, MediaPath, Rotation};
use app_core::{ClipId, MediaAsset, Project, Rgba8, Time};

use super::GpuContext;
#[cfg(windows)]
use super::compositor::gpu_source;
use super::compositor::{Compositor, CompositorConfig, create_canvas};
use super::convert::{AlphaMode, ConvertParams, TransferPath};
#[cfg(windows)]
use super::convert::{CONVERT_FORMAT, ConvertPass};
use super::frames::{FetchPolicy, FrameId, FrameLookup, FrameProvider, FrameRef, Pace};
use super::gpu::{OPTIONAL_FEATURES, create_instance};
use super::offline::{FailedMedia, OfflineOptions, OfflineRenderer, OutputFormat};
use super::offscreen::{OUTPUT_FORMAT, Readback};
use super::plan::{Affine2, BackgroundPlan, LayerContent, LayerPlan, RenderPlan};
use super::present::PresentPass;
use crate::color::{ColorRange, YuvMatrix};
#[cfg(windows)]
use crate::media::readers::{ReaderOptions, ReaderPool};
use crate::media::{CpuFrame, DecodedVideoFrame, FrameData, PlaneBuf, PlaneLayout, SampleDepth};

const TIMESTAMPS: wgpu::Features =
    wgpu::Features::TIMESTAMP_QUERY.union(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);

/// The adapter `CUTFRAME_GPU` asks for, with timestamp queries when it has them.
fn timing_gpu() -> Arc<GpuContext> {
    let instance = create_instance();
    let integrated =
        std::env::var("CUTFRAME_GPU").is_ok_and(|v| v.eq_ignore_ascii_case("integrated"));
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: if integrated {
            wgpu::PowerPreference::LowPower
        } else {
            wgpu::PowerPreference::HighPerformance
        },
        ..Default::default()
    }))
    .expect("a GPU");
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("timing"),
        required_features: adapter.features() & (OPTIONAL_FEATURES | TIMESTAMPS),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .expect("a device");
    let info = adapter.get_info();
    eprintln!(
        "adapter: {} ({:?}, driver {}), GPU timestamps: {}",
        info.name,
        info.device_type,
        info.driver_info,
        device.features().contains(TIMESTAMPS)
    );
    Arc::new(GpuContext {
        instance,
        adapter,
        device,
        queue,
        fallback: None,
    })
}

/// GPU time of the work recorded between [`Self::begin`] and [`Self::end`].
struct GpuTimer {
    queries: Option<(wgpu::QuerySet, wgpu::Buffer, wgpu::Buffer)>,
}

impl GpuTimer {
    fn new(gpu: &GpuContext) -> Self {
        let queries = gpu.device.features().contains(TIMESTAMPS).then(|| {
            let set = gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("timing"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            });
            let resolve = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timing.resolve"),
                size: 16,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let read = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timing.read"),
                size: 16,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            (set, resolve, read)
        });
        Self { queries }
    }

    fn begin(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some((set, ..)) = &self.queries {
            encoder.write_timestamp(set, 0);
        }
    }

    fn end(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some((set, resolve, read)) = &self.queries {
            encoder.write_timestamp(set, 1);
            encoder.resolve_query_set(set, 0..2, resolve, 0);
            encoder.copy_buffer_to_buffer(resolve, 0, read, 0, 16);
        }
    }

    /// Submits `encoder`, waits, and returns the GPU time between `begin` and `end`
    /// (timestamps), or the wall time of submit and wait without timestamps.
    fn submit(&self, gpu: &GpuContext, encoder: wgpu::CommandEncoder) -> Duration {
        let start = Instant::now();
        let index = gpu.queue.submit([encoder.finish()]);
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(index),
                timeout: None,
            })
            .expect("poll");
        let wall = start.elapsed();
        let Some((_, _, read)) = &self.queries else {
            return wall;
        };
        self.read(gpu, read)
    }

    fn read(&self, gpu: &GpuContext, read: &wgpu::Buffer) -> Duration {
        let slice = read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let ticks: [u64; 2] = {
            let view = slice.get_mapped_range().expect("mapped");
            bytemuck::pod_read_unaligned(&view[..16])
        };
        read.unmap();
        let ns =
            ticks[1].saturating_sub(ticks[0]) as f64 * f64::from(gpu.queue.get_timestamp_period());
        Duration::from_nanos(ns as u64)
    }

    /// The GPU time of a submission that already completed (`None` without timestamps).
    fn last(&self, gpu: &GpuContext) -> Option<Duration> {
        self.queries
            .as_ref()
            .map(|(_, _, read)| self.read(gpu, read))
    }
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort_unstable();
    times[times.len() / 2]
}

fn ms(d: Duration) -> String {
    format!("{:.3} ms", d.as_secs_f64() * 1000.0)
}

fn timing_clip() -> Option<PathBuf> {
    std::env::var_os("CUTFRAME_TIMING_CLIP").map(PathBuf::from)
}

fn clip_asset(path: &std::path::Path) -> MediaAsset {
    let probed = crate::media::probe(path).expect("probe");
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: crate::media::fingerprint(path).expect("fingerprint"),
        info: probed.info,
    }
}

/// Converts recorded into one submission for the sustained number.
#[cfg(windows)]
const SUSTAINED_CONVERTS: u32 = 12;

/// Budget: convert of one 4K P010 frame to 1280 x 720 with the tone map, at most 2 ms GPU. The
/// first number is one convert per submission, waited for: the budget's measurement, in which an
/// integrated GPU never leaves its low clocks. The second is the time per convert of
/// [`SUSTAINED_CONVERTS`] in one submission, which keeps the GPU busy; it varies far less between
/// runs, so use it to compare two versions of the shader.
#[cfg(windows)]
#[test]
#[ignore = "timing: hardware GPU, release build and CUTFRAME_TIMING_CLIP"]
fn convert_of_a_4k_p010_frame_to_720p() {
    let Some(path) = timing_clip() else {
        eprintln!("CUTFRAME_TIMING_CLIP is not set");
        return;
    };
    let gpu = timing_gpu();
    let asset = clip_asset(&path);
    let mut readers = ReaderPool::new(Some(Arc::clone(&gpu)), ReaderOptions::default(), |_| {});
    let mut project = Project::new("timing");
    project.media = vec![asset.clone()];
    readers.set_project(&project);
    readers.begin_frame();
    let FrameLookup::Exact(frame) =
        readers.video(asset.id, Time::ZERO, Pace::NORMAL, FetchPolicy::Exact)
    else {
        panic!("no frame");
    };
    let FrameData::Gpu(surface) = frame.data() else {
        panic!("not a zero-copy frame: {:?}", readers.decode_path(asset.id));
    };
    assert_eq!(surface.texture.format(), wgpu::TextureFormat::P010);
    let params = ConvertParams::for_video(asset.info.video.as_ref().expect("video"));
    eprintln!(
        "frame: coded {:?}, visible {:?}, {:?}",
        surface.coded, surface.visible, params.transfer
    );
    let pass = ConvertPass::new(&gpu.device);
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("timing.target"),
        size: wgpu::Extent3d {
            width: 1280,
            height: 720,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: CONVERT_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let timer = GpuTimer::new(&gpu);
    for (converts, what) in [
        (1, "one per submission (budget 2 ms)"),
        (SUSTAINED_CONVERTS, "sustained, per convert"),
    ] {
        let mut times = Vec::new();
        for _ in 0..60 {
            let source = gpu_source(surface);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            timer.begin(&mut encoder);
            for _ in 0..converts {
                pass.encode(
                    &gpu.device,
                    &mut encoder,
                    &source,
                    &params,
                    &view,
                    (1280, 720),
                );
            }
            timer.end(&mut encoder);
            surface.record_release(&mut encoder);
            times.push(timer.submit(&gpu, encoder) / converts);
        }
        eprintln!(
            "convert 4K P010 -> 1280x720 with tone map, {what}: median {}, min {}",
            ms(median(times.clone())),
            ms(*times.iter().min().expect("times"))
        );
    }
}

/// A provider of synthetic 8-bit 4:2:0 CPU frames, one source per media; with `fresh` every
/// composite gets new frames (new pts), so it uploads and converts again.
struct Synthetic {
    frames: Vec<(MediaId, CpuFrame)>,
    fresh: bool,
    pts: i64,
}

impl Synthetic {
    fn new(count: usize, size: (u32, u32), fresh: bool) -> Self {
        let (w, h) = size;
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let plane = |w: u32, h: u32, seed: u32| PlaneBuf {
            stride: w as usize,
            bytes: (0..w * h)
                .map(|i| ((i * 7 + seed * 31) % 220 + 16) as u8)
                .collect(),
        };
        let frames = (0..count)
            .map(|i| {
                let seed = i as u32;
                let frame = CpuFrame {
                    layout: PlaneLayout::Planar3 {
                        chroma_w: cw,
                        chroma_h: ch,
                    },
                    depth: SampleDepth::U8,
                    visible: size,
                    planes: [
                        Some(plane(w, h, seed)),
                        Some(plane(cw, ch, seed + 1)),
                        Some(plane(cw, ch, seed + 2)),
                    ],
                };
                (MediaId::new(), frame)
            })
            .collect();
        Self {
            frames,
            fresh,
            pts: 0,
        }
    }

    fn params(size: (u32, u32)) -> ConvertParams {
        ConvertParams {
            matrix: Some(YuvMatrix::Bt709),
            range: ColorRange::Limited,
            transfer: TransferPath::Sdr,
            rotation: Rotation::None,
            alpha: AlphaMode::Opaque,
            display_size: size,
        }
    }
}

impl FrameProvider for Synthetic {
    fn begin_frame(&mut self) {
        if self.fresh {
            self.pts += 1;
        }
    }

    fn video(&mut self, media: MediaId, _: Time, _: Pace, _: FetchPolicy) -> FrameLookup {
        let (_, frame) = self
            .frames
            .iter()
            .find(|(id, _)| *id == media)
            .expect("a synthetic source");
        let id = FrameId {
            media,
            source: 1,
            pts: Some(Time(self.pts)),
        };
        let decoded = DecodedVideoFrame {
            pts: Time(self.pts),
            data: FrameData::Cpu(frame.clone()),
        };
        FrameLookup::Exact(FrameRef::new(id, Arc::new(decoded)))
    }

    fn image(&mut self, _: MediaId, _: FetchPolicy) -> FrameLookup {
        FrameLookup::Missing
    }
}

/// A plan with one video layer per source of `provider`, each smaller than the one below and
/// all but the first half transparent.
fn plan_of(provider: &Synthetic, canvas: (u32, u32), render: (u32, u32), n: i64) -> RenderPlan {
    let (w, h) = (canvas.0 as f32, canvas.1 as f32);
    let layers = provider
        .frames
        .iter()
        .enumerate()
        .map(|(i, (media, frame))| {
            let inset = i as f32 * 0.1;
            LayerPlan {
                clip: ClipId::new(),
                content: LayerContent::Video {
                    media: *media,
                    sample_time: Time::ZERO,
                    pace: Pace::NORMAL,
                    frames: app_core::FrameWork::NONE,
                    convert: Synthetic::params(frame.visible),
                    patches: Vec::new(),
                    upscale: None,
                },
                transform: Affine2::rect(
                    w * inset,
                    h * inset,
                    w * (1.0 - 2.0 * inset),
                    h * (1.0 - 2.0 * inset),
                ),
                crop: Default::default(),
                stabilize: None,
                opacity: if i == 0 { 1.0 } else { 0.5 },
                blend: app_core::props::BlendMode::Normal,
                effects: Vec::new(),
                matte: None,
                faces: None,
            }
        })
        .collect();
    RenderPlan {
        frame: n,
        time: Time::ZERO,
        canvas,
        render_size: render,
        background: BackgroundPlan::Color(Rgba8::BLACK),
        layers,
        transitions: Vec::new(),
    }
}

/// Budgets: composite + present of a 1080p canvas into a 1280 x 720 preview with 4 layers, at
/// most 4 ms GPU (sources already converted, the paused-edit case); an offline 1080p frame
/// excluding decode, at most 8 ms on the iGPU (upload, convert, composite, output pass and
/// read-back of a new source frame each time).
#[test]
#[ignore = "timing: hardware GPU and a release build"]
fn composite_present_and_offline_frame() {
    let gpu = timing_gpu();
    let timer = GpuTimer::new(&gpu);

    let canvas = (1920, 1080);
    let render = super::plan::render_size(canvas, (1280, 720), 1);
    let mut provider = Synthetic::new(4, canvas, false);
    let mut compositor = Compositor::new(&gpu);
    let (_canvas_texture, canvas_view) = create_canvas(&gpu.device, render);
    let surface = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("timing.surface"),
        size: wgpu::Extent3d {
            width: 1280,
            height: 720,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let surface_view = surface.create_view(&wgpu::TextureViewDescriptor::default());
    let mut present = PresentPass::new(&gpu.device, wgpu::TextureFormat::Bgra8Unorm);
    let mut times = Vec::new();
    for n in 0..120 {
        // A new frame index each time: the plan changes, the sources stay cached.
        let plan = plan_of(&provider, canvas, render, n);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        timer.begin(&mut encoder);
        let outcome = compositor.render(&gpu, &mut encoder, &plan, &mut provider, &canvas_view);
        assert!(outcome.drawn);
        present.encode(
            &gpu.device,
            &gpu.queue,
            &mut encoder,
            &canvas_view,
            render,
            &surface_view,
            (1280, 720),
        );
        timer.end(&mut encoder);
        let time = timer.submit(&gpu, encoder);
        compositor.submitted(&gpu);
        if n >= 10 {
            times.push(time);
        }
    }
    eprintln!(
        "composite {render:?} (1080p canvas, 4 layers, cached sources) + present into 1280x720: \
         median {}, min {} (budget 4 ms)",
        ms(median(times.clone())),
        ms(*times.iter().min().expect("times"))
    );

    let mut provider = Synthetic::new(1, canvas, true);
    let mut compositor = Compositor::with_config(&gpu, CompositorConfig::EXPORT);
    let (_texture, canvas_view) = create_canvas(&gpu.device, canvas);
    let mut output = PresentPass::new(&gpu.device, OUTPUT_FORMAT);
    let mut readback = Readback::new(&gpu.device, canvas);
    let mut wall = Vec::new();
    let mut gpu_times = Vec::new();
    for n in 0..60 {
        let start = Instant::now();
        let plan = plan_of(&provider, canvas, canvas, n);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        timer.begin(&mut encoder);
        compositor.render(&gpu, &mut encoder, &plan, &mut provider, &canvas_view);
        output.encode(
            &gpu.device,
            &gpu.queue,
            &mut encoder,
            &canvas_view,
            canvas,
            &readback.view,
            canvas,
        );
        timer.end(&mut encoder);
        readback.encode_copy(&mut encoder);
        let index = gpu.queue.submit([encoder.finish()]);
        let pixels = readback.read(&gpu, index).expect("read-back").len();
        assert_eq!(pixels, 1920 * 1080 * 4);
        let elapsed = start.elapsed();
        if n >= 5 {
            wall.push(elapsed);
            if let Some(time) = timer.last(&gpu) {
                gpu_times.push(time);
            }
        }
    }
    eprintln!(
        "offline 1080p frame (new 8-bit 4:2:0 source: upload, convert, composite, output, \
         read-back): wall median {}, GPU median {} (budget 8 ms on the iGPU)",
        ms(median(wall)),
        if gpu_times.is_empty() {
            "n/a".to_string()
        } else {
            ms(median(gpu_times))
        }
    );
}

/// The first frame with a compound clip on a compositor that is already drawing (task 0640,
/// design `compound-group-speed-curves.md` §4.6): it makes the child compositor and the
/// intermediate textures. Budget: about one frame at 30 fps more than a frame after it.
#[test]
#[ignore = "timing: hardware GPU and a release build"]
fn first_frame_of_a_compound() {
    let gpu = timing_gpu();
    let canvas = (1920, 1080);
    let render = super::plan::render_size(canvas, (1280, 720), 1);
    let (_texture, view) = create_canvas(&gpu.device, render);
    for _ in 0..3 {
        let mut provider = Synthetic::new(2, canvas, false);
        let flat: Vec<_> = (0..10)
            .map(|n| plan_of(&provider, canvas, render, n))
            .collect();
        let compounds: Vec<_> = (10..20)
            .map(|n| {
                let mut inside = plan_of(&provider, canvas, render, n);
                inside.background = BackgroundPlan::Color(Rgba8 {
                    a: 0,
                    ..Rgba8::BLACK
                });
                let mut plan = plan_of(&provider, canvas, render, n);
                plan.layers.truncate(1);
                plan.layers[0].content = LayerContent::Compound(Box::new(inside));
                plan
            })
            .collect();
        let mut compositor = Compositor::new(&gpu);
        let mut frame = |plan: &RenderPlan| {
            let started = Instant::now();
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            let outcome = compositor.render(&gpu, &mut encoder, plan, &mut provider, &view);
            assert!(outcome.drawn);
            gpu.queue.submit([encoder.finish()]);
            compositor.submitted(&gpu);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("wait");
            started.elapsed()
        };
        let before: Vec<_> = flat.iter().map(&mut frame).collect();
        let first = frame(&compounds[0]);
        let after: Vec<_> = compounds[1..].iter().map(&mut frame).collect();
        eprintln!(
            "without a compound: median {}; its first frame {}; the next: median {}",
            ms(median(before)),
            ms(first),
            ms(median(after))
        );
    }
}

/// 4K HEVC 10-bit decode + convert through `OfflineRenderer::render_frame` in sequence, at the
/// canvas size and at 1080p (frames per second, decode path).
#[test]
#[ignore = "timing: hardware GPU, release build and CUTFRAME_TIMING_CLIP"]
fn offline_4k_hevc_decode_and_convert_rate() {
    let Some(path) = timing_clip() else {
        eprintln!("CUTFRAME_TIMING_CLIP is not set");
        return;
    };
    let gpu = timing_gpu();
    let asset = clip_asset(&path);
    let display = asset.info.video.as_ref().expect("video").display_size();
    let duration = asset.info.duration.expect("duration");
    let mut project = Project::new("timing");
    project.settings.width = display.0;
    project.settings.height = display.1;
    project.settings.frame_rate = app_core::FrameRate::FPS_60;
    project.media = vec![asset.clone()];
    project.tracks[0].clips = vec![app_core::Clip::from(app_core::ClipFields {
        source: app_core::ClipSource::media_at(asset.id, Time::ZERO),
        ..app_core::Clip::color("clip", Time::ZERO, duration, Rgba8::BLACK).into()
    })];
    project.validate().expect("valid");
    let frames = duration.to_frames(project.settings.frame_rate).min(240);
    for (size, format) in [
        (display, OutputFormat::GpuCanvas),
        ((1920, 1080), OutputFormat::GpuCanvas),
        ((1920, 1080), OutputFormat::Rgba8),
    ] {
        let mut renderer = OfflineRenderer::new(
            Arc::clone(&gpu),
            OfflineOptions {
                failed_media: FailedMedia::Error,
                below_normal_priority: false,
                ..OfflineOptions::default()
            },
        );
        // Warm up: open the reader, decode the first frame.
        renderer
            .render_frame(&project, 0, size, format)
            .expect("frame 0");
        let start = Instant::now();
        for n in 1..frames {
            renderer
                .render_frame(&project, n, size, format)
                .expect("frame");
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("poll");
        }
        let elapsed = start.elapsed();
        eprintln!(
            "OfflineRenderer {size:?} {format:?}: {} frames in {:.2} s = {:.1} fps ({:?})",
            frames - 1,
            elapsed.as_secs_f64(),
            (frames - 1) as f64 / elapsed.as_secs_f64(),
            renderer.decode_path(asset.id)
        );
    }
}

/// The packages of `effects/`.
fn bundled_effects() -> app_core::effects::EffectCatalog {
    use app_core::effects::{EffectCatalog, PackageSource};
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../effects");
    let packages = std::fs::read_dir(folder)
        .expect("effects")
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let manifest = std::fs::read_to_string(path.join("effect.json")).ok()?;
            let mut source = PackageSource::new(path.file_name()?.to_string_lossy(), manifest);
            source.shader = std::fs::read_to_string(path.join("shader.wgsl")).ok();
            Some(source)
        })
        .collect();
    let (catalog, errors) = EffectCatalog::from_packages(packages);
    assert!(errors.is_empty(), "{errors:?}");
    catalog
}

/// The weights of `segments::frame_cost` against the GPU: what each part of a frame adds to the
/// time of a composite, in ms and in "1 = one pass of a still layer". Several composites per
/// submission keep the clocks of an integrated GPU up. Run it a few times and compare.
#[test]
#[ignore = "timing: hardware GPU and a release build"]
fn cost_of_the_parts_of_a_frame() {
    use std::collections::HashSet;

    use app_core::effects::{EffectInstance, EffectInstanceId, EffectRef};
    use app_core::props::BlendMode;
    use app_core::{CanvasBackground, Clip, ClipSource, Timeline, Track, TrackKind, Transition};

    use super::plan::{NoText, build_plan_with};
    use super::segments::frame_cost;

    /// Composites recorded into one submission.
    const REPEAT: u32 = 6;
    /// Copies of a part, so that it stands out of the noise.
    const COPIES: usize = 4;

    let gpu = timing_gpu();
    let timer = GpuTimer::new(&gpu);
    let catalog = Arc::new(bundled_effects());
    let canvas = (1920, 1080);
    let small = Synthetic::new(COPIES + 1, canvas, true);
    let large = Synthetic::new(COPIES + 1, (3840, 2160), true);
    let second = Time::from_seconds(1);
    let effect_ref = |id: &str| {
        let id = id.parse().expect("an id");
        let version = catalog.get(&id).expect("bundled").version;
        EffectRef { id, version }
    };
    let still = |n: usize| {
        let mut clip = Clip::color("C", Time::ZERO, second, Rgba8::rgb(20 * n as u8, 90, 160));
        clip.visual.as_mut().expect("visual").opacity.value = 0.9;
        clip
    };
    let video = |provider: &Synthetic, n: usize| {
        let mut clip = still(n);
        clip.source = ClipSource::media_at(provider.frames[n].0, Time::ZERO);
        clip
    };
    // The media the plans need to know; the frames come from the synthetic providers.
    let assets = |provider: &Synthetic, size: (u32, u32)| -> Vec<MediaAsset> {
        let asset = |(id, _): &(MediaId, CpuFrame)| {
            let mut asset = app_core::media::samples::video(1);
            asset.id = *id;
            let video = asset.info.video.as_mut().expect("video");
            (video.width, video.height) = size;
            asset
        };
        provider.frames.iter().map(asset).collect()
    };
    let project = |layers: Vec<Clip>| {
        let mut project = Project::new("cost");
        (project.settings.width, project.settings.height) = canvas;
        project.magnetic = false;
        project.media = assets(&small, canvas);
        project.media.extend(assets(&large, (3840, 2160)));
        let mut layers = layers.into_iter();
        let main = project.main_index().expect("main");
        project.tracks[main].clips = layers.next().into_iter().collect();
        for clip in layers {
            let mut track = Track::new(TrackKind::Video, "More");
            track.clips = vec![clip];
            project.tracks.insert(0, track);
        }
        project
    };
    let stills = |edit: &dyn Fn(&mut Clip)| {
        let layers = (0..=COPIES).map(|n| {
            let mut clip = still(n);
            if n > 0 {
                edit(&mut clip);
            }
            clip
        });
        project(layers.collect())
    };
    let with_effect = |id: &'static str| {
        stills(&|clip: &mut Clip| {
            clip.effects = vec![EffectInstance::new(
                EffectInstanceId::new(),
                effect_ref(id),
                &Default::default(),
            )];
        })
    };
    let one = project(vec![still(0)]);
    let five = stills(&|_| {});
    let videos = |provider: &Synthetic, count: usize| {
        project((0..count).map(|n| video(provider, n)).collect())
    };
    let transition = |id: &str| {
        let mut project = project(vec![still(0)]);
        let mut next = still(3);
        next.start = second;
        let main = project.main_index().expect("main");
        project.tracks[main].clips[0].transition = Some(Transition {
            effect: effect_ref(id),
            duration: second,
            params: Default::default(),
        });
        project.tracks[main].clips.push(next);
        project
    };
    let blurred = || {
        let mut project = videos(&small, 1);
        let main = project.main_index().expect("main");
        let clip = &mut project.tracks[main].clips[0];
        clip.visual.as_mut().expect("visual").scale =
            app_core::props::Animated::constant(app_core::Vec2 { x: 0.5, y: 0.5 });
        project.background = CanvasBackground::Blur { amount: 0.5 };
        project
    };
    let compounds = stills(&|clip: &mut Clip| {
        let mut track = Track::new(TrackKind::Video, "In");
        let mut inside = clip.clone();
        inside.id = ClipId::new();
        track.clips = vec![inside];
        let timeline = Timeline {
            main_track: track.id,
            magnetic: false,
            tracks: vec![track],
            markers: Vec::new(),
        };
        *clip = Clip::compound("Compound", Time::ZERO, timeline);
    });
    let mut four_large = HashSet::new();
    four_large.extend(large.frames.iter().map(|(id, _)| *id));

    // (what, with it, without it, copies)
    let cases: Vec<(&str, Project, &Project, usize)> = vec![
        ("still layer", five.clone(), &one, COPIES),
        ("video layer, 1080p", videos(&small, COPIES), &one, COPIES),
        ("video layer, 4K", videos(&large, COPIES), &one, COPIES),
        (
            "filter teal-orange (1 pass)",
            with_effect("teal-orange"),
            &five,
            COPIES,
        ),
        ("effect vhs (1 pass)", with_effect("vhs"), &five, COPIES),
        ("effect glow", with_effect("glow"), &five, COPIES),
        (
            "effect gaussian-blur",
            with_effect("gaussian-blur"),
            &five,
            COPIES,
        ),
        ("effect adjust", with_effect("adjust"), &five, COPIES),
        (
            "blend screen",
            stills(&|clip: &mut Clip| {
                clip.visual.as_mut().expect("visual").blend = BlendMode::Screen;
            }),
            &five,
            COPIES,
        ),
        (
            "adjustment layer, filter (1 pass)",
            {
                let mut project = one.clone();
                let mut layer = Clip::adjustment("A", Time::ZERO, second);
                layer.effects = vec![EffectInstance::new(
                    EffectInstanceId::new(),
                    effect_ref("teal-orange"),
                    &Default::default(),
                )];
                let mut track = Track::new(TrackKind::Adjustment, "Adjustment");
                track.clips = vec![layer];
                project.tracks.insert(0, track);
                project
            },
            &one,
            1,
        ),
        ("compound of a still", compounds, &five, COPIES),
        (
            "transition cross-dissolve",
            transition("cross-dissolve"),
            &one,
            1,
        ),
        ("transition whip-pan", transition("whip-pan"), &one, 1),
        ("blurred background (+ video)", blurred(), &one, 1),
    ];

    for target in [(1280, 720), (1920, 1080)] {
        let render = super::plan::render_size(canvas, target, 1);
        let (_texture, view) = create_canvas(&gpu.device, render);
        let frame = |project: &Project| -> (Duration, u32) {
            let at = Time(second.flicks() * 9 / 10);
            let mut plan = build_plan_with(project, at, render, &mut NoText, &catalog);
            let cost = frame_cost(&plan, &catalog, &four_large);
            let mut compositor = Compositor::new(&gpu);
            compositor.set_catalog(Arc::clone(&catalog));
            let mut frames = Synthetic {
                frames: small.frames.iter().chain(&large.frames).cloned().collect(),
                fresh: true,
                pts: 0,
            };
            let mut times = Vec::new();
            for round in 0..24 {
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                timer.begin(&mut encoder);
                for _ in 0..REPEAT {
                    // The same plan again would not be drawn.
                    plan.frame += 1;
                    let done = compositor.render(&gpu, &mut encoder, &plan, &mut frames, &view);
                    assert!(done.drawn);
                }
                timer.end(&mut encoder);
                let time = timer.submit(&gpu, encoder) / REPEAT;
                compositor.submitted(&gpu);
                if round >= 6 {
                    times.push(time);
                }
            }
            (median(times), cost)
        };
        eprintln!("\ncomposite at {render:?}: what one more costs");
        let (alone, _) = frame(&one);
        eprintln!("{:<32} {:>8}", "one still layer, whole frame", ms(alone));
        for (what, with, without, copies) in &cases {
            let ((with, more), (without, less)) = (frame(with), frame(without));
            let each = with.saturating_sub(without) / *copies as u32;
            eprintln!(
                "{what:<32} {:>8} each, weight {:.1}, {:.3} ms per point",
                ms(each),
                f64::from(more - less) / *copies as f64,
                each.as_secs_f64() * 1e3 * *copies as f64 / f64::from((more - less).max(1)),
            );
        }
    }
}
