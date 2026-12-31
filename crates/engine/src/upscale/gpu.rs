//! The network on the GPU: tiles that overlap by what an output pixel sees, and one short submission
//! after another, so that the preview, which shares the graphics card, is not held up and a cancelled
//! job stops soon (design `video-upscaling.md` §4.2).

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use half::f16;

use super::detail::DetailFilter;
use super::model::Layer;
use super::{SCALE, UpscaleError, UpscaleModel};
use crate::render::{CANVAS_FORMAT, GpuContext};

/// Longest side of a tile in input pixels, overlap included.
pub const MAX_TILE: u32 = 512;
/// How long one submission may take; longer layers are split into bands of rows.
const SUBMISSION: Duration = Duration::from_millis(20);
/// Submissions the GPU has at most, so that it need not wait for the next one.
const IN_FLIGHT: usize = 3;
/// Rows of a shader workgroup, and pixels per row of one of `load` and `store`.
const GROUP: u32 = 8;
/// Pixels per row of a workgroup of `conv`.
const CONV_GROUP: u32 = 16;
/// Outputs one invocation computes.
const BLOCK: usize = 16;

const SHADER: &str = include_str!("../render/shaders/upscale.wgsl");

/// The shader's `Params`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Params {
    origin: [u32; 2],
    size: [u32; 2],
    keep_from: [u32; 2],
    keep_to: [u32; 2],
    stride: u32,
    inputs: u32,
    weights: u32,
    first_row: u32,
}

/// Where a tile starts, its length and the part of it that is kept, along one axis.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Span {
    origin: u32,
    size: u32,
    keep: Range<u32>,
}

/// Cuts `length` into parts of about equal size; each tile is its part with `overlap` more on inner
/// sides, and at most `tile` long.
fn spans(length: u32, tile: u32, overlap: u32) -> Vec<Span> {
    let count = if length <= tile {
        1
    } else {
        length.div_ceil(tile - 2 * overlap)
    };
    let cut = |n: u32| (u64::from(length) * u64::from(n) / u64::from(count)) as u32;
    (0..count)
        .map(|n| {
            let (from, to) = (cut(n), cut(n + 1));
            let origin = from.saturating_sub(overlap);
            Span {
                origin,
                size: (to + overlap).min(length) - origin,
                keep: from - origin..to - origin,
            }
        })
        .collect()
}

/// One layer in the weights buffer.
#[derive(Debug, Clone, Copy)]
struct LayerInfo {
    /// Index of its first vector.
    offset: u32,
    /// Groups of 4 inputs.
    inputs: u32,
    /// Blocks of [`BLOCK`] outputs.
    blocks: u32,
}

/// Two vectors of 4 values as 16-bit floats.
fn pack(values: [f32; 8]) -> [u32; 4] {
    let bits = values.map(|v| u32::from(f16::from_f32(v).to_bits()));
    std::array::from_fn(|n| bits[2 * n] | bits[2 * n + 1] << 16)
}

/// Appends `layer` in the order the shader reads.
fn pack_layer(layer: &Layer, out: &mut Vec<[u32; 4]>) -> LayerInfo {
    let info = LayerInfo {
        offset: out.len() as u32,
        inputs: layer.inputs.div_ceil(4) as u32,
        blocks: layer.outputs.div_ceil(BLOCK) as u32,
    };
    let weight = |output: usize, input: usize, tap: usize| {
        if output < layer.outputs && input < layer.inputs {
            layer.weights[(output * layer.inputs + input) * 9 + tap]
        } else {
            0.0
        }
    };
    for first in (0..info.blocks as usize).map(|block| block * BLOCK) {
        for values in [&layer.bias, &layer.slopes] {
            for half in [first, first + 8] {
                out.push(pack(std::array::from_fn(|n| {
                    values.get(half + n).copied().unwrap_or(0.0)
                })));
            }
        }
        for row in 0..3 {
            for input in (0..layer.inputs).step_by(4) {
                for output in (first..first + BLOCK).step_by(4) {
                    for tap in row * 3..row * 3 + 3 {
                        // A matrix, two of its columns at a time.
                        for column in [input, input + 2] {
                            out.push(pack(std::array::from_fn(|n| {
                                weight(output + n % 4, column + n / 4, tap)
                            })));
                        }
                    }
                }
            }
        }
    }
    info
}

/// Enlarges pictures of one size. Draw into [`Self::input`], call [`Self::run`], read
/// [`Self::output`].
#[derive(Debug)]
pub struct Upscaler {
    gpu: Arc<GpuContext>,
    layers: Vec<LayerInfo>,
    /// Groups of 4 channels per pixel in the feature buffers.
    stride: u32,
    columns: Vec<Span>,
    rows: Vec<Span>,
    params: wgpu::Buffer,
    values: [wgpu::Buffer; 2],
    /// Reading the first buffer and writing the second, and the other way round.
    bindings: [wgpu::BindGroup; 2],
    load: wgpu::ComputePipeline,
    conv: wgpu::ComputePipeline,
    store: wgpu::ComputePipeline,
    input: wgpu::TextureView,
    /// What the network makes of the input.
    #[cfg(test)]
    enlarged: wgpu::TextureView,
    detail: DetailFilter,
    /// The first error of the device, a loss included.
    failure: Arc<OnceLock<String>>,
    /// What the GPU has not been seen to finish, with the multiplications of each.
    running: VecDeque<(wgpu::SubmissionIndex, Option<f64>)>,
    /// When the last submission was seen to end, or the GPU got its first one; `None` for one that had
    /// ended before.
    since: Option<Instant>,
    /// Multiplications a submission can hold, from the time earlier ones took.
    work: f64,
    longest: Duration,
}

impl Upscaler {
    /// For pictures of `size` input pixels. `gpu` should be the job's own: its error handlers are
    /// replaced.
    pub fn new(
        gpu: Arc<GpuContext>,
        model: &UpscaleModel,
        size: (u32, u32),
    ) -> Result<Self, UpscaleError> {
        Self::with_tile(gpu, model, size, MAX_TILE)
    }

    pub(super) fn with_tile(
        gpu: Arc<GpuContext>,
        model: &UpscaleModel,
        size: (u32, u32),
        tile: u32,
    ) -> Result<Self, UpscaleError> {
        let device = &gpu.device;
        let limits = device.limits();
        let overlap = model.radius();
        let side = size.0.max(size.1);
        if size.0 == 0
            || size.1 == 0
            || side * SCALE > limits.max_texture_dimension_2d
            || tile <= 2 * overlap
        {
            return Err(UpscaleError::Gpu(format!("cannot enlarge {size:?}")));
        }
        let failure = Arc::new(OnceLock::new());
        let lost = failure.clone();
        device.set_device_lost_callback(move |reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                let _ = lost.set(format!("device lost: {message}"));
            }
        });
        let failed = failure.clone();
        device.on_uncaptured_error(Arc::new(move |err| {
            let _ = failed.set(err.to_string());
        }));

        let columns = spans(size.0, tile, overlap);
        let rows = spans(size.1, tile, overlap);
        let longest = |spans: &[Span]| spans.iter().map(|s| s.size).max().unwrap_or(0) + 2;
        let stride = (model.features() / 4) as u32;
        let bytes =
            u64::from(longest(&columns)) * u64::from(longest(&rows)) * u64::from(stride) * 8;

        let mut weights = Vec::new();
        let layers = model
            .layers()
            .iter()
            .map(|layer| pack_layer(layer, &mut weights))
            .collect();
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let weight_buffer = buffer(
            "upscale.weights",
            (weights.len() * 16) as u64,
            wgpu::BufferUsages::STORAGE,
        );
        gpu.queue
            .write_buffer(&weight_buffer, 0, bytemuck::cast_slice(&weights));
        let params = buffer(
            "upscale.params",
            std::mem::size_of::<Params>() as u64,
            wgpu::BufferUsages::UNIFORM,
        );
        let values = [
            buffer("upscale.values0", bytes, wgpu::BufferUsages::STORAGE),
            buffer("upscale.values1", bytes, wgpu::BufferUsages::STORAGE),
        ];

        let texture = |label, scale, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size.0 * scale,
                        height: size.1 * scale,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: CANVAS_FORMAT,
                    usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let input = texture(
            "upscale.input",
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
        );
        let enlarged = texture(
            "upscale.enlarged",
            SCALE,
            wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        );
        let detail = DetailFilter::new(&gpu, &input, &enlarged, size);

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let storage = |read_only| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("upscale.layout"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(1, storage(true)),
                entry(2, storage(true)),
                entry(3, storage(false)),
                entry(
                    4,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    5,
                    wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: CANVAS_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                ),
            ],
        });
        let bindings = [0, 1].map(|from| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("upscale.bindings"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: params.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: weight_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: values[from].as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: values[1 - from].as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&input),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(&enlarged),
                    },
                ],
            })
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("upscale"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("upscale.pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipeline = |name| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let this = Self {
            load: pipeline("load"),
            conv: pipeline("conv"),
            store: pipeline("store"),
            layers,
            stride,
            columns,
            rows,
            params,
            values,
            bindings,
            input,
            #[cfg(test)]
            enlarged,
            detail,
            failure,
            // Enough for any GPU to finish in time; the first submissions raise it.
            work: 1e8,
            running: VecDeque::new(),
            since: None,
            longest: Duration::ZERO,
            gpu,
        };
        this.check()?;
        Ok(this)
    }

    /// The picture to enlarge, in [`CANVAS_FORMAT`]: a render target or the target of a copy.
    pub fn input(&self) -> &wgpu::TextureView {
        &self.input
    }

    /// The result, [`SCALE`] times the size, opaque, 0 to 1.
    pub fn output(&self) -> &wgpu::TextureView {
        self.detail.result()
    }

    /// What the network makes of the input, before the detail filter. Not clamped.
    #[cfg(test)]
    pub(super) fn enlarged(&self) -> &wgpu::TextureView {
        &self.enlarged
    }

    /// The longest submission so far.
    pub fn longest_submission(&self) -> Duration {
        self.longest
    }

    /// The next picture does not follow the last one.
    pub fn restart(&mut self) {
        self.detail.restart();
    }

    /// Enlarges [`Self::input`], the next picture of the video, into [`Self::output`] and waits for it.
    /// `cancel` is looked at between submissions; [`Self::restart`] after a cancelled run.
    pub fn run(&mut self, cancel: &AtomicBool) -> Result<(), UpscaleError> {
        for row in self.rows.clone() {
            for column in &self.columns.clone() {
                self.run_tile(column, &row, cancel)?;
            }
        }
        for step in self.detail.steps() {
            self.submit(None, cancel, |this, encoder| {
                let input = this.input.texture();
                this.detail.encode(&this.gpu.queue, encoder, input, step);
            })?;
        }
        while !self.running.is_empty() {
            self.wait_for_one()?;
        }
        self.detail.advance();
        Ok(())
    }

    fn run_tile(
        &mut self,
        column: &Span,
        row: &Span,
        cancel: &AtomicBool,
    ) -> Result<(), UpscaleError> {
        let mut params = Params {
            origin: [column.origin, row.origin],
            size: [column.size, row.size],
            keep_from: [column.keep.start, row.keep.start],
            keep_to: [column.keep.end, row.keep.end],
            stride: self.stride,
            inputs: 0,
            weights: 0,
            first_row: 0,
        };
        for index in 0..self.layers.len() {
            let layer = self.layers[index];
            params.inputs = layer.inputs;
            params.weights = layer.offset;
            let per_row = f64::from(column.size)
                * f64::from(layer.inputs * 4 * 9)
                * f64::from(layer.blocks * BLOCK as u32);
            let mut first = 0;
            while first < row.size {
                let rows = ((self.work / per_row) as u32 / GROUP * GROUP).max(GROUP);
                let rows = rows.min(row.size - first);
                params.first_row = first;
                let start = index == 0 && first == 0;
                let work = f64::from(rows) * per_row;
                self.submit((!start).then_some(work), cancel, |this, encoder| {
                    this.set(&params);
                    if start {
                        // The border of another tile lies elsewhere.
                        for buffer in &this.values {
                            encoder.clear_buffer(buffer, 0, None);
                        }
                        let groups = [column.size, row.size].map(|v| v.div_ceil(GROUP));
                        dispatch(
                            encoder,
                            &this.load,
                            &this.bindings[1],
                            [groups[0], groups[1], 1],
                        );
                    }
                    dispatch(
                        encoder,
                        &this.conv,
                        &this.bindings[index % 2],
                        [
                            column.size.div_ceil(CONV_GROUP),
                            rows.div_ceil(GROUP),
                            layer.blocks,
                        ],
                    );
                })?;
                first += rows;
            }
        }
        let from = self.layers.len() % 2;
        self.submit(None, cancel, |this, encoder| {
            this.set(&params);
            let size = [column.keep.len() as u32, row.keep.len() as u32].map(|v| v.div_ceil(GROUP));
            dispatch(
                encoder,
                &this.store,
                &this.bindings[from],
                [size[0], size[1], 1],
            );
        })?;
        Ok(())
    }

    /// The parameters of the submission that is being recorded: written before it runs and after the
    /// earlier ones have.
    fn set(&self, params: &Params) {
        self.gpu
            .queue
            .write_buffer(&self.params, 0, bytemuck::bytes_of(params));
    }

    /// Submits what `record` records, once the GPU has fewer than [`IN_FLIGHT`]. `work` is how many
    /// multiplications it holds, to learn how many fit into [`SUBMISSION`].
    fn submit(
        &mut self,
        work: Option<f64>,
        cancel: &AtomicBool,
        record: impl FnOnce(&Self, &mut wgpu::CommandEncoder),
    ) -> Result<(), UpscaleError> {
        while self.running.len() >= IN_FLIGHT {
            self.wait_for_one()?;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(UpscaleError::Cancelled);
        }
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("upscale"),
            });
        record(self, &mut encoder);
        let submission = self.gpu.queue.submit([encoder.finish()]);
        if self.running.is_empty() {
            self.since = Some(Instant::now());
        }
        self.running.push_back((submission, work));
        Ok(())
    }

    /// Waits for the oldest submission.
    fn wait_for_one(&mut self) -> Result<(), UpscaleError> {
        let Some((submission, work)) = self.running.pop_front() else {
            return Ok(());
        };
        let asked = Instant::now();
        self.gpu
            .device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: None,
            })
            .map_err(|err| UpscaleError::Gpu(err.to_string()))?;
        let now = Instant::now();
        let ended_now = now - asked > Duration::from_micros(200);
        let most = self.work * 2.0;
        match self.since.filter(|_| ended_now) {
            Some(since) => {
                let took = now - since;
                self.longest = self.longest.max(took);
                if let Some(work) = work {
                    let possible = work * SUBMISSION.as_secs_f64() / took.as_secs_f64();
                    // Up carefully, down at once.
                    self.work = possible.clamp(1e7, most);
                }
            }
            // Full and yet too short to be waited for: the GPU may have had nothing to do.
            None if !ended_now && work.is_some_and(|w| 2.0 * w > self.work) => self.work = most,
            None => {}
        }
        self.since = ended_now.then_some(now);
        self.check()
    }

    /// The error the device has reported, if any.
    fn check(&self) -> Result<(), UpscaleError> {
        match self.failure.get() {
            Some(err) => Err(UpscaleError::Gpu(err.clone())),
            None => Ok(()),
        }
    }
}

pub(super) fn dispatch(
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::ComputePipeline,
    bindings: &wgpu::BindGroup,
    [x, y, z]: [u32; 3],
) {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bindings, &[]);
    pass.dispatch_workgroups(x, y, z);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_keep_every_pixel_once_and_see_enough_around_it() {
        for (length, tile, overlap) in [
            (1, 512, 18),
            (512, 512, 18),
            (513, 512, 18),
            (640, 512, 18),
            (1920, 512, 18),
            (97, 40, 6),
        ] {
            let spans = spans(length, tile, overlap);
            let mut next = 0;
            for span in &spans {
                assert!(span.size <= tile, "{length}: {span:?}");
                assert_eq!(span.origin + span.keep.start, next);
                next = span.origin + span.keep.end;
                assert!(span.origin == 0 || span.keep.start == overlap);
                assert!(span.origin + span.size == length || span.size - span.keep.end == overlap);
            }
            assert_eq!(next, length);
        }
        assert_eq!(spans(640, 512, 18).len(), 2);
        assert_eq!(spans(1280, 512, 18).len(), 3);
    }
}
