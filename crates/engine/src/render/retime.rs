//! The pictures of the frame effects (design `docs/design/retime-image-processing.md` §5): from the
//! converted source frames around a sample time, [`Retimer::run`] makes the picture a layer with
//! [`FrameWork`] shows. In this order: noise reduction of the frames that are used, a picture in
//! between (or an average), motion blur.
//!
//! The motion between two frames is found on a grid of at most [`GRID_SIDE`] texels: a full search
//! on the coarsest level of a luma pyramid, then per level the best guess of the level above,
//! Lucas-Kanade steps and a median. Motions, pyramids and cleaned frames are kept for the next
//! composites, since a slow clip shows several pictures between the same two frames.

use app_core::{FrameMix, FrameWork, Time};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use super::compositor::{CANVAS_FORMAT, CacheKey};

const SHADER: &str = include_str!("shaders/retime.wgsl");

/// Longest side of the motion grid.
const GRID_SIDE: u32 = 512;
/// The pyramid ends at the level whose longer side is at most this.
const COARSEST_SIDE: u32 = 36;
/// The pyramid ends before the shorter side gets below this.
const SMALLEST_SIDE: u32 = 8;
/// Frames further apart are held: a still screen recording has seconds between two frames.
const MAX_GAP: Time = Time(app_core::FLICKS_PER_SECOND / 4);
/// A picture this close to a source frame (as a part of the gap) is that frame.
const SNAP: f32 = 0.02;
/// The longest motion blur, as a fraction of the picture's width.
const MAX_BLUR: f32 = 0.12;
/// Texels of the motion grid per tile of the motion blur; at least [`MAX_BLUR`] of it, so what
/// reaches a place is in a tile next to it.
const TILE: u32 = 32;
/// Composites after which a kept motion or pyramid that is not used is dropped.
const MOTION_AGE: u64 = 8;
/// The same for cleaned frames, which are as large as the picture.
const CLEAN_AGE: u64 = 2;
/// Spare textures kept for reuse.
const SPARE_TEXTURES: usize = 24;

const GRID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Textures a pass can read.
const INPUTS: usize = 8;

/// A converted source frame.
#[derive(Debug, Clone)]
pub(super) struct Picture {
    pub key: CacheKey,
    pub view: wgpu::TextureView,
}

impl Picture {
    fn pts(&self) -> Time {
        self.key.frame.pts.unwrap_or(Time::ZERO)
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, Pod, Zeroable)]
struct Params {
    target_size: [f32; 4],
    grid: [f32; 4],
    a: [f32; 4],
    b: [f32; 4],
}

/// A texture of the pool.
#[derive(Debug, Clone)]
struct Tex {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl Tex {
    fn size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    Luma,
    Half,
    Grad,
    Search,
    Match,
    Refine,
    Smooth,
    Trust,
    Between,
    Mean,
    Velocity,
    Tile,
    Around,
    Blur,
    Guide,
    Denoise,
}

impl Pass {
    const ALL: [(Pass, &str); 16] = [
        (Pass::Luma, "fs_luma"),
        (Pass::Half, "fs_half"),
        (Pass::Grad, "fs_grad"),
        (Pass::Search, "fs_search"),
        (Pass::Match, "fs_match"),
        (Pass::Refine, "fs_refine"),
        (Pass::Smooth, "fs_smooth"),
        (Pass::Trust, "fs_trust"),
        (Pass::Between, "fs_between"),
        (Pass::Mean, "fs_mean"),
        (Pass::Velocity, "fs_velocity"),
        (Pass::Tile, "fs_tile"),
        (Pass::Around, "fs_around"),
        (Pass::Blur, "fs_blur"),
        (Pass::Guide, "fs_guide"),
        (Pass::Denoise, "fs_denoise"),
    ];
}

/// The pipelines, shared by the compositors of one device.
#[derive(Debug, Clone)]
struct Pipelines {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    blank: wgpu::TextureView,
    /// In the order of [`Pass::ALL`].
    pipelines: Vec<wgpu::RenderPipeline>,
}

impl Pipelines {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("retime"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let mut entries = vec![
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Params>() as u64),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ];
        entries.extend(
            (2..)
                .take(INPUTS)
                .map(|binding| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                }),
        );
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("retime.layout"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("retime.pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipelines = Pass::ALL
            .iter()
            .map(|&(_, entry)| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some(entry),
                        compilation_options: Default::default(),
                        targets: &[Some(CANVAS_FORMAT.into())],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            })
            .collect();
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("retime.sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let blank = texture(device, (1, 1)).view;
        Self {
            layout,
            sampler,
            blank,
            pipelines,
        }
    }
}

fn texture(device: &wgpu::Device, size: (u32, u32)) -> Tex {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("retime"),
        size: wgpu::Extent3d {
            width: size.0.max(1),
            height: size.1.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: GRID_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Tex { texture, view }
}

/// Something kept for later composites.
#[derive(Debug)]
struct Kept<K, T> {
    key: K,
    value: T,
    last_used: u64,
}

type CleanKey = ([Option<CacheKey>; 3], u32);

/// The motion between two frames.
#[derive(Debug, Clone)]
struct Motion {
    flow: Tex,
    /// One texel: the part of the picture whose motion was not found.
    trust: Tex,
}

/// Makes the pictures of the frame effects (module docs). Costs nothing until it is first used.
#[derive(Debug, Default)]
pub(super) struct Retimer {
    pipelines: Option<Pipelines>,
    /// Grid textures of the slopes of a frame's luma, finest level first.
    pyramids: Vec<Kept<CacheKey, Vec<Tex>>>,
    motions: Vec<Kept<[CacheKey; 2], Motion>>,
    /// Cleaned frames, by the frame, those it was compared with, and the strength.
    cleaned: Vec<Kept<CleanKey, Tex>>,
    /// Textures free for the next pass.
    spare: Vec<Tex>,
    /// Results of this composite, free at the next one.
    lent: Vec<Tex>,
    /// The number of the composite.
    now: u64,
}

/// What the passes record into.
struct Recorder<'a> {
    device: &'a wgpu::Device,
    encoder: &'a mut wgpu::CommandEncoder,
}

impl Retimer {
    /// A retimer with the same pipelines and nothing kept.
    pub fn share(&self) -> Self {
        Self {
            pipelines: self.pipelines.clone(),
            ..Self::default()
        }
    }

    /// Starts composite `now`: the results of the last one are free again, and what was not used
    /// lately goes.
    pub fn begin(&mut self, now: u64) {
        self.now = now;
        self.spare.append(&mut self.lent);
        let fresh = |used: u64, age: u64| now.saturating_sub(used) <= age;
        let spare = &mut self.spare;
        for old in self
            .pyramids
            .extract_if(.., |kept| !fresh(kept.last_used, MOTION_AGE))
        {
            spare.extend(old.value);
        }
        for old in self
            .motions
            .extract_if(.., |kept| !fresh(kept.last_used, MOTION_AGE))
        {
            spare.extend([old.value.flow, old.value.trust]);
        }
        for old in self
            .cleaned
            .extract_if(.., |kept| !fresh(kept.last_used, CLEAN_AGE))
        {
            spare.push(old.value);
        }
        if spare.len() > SPARE_TEXTURES {
            spare.drain(..spare.len() - SPARE_TEXTURES);
        }
    }

    /// Frees everything that the last composite did not make.
    pub fn trim(&mut self) {
        let now = self.now;
        self.pyramids.retain(|kept| kept.last_used == now);
        self.motions.retain(|kept| kept.last_used == now);
        self.cleaned.retain(|kept| kept.last_used == now);
        self.spare.clear();
    }

    /// The picture `work` asks for at media time `time`, made of `frames` (in time order, the one
    /// shown at `time` at index `main`), as large as that frame. `None`: that frame as it is.
    /// Valid until the next [`Self::begin`].
    pub fn run(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        frames: &[Picture],
        main: usize,
        time: Time,
        work: &FrameWork,
    ) -> Option<(wgpu::TextureView, (u32, u32))> {
        let shown = frames.get(main)?;
        let size = shown.key.size;
        let r = &mut Recorder { device, encoder };
        let next = frames
            .get(main + 1)
            .filter(|next| gap(shown, next).is_some());
        let phase = next
            .and_then(|next| gap(shown, next))
            .map_or(0.0, |gap| (time - shown.pts()).flicks() as f32 / gap)
            .clamp(0.0, 1.0);

        // What is shown before motion blur; `None` is the frame itself.
        let mut picture: Option<wgpu::TextureView> = None;
        // Where motion blur looks the motion up: two frames, and the place between them.
        let mut around = next.map(|next| (shown, next, 0.0));
        match work.mix {
            FrameMix::Average { window } => {
                let shares = shares(frames, time, window);
                if shares.iter().filter(|&&share| share > 0.0).count() > 1 {
                    let views: Vec<_> = frames.iter().map(|f| &f.view).collect();
                    picture = Some(self.mean(r, &views, &shares, size));
                }
            }
            FrameMix::Blend | FrameMix::Flow if next.is_some() && phase > SNAP => {
                let next = next?;
                if phase >= 1.0 - SNAP {
                    picture = Some(self.clean(r, frames, main + 1, work.denoise, size));
                    around = around.map(|(a, b, _)| (a, b, 1.0));
                } else {
                    let a = self.clean(r, frames, main, work.denoise, size);
                    let b = self.clean(r, frames, main + 1, work.denoise, size);
                    picture = Some(if work.mix == FrameMix::Flow {
                        around = around.map(|(a, b, _)| (a, b, phase));
                        self.between(r, (shown, &a), (next, &b), phase, size)
                    } else {
                        self.mean(r, &[&a, &b], &[1.0 - phase, phase], size)
                    });
                }
            }
            FrameMix::Hold | FrameMix::Blend | FrameMix::Flow => {
                if work.denoise > 0.0 {
                    picture = Some(self.clean(r, frames, main, work.denoise, size));
                }
            }
        }
        if work.exposure > Time::ZERO {
            // The last frame moves on like the one before it.
            let around = around.or_else(|| {
                let before = frames.get(main.checked_sub(1)?)?;
                Some((before, shown, 1.0))
            });
            if let Some((a, b, phase)) = around
                && let Some(gap) = gap(a, b)
            {
                let exposure = work.exposure.flicks() as f32 / gap;
                let input = picture.as_ref().unwrap_or(&shown.view).clone();
                picture = Some(self.blur(r, &input, (a, b), phase, exposure, size));
            }
        }
        picture.map(|view| (view, size))
    }

    /// Records `pass` over `inputs` into a texture of `size`.
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        r: &mut Recorder,
        pass: Pass,
        inputs: &[&wgpu::TextureView],
        size: (u32, u32),
        grid: (u32, u32),
        a: [f32; 4],
        b: [f32; 4],
    ) -> Tex {
        let size = (size.0.max(1), size.1.max(1));
        let target = match self.spare.iter().rposition(|tex| tex.size() == size) {
            Some(index) => self.spare.swap_remove(index),
            None => texture(r.device, size),
        };
        let pipelines = self
            .pipelines
            .get_or_insert_with(|| Pipelines::new(r.device));
        let (w, h) = (size.0 as f32, size.1 as f32);
        let params = Params {
            target_size: [w, h, 1.0 / w, 1.0 / h],
            grid: [1.0 / grid.0 as f32, 1.0 / grid.1 as f32, 0.0, 0.0],
            a,
            b,
        };
        let buffer = r
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("retime.params"),
                contents: bytemuck::bytes_of(&params),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&pipelines.sampler),
            },
        ];
        let views = inputs
            .iter()
            .copied()
            .chain(std::iter::repeat(&pipelines.blank));
        entries.extend(
            (2..)
                .zip(views.take(INPUTS))
                .map(|(binding, view)| wgpu::BindGroupEntry {
                    binding,
                    resource: wgpu::BindingResource::TextureView(view),
                }),
        );
        let group = r.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("retime.bind_group"),
            layout: &pipelines.layout,
            entries: &entries,
        });
        let mut recorded = r.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(Pass::ALL[pass as usize].1),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        recorded.set_pipeline(&pipelines.pipelines[pass as usize]);
        recorded.set_bind_group(0, &group, &[]);
        recorded.draw(0..3, 0..1);
        drop(recorded);
        target
    }

    /// Keeps a result until the next composite.
    fn lend(&mut self, tex: Tex) -> wgpu::TextureView {
        let view = tex.view.clone();
        self.lent.push(tex);
        view
    }

    /// The pyramid of `frame` (its views).
    fn pyramid(&mut self, r: &mut Recorder, frame: &Picture) -> Vec<wgpu::TextureView> {
        let views = |levels: &[Tex]| levels.iter().map(|tex| tex.view.clone()).collect();
        if let Some(kept) = self.pyramids.iter_mut().find(|k| k.key == frame.key) {
            kept.last_used = self.now;
            return views(&kept.value);
        }
        let mut levels = Vec::new();
        let mut below: Option<Tex> = None;
        for size in grid_levels(frame.key.size) {
            let luma = match &below {
                None => self.draw(
                    r,
                    Pass::Luma,
                    &[&frame.view],
                    size,
                    size,
                    [0.0; 4],
                    [0.0; 4],
                ),
                Some(below) => {
                    let below = below.view.clone();
                    self.draw(r, Pass::Half, &[&below], size, size, [0.0; 4], [0.0; 4])
                }
            };
            levels.push(self.draw(r, Pass::Grad, &[&luma.view], size, size, [0.0; 4], [0.0; 4]));
            self.spare.extend(below.replace(luma));
        }
        self.spare.extend(below);
        let made = views(&levels);
        self.pyramids.push(Kept {
            key: frame.key,
            value: levels,
            last_used: self.now,
        });
        made
    }

    /// The motion between frames `a` and `b`.
    fn motion(&mut self, r: &mut Recorder, a: &Picture, b: &Picture) -> Motion {
        let key = [a.key, b.key];
        if let Some(kept) = self.motions.iter_mut().find(|k| k.key == key) {
            kept.last_used = self.now;
            return kept.value.clone();
        }
        let (from, to) = (self.pyramid(r, a), self.pyramid(r, b));
        let sizes = grid_levels(a.key.size);
        let mut flow: Option<Tex> = None;
        for (level, &size) in sizes.iter().enumerate().rev() {
            let pair = [&from[level], &to[level]];
            let steps: &[(Pass, f32)] = &[
                (Pass::Smooth, 1.0),
                (Pass::Refine, REGULAR),
                (Pass::Refine, REGULAR),
                (Pass::Smooth, 2.0),
                (Pass::Smooth, 1.0),
            ];
            let mut now = match flow.take() {
                None => self.draw(r, Pass::Search, &pair, size, size, [0.0; 4], [0.0; 4]),
                Some(coarse) => {
                    let inputs = [pair[0], pair[1], &coarse.view];
                    let made = self.draw(r, Pass::Match, &inputs, size, size, [0.0; 4], [0.0; 4]);
                    self.spare.push(coarse);
                    made
                }
            };
            for &(pass, number) in steps {
                let inputs = [pair[0], pair[1], &now.view];
                let made = self.draw(
                    r,
                    pass,
                    &inputs,
                    size,
                    size,
                    [number, 0.0, 0.0, 0.0],
                    [0.0; 4],
                );
                self.spare.push(std::mem::replace(&mut now, made));
            }
            flow = Some(now);
        }
        let flow = flow.expect("a pyramid has a level");
        let inputs = [&from[0], &to[0], &flow.view];
        let trust = self.draw(
            r,
            Pass::Trust,
            &inputs,
            (1, 1),
            sizes[0],
            [0.0; 4],
            [0.0; 4],
        );
        let motion = Motion { flow, trust };
        self.motions.push(Kept {
            key,
            value: motion.clone(),
            last_used: self.now,
        });
        motion
    }

    /// The picture at `phase` between `a` and `b`, each a frame and what to show of it.
    fn between(
        &mut self,
        r: &mut Recorder,
        a: (&Picture, &wgpu::TextureView),
        b: (&Picture, &wgpu::TextureView),
        phase: f32,
        size: (u32, u32),
    ) -> wgpu::TextureView {
        let motion = self.motion(r, a.0, b.0);
        let (from, to) = (self.pyramid(r, a.0), self.pyramid(r, b.0));
        let inputs = [
            a.1,
            b.1,
            &from[0],
            &to[0],
            &motion.flow.view,
            &motion.trust.view,
        ];
        let grid = grid_levels(a.0.key.size)[0];
        let made = self.draw(
            r,
            Pass::Between,
            &inputs,
            size,
            grid,
            [phase, 0.0, 0.0, 0.0],
            [0.0; 4],
        );
        self.lend(made)
    }

    /// The weighted mean of `views`.
    fn mean(
        &mut self,
        r: &mut Recorder,
        views: &[&wgpu::TextureView],
        shares: &[f32],
        size: (u32, u32),
    ) -> wgpu::TextureView {
        let share = |index: usize| shares.get(index).copied().unwrap_or(0.0);
        let a = [share(0), share(1), share(2), share(3)];
        let made = self.draw(
            r,
            Pass::Mean,
            views,
            size,
            size,
            a,
            [share(4), 0.0, 0.0, 0.0],
        );
        self.lend(made)
    }

    /// Frame `index` of `frames` with less noise; with `strength` 0 the frame.
    fn clean(
        &mut self,
        r: &mut Recorder,
        frames: &[Picture],
        index: usize,
        strength: f32,
        size: (u32, u32),
    ) -> wgpu::TextureView {
        let frame = &frames[index];
        if strength <= 0.0 {
            return frame.view.clone();
        }
        let before = index
            .checked_sub(1)
            .map(|before| &frames[before])
            .filter(|before| gap(before, frame).is_some());
        let after = frames
            .get(index + 1)
            .filter(|after| gap(frame, after).is_some());
        let key = (
            [Some(frame), before, after].map(|frame| frame.map(|frame| frame.key)),
            strength.to_bits(),
        );
        if let Some(kept) = self.cleaned.iter_mut().find(|k| k.key == key) {
            kept.last_used = self.now;
            return kept.value.view.clone();
        }
        let blank = self
            .pipelines
            .get_or_insert_with(|| Pipelines::new(r.device))
            .blank
            .clone();
        let guides = [Some(frame), before, after].map(|frame| {
            let frame = frame?;
            let guide = self.draw(
                r,
                Pass::Guide,
                &[&frame.view],
                frame.key.size,
                size,
                [0.0; 4],
                [0.0; 4],
            );
            Some(guide)
        });
        let from_before = before.map(|before| self.motion(r, before, frame).flow.view);
        let to_after = after.map(|after| self.motion(r, frame, after).flow.view);
        let guide = |index: usize| guides[index].as_ref().map_or(&blank, |tex| &tex.view);
        let inputs = [
            &frame.view,
            before.map_or(&blank, |f| &f.view),
            after.map_or(&blank, |f| &f.view),
            guide(0),
            guide(1),
            guide(2),
            from_before.as_ref().unwrap_or(&blank),
            to_after.as_ref().unwrap_or(&blank),
        ];
        let noise = LEAST_NOISE + (MOST_NOISE - LEAST_NOISE) * strength;
        let has = |frame: Option<&Picture>| f32::from(u8::from(frame.is_some()));
        let numbers = [1.0 / (noise * noise), has(before), has(after), 0.0];
        let made = self.draw(
            r,
            Pass::Denoise,
            &inputs,
            frame.key.size,
            size,
            numbers,
            [0.0; 4],
        );
        self.spare.extend(guides.into_iter().flatten());
        let view = made.view.clone();
        self.cleaned.push(Kept {
            key,
            value: made,
            last_used: self.now,
        });
        view
    }

    /// `input`, the picture at `phase` between frames `a` and `b`, blurred along the motion for
    /// `exposure` times the gap between them.
    fn blur(
        &mut self,
        r: &mut Recorder,
        input: &wgpu::TextureView,
        (a, b): (&Picture, &Picture),
        phase: f32,
        exposure: f32,
        size: (u32, u32),
    ) -> wgpu::TextureView {
        let motion = self.motion(r, a, b);
        let (from, to) = (self.pyramid(r, a), self.pyramid(r, b));
        let grid = grid_levels(a.key.size)[0];
        let inputs = [&from[0], &to[0], &motion.flow.view, &motion.trust.view];
        let numbers = [phase, exposure, MAX_BLUR, 0.0];
        let velocity = self.draw(r, Pass::Velocity, &inputs, grid, grid, numbers, [0.0; 4]);
        let tiles = (grid.0.div_ceil(TILE), grid.1.div_ceil(TILE));
        let tile = self.draw(
            r,
            Pass::Tile,
            &[&velocity.view],
            tiles,
            grid,
            [0.0; 4],
            [0.0; 4],
        );
        let around = self.draw(
            r,
            Pass::Around,
            &[&tile.view],
            tiles,
            grid,
            [0.0; 4],
            [0.0; 4],
        );
        let inputs = [input, &velocity.view, &around.view];
        let made = self.draw(r, Pass::Blur, &inputs, size, grid, [0.0; 4], [0.0; 4]);
        self.spare.extend([velocity, tile, around]);
        self.lend(made)
    }
}

/// Keeps the motion of flat places at what the steps before found, instead of following noise.
const REGULAR: f32 = 1e-3;
/// The difference between two places that still counts as noise, at the least and the most noise
/// reduction (0..=1 is black to white, after the soft copy of the frame has removed most).
const LEAST_NOISE: f32 = 0.01;
const MOST_NOISE: f32 = 0.08;

/// The time from `a` to `b` in flicks; `None` when there is none to speak of or it is so long that
/// nothing connects the two.
fn gap(a: &Picture, b: &Picture) -> Option<f32> {
    let gap = b.pts() - a.pts();
    (gap > Time::ZERO && gap <= MAX_GAP).then_some(gap.flicks() as f32)
}

/// The sizes of the pyramid of a picture of `size`, finest first.
fn grid_levels(size: (u32, u32)) -> Vec<(u32, u32)> {
    let long = size.0.max(size.1).max(1);
    let fit = |side: u32| {
        if long <= GRID_SIDE {
            side.max(1)
        } else {
            (side * GRID_SIDE).div_ceil(long).max(1)
        }
    };
    let mut levels = vec![(fit(size.0), fit(size.1))];
    while let Some(&(w, h)) = levels.last()
        && w.max(h) > COARSEST_SIDE
        && w.min(h) >= 2 * SMALLEST_SIDE
    {
        levels.push((w.div_ceil(2), h.div_ceil(2)));
    }
    levels
}

/// How much of the `window` around `time` each of `frames` is shown (sums to 1). A frame shows
/// until the next one; the last as long as the one before it.
fn shares(frames: &[Picture], time: Time, window: Time) -> Vec<f32> {
    let pts: Vec<Time> = frames.iter().map(Picture::pts).collect();
    overlaps(&pts, time, window)
}

fn overlaps(pts: &[Time], time: Time, window: Time) -> Vec<f32> {
    let start = time - Time(window.flicks() / 2);
    let end = start + window;
    let last = pts
        .windows(2)
        .last()
        .map_or(window, |pair| pair[1] - pair[0]);
    let shown = |index: usize| {
        let until = pts
            .get(index + 1)
            .copied()
            .unwrap_or_else(|| pts[index] + last);
        (until.min(end) - pts[index].max(start)).max(Time::ZERO)
    };
    let shown: Vec<f32> = (0..pts.len())
        .map(|index| shown(index).flicks() as f32)
        .collect();
    let total: f32 = shown.iter().sum();
    if total <= 0.0 {
        return vec![0.0; pts.len()];
    }
    shown.iter().map(|share| share / total).collect()
}

#[cfg(test)]
mod tests;
