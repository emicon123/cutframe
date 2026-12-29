//! The mattes of the current composite on the GPU (design `local-cutout.md` §6.1): one `R8Unorm` array
//! texture per layer that needs them, layer 0 the matte of the frame, then the earlier ones.

use std::sync::Arc;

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
