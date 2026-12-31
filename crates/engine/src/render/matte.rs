//! The mattes of the current composite on the GPU (design `local-cutout.md` §6.1): one `R8Unorm` array
//! texture per layer that needs them, layer 0 the matte of the frame, then the earlier ones. And the points
//! of faces ([`FaceTextures`]).

use std::sync::Arc;

use app_core::faces::{FACE_POINTS, FACE_VALUES, MAX_FACES, face_values};

use crate::media::mattes::{Matte, MatteId};

/// Textures not used for this many composites are dropped.
const AGE: u64 = 60;

/// The mattes a layer's effects read.
#[derive(Debug)]
pub(super) struct LayerMattes {
    pub now: Arc<Matte>,
    /// Newest first; `None` where there is none (a cut, or a file that is gone).
    pub earlier: Vec<Option<Arc<Matte>>>,
}

#[derive(Debug)]
struct Entry {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
    /// What each array layer holds; `None` = zeros.
    content: Vec<Option<MatteId>>,
    /// Composite number of the last use.
    used: u64,
}

/// The pool of matte textures of one compositor. Mattes that did not change are not uploaded again.
#[derive(Debug, Default)]
pub(super) struct MatteTextures {
    entries: Vec<Entry>,
}

impl MatteTextures {
    /// The texture with `mattes` for composite `now`. It is written with `Queue::write_texture`, so
    /// the encoder of the composite before must be submitted (the compositor's contract).
    pub fn view(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mattes: &LayerMattes,
        now: u64,
    ) -> wgpu::TextureView {
        let size = mattes.now.size;
        let fits = |matte: &&Arc<Matte>| matte.size == size;
        let earlier = mattes.earlier.iter().map(|m| m.as_ref().filter(fits));
        let layers: Vec<Option<&Arc<Matte>>> =
            [Some(&mattes.now)].into_iter().chain(earlier).collect();
        let wanted = |entry: &Entry| {
            entry.size == size
                && entry.content.len() == layers.len()
                && entry
                    .content
                    .iter()
                    .zip(&layers)
                    .all(|(a, b)| *a == b.map(|m| m.id))
        };
        let free = |entry: &Entry| {
            entry.size == size && entry.content.len() == layers.len() && entry.used != now
        };
        let known = self.entries.iter().position(wanted);
        let index = known.or_else(|| self.entries.iter().position(free));
        let index = index.unwrap_or_else(|| {
            let (texture, view) = array_texture(device, size, layers.len() as u32);
            self.entries.push(Entry {
                texture,
                view,
                size,
                content: vec![None; layers.len()],
                used: now,
            });
            self.entries.len() - 1
        });
        let entry = &mut self.entries[index];
        entry.used = now;
        for (n, (held, matte)) in entry.content.iter_mut().zip(&layers).enumerate() {
            let id = matte.map(|m| m.id);
            if *held == id {
                continue;
            }
            match matte {
                Some(matte) => write_layer(queue, &entry.texture, n as u32, size, &matte.alpha),
                None => {
                    let zeros = vec![0; size.0 as usize * size.1 as usize];
                    write_layer(queue, &entry.texture, n as u32, size, &zeros);
                }
            }
            *held = id;
        }
        entry.view.clone()
    }

    /// Drops the textures that were not used lately.
    pub fn expire(&mut self, now: u64) {
        self.entries
            .retain(|entry| now.saturating_sub(entry.used) <= AGE);
    }

    /// Drops every texture.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// A zeroed `R8Unorm` texture with `layers` array layers, and its view as an array.
pub(super) fn array_texture(
    device: &wgpu::Device,
    size: (u32, u32),
    layers: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fx.matte"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    (texture, view)
}

/// Writes one byte per pixel into array layer `layer`.
pub(super) fn write_layer(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    layer: u32,
    size: (u32, u32),
    alpha: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            origin: wgpu::Origin3d {
                x: 0,
                y: 0,
                z: layer,
            },
            ..texture.as_image_copy()
        },
        alpha,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.0),
            rows_per_image: Some(size.1),
        },
        wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
    );
}

/// The face points of one compositor on the GPU (design `face-retouch.md` §4.2): one `Rg32Float` texture
/// per frame shown, a row per face with its weight, its points and the corners of the box around them.
#[derive(Debug, Default)]
pub(super) struct FaceTextures {
    /// What it shows, its view and the composite of the last use.
    entries: Vec<(MatteId, wgpu::TextureView, u64)>,
}

impl FaceTextures {
    /// The texture of `table` for composite `now`; `None` when it is no table of faces.
    pub fn view(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        table: &Matte,
        now: u64,
    ) -> Option<wgpu::TextureView> {
        if let Some((_, view, used)) = self.entries.iter_mut().find(|(id, ..)| *id == table.id) {
            *used = now;
            return Some(view.clone());
        }
        let view = face_texture(device, queue, &face_values(&table.alpha)?);
        self.entries.push((table.id, view.clone(), now));
        Some(view)
    }

    /// Drops what was not used lately. A face that moves needs another texture every frame, so few are
    /// kept.
    pub fn expire(&mut self, now: u64) {
        const AGE: u64 = 2;
        self.entries
            .retain(|(.., used)| now.saturating_sub(*used) <= AGE);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// The texture of a frame without faces.
pub(super) fn no_faces(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    face_texture(device, queue, &vec![0.0; MAX_FACES * FACE_VALUES])
}

fn face_texture(device: &wgpu::Device, queue: &wgpu::Queue, values: &[f32]) -> wgpu::TextureView {
    /// The weight, the points and two corners.
    const WIDTH: usize = 1 + FACE_POINTS + 2;
    let mut texels: Vec<[f32; 2]> = Vec::with_capacity(WIDTH * MAX_FACES);
    for face in values.as_chunks::<FACE_VALUES>().0 {
        let points = face[1..].as_chunks::<2>().0;
        let corner = |pick: fn(f32, f32) -> f32| {
            let first = points[0];
            points
                .iter()
                .fold(first, |a, b| [pick(a[0], b[0]), pick(a[1], b[1])])
        };
        texels.push([face[0], 0.0]);
        texels.extend(points);
        texels.push(corner(f32::min));
        texels.push(corner(f32::max));
    }
    let size = wgpu::Extent3d {
        width: WIDTH as u32,
        height: MAX_FACES as u32,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fx.faces"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rg32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&texels),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(WIDTH as u32 * 8),
            rows_per_image: None,
        },
        size,
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}
