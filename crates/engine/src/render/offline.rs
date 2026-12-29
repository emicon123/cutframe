//! The offline entry point of the render graph (render-graph.md §4.5): one project frame at a
//! time, every source frame exact (`FetchPolicy::Exact`), through the same [`Compositor`] as the
//! preview. Export (task 0380), stills and the golden-frame tests use it.
//!
//! Deviation from the design's sketch: `OfflineRenderer::new` takes no `MediaPaths`. The media
//! paths come from the project's `MediaAsset`s, which [`OfflineRenderer::render_frame`] reads
//! from the project it is given.

use std::sync::Arc;

use app_core::effects::EffectCatalog;
use app_core::media::MediaId;
use app_core::{CanvasBackground, ClipId, MediaAsset, Project, Time};

use super::GpuContext;
use super::compositor::{Compositor, CompositorConfig, create_canvas};
use super::frames::{FetchPolicy, FrameLookup, FrameProvider, FrameSpan, Pace, PlaceholderKind};
use super::offscreen::{OUTPUT_FORMAT, Readback};
use super::plan::{BackgroundPlan, LayerContent, RenderPlan, build_plan_with};
use super::present::PresentPass;
use crate::media::mattes::MatteStore;
use crate::media::readers::{DecodePath, ReaderOptions, ReaderPool};

/// Reader limits and thread priority. Export uses `max_readers: 4, max_hw_readers: 2` and
/// below-normal priority so it does not starve the preview (export.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfflineOptions {
    pub max_readers: usize,
    pub max_hw_readers: usize,
    pub below_normal_priority: bool,
    /// What a layer whose media is offline or does not decode, or whose matte is missing, does.
    pub failed_media: FailedMedia,
}

impl Default for OfflineOptions {
    /// The export settings; failed media make [`OfflineRenderer::render_frame`] fail.
    fn default() -> Self {
        Self {
            max_readers: 4,
            max_hw_readers: 2,
            below_normal_priority: true,
            failed_media: FailedMedia::Error,
        }
    }
}

/// How the offline renderer treats media that are offline or fail to decode, and mattes that are
/// missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailedMedia {
    /// `render_frame` returns [`RenderError::MediaOffline`], [`RenderError::Decode`] or
    /// [`RenderError::MatteMissing`].
    Error,
    /// The layer shows the placeholder, like in the preview (an export the user continued
    /// anyway, golden tests). Without its matte a clip is drawn without the effects that read it.
    Placeholder,
}

/// The output of [`OfflineRenderer::render_frame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    /// 8-bit R'G'B'A, BT.1886 / Rec.709, read back to the CPU: golden tests, posters, stills.
    Rgba8,
    /// The `Rgba16Float` canvas kept on the GPU, for an encoder pass that task 0380 adds.
    GpuCanvas,
}

/// A rendered frame. Borrows the renderer, so the canvas cannot be overwritten while in use.
#[derive(Debug)]
pub enum RenderedFrame<'a> {
    /// Tight RGBA8 rows, `size.0 * 4` bytes each, top to bottom. Opaque: the canvas over black.
    Rgba8(&'a [u8]),
    /// The canvas ([`super::compositor::CANVAS_FORMAT`]); its commands are already submitted.
    /// Valid until the next `render_frame`.
    Gpu(&'a wgpu::TextureView),
}

/// Why a frame could not be rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RenderError {
    #[error("media {0} is offline")]
    MediaOffline(MediaId),
    #[error("media {0} cannot be decoded")]
    Decode(MediaId),
    /// An effect of the clip reads its matte, which was not made yet or is gone.
    #[error("the cutout of clip {} is not there", .0.0)]
    MatteMissing(ClipId),
    #[error("the GPU failed (device lost or read-back error)")]
    Gpu,
}

/// The canvas and output targets of one size, reused for every frame of that size (review
/// F48).
#[derive(Debug)]
struct Targets {
    size: (u32, u32),
    _canvas: wgpu::Texture,
    canvas_view: wgpu::TextureView,
    readback: Option<Readback>,
}

/// Renders project frames one at a time on its own readers. Runs on an export job worker (or a
/// test thread), never on the preview thread.
pub struct OfflineRenderer {
    gpu: Arc<GpuContext>,
    options: OfflineOptions,
    compositor: Compositor,
    output: PresentPass,
    readers: ReaderPool,
    /// What the readers were last given (`ReaderPool::set_project` runs when it changes).
    media: Option<(Vec<MediaAsset>, (u32, u32))>,
    /// The effect packages the plan resolves clip animations against.
    catalog: Arc<EffectCatalog>,
    targets: Option<Targets>,
    failures: Vec<(MediaId, PlaceholderKind)>,
}

impl std::fmt::Debug for OfflineRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OfflineRenderer")
            .field("options", &self.options)
            .field("readers", &self.readers)
            .finish_non_exhaustive()
    }
}

impl OfflineRenderer {
    pub fn new(gpu: Arc<GpuContext>, options: OfflineOptions) -> Self {
        let mut readers = ReaderPool::new(
            Some(Arc::clone(&gpu)),
            ReaderOptions {
                max_readers: options.max_readers.max(1),
                max_hw_readers: options.max_hw_readers,
                below_normal_priority: options.below_normal_priority,
                ..ReaderOptions::default()
            },
            // Failures are returned by `render_frame`; nothing waits for `FrameReady`.
            |_| {},
        );
        // Frames come in order, as if playing at 1x: decode ahead (and prepare the next earlier
        // window of reversed clips); `Exact` lookups never skip frames.
        readers.set_rate(1);
        Self {
            compositor: Compositor::with_config(&gpu, CompositorConfig::EXPORT),
            output: PresentPass::new(&gpu.device, OUTPUT_FORMAT),
            gpu,
            options,
            readers,
            media: None,
            catalog: Arc::new(EffectCatalog::default()),
            targets: None,
            failures: Vec::new(),
        }
    }

    /// The device this renderer draws on.
    pub fn gpu(&self) -> &Arc<GpuContext> {
        &self.gpu
    }

    /// Resolves clip animations against `catalog` (an empty catalogue draws clips as if they had
    /// no animation).
    pub fn set_catalog(&mut self, catalog: Arc<EffectCatalog>) {
        self.compositor.set_catalog(Arc::clone(&catalog));
        self.catalog = catalog;
    }

    /// Looks the LUTs of `adjust` instances up in `luts` (the preview's store, so exports match).
    pub fn set_luts(&mut self, luts: super::fx::LutStore) {
        self.compositor.set_luts(luts);
    }

    /// Reads mattes from `mattes` (the preview's store; a new renderer has none).
    pub fn set_mattes(&mut self, mattes: MatteStore) {
        self.compositor.set_mattes(mattes);
    }

    /// Draws text with `fonts` (the same library as the preview, so titles match; a new
    /// renderer has no fonts).
    pub fn set_fonts(&mut self, fonts: crate::text::FontLibraryHandle) {
        self.compositor.set_fonts(fonts);
    }

    /// The decode path of the reader of `media` (diagnostics, hardware tests).
    pub fn decode_path(&self, media: MediaId) -> Option<DecodePath> {
        self.readers.decode_path(media)
    }

    /// Renders project frame `n` at `size` (normally the canvas size; same aspect) and returns
    /// it in `format`. Blocks until every source frame is decoded. Same pixels as the preview at
    /// full quality.
    pub fn render_frame(
        &mut self,
        project: &Project,
        n: i64,
        size: (u32, u32),
        format: OutputFormat,
    ) -> Result<RenderedFrame<'_>, RenderError> {
        let canvas = (project.settings.width, project.settings.height);
        if self
            .media
            .as_ref()
            .is_none_or(|(media, size)| *media != project.media || *size != canvas)
        {
            self.readers.set_project(project);
            self.media = Some((project.media.clone(), canvas));
        }
        let plan = build_plan_with(
            project,
            Time::from_frames(n, project.settings.frame_rate),
            size,
            self.compositor.text_engine(),
            &self.catalog,
        );
        if self.options.failed_media == FailedMedia::Error
            && let Some(media) = unknown_media(project, &plan)
        {
            return Err(RenderError::MediaOffline(media));
        }
        self.render_plan(&plan, format)
    }

    /// Renders `plan` with this renderer's readers.
    fn render_plan(
        &mut self,
        plan: &RenderPlan,
        format: OutputFormat,
    ) -> Result<RenderedFrame<'_>, RenderError> {
        let size = (plan.render_size.0.max(1), plan.render_size.1.max(1));
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            let (canvas, canvas_view) = create_canvas(&self.gpu.device, size);
            self.targets = Some(Targets {
                size,
                _canvas: canvas,
                canvas_view,
                readback: None,
            });
            self.compositor.invalidate();
        }
        let gpu = Arc::clone(&self.gpu);
        let Some(targets) = self.targets.as_mut() else {
            return Err(RenderError::Gpu);
        };
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("offline"),
            });
        self.failures.clear();
        let mut provider = Recording {
            inner: &mut self.readers,
            failures: &mut self.failures,
        };
        self.compositor.render(
            &gpu,
            &mut encoder,
            plan,
            &mut provider,
            &targets.canvas_view,
        );
        let failure = match self.options.failed_media {
            FailedMedia::Error => {
                let failed = self.failures.first().copied().map(failure_error);
                let missing = self.compositor.missing_matte();
                failed.or(missing.map(RenderError::MatteMissing))
            }
            FailedMedia::Placeholder => None,
        };
        match format {
            OutputFormat::GpuCanvas => {
                gpu.queue.submit([encoder.finish()]);
                self.compositor.submitted(&gpu);
                self.compositor.release_completed();
                if let Some(failure) = failure {
                    return Err(failure);
                }
                Ok(RenderedFrame::Gpu(&targets.canvas_view))
            }
            OutputFormat::Rgba8 => {
                let readback = targets
                    .readback
                    .get_or_insert_with(|| Readback::new(&gpu.device, size));
                self.output.encode(
                    &gpu.device,
                    &gpu.queue,
                    &mut encoder,
                    &targets.canvas_view,
                    size,
                    &readback.view,
                    size,
                );
                readback.encode_copy(&mut encoder);
                let submission = gpu.queue.submit([encoder.finish()]);
                self.compositor.submitted(&gpu);
                let pixels = readback.read(&gpu, submission).map_err(|err| {
                    tracing::error!(%err, "offline render read-back failed");
                    RenderError::Gpu
                });
                // The wait above ran the completion callbacks.
                self.compositor.release_completed();
                let pixels = pixels?;
                if let Some(failure) = failure {
                    return Err(failure);
                }
                Ok(RenderedFrame::Rgba8(pixels))
            }
        }
    }
}

fn failure_error((media, kind): (MediaId, PlaceholderKind)) -> RenderError {
    match kind {
        PlaceholderKind::Offline => RenderError::MediaOffline(media),
        PlaceholderKind::DecodeError => RenderError::Decode(media),
    }
}

/// The media of the first clip (or of the image background) that the plan draws as a
/// placeholder because its media id is not in the project (an invalid project;
/// `Project::validate` rejects it).
fn unknown_media(project: &Project, plan: &RenderPlan) -> Option<MediaId> {
    if let BackgroundPlan::Image {
        content: LayerContent::Placeholder(_),
        ..
    } = plan.background
        && let CanvasBackground::Image { media } = project.background
    {
        return Some(media);
    }
    plan.layers.iter().find_map(|layer| match &layer.content {
        LayerContent::Placeholder(_) => project
            .all_clips()
            .find(|clip| clip.id == layer.clip)
            .and_then(|clip| clip.source.media()),
        LayerContent::Compound(nested) => unknown_media(project, nested),
        _ => None,
    })
}

/// A provider that records which media failed.
struct Recording<'a> {
    inner: &'a mut ReaderPool,
    failures: &'a mut Vec<(MediaId, PlaceholderKind)>,
}

impl Recording<'_> {
    fn record(&mut self, media: MediaId, lookup: FrameLookup) -> FrameLookup {
        if let FrameLookup::Failed(kind) = lookup {
            self.failures.push((media, kind));
        }
        lookup
    }
}

impl FrameProvider for Recording<'_> {
    fn begin_frame(&mut self) {
        self.inner.begin_frame();
    }

    fn video(
        &mut self,
        media: MediaId,
        sample_time: Time,
        pace: Pace,
        policy: FetchPolicy,
    ) -> FrameLookup {
        let lookup = self.inner.video(media, sample_time, pace, policy);
        self.record(media, lookup)
    }

    fn video_span(
        &mut self,
        media: MediaId,
        sample_time: Time,
        neighbours: (u8, u8),
        pace: Pace,
        policy: FetchPolicy,
    ) -> FrameSpan {
        let mut span = self
            .inner
            .video_span(media, sample_time, neighbours, pace, policy);
        span.frame = self.record(media, span.frame);
        span
    }

    fn image(&mut self, media: MediaId, policy: FetchPolicy) -> FrameLookup {
        let lookup = self.inner.image(media, policy);
        self.record(media, lookup)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use app_core::media::MediaPath;
    use app_core::props::{CropInsets, Vec2};
    use app_core::{
        Clip, ClipFields, ClipSource, Easing, FrameRate, Keyframe, Rgba8, Track, TrackKind,
    };

    use super::*;
    use crate::media::readers::ReaderOptions;
    use crate::media::{fingerprint, probe};
    use crate::render::Readback;
    use crate::render::compositor::MissingLayers;
    use crate::render::plan::build_plan;

    fn asset(name: &str) -> MediaAsset {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/media")
            .join(name);
        let probed = probe(&path).expect("probe");
        MediaAsset {
            id: MediaId::new(),
            kind: probed.kind,
            path: MediaPath::absolute(path.to_string_lossy()),
            fingerprint: fingerprint(&path).expect("fingerprint"),
            info: probed.info,
        }
    }

    /// Every 0350 property and a blurred background: a cropped, flipped, rotated video on the
    /// main track and a scaled image above it whose position and opacity are keyframed (0520).
    fn scene() -> Project {
        let video = asset("h264-aac.mp4");
        let image = asset("image-alpha.png");
        let mut main = Clip::from(ClipFields {
            source: ClipSource::media_at(video.id, Time::ZERO),
            ..Clip::color("V", Time::ZERO, Time::from_seconds(1), Rgba8::BLACK).into()
        });
        let visual = main.visual.as_mut().expect("visual");
        visual.crop.value = CropInsets {
            left: 0.1,
            top: 0.0,
            right: 0.2,
            bottom: 0.1,
        };
        visual.flip.horizontal = true;
        visual.rotation.value = 20.0;
        let mut overlay = Clip::from(ClipFields {
            source: ClipSource::media_at(image.id, Time::ZERO),
            ..Clip::color("I", Time::ZERO, Time::from_seconds(1), Rgba8::BLACK).into()
        });
        let visual = overlay.visual.as_mut().expect("visual");
        visual.scale.value = Vec2 { x: 0.6, y: 0.4 };
        // Keyframed position and opacity (task 0520): frame 10 is inside eased segments.
        visual.position.keyframes = vec![
            Keyframe {
                time: Time::ZERO,
                value: Vec2 { x: 0.2, y: 0.25 },
                easing: Easing::EaseInOut,
            },
            Keyframe {
                time: Time::from_frames(20, FrameRate::FPS_30),
                value: Vec2 { x: -0.2, y: -0.1 },
                easing: Easing::Linear,
            },
        ];
        visual.opacity.keyframes = vec![
            Keyframe {
                time: Time::ZERO,
                value: 0.2,
                easing: Easing::Bezier {
                    x1: 0.3,
                    y1: 0.0,
                    x2: 0.2,
                    y2: 1.0,
                },
            },
            Keyframe {
                time: Time::from_frames(15, FrameRate::FPS_30),
                value: 0.9,
                easing: Easing::Hold,
            },
        ];
        let mut project = Project::new("Parity");
        project.settings.width = 128;
        project.settings.height = 72;
        project.settings.frame_rate = FrameRate::FPS_30;
        project.background = CanvasBackground::Blur { amount: 0.8 };
        project.media = vec![video, image];
        project.tracks[0].clips = vec![main];
        let mut track = Track::new(TrackKind::Video, "Overlay");
        track.clips = vec![overlay];
        project.tracks.insert(0, track);
        // A styled, rotated title (design `text.md` §9 parity).
        let mut title = Clip::text("T", Time::ZERO, Time::from_seconds(1), "Zażółć 你好");
        if let ClipSource::Text { style, .. } = &mut title.source {
            style.size = 0.2;
            style.stroke.enabled = true;
            style.shadow.enabled = true;
            style.glow.enabled = true;
            style.fill.gradient.enabled = true;
            style.background.enabled = true;
        }
        title.visual.as_mut().expect("visual").rotation.value = -10.0;
        let mut text = Track::new(TrackKind::Text, "Text");
        text.clips = vec![title];
        project.tracks.insert(0, text);
        project.validate().expect("valid");
        project
    }

    /// Export equals the preview (render-graph.md §4.5 "Same pixels as the preview at full
    /// quality"): the preview's compositor configuration (`BestAvailable`, waiting until no layer
    /// is stale or missing) and its present pass give the offline renderer's pixels.
    #[test]
    fn the_preview_path_gives_the_offline_pixels() {
        let gpu = Arc::new(
            GpuContext::for_tests().expect("the test GPU (WARP on Windows, Metal on macOS)"),
        );
        let project = scene();
        let size = (128, 72);
        let fonts = crate::text::tests::test_fonts();
        let mut offline = OfflineRenderer::new(Arc::clone(&gpu), OfflineOptions::default());
        offline.set_fonts(fonts.clone());
        let exported = match offline
            .render_frame(&project, 10, size, OutputFormat::Rgba8)
            .expect("render")
        {
            RenderedFrame::Rgba8(rgba) => rgba.to_vec(),
            RenderedFrame::Gpu(_) => panic!("asked for Rgba8"),
        };

        let mut compositor = Compositor::new(&gpu);
        compositor.set_fonts(fonts);
        let mut readers = ReaderPool::new(Some(Arc::clone(&gpu)), ReaderOptions::default(), |_| {});
        readers.set_project(&project);
        let plan = build_plan(
            &project,
            Time::from_frames(10, project.settings.frame_rate),
            size,
            compositor.text_engine(),
        );
        let (_texture, canvas) = create_canvas(&gpu.device, size);
        let mut output = PresentPass::new(&gpu.device, OUTPUT_FORMAT);
        let mut readback = Readback::new(&gpu.device, size);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let previewed = loop {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            compositor.invalidate();
            let outcome = compositor.render_with(
                &gpu,
                &mut encoder,
                &plan,
                &mut readers,
                &canvas,
                MissingLayers::LeaveOut,
            );
            output.encode(
                &gpu.device,
                &gpu.queue,
                &mut encoder,
                &canvas,
                size,
                &readback.view,
                size,
            );
            readback.encode_copy(&mut encoder);
            let submission = gpu.queue.submit([encoder.finish()]);
            compositor.submitted(&gpu);
            let rgba = readback.read(&gpu, submission).expect("read-back").to_vec();
            compositor.release_completed();
            if outcome.stale_layers == 0 && outcome.missing_layers == 0 {
                break rgba;
            }
            assert!(std::time::Instant::now() < deadline, "frames never arrived");
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert!(previewed == exported, "the preview differs from the export");
    }
}
