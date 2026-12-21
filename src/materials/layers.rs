//! Mask-layered materials: Arnold's `aiLayerRGBA` / `aiLayerFloat`, baked.
//!
//! A product shot's label is a stack of layers over a base — metal, then
//! paint where one mask says, then lettering where another says — each with
//! its own colour, roughness and metalness. [`bake_layers`] composites such a
//! stack, top-down, into the material's own maps: the colour into `map`,
//! roughness and metalness into one packed `roughness_map`/`metalness_map`
//! (green and blue, as three.js and glTF read them), emission into
//! `emissive_map`. The material's own maps and values are the bottom of the
//! stack.
//!
//! Baked rather than blended in the shader, so every renderer — wgpu, WebGL2,
//! Metal and both path tracers — draws the same stack at no cost per pixel
//! and with no texture binding of its own (WebGL2 has none to spare). For one
//! layer the result is exact: a mix is linear in its mask, so filtering the
//! baked map is filtering the mask. Layers deeper than one are exact at the
//! texels and close between them.
//!
//! ```
//! use std::sync::Arc;
//! use threers::materials::{bake_layers, MaterialLayer, MaskChannel};
//! use threers::textures::{Texture, TextureFormat};
//! use threers::{Color, StandardMaterial};
//! // Left half painted red and matte over a polished metal.
//! let mask = Arc::new(Texture::new(2, 1, TextureFormat::Rgba8Unorm, vec![255, 255, 255, 255, 0, 0, 0, 255]));
//! let mut can = StandardMaterial::new(Color::new(0.9, 0.9, 0.9)).with_metalness(1.0).with_roughness(0.2);
//! bake_layers(
//!     &mut can,
//!     &[MaterialLayer::new(mask, MaskChannel::Red)
//!         .with_color(Color::new(0.8, 0.05, 0.05))
//!         .with_roughness(0.6)
//!         .with_metalness(0.0)],
//!     Some(64),
//! );
//! assert!(can.map.is_some() && can.roughness_map.is_some());
//! ```

use super::{PhysicalMaterial, StandardMaterial};
use crate::math::{Color, Vector2, Vector3};
use crate::textures::{CpuTexture, Texture, TextureFormat};
use std::sync::Arc;

/// Which part of a mask texture is the mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskChannel {
    Red,
    Green,
    Blue,
    Alpha,
    /// Rec. 709 luminance of the RGB.
    Luminance,
}

/// One layer: where it is (a mask), and what it sets there. Anything left
/// `None` shows the layers below through it.
#[derive(Debug, Clone)]
pub struct MaterialLayer {
    pub mask: Arc<Texture>,
    pub channel: MaskChannel,
    /// Use `1 − mask`.
    pub invert: bool,
    /// The layer's colour (linear), multiplying `color_map` when there is one.
    pub color: Option<Color>,
    /// A texture for the layer's colour, read through its own UV transform.
    pub color_map: Option<Arc<Texture>>,
    pub roughness: Option<f32>,
    pub metalness: Option<f32>,
    /// Emitted colour (linear, intensity included): a lit sign, a screen.
    pub emissive: Option<Color>,
}

impl MaterialLayer {
    pub fn new(mask: Arc<Texture>, channel: MaskChannel) -> Self {
        Self {
            mask,
            channel,
            invert: false,
            color: None,
            color_map: None,
            roughness: None,
            metalness: None,
            emissive: None,
        }
    }
    pub fn inverted(mut self) -> Self {
        self.invert = !self.invert;
        self
    }
    pub fn with_color(mut self, c: Color) -> Self {
        self.color = Some(c);
        self
    }
    pub fn with_color_map(mut self, t: Arc<Texture>) -> Self {
        self.color_map = Some(t);
        self
    }
    pub fn with_roughness(mut self, r: f32) -> Self {
        self.roughness = Some(r);
        self
    }
    pub fn with_metalness(mut self, m: f32) -> Self {
        self.metalness = Some(m);
        self
    }
    pub fn with_emissive(mut self, c: Color) -> Self {
        self.emissive = Some(c);
        self
    }
}

/// The parts of a material [`bake_layers`] reads and writes.
pub trait LayeredMaterial {
    #[doc(hidden)]
    fn layer_inputs(&mut self) -> LayerInputs<'_>;
}

#[doc(hidden)]
pub struct LayerInputs<'a> {
    color: &'a mut Color,
    map: &'a mut Option<Arc<Texture>>,
    roughness: &'a mut f32,
    roughness_map: &'a mut Option<Arc<Texture>>,
    metalness: &'a mut f32,
    metalness_map: &'a mut Option<Arc<Texture>>,
    emissive: &'a mut Color,
    emissive_intensity: &'a mut f32,
    emissive_map: &'a mut Option<Arc<Texture>>,
}

macro_rules! layered {
    ($t:ty) => {
        impl LayeredMaterial for $t {
            fn layer_inputs(&mut self) -> LayerInputs<'_> {
                LayerInputs {
                    color: &mut self.color,
                    map: &mut self.map,
                    roughness: &mut self.roughness,
                    roughness_map: &mut self.roughness_map,
                    metalness: &mut self.metalness,
                    metalness_map: &mut self.metalness_map,
                    emissive: &mut self.emissive,
                    emissive_intensity: &mut self.emissive_intensity,
                    emissive_map: &mut self.emissive_map,
                }
            }
        }
    };
}
layered!(StandardMaterial);
layered!(PhysicalMaterial);

/// Composite `layers` (bottom first) over `material` into its maps, at
/// `size`² texels — by default the largest of the masks and maps involved,
/// at most 4096. The baked maps cover UV 0–1 with no transform; a base map
/// that repeats is baked repeated, so give it the texels. Layers whose mask
/// has no CPU pixels (a render target) are skipped.
pub fn bake_layers(
    material: &mut impl LayeredMaterial,
    layers: &[MaterialLayer],
    size: Option<u32>,
) {
    let m = material.layer_inputs();
    let decode = |t: &Option<Arc<Texture>>| t.as_ref().and_then(|t| CpuTexture::from_texture(t));
    let base_map = decode(m.map);
    let base_rough = decode(m.roughness_map);
    let base_metal = decode(m.metalness_map);
    let base_emit = decode(m.emissive_map);
    let decoded: Vec<(&MaterialLayer, CpuTexture, Option<CpuTexture>)> = layers
        .iter()
        .filter_map(|l| {
            let mask = CpuTexture::from_texture(&l.mask)?;
            Some((
                l,
                mask,
                l.color_map
                    .as_ref()
                    .and_then(|t| CpuTexture::from_texture(t)),
            ))
        })
        .collect();
    let size = size.unwrap_or_else(|| {
        decoded
            .iter()
            .flat_map(|(_, m, c)| [Some(m), c.as_ref()])
            .chain([
                base_map.as_ref(),
                base_rough.as_ref(),
                base_metal.as_ref(),
                base_emit.as_ref(),
            ])
            .flatten()
            .map(|t| t.width().max(t.height()))
            .max()
            .unwrap_or(256)
    });
    let size = size.clamp(1, 4096);
    let emits = base_emit.is_some() || decoded.iter().any(|(l, _, _)| l.emissive.is_some());

    let (mut color_px, mut orm_px, mut emit_px) = (
        Vec::with_capacity((size * size * 4) as usize),
        Vec::with_capacity((size * size * 4) as usize),
        Vec::with_capacity(if emits { (size * size * 4) as usize } else { 0 }),
    );
    let lin = |c: Color| Vector3::new(c.r, c.g, c.b);
    let rgb = |t: &CpuTexture, uv: Vector2| t.sample_rgb(uv);
    let emissive0 = lin(*m.emissive) * *m.emissive_intensity;
    // Rows top first, as an image is stored; `flip_y` puts v = 0 at the bottom.
    for y in 0..size {
        for x in 0..size {
            let uv = Vector2::new(
                (x as f32 + 0.5) / size as f32,
                1.0 - (y as f32 + 0.5) / size as f32,
            );
            let mut color = lin(*m.color);
            if let Some(t) = &base_map {
                color = mul(color, rgb(t, uv));
            }
            // three.js: roughness from green, metalness from blue.
            let mut rough = *m.roughness * base_rough.as_ref().map_or(1.0, |t| t.sample(uv)[1]);
            let mut metal = *m.metalness * base_metal.as_ref().map_or(1.0, |t| t.sample(uv)[2]);
            let mut emit = match &base_emit {
                Some(t) => mul(emissive0, rgb(t, uv)),
                None => emissive0,
            };
            for (l, mask, cmap) in &decoded {
                let s = mask.sample(uv);
                let mut w = match l.channel {
                    MaskChannel::Red => s[0],
                    MaskChannel::Green => s[1],
                    MaskChannel::Blue => s[2],
                    MaskChannel::Alpha => s[3],
                    MaskChannel::Luminance => 0.2126 * s[0] + 0.7152 * s[1] + 0.0722 * s[2],
                }
                .clamp(0.0, 1.0);
                if l.invert {
                    w = 1.0 - w;
                }
                if l.color.is_some() || cmap.is_some() {
                    let mut c = l.color.map_or(Vector3::ONE, lin);
                    if let Some(t) = cmap {
                        c = mul(c, rgb(t, uv));
                    }
                    color = color.lerp(c, w);
                }
                if let Some(r) = l.roughness {
                    rough += (r - rough) * w;
                }
                if let Some(v) = l.metalness {
                    metal += (v - metal) * w;
                }
                if let Some(e) = l.emissive {
                    emit = emit.lerp(lin(e), w);
                }
            }
            color_px.extend(encode_srgb(color));
            orm_px.extend([255, unorm(rough), unorm(metal), 255]);
            if emits {
                // Stored relative to the brightest emitter, which becomes the
                // material's emissive colour.
                emit_px.extend([emit.x, emit.y, emit.z]);
            }
        }
    }

    *m.color = Color::WHITE;
    *m.map = Some(Arc::new(Texture::new(
        size,
        size,
        TextureFormat::Rgba8UnormSrgb,
        color_px,
    )));
    let orm = Arc::new(Texture::new(size, size, TextureFormat::Rgba8Unorm, orm_px));
    *m.roughness = 1.0;
    *m.metalness = 1.0;
    *m.roughness_map = Some(orm.clone());
    *m.metalness_map = Some(orm);
    if emits {
        let peak = emit_px.iter().fold(0.0f32, |a, &v| a.max(v)).max(1e-6);
        let bytes: Vec<u8> = emit_px
            .chunks(3)
            .flat_map(|e| {
                let [r, g, b, a] = encode_srgb(Vector3::new(e[0], e[1], e[2]) * (1.0 / peak));
                [r, g, b, a]
            })
            .collect();
        *m.emissive = Color::WHITE;
        *m.emissive_intensity = peak;
        *m.emissive_map = Some(Arc::new(Texture::new(
            size,
            size,
            TextureFormat::Rgba8UnormSrgb,
            bytes,
        )));
    }
}

fn mul(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

fn unorm(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn encode_srgb(c: Vector3) -> [u8; 4] {
    let e = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        let s = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round() as u8
    };
    [e(c.x), e(c.y), e(c.z), 255]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mask: white where `f(u, v)`, black elsewhere, 64².
    fn mask(f: impl Fn(f32, f32) -> bool) -> Arc<Texture> {
        let s = 64u32;
        let data = (0..s * s)
            .flat_map(|i| {
                // Row 0 at the top: v = 1 there.
                let (u, v) = ((i % s) as f32 / s as f32, 1.0 - (i / s) as f32 / s as f32);
                let x = if f(u, v) { 255 } else { 0 };
                [x, x, x, 255]
            })
            .collect();
        Arc::new(Texture::new(s, s, TextureFormat::Rgba8Unorm, data))
    }

    fn texel(t: &Texture, u: f32, v: f32) -> [f32; 4] {
        CpuTexture::from_texture(t)
            .unwrap()
            .sample(Vector2::new(u, v))
    }

    #[test]
    fn layers_stack_top_down_and_leave_unset_values_alone() {
        let mut m = StandardMaterial::new(Color::new(0.5, 0.5, 0.5))
            .with_metalness(1.0)
            .with_roughness(0.2);
        bake_layers(
            &mut m,
            &[
                // Paint over the left half.
                MaterialLayer::new(mask(|u, _| u < 0.5), MaskChannel::Red)
                    .with_color(Color::new(0.8, 0.0, 0.0))
                    .with_roughness(0.7)
                    .with_metalness(0.0),
                // Lettering over the top half, colour only.
                MaterialLayer::new(mask(|_, v| v > 0.5), MaskChannel::Luminance)
                    .with_color(Color::new(0.0, 0.0, 0.9)),
            ],
            Some(64),
        );
        let (map, orm) = (m.map.clone().unwrap(), m.roughness_map.clone().unwrap());
        let near = |a: f32, b: f32| (a - b).abs() < 0.02;
        // Bottom right: the base.
        let c = texel(&map, 0.75, 0.25);
        let r = texel(&orm, 0.75, 0.25);
        assert!(near(c[0], 0.5) && near(c[2], 0.5), "{c:?}");
        assert!(near(r[1], 0.2) && near(r[2], 1.0), "{r:?}");
        // Bottom left: paint.
        let c = texel(&map, 0.25, 0.25);
        let r = texel(&orm, 0.25, 0.25);
        assert!(near(c[0], 0.8) && near(c[2], 0.0), "{c:?}");
        assert!(near(r[1], 0.7) && near(r[2], 0.0), "{r:?}");
        // Top left: lettering over paint keeps the paint's finish.
        let c = texel(&map, 0.25, 0.75);
        let r = texel(&orm, 0.25, 0.75);
        assert!(near(c[2], 0.9) && near(c[0], 0.0), "{c:?}");
        assert!(near(r[1], 0.7), "{r:?}");
        // Top right: lettering over bare metal keeps the metal's.
        let r = texel(&orm, 0.75, 0.75);
        assert!(near(r[1], 0.2) && near(r[2], 1.0), "{r:?}");
        // The scalars no longer scale the maps.
        assert_eq!((m.roughness, m.metalness), (1.0, 1.0));
        assert_eq!(m.color, Color::WHITE);
    }

    #[test]
    fn inverted_masks_and_emission() {
        let mut m = PhysicalMaterial::new(Color::new(0.1, 0.1, 0.1));
        bake_layers(
            &mut m,
            &[MaterialLayer::new(mask(|u, _| u < 0.5), MaskChannel::Red)
                .inverted()
                .with_emissive(Color::new(4.0, 2.0, 0.0))],
            Some(32),
        );
        assert!((m.emissive_intensity - 4.0).abs() < 1e-3);
        let e = m.emissive_map.clone().unwrap();
        let lit = texel(&e, 0.75, 0.5);
        let dark = texel(&e, 0.25, 0.5);
        assert!(
            (lit[0] - 1.0).abs() < 0.02 && (lit[1] - 0.5).abs() < 0.02,
            "{lit:?}"
        );
        assert!(dark[0] < 0.01, "{dark:?}");
    }
}
