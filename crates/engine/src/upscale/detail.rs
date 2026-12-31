//! The detail filter after the network, on the GPU (design `video-upscaling.md` §4.4): keeps what the
//! network adds from flickering and from changing the brightness. `reference::Detail` says what it computes.

use bytemuck::{Pod, Zeroable};

use super::SCALE;
use super::gpu::dispatch;
use crate::render::{CANVAS_FORMAT, GpuContext};

const SHADER: &str = include_str!("../render/shaders/upscale_detail.wgsl");
/// Side of a cell in input pixels (`CELL` in the shader).
pub(super) const CELL: u32 = 16;
/// Pixels of a result one submission works on, so that it stays short.
const BAND: u32 = 1 << 20;
const GROUP: u32 = 8;

/// The shader's `Params`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Params {
    size: [u32; 2],
    cells: [u32; 2],
    first_row: u32,
    follows: u32,
    pad: [u32; 2],
}

/// One submission's work.
#[derive(Debug, Clone, Copy)]
pub(super) enum Step {
    /// Everything that is needed of the whole picture.
    Measure,
    /// The result from this row on, [`DetailFilter::band`] rows.
    Settle(u32),
}

#[derive(Debug)]
pub(super) struct DetailFilter {
    params: wgpu::Buffer,
    /// Reading one history and writing the other.
    bindings: [wgpu::BindGroup; 2],
    change: wgpu::ComputePipeline,
    measure: wgpu::ComputePipeline,
    cut: wgpu::ComputePipeline,
    settle: wgpu::ComputePipeline,
    previous: wgpu::Texture,
    result: wgpu::TextureView,
    size: (u32, u32),
    /// Frames since the start.
    frame: usize,
}

impl DetailFilter {
    pub fn new(
        gpu: &GpuContext,
        input: &wgpu::TextureView,
        enlarged: &wgpu::TextureView,
        size: (u32, u32),
    ) -> Self {
        let device = &gpu.device;
        let texture = |label, scale, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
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
        };
        let view = |texture: &wgpu::Texture| texture.create_view(&Default::default());
        let storage = wgpu::TextureUsages::STORAGE_BINDING;
        let previous = texture("upscale.previous", 1, wgpu::TextureUsages::COPY_DST);
        let histories = [0, 1].map(|_| view(&texture("upscale.history", SCALE, storage)));
        let result = view(&texture(
            "upscale.result",
            SCALE,
            storage | wgpu::TextureUsages::COPY_SRC,
        ));
        let buffer = |label, size: u32, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: u64::from(size),
                usage,
                mapped_at_creation: false,
            })
        };
        let params = buffer(
            "upscale.detail",
            std::mem::size_of::<Params>() as u32,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let cells = buffer(
            "upscale.cells",
            (size.0.div_ceil(CELL) * size.1.div_ceil(CELL) + 1) * 16,
            wgpu::BufferUsages::STORAGE,
        );
        let changes = buffer(
            "upscale.changes",
            (size.0 * size.1 * 4).max(16),
            wgpu::BufferUsages::STORAGE,
        );

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let block = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let read = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let write = wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: CANVAS_FORMAT,
            view_dimension: wgpu::TextureViewDimension::D2,
        };
        let shared = block(wgpu::BufferBindingType::Storage { read_only: false });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("upscale.detail"),
            entries: &[
                entry(0, block(wgpu::BufferBindingType::Uniform)),
                entry(1, read),
                entry(2, read),
                entry(3, read),
                entry(4, read),
                entry(5, write),
                entry(6, write),
                entry(7, shared),
                entry(8, shared),
            ],
        });
        let bindings = [0, 1].map(|from| {
            let previous = view(&previous);
            let texture = wgpu::BindingResource::TextureView;
            let resources = [
                params.as_entire_binding(),
                texture(input),
                texture(&previous),
                texture(enlarged),
                texture(&histories[from]),
                texture(&histories[1 - from]),
                texture(&result),
                cells.as_entire_binding(),
                changes.as_entire_binding(),
            ];
            let entries: Vec<_> = (0..)
                .zip(resources)
                .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("upscale.detail"),
                layout: &layout,
                entries: &entries,
            })
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("upscale_detail"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("upscale.detail"),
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
        Self {
            change: pipeline("change"),
            measure: pipeline("measure"),
            cut: pipeline("cut"),
            settle: pipeline("settle"),
            params,
            bindings,
            previous,
            result,
            size,
            frame: 0,
        }
    }

    pub fn result(&self) -> &wgpu::TextureView {
        &self.result
    }

    /// Forgets the earlier frames.
    pub fn restart(&mut self) {
        self.frame = 0;
    }

    fn band(&self) -> u32 {
        (BAND / (self.size.0 * SCALE) / GROUP * GROUP).max(GROUP)
    }

    /// What to submit for a frame, in this order.
    pub fn steps(&self) -> Vec<Step> {
        let rows = (0..self.size.1 * SCALE).step_by(self.band() as usize);
        std::iter::once(Step::Measure)
            .chain(rows.map(Step::Settle))
            .collect()
    }

    /// Writes the step's parameters and records it.
    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        step: Step,
    ) {
        let (width, height) = self.size;
        let cells = [width, height].map(|v| v.div_ceil(CELL));
        let first_row = match step {
            Step::Measure => 0,
            Step::Settle(row) => row,
        };
        let params = Params {
            size: [width, height],
            cells,
            first_row,
            follows: u32::from(self.frame > 0),
            pad: [0; 2],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        let bindings = &self.bindings[self.frame % 2];
        match step {
            Step::Measure => {
                let groups = [width.div_ceil(GROUP), height.div_ceil(GROUP), 1];
                dispatch(encoder, &self.change, bindings, groups);
                let groups = [cells[0].div_ceil(4), cells[1].div_ceil(4), 1];
                dispatch(encoder, &self.measure, bindings, groups);
                dispatch(encoder, &self.cut, bindings, [1, 1, 1]);
            }
            Step::Settle(row) => {
                let rows = self.band().min(height * SCALE - row);
                let groups = [(width * SCALE).div_ceil(GROUP), rows.div_ceil(GROUP), 1];
                dispatch(encoder, &self.settle, bindings, groups);
                if row + rows == height * SCALE {
                    encoder.copy_texture_to_texture(
                        input.as_image_copy(),
                        self.previous.as_image_copy(),
                        input.size(),
                    );
                }
            }
        }
    }

    /// The frame is done.
    pub fn advance(&mut self) {
        self.frame += 1;
    }
}
