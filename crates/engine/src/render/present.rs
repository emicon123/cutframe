//! The output pass of the canvas (render-graph.md §4.2 step 4, §8): a bilinear scale of the
//! `Rgba16Float` canvas into an 8-bit target with a black letterbox. The preview presents into
//! its `Bgra8Unorm` surface with it, and the offline output pass converts the canvas 1:1 into
//! `Rgba8Unorm` R'G'B' with it (`OfflineRenderer`). Engine overlays (task 0360) are drawn after
//! it, in the preview only. The canvas is dithered to the target's 8 bits (ADR-0014). The preview's zoom and pan (`super::view`) only change the rectangle
//! the canvas is drawn into.

use bytemuck::{Pod, Zeroable};

const SHADER: &str = concat!(
    include_str!("shaders/dither.wgsl"),
    include_str!("shaders/present.wgsl")
);

/// The shader's `Params`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    rect: [f32; 4],
    /// The largest code value of the target in `x`.
    levels: [f32; 4],
}

/// The pipeline for one target format. The uniform buffer is written with
/// `Queue::write_buffer`, so submit each encoder before encoding the next output with the same
/// pass.
#[derive(Debug)]
pub(crate) struct PresentPass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    /// The largest code value of the target format: the step of the dither.
    levels: f32,
    /// The bind group of the last canvas view, rebuilt when the canvas changes.
    bound: Option<(wgpu::TextureView, wgpu::BindGroup)>,
}

impl PresentPass {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("present"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("present.layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<Uniforms>() as u64
                        ),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("present.pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("present.pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("present.sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("present.uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            sampler,
            uniforms,
            levels: match format {
                wgpu::TextureFormat::Rgb10a2Unorm => 1023.0,
                _ => 255.0,
            },
            bound: None,
        }
    }

    /// Records the scale of `canvas` (`canvas_size` pixels) into `target` (`target_size`
    /// pixels, this pass's format): fitted and centred, black around it.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::TextureView,
        canvas_size: (u32, u32),
        target: &wgpu::TextureView,
        target_size: (u32, u32),
    ) {
        let rect = letterbox(canvas_size, target_size);
        self.encode_rect(device, queue, encoder, canvas, target, rect);
    }

    /// Records the scale of `canvas` into the rectangle `rect` (x, y, width, height in `target`
    /// pixels, see `super::view::present_rect`), black around it.
    pub fn encode_rect(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::TextureView,
        target: &wgpu::TextureView,
        rect: [f32; 4],
    ) {
        let uniforms = Uniforms {
            rect,
            levels: [self.levels, 0.0, 0.0, 0.0],
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
        if self.bound.as_ref().is_none_or(|(view, _)| view != canvas) {
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("present.bind_group"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniforms.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(canvas),
                    },
                ],
            });
            self.bound = Some((canvas.clone(), bind_group));
        }
        let Some((_, bind_group)) = &self.bound else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("present.pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The rectangle (x, y, width, height in target pixels) of a `canvas`-shaped picture fitted
/// into `target` and centred, on whole pixels so the letterbox edges are sharp.
pub(crate) fn letterbox(canvas: (u32, u32), target: (u32, u32)) -> [f32; 4] {
    let (cw, ch) = (u64::from(canvas.0.max(1)), u64::from(canvas.1.max(1)));
    let (tw, th) = (u64::from(target.0.max(1)), u64::from(target.1.max(1)));
    // The tighter axis fills the target; integer arithmetic keeps it exact for equal aspects.
    let (w, h) = if tw * ch <= th * cw {
        (tw, (tw * ch).div_ceil(cw).min(th))
    } else {
        ((th * cw).div_ceil(ch).min(tw), th)
    };
    let (x, y) = ((tw - w) / 2, (th - h) / 2);
    [x as f32, y as f32, w as f32, h as f32]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::dither_offset;
    use crate::render::GpuContext;
    use crate::render::compositor::create_canvas;
    use crate::render::offscreen::{OUTPUT_FORMAT, Readback};

    #[test]
    fn letterbox_fits_and_centres_on_whole_pixels() {
        assert_eq!(
            letterbox((1920, 1080), (1280, 720)),
            [0.0, 0.0, 1280.0, 720.0]
        );
        assert_eq!(
            letterbox((1920, 1080), (1280, 1000)),
            [0.0, 140.0, 1280.0, 720.0]
        );
        assert_eq!(
            letterbox((1080, 1920), (1280, 720)),
            [437.0, 0.0, 405.0, 720.0]
        );
        assert_eq!(letterbox((64, 36), (64, 36)), [0.0, 0.0, 64.0, 36.0]);
        assert_eq!(letterbox((1920, 1080), (0, 0)), [0.0, 0.0, 1.0, 1.0]);
    }

    /// The shader's dither is `color::dither_offset`: a flat canvas of a value between two codes
    /// gives the same 8 x 8 pattern on the GPU, equal in R, G and B.
    #[test]
    fn a_flat_canvas_is_dithered_like_the_reference() {
        let gpu = GpuContext::for_tests().expect("the test GPU (WARP on Windows, Metal on macOS)");
        let size = (16, 16);
        let (_texture, canvas) = create_canvas(&gpu.device, size);
        let mut pass = PresentPass::new(&gpu.device, OUTPUT_FORMAT);
        let mut readback = Readback::new(&gpu.device, size);
        for code in [100.0f32, 100.3, 100.45, 100.8, 230.6] {
            // The value an Rgba16Float texel holds: 11 significant bits.
            let value = code / 255.0;
            let ulp = 2f32.powi(value.log2().floor() as i32 - 10);
            let stored = (value / ulp).round() * ulp;
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            let v = f64::from(stored);
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present.test"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &canvas,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: v,
                            g: v,
                            b: v,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.encode(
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
            let got = readback.read(&gpu, submission).expect("read-back").to_vec();
            let expected: Vec<u8> = (0..256u32)
                .flat_map(|i| {
                    let c = (stored * 255.0 + 0.5 + dither_offset(i % 16, i / 16)).floor() as u8;
                    [c, c, c, 255]
                })
                .collect();
            assert_eq!(got, expected, "{code}");
        }
    }
}
