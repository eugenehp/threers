//! The rect-area light tables and the spot lights' cookies, as the layers of
//! the wgpu renderer's `ltc_tex` (see [`crate::renderer::cookie_layers`]).

use crate::renderer::cookie_layers::{
    cookie_key, ltc_tables, mips, resample, CookieKey, Decoded, LTC_SIZE,
};
use crate::textures::Texture;
use std::sync::Arc;

pub(in crate::renderer) struct LtcCookies {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    /// The cookies `sync` was last given, and the layer each went to.
    keys: Vec<CookieKey>,
    layers: Vec<Option<u32>>,
}

impl LtcCookies {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let (texture, view) = build(device, queue, &Decoded::new(&[]));
        Self {
            texture,
            view,
            keys: Vec::new(),
            layers: Vec::new(),
        }
    }

    /// Put `cookies` (distinct ones, in order) in the layers after the
    /// tables, rebuilding the texture if they differ from last time. Returns
    /// each one's layer, and whether the view changed — which leaves the bind
    /// groups over it stale.
    pub fn sync(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        cookies: &[Arc<Texture>],
    ) -> (&[Option<u32>], bool) {
        let keys: Vec<CookieKey> = cookies.iter().map(cookie_key).collect();
        let changed = keys != self.keys;
        if changed {
            let decoded = Decoded::new(cookies);
            let (texture, view) = build(device, queue, &decoded);
            self.texture = texture;
            self.view = view;
            self.keys = keys;
            self.layers = decoded.layers;
        }
        (&self.layers, changed)
    }
}

fn build(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    d: &Decoded,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("threers RectAreaLight LTC tables + spot cookies"),
        size: wgpu::Extent3d {
            width: d.size,
            height: d.size,
            depth_or_array_layers: d.layer_count(),
        },
        mip_level_count: d.mip_count(),
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let write_level = |layer: u32, level: u32, side: u32, half: &[u16]| {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(half),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(side * 8),
                rows_per_image: Some(side),
            },
            wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 1,
            },
        );
    };
    let write = |layer: u32, side: u32, half: &[u16]| write_level(layer, 0, side, half);
    let tables = ltc_tables();
    let table = (LTC_SIZE * LTC_SIZE * 4) as usize;
    write(0, LTC_SIZE, &tables[..table]);
    write(1, LTC_SIZE, &tables[table..2 * table]);
    for (i, c) in d.cookies.iter().enumerate() {
        let level0 = resample(c, d.size);
        write(2 + i as u32, d.size, &level0);
        for (k, level) in mips(&level0, d.size).iter().enumerate() {
            write_level(2 + i as u32, k as u32 + 1, d.size >> (k + 1), level);
        }
    }
    // The tables' layers are read at level 0 only; their lower levels stay
    // zero.
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    (texture, view)
}
