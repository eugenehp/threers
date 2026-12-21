//! Spot-light cookies (three.js `SpotLight.map`) as layers of the texture
//! array that holds the rect-area light tables — the part both raster
//! backends share.
//!
//! One array because the wgpu mesh layout is already at WebGL2's sixteen
//! texture units, and a cookie is a 2D colour image sampled linearly, exactly
//! as the two LTC tables are. Layers 0 and 1 hold the tables in their 64×64
//! corner; each cookie after them fills a whole layer, resampled to the layer
//! size. With no cookies the layers are 64×64, as the tables alone were.

use crate::math::{Matrix4, Vector2, Vector3};
use crate::textures::{CpuTexture, Texture};
use std::sync::Arc;

/// The largest layer side a cookie is resampled to.
pub(crate) const MAX_COOKIE_SIZE: u32 = 1024;
/// The tables' side, and the smallest layer.
pub(crate) const LTC_SIZE: u32 = 64;

/// What makes two cookies the same layer: the uploaded bytes (`tex_cache_key`),
/// the streamed frame, and the UV transform, since the resampling applies it.
pub(crate) type CookieKey = (super::gpu_texture::TexCacheKey, u64, [u32; 5]);

pub(crate) fn cookie_key(t: &Arc<Texture>) -> CookieKey {
    (
        super::gpu_texture::tex_cache_key(t),
        t.stream.as_ref().map_or(0, |s| s.frames()),
        [
            t.offset.x.to_bits(),
            t.offset.y.to_bits(),
            t.repeat.x.to_bits(),
            t.repeat.y.to_bits(),
            t.rotation.to_bits(),
        ],
    )
}

/// The cookie's projection for the shader: the shadow camera's right axis
/// (`Matrix4::look_at` from the light along `dir`, as the spot shadow pass
/// builds it), and `1 / tan(fov / 2)` for its square frustum `2 · angle` wide.
pub(crate) fn cookie_projection(pos: Vector3, dir: Vector3, angle: f32) -> [f32; 4] {
    let e = Matrix4::look_at(pos, pos + dir, Vector3::UP).elements;
    let fov = (angle * 2.0).clamp(0.05, std::f32::consts::PI - 0.05);
    [e[0], e[4], e[8], 1.0 / (fov * 0.5).tan()]
}

/// The distinct cookies among `maps` (by `Arc` identity, in first-seen
/// order), and which of them each entry of `maps` is.
pub(crate) fn distinct(maps: &[Arc<Texture>]) -> (Vec<Arc<Texture>>, Vec<usize>) {
    let mut out: Vec<Arc<Texture>> = Vec::new();
    let which = maps
        .iter()
        .map(|map| {
            out.iter()
                .position(|d| Arc::ptr_eq(d, map))
                .unwrap_or_else(|| {
                    out.push(map.clone());
                    out.len() - 1
                })
        })
        .collect();
    (out, which)
}

/// A set of cookies decoded for upload: the layer side, each one's layer
/// (`None` for a texture with no CPU pixels, a render target say), and the
/// decoded ones in layer order from 2.
pub(crate) struct Decoded {
    pub size: u32,
    pub layers: Vec<Option<u32>>,
    pub cookies: Vec<CpuTexture>,
}

impl Decoded {
    pub fn new(maps: &[Arc<Texture>]) -> Self {
        let mut cookies = Vec::new();
        let layers = maps
            .iter()
            .map(|t| {
                let c = CpuTexture::from_texture(t)?;
                cookies.push(c);
                Some(1 + cookies.len() as u32)
            })
            .collect();
        let size = cookies
            .iter()
            .map(|c| c.width().max(c.height()))
            .max()
            .map_or(LTC_SIZE, |s| {
                s.next_power_of_two().clamp(LTC_SIZE, MAX_COOKIE_SIZE)
            });
        Self {
            size,
            layers,
            cookies,
        }
    }

    /// Mip levels: a full chain once there are cookies (a gobo seen from
    /// afar would shimmer at one level), one for the tables alone.
    pub fn mip_count(&self) -> u32 {
        if self.cookies.is_empty() {
            1
        } else {
            32 - self.size.leading_zeros()
        }
    }

    /// Layers in the array: the two tables and the cookies — one more when
    /// that is a multiple of six, which wgpu's GL backend would make a cube
    /// map that then does not bind as a 2D array.
    pub fn layer_count(&self) -> u32 {
        let n = 2 + self.cookies.len() as u32;
        if n.is_multiple_of(6) {
            n + 1
        } else {
            n
        }
    }
}

/// `cookie` at `size`², linear RGBA half floats, row 0 at v = 0 as the shader
/// reads it, averaging a box of samples per texel when the source is larger.
pub(crate) fn resample(cookie: &CpuTexture, size: u32) -> Vec<u16> {
    let f16 = super::gpu_texture::f32_to_f16_bits;
    let n = cookie.width().max(cookie.height()).div_ceil(size).max(1);
    let inv = 1.0 / (n * n) as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0.0f32; 4];
            for sy in 0..n {
                for sx in 0..n {
                    let u = (x as f32 + (sx as f32 + 0.5) / n as f32) / size as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / n as f32) / size as f32;
                    let c = cookie.sample(Vector2::new(u, v));
                    for k in 0..4 {
                        acc[k] += c[k];
                    }
                }
            }
            out.extend(acc.map(|a| f16(a * inv)));
        }
    }
    out
}

/// The mip chain under `level0` (`size`² RGBA half floats, as [`resample`]
/// makes it), box-filtered: levels 1 and down, halving to 1².
pub(crate) fn mips(level0: &[u16], size: u32) -> Vec<Vec<u16>> {
    let f16 = super::gpu_texture::f32_to_f16_bits;
    let mut out = Vec::new();
    let mut side = size as usize;
    let mut cur: Vec<f32> = level0
        .iter()
        .map(|&h| crate::math::float::f16_to_f32(h))
        .collect();
    while side > 1 {
        let half = side / 2;
        let mut next = vec![0.0f32; half * half * 4];
        for y in 0..half {
            for x in 0..half {
                for c in 0..4 {
                    let at = |xx: usize, yy: usize| cur[(yy * side + xx) * 4 + c];
                    next[(y * half + x) * 4 + c] = 0.25
                        * (at(2 * x, 2 * y)
                            + at(2 * x + 1, 2 * y)
                            + at(2 * x, 2 * y + 1)
                            + at(2 * x + 1, 2 * y + 1));
                }
            }
        }
        out.push(next.iter().map(|&v| f16(v)).collect());
        cur = next;
        side = half;
    }
    out
}

/// three.js's `RectAreaLight` lookup tables — `RectAreaLightUniformsLib`'s
/// `LTC_MAT_1` and `LTC_MAT_2` (Heitz et al.'s fitted linearly transformed
/// cosines), extracted from three.js r165 — as two 64×64 RGBA half-float
/// layers, one after the other: half floats filter on every backend (three.js
/// falls back to the same `LTC_HALF` tables), and two layers keep the bilinear
/// filter from reading across from one table into the other.
///
/// Built with `--cfg threers_no_rect_area_light` the tables are not embedded
/// (they are 128 KB of floats that barely compress — a fifth of a small wasm)
/// and they are zeros instead: same shape, same bindings, and a RectAreaLight
/// simply contributes nothing. For consumers that never use one.
pub(crate) fn ltc_tables() -> Vec<u16> {
    #[cfg(not(threers_no_rect_area_light))]
    let half: Vec<u16> = {
        const LTC_1: &[u8] = include_bytes!("ltc/ltc_float_1.bin");
        const LTC_2: &[u8] = include_bytes!("ltc/ltc_float_2.bin");
        [LTC_1, LTC_2]
            .iter()
            .flat_map(|b| b.as_chunks::<4>().0)
            .map(|c| {
                super::gpu_texture::f32_to_f16_bits(f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            })
            .collect()
    };
    #[cfg(threers_no_rect_area_light)]
    let half: Vec<u16> = vec![0; 64 * 64 * 4 * 2];
    half
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textures::TextureFormat;

    #[test]
    fn a_large_cookie_is_box_filtered_not_point_sampled() {
        // A one-pixel checker at 256² averages to grey at 64², where bilinear
        // taps between texel centres would alias into stripes.
        let s = 256u32;
        let data: Vec<u8> = (0..s * s)
            .flat_map(|i| {
                let v = if (i % s + i / s).is_multiple_of(2) {
                    255
                } else {
                    0
                };
                [v, v, v, 255]
            })
            .collect();
        let t = Texture::new(s, s, TextureFormat::Rgba8Unorm, data);
        let half = resample(&CpuTexture::from_texture(&t).unwrap(), 64);
        for px in half.chunks(4) {
            let r = crate::math::float::f16_to_f32(px[0]);
            assert!(
                (r - 0.5).abs() < 0.01,
                "texel {r} is not the checker's mean"
            );
        }
    }

    #[test]
    fn layers_skip_textures_without_pixels_and_never_make_a_cube() {
        let px = |n: u32| {
            Arc::new(Texture::new(
                n,
                n,
                TextureFormat::Rgba8Unorm,
                vec![9; (n * n * 4) as usize],
            ))
        };
        let rt = Arc::new(Texture::from_render_target(
            3,
            8,
            8,
            TextureFormat::Rgba8Unorm,
        ));
        let d = Decoded::new(&[px(100), rt, px(4), px(4), px(4)]);
        assert_eq!(d.layers, vec![Some(2), None, Some(3), Some(4), Some(5)]);
        // 100 rounds up to the next power of two.
        assert_eq!(d.size, 128);
        // Two tables and four cookies are six layers: one more.
        assert_eq!(d.layer_count(), 7);
        assert_eq!(Decoded::new(&[]).size, LTC_SIZE);
        assert_eq!(Decoded::new(&[]).layer_count(), 2);
    }
}
