//! Textures made from numbers rather than loaded: the gradient a softbox's
//! diffusion fabric gives its light, and the imperfections that make a
//! rendered product read as photographed — smudges, fingerprints, scratches
//! and dust, mixed into a roughness map.
//!
//! Everything here is baked into an ordinary [`Texture`], so it works in
//! every renderer and in the path tracer alike: there is no shader graph to
//! evaluate at render time. Every generator is deterministic for a given
//! seed, and the imperfection patterns tile — the left edge continues the
//! right — so they can be repeated across a large surface.
//!
//! ```no_run
//! use threers::textures::procedural::Imperfections;
//! # use threers::prelude::*;
//! // Glossy black plastic, handled: mostly 0.08, up to 0.4 where touched.
//! let roughness = Imperfections::handled(7).roughness_map(0.08, 0.4);
//! let plastic = StandardMaterial::new(Color::new(0.02, 0.02, 0.02))
//!     .with_roughness(1.0) // the map is the roughness
//!     .with_roughness_map(roughness);
//! ```

use std::sync::Arc;

use super::{Texture, TextureFormat, TextureWrap};

/// How a softbox's light falls across its face
/// ([`softbox_gradient`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SoftboxFalloff {
    /// Brightest at the centre, `edge` (a fraction of the centre) at the
    /// rim, falling as a power `exponent` of the distance from the centre —
    /// a softbox's diffusion fabric, lit from behind. Measured to the
    /// inscribed ellipse, so it suits round and square boxes alike.
    Radial { edge: f32, exponent: f32 },
    /// From `start` at v = 0 to `end` at v = 1 (fractions of the brightest),
    /// smoothly — a strip light graded along its length, the classic
    /// highlight that fades down a bottle.
    Linear { start: f32, end: f32 },
}

impl Default for SoftboxFalloff {
    fn default() -> Self {
        Self::Radial {
            edge: 0.35,
            exponent: 2.0,
        }
    }
}

/// A gradient to put on an area light's face
/// ([`RectAreaLight::map`](crate::lights::RectAreaLight::map)): `size`
/// texels square, linear, white at its brightest. The light's colour and
/// intensity scale it; this only shapes it, so a highlight in chrome falls
/// off softly instead of ending at a hard rectangle.
pub fn softbox_gradient(size: u32, falloff: SoftboxFalloff) -> Arc<Texture> {
    let size = size.max(2);
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32;
            let v = (y as f32 + 0.5) / size as f32;
            let k = match falloff {
                SoftboxFalloff::Radial { edge, exponent } => {
                    let r = (((u - 0.5) * 2.0).powi(2) + ((v - 0.5) * 2.0).powi(2))
                        .sqrt()
                        .min(1.0);
                    1.0 - (1.0 - edge.clamp(0.0, 1.0)) * r.powf(exponent.max(1e-3))
                }
                SoftboxFalloff::Linear { start, end } => {
                    let t = v * v * (3.0 - 2.0 * v);
                    start + (end - start) * t
                }
            };
            let b = (k.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            data.extend_from_slice(&[b, b, b, 255]);
        }
    }
    let mut t = Texture::new(size, size, TextureFormat::Rgba8Unorm, data);
    // Texel (0, 0) is the light's (−x, −y) corner, as its UVs have it.
    t.flip_y = false;
    Arc::new(t)
}

/// A gobo — the pattern a spot light throws when given it as its cookie
/// ([`SpotLight::map`](crate::lights::SpotLight::map)): light through window
/// blinds or through leaves, laid across a backdrop to break up a plain
/// wall. White passes light, black stops it; `size` texels square.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gobo {
    /// Parallel slats: `slats` of them across, each letting through
    /// `open` of its pitch, edges softened over `softness` of it, turned by
    /// `angle` radians — sun through venetian blinds.
    Blinds {
        slats: u32,
        open: f32,
        softness: f32,
        angle: f32,
    },
    /// Dappled light through foliage: patches of light from noise,
    /// `cover` the share of the light the leaves stop, `seed` placing them.
    Dapple { cover: f32, seed: u32 },
}

/// The [`Gobo`] as a texture, fading to black at its rim so the beam has no
/// hard square edge.
pub fn gobo(size: u32, pattern: Gobo) -> Arc<Texture> {
    let size = size.max(8);
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32;
            let v = (y as f32 + 0.5) / size as f32;
            let k = match pattern {
                Gobo::Blinds {
                    slats,
                    open,
                    softness,
                    angle,
                } => {
                    let (s, c) = angle.sin_cos();
                    let w = ((u - 0.5) * c + (v - 0.5) * s + 0.5) * slats.max(1) as f32;
                    let f = w - w.floor();
                    let soft = (softness * 0.5).max(1e-3);
                    let open = open.clamp(0.0, 1.0);
                    smoothstep(0.0, soft, f) * (1.0 - smoothstep(open - soft, open, f))
                }
                Gobo::Dapple { cover, seed } => {
                    // Summed noise huddles round a half; spread it out so
                    // `cover` is close to the share it stops.
                    let n = (fbm(u, v, 4, 4, seed) * 0.75 + fbm(u, v, 16, 2, seed ^ 0x51) * 0.25
                        - 0.5)
                        * 3.0
                        + 0.5;
                    let t = cover.clamp(0.0, 1.0) * 0.5 + 0.25;
                    smoothstep(t, t + 0.06, n)
                }
            };
            let r = (((u - 0.5) * 2.0).powi(2) + ((v - 0.5) * 2.0).powi(2)).sqrt();
            let rim = 1.0 - smoothstep(0.75, 1.0, r);
            let b = ((k * rim).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            data.extend_from_slice(&[b, b, b, 255]);
        }
    }
    let mut t = Texture::new(size, size, TextureFormat::Rgba8Unorm, data);
    t.flip_y = false;
    Arc::new(t)
}

/// Surface relief, as a height field to turn into a normal map
/// ([`relief_normal_map`]): the micro-detail that makes a machined or woven
/// surface read at a glance. All tile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Relief {
    /// Diamond knurling, as on a cap or a dial: two sets of grooves crossing
    /// at `angle` radians either side of v, `pitch` grooves across.
    Knurl { pitch: u32, angle: f32 },
    /// Plain-weave fabric: `threads` warp and weft threads across, each
    /// passing over one and under the next.
    Weave { threads: u32 },
    /// Brushed metal: fine scratches all along u, `seed` placing them.
    Brushed { seed: u32 },
}

/// The height field of a [`Relief`], `size` texels square, 0..1.
pub fn relief_height(size: u32, relief: Relief) -> Vec<f32> {
    let n = size.max(8) as usize;
    let mut h = vec![0.0f32; n * n];
    for y in 0..n {
        for x in 0..n {
            let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
            h[y * n + x] = match relief {
                Relief::Knurl { pitch, angle } => {
                    let (s, c) = angle.sin_cos();
                    let p = pitch.max(1) as f32;
                    // Two V-grooves, each the distance to its nearest line;
                    // a pyramid where they cross.
                    let tri = |t: f32| (t - t.floor() - 0.5).abs() * 2.0;
                    tri((u * c + v * s) * p).min(tri((u * c - v * s) * p))
                }
                Relief::Weave { threads } => {
                    let t = threads.max(1) as f32;
                    let (fu, fv) = (u * t, v * t);
                    let (cu, cv) = (fu.floor() as i32, fv.floor() as i32);
                    // Over or under, alternating; each thread rounded across.
                    let over_u = (cu + cv).rem_euclid(2) == 0;
                    let across_v = (std::f32::consts::PI * (fv - fv.floor())).sin();
                    let across_u = (std::f32::consts::PI * (fu - fu.floor())).sin();
                    let along_u = 0.5 + 0.5 * (std::f32::consts::PI * (fu - cu as f32)).sin();
                    let along_v = 0.5 + 0.5 * (std::f32::consts::PI * (fv - cv as f32)).sin();
                    if over_u {
                        across_v * along_u
                    } else {
                        across_u * along_v
                    }
                }
                // Fine noise, smeared along u below into streaks.
                Relief::Brushed { seed } => {
                    (0..4)
                        .map(|k| {
                            value_noise(u, v, 1 << (6 + k), seed.wrapping_add(k as u32 * 77))
                                / (k + 1) as f32
                        })
                        .sum::<f32>()
                        * 0.5
                }
            };
        }
    }
    if let Relief::Brushed { .. } = relief {
        // Streaks: average along u so the noise runs out into lines.
        let reach = (n / 16).max(1);
        let src = h.clone();
        for y in 0..n {
            for x in 0..n {
                let mut acc = 0.0;
                for k in 0..=reach * 2 {
                    acc += src[y * n + (x + n + k - reach) % n];
                }
                h[y * n + x] = acc / (reach * 2 + 1) as f32;
            }
        }
    }
    h
}

/// An emboss (positive `depth`) or deboss (negative) of `mask` — a logo or
/// lettering, 1 where it is, `size × size` row by row — with shoulders
/// softened over `soften` texels, as a stamped edge is. Feed it to
/// [`height_to_normal_map`].
pub fn emboss_height(mask: &[f32], size: u32, soften: f32, depth: f32) -> Vec<f32> {
    let n = size as usize;
    let blurred = crate::compositing::Plate::from_rgba(
        size,
        size,
        mask.iter().flat_map(|&m| [m, m, m, 1.0]).collect(),
    )
    .blur(soften.max(0.0))
    .rgba;
    (0..n * n).map(|i| blurred[i * 4] * depth).collect()
}

/// A tangent-space normal map of `height` (`size × size`, row by row from
/// v = 0, tiling), its slopes scaled by `strength`: what to give a
/// material's `normal_map`.
pub fn height_to_normal_map(height: &[f32], size: u32, strength: f32) -> Arc<Texture> {
    let n = size as usize;
    let at = |x: isize, y: isize| {
        height[(y.rem_euclid(n as isize) as usize) * n + x.rem_euclid(n as isize) as usize]
    };
    let mut data = Vec::with_capacity(n * n * 4);
    for y in 0..n as isize {
        for x in 0..n as isize {
            let dx = (at(x + 1, y) - at(x - 1, y)) * 0.5 * strength;
            let dy = (at(x, y + 1) - at(x, y - 1)) * 0.5 * strength;
            let (nx, ny, nz) = (-dx, -dy, 1.0f32);
            let l = (nx * nx + ny * ny + nz * nz).sqrt();
            let enc = |v: f32| ((v / l * 0.5 + 0.5) * 255.0 + 0.5) as u8;
            data.extend_from_slice(&[enc(nx), enc(ny), enc(nz), 255]);
        }
    }
    let mut t = Texture::new(size, size, TextureFormat::Rgba8Unorm, data);
    t.flip_y = false;
    t.wrap_s = TextureWrap::Repeat;
    t.wrap_t = TextureWrap::Repeat;
    Arc::new(t)
}

/// [`relief_height`] as a normal map, `strength` steep.
pub fn relief_normal_map(size: u32, relief: Relief, strength: f32) -> Arc<Texture> {
    height_to_normal_map(&relief_height(size, relief), size.max(8), strength)
}

/// The three maps a surface needs to read as a real material: colour (sRGB),
/// roughness (grey, as [`Imperfections::roughness_map`] makes it) and a
/// tangent-space normal map. All tile.
#[derive(Debug, Clone)]
pub struct SurfaceMaps {
    pub color: Arc<Texture>,
    pub roughness: Arc<Texture>,
    pub normal: Arc<Texture>,
}

impl SurfaceMaps {
    fn build(
        size: u32,
        color: &[[f32; 3]],
        roughness: &[f32],
        height: &[f32],
        relief: f32,
    ) -> Self {
        let n = size as usize;
        let enc = |v: f32| {
            let v = v.clamp(0.0, 1.0);
            ((if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            }) * 255.0
                + 0.5) as u8
        };
        let mut c = Vec::with_capacity(n * n * 4);
        for p in color {
            c.extend_from_slice(&[enc(p[0]), enc(p[1]), enc(p[2]), 255]);
        }
        let mut r = Vec::with_capacity(n * n * 4);
        for &v in roughness {
            let b = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            r.extend_from_slice(&[b, b, b, 255]);
        }
        let tile = |mut t: Texture| {
            t.flip_y = false;
            t.wrap_s = TextureWrap::Repeat;
            t.wrap_t = TextureWrap::Repeat;
            Arc::new(t)
        };
        Self {
            color: tile(Texture::new(size, size, TextureFormat::Rgba8UnormSrgb, c)),
            roughness: tile(Texture::new(size, size, TextureFormat::Rgba8Unorm, r)),
            normal: height_to_normal_map(height, size, relief),
        }
    }
}

/// Travertine — the cream limestone of plinths and display props: bands of
/// sediment along u, a slow mottle of colour, and small open pores that are
/// darker, rougher and sunken. `base` is its linear colour.
pub fn travertine(size: u32, seed: u32, base: [f32; 3]) -> SurfaceMaps {
    let n = size.max(16) as usize;
    let (mut color, mut rough, mut height) = (
        Vec::with_capacity(n * n),
        Vec::with_capacity(n * n),
        Vec::with_capacity(n * n),
    );
    for y in 0..n {
        for x in 0..n {
            let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
            // Bands: noise stretched along u, sharpened into layers.
            let band = fbm(u * 0.25, v, 3, 5, seed);
            let layer = (band * 9.0).fract();
            let streak = smoothstep(0.75, 0.95, layer) * 0.5;
            let mottle = fbm(u, v, 4, 4, seed ^ 0x1f) - 0.5;
            // Pores: rare, sharp dips in fine noise.
            let pore = smoothstep(0.78, 0.9, 1.0 - value_noise(u, v, 96, seed ^ 0x77))
                * smoothstep(0.4, 0.7, fbm(u, v, 8, 2, seed ^ 0x33));
            let shade = 1.0 + mottle * 0.18 - streak * 0.12 - pore * 0.45;
            let warm = 1.0 + (band - 0.5) * 0.08;
            color.push([
                base[0] * shade * warm,
                base[1] * shade,
                base[2] * shade / warm,
            ]);
            rough.push(0.55 + mottle * 0.15 + pore * 0.35);
            height.push(-pore * 1.0 + band * 0.15);
        }
    }
    SurfaceMaps::build(n as u32, &color, &rough, &height, 6.0)
}

/// Seamless studio paper (or a label's stock): a faint mottle and fibres,
/// matte with a little variation in its sheen, a fine tooth in relief.
pub fn paper(size: u32, seed: u32, base: [f32; 3], roughness: f32) -> SurfaceMaps {
    let n = size.max(16) as usize;
    let (mut color, mut rough, mut height) = (
        Vec::with_capacity(n * n),
        Vec::with_capacity(n * n),
        Vec::with_capacity(n * n),
    );
    for y in 0..n {
        for x in 0..n {
            let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
            let mottle = fbm(u, v, 3, 4, seed) - 0.5;
            // Fibres: fine noise stretched a little one way.
            let fibre = value_noise(u * 0.5, v, 128, seed ^ 0x2a) - 0.5;
            let tooth = value_noise(u, v, 256, seed ^ 0x5c) - 0.5;
            let shade = 1.0 + mottle * 0.05 + fibre * 0.03;
            color.push([base[0] * shade, base[1] * shade, base[2] * shade]);
            rough.push(roughness + mottle * 0.05 + tooth * 0.04);
            height.push(fibre * 0.4 + tooth * 0.6);
        }
    }
    SurfaceMaps::build(n as u32, &color, &rough, &height, 2.0)
}

/// The wear a handled object carries, as amounts of each kind (0 for none,
/// 1 for plenty) and the seed that places it. [`Self::mask`] is how much
/// of the wear covers each texel, 0 to 1; [`Self::roughness_map`] turns
/// that into a roughness map, since a smudge on a glossy surface is mostly a
/// rougher patch in its reflection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Imperfections {
    /// Texels on a side.
    pub size: u32,
    pub seed: u32,
    /// Broad wipes and haze.
    pub smudges: f32,
    /// Whorled ridge patterns, a thumb's width across (about a tenth of the
    /// texture).
    pub fingerprints: f32,
    /// Fine straight and slightly curved scratches.
    pub scratches: f32,
    /// Specks.
    pub dust: f32,
}

impl Default for Imperfections {
    fn default() -> Self {
        Self {
            size: 1024,
            seed: 1,
            smudges: 0.0,
            fingerprints: 0.0,
            scratches: 0.0,
            dust: 0.0,
        }
    }
}

impl Imperfections {
    /// A little of everything: a product that has been picked up.
    pub fn handled(seed: u32) -> Self {
        Self {
            seed,
            smudges: 0.5,
            fingerprints: 0.6,
            scratches: 0.3,
            dust: 0.3,
            ..Self::default()
        }
    }

    /// Metal that has been used: scratches and some haze, no prints.
    pub fn worn_metal(seed: u32) -> Self {
        Self {
            seed,
            smudges: 0.3,
            scratches: 0.8,
            dust: 0.1,
            ..Self::default()
        }
    }

    /// How much wear covers each texel, row by row from v = 0, in 0..=1.
    pub fn mask(&self) -> Vec<f32> {
        let n = self.size.max(8) as usize;
        let mut m = vec![0.0f32; n * n];
        let mut rng = Pcg::new(self.seed);
        if self.smudges > 0.0 {
            let s = Pcg::new(self.seed ^ 0x5bd1_e995).next_u32();
            for y in 0..n {
                for x in 0..n {
                    let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
                    let f = fbm(u, v, 3, 5, s);
                    let k = smoothstep(0.52, 0.8, f) * 0.7
                        + smoothstep(0.35, 0.9, fbm(u, v, 12, 3, s ^ 7)) * 0.3;
                    m[y * n + x] += k * self.smudges;
                }
            }
        }
        if self.fingerprints > 0.0 {
            let count = (self.fingerprints * 12.0).ceil() as u32;
            for _ in 0..count {
                fingerprint(&mut m, n, &mut rng, self.fingerprints.min(1.0));
            }
        }
        if self.scratches > 0.0 {
            let count = (self.scratches * 220.0).ceil() as u32;
            for _ in 0..count {
                scratch(&mut m, n, &mut rng, self.scratches.min(1.0));
            }
        }
        if self.dust > 0.0 {
            let count = (self.dust * n as f32 * n as f32 / 600.0).ceil() as u32;
            for _ in 0..count {
                let (cx, cy) = (rng.next_f32() * n as f32, rng.next_f32() * n as f32);
                let r = 0.6 + rng.next_f32().powi(3) * 2.4;
                let a = 0.4 + 0.6 * rng.next_f32();
                splat(&mut m, n, cx, cy, r, a);
            }
        }
        for v in &mut m {
            *v = v.clamp(0.0, 1.0);
        }
        m
    }

    /// A roughness map: `base` where the surface is clean, rising to
    /// `worn` where the wear is thickest. Grey, so it reads the same through
    /// any channel; three.js takes roughness from green and multiplies it by
    /// the material's, so set the material's roughness to 1 and this is the
    /// roughness. Repeats.
    pub fn roughness_map(&self, base: f32, worn: f32) -> Arc<Texture> {
        let n = self.size.max(8);
        let mask = self.mask();
        let mut data = Vec::with_capacity(mask.len() * 4);
        for k in mask {
            let r = base + (worn - base) * k;
            let b = (r.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            data.extend_from_slice(&[b, b, b, 255]);
        }
        let mut t = Texture::new(n, n, TextureFormat::Rgba8Unorm, data);
        t.flip_y = false;
        t.wrap_s = TextureWrap::Repeat;
        t.wrap_t = TextureWrap::Repeat;
        Arc::new(t)
    }
}

/// A small, seedable PCG32: enough to scatter features reproducibly.
struct Pcg(u64);

impl Pcg {
    fn new(seed: u32) -> Self {
        let mut p = Self(0x853c_49e6_748f_ea9b ^ (seed as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        p.next_u32();
        p
    }

    fn next_u32(&mut self) -> u32 {
        let old = self.0;
        self.0 = old
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        xorshifted.rotate_right((old >> 59) as u32)
    }

    fn next_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / (1u32 << 24) as f32
    }
}

fn hash2(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Value noise on a lattice `period` cells across the unit square, wrapping,
/// so it tiles.
fn value_noise(u: f32, v: f32, period: i32, seed: u32) -> f32 {
    let (x, y) = (u * period as f32, v * period as f32);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let w = |i: i32| i.rem_euclid(period);
    let (ix, iy) = (x0 as i32, y0 as i32);
    let a = hash2(w(ix), w(iy), seed);
    let b = hash2(w(ix + 1), w(iy), seed);
    let c = hash2(w(ix), w(iy + 1), seed);
    let d = hash2(w(ix + 1), w(iy + 1), seed);
    let top = a + (b - a) * sx;
    let bottom = c + (d - c) * sx;
    top + (bottom - top) * sy
}

/// Fractal value noise from `period` cells, `octaves` of them each twice as
/// fine, normalised to about 0..1. Tiles.
fn fbm(u: f32, v: f32, period: i32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut p) = (0.0, 1.0, 0.0, period);
    for o in 0..octaves {
        sum += value_noise(u, v, p, seed.wrapping_add(o * 101)) * amp;
        norm += amp;
        amp *= 0.5;
        p *= 2;
    }
    sum / norm
}

/// Add `a` to texel (x, y), wrapping.
fn add(m: &mut [f32], n: usize, x: i32, y: i32, a: f32) {
    let (x, y) = (
        x.rem_euclid(n as i32) as usize,
        y.rem_euclid(n as i32) as usize,
    );
    let v = &mut m[y * n + x];
    *v = (*v + a).min(1.5);
}

/// A soft round speck of radius `r` texels.
fn splat(m: &mut [f32], n: usize, cx: f32, cy: f32, r: f32, a: f32) {
    let reach = (r * 2.0).ceil() as i32;
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let (x, y) = (cx.floor() as i32 + dx, cy.floor() as i32 + dy);
            let d2 = (x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2);
            let k = (-d2 / (r * r)).exp();
            if k > 0.01 {
                add(m, n, x, y, a * k);
            }
        }
    }
}

/// One print: an ellipse of ridges round a centre, warped so they whorl,
/// fading out at its rim.
fn fingerprint(m: &mut [f32], n: usize, rng: &mut Pcg, strength: f32) {
    let (cx, cy) = (rng.next_f32() * n as f32, rng.next_f32() * n as f32);
    let radius = n as f32 * (0.04 + 0.03 * rng.next_f32());
    let aspect = 0.65 + 0.2 * rng.next_f32();
    let angle = rng.next_f32() * std::f32::consts::TAU;
    let (s, c) = angle.sin_cos();
    // Ridges about 1/45 of the print's width apart.
    let ridges = 22.0 + 6.0 * rng.next_f32();
    let warp_seed = rng.next_u32();
    let alpha = (0.35 + 0.4 * rng.next_f32()) * strength;
    let reach = (radius * 1.1).ceil() as i32;
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let (px, py) = (dx as f32, dy as f32);
            // Into the print's frame.
            let lx = (px * c + py * s) / radius;
            let ly = (-px * s + py * c) / (radius * aspect);
            let r = (lx * lx + ly * ly).sqrt();
            if r >= 1.0 {
                continue;
            }
            let warp = fbm(lx * 0.25 + 0.5, ly * 0.25 + 0.5, 4, 2, warp_seed) - 0.5;
            let ridge =
                0.5 + 0.5 * ((r + warp * 0.35 + lx * 0.08) * ridges * std::f32::consts::TAU).cos();
            let fade = 1.0 - smoothstep(0.55, 1.0, r);
            add(
                m,
                n,
                cx as i32 + dx,
                cy as i32 + dy,
                alpha * fade * smoothstep(0.45, 0.85, ridge),
            );
        }
    }
}

/// One scratch: a thin, slightly bowed line, fainter towards its ends.
fn scratch(m: &mut [f32], n: usize, rng: &mut Pcg, strength: f32) {
    let (x0, y0) = (rng.next_f32() * n as f32, rng.next_f32() * n as f32);
    let len = n as f32 * (0.02 + 0.2 * rng.next_f32().powi(2));
    let angle = rng.next_f32() * std::f32::consts::TAU;
    let bow = (rng.next_f32() - 0.5) * 0.25;
    let width = 0.5 + 0.7 * rng.next_f32();
    let alpha = (0.3 + 0.7 * rng.next_f32()) * strength;
    let steps = (len * 2.0).ceil() as u32;
    let (dx, dy) = (angle.cos(), angle.sin());
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        // A bow perpendicular to the line, greatest at its middle.
        let off = bow * len * 4.0 * t * (1.0 - t);
        let (x, y) = (x0 + dx * len * t - dy * off, y0 + dy * len * t + dx * off);
        let fade = (4.0 * t * (1.0 - t)).sqrt();
        // Half a texel per step: spread so the line is even, not dotted.
        splat(m, n, x, y, width, alpha * fade * 0.5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imperfections_are_deterministic_and_in_range() {
        let i = Imperfections {
            size: 128,
            ..Imperfections::handled(3)
        };
        let a = i.mask();
        assert_eq!(a, i.mask(), "the same seed gives the same wear");
        assert!(a.iter().all(|v| (0.0..=1.0).contains(v)));
        let covered = a.iter().filter(|&&v| v > 0.05).count() as f32 / a.len() as f32;
        // Some wear, not a uniform coat.
        assert!(covered > 0.05 && covered < 0.9, "covered {covered}");
        let b = Imperfections { seed: 4, ..i }.mask();
        assert_ne!(a, b, "another seed moves it");
    }

    #[test]
    fn a_clean_surface_has_no_wear() {
        let m = Imperfections {
            size: 64,
            ..Default::default()
        }
        .mask();
        assert!(m.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn smudges_tile() {
        // The noise wraps: the first column continues from the last as
        // smoothly as any two neighbours do.
        let n = 128usize;
        let m = Imperfections {
            size: n as u32,
            smudges: 1.0,
            ..Default::default()
        }
        .mask();
        let step = |a: usize, b: usize| {
            (0..n)
                .map(|y| (m[y * n + a] - m[y * n + b]).abs())
                .sum::<f32>()
                / n as f32
        };
        let seam = step(n - 1, 0);
        let inside = (1..n).map(|x| step(x - 1, x)).sum::<f32>() / (n - 1) as f32;
        assert!(seam < 4.0 * inside + 1e-3, "seam {seam} against {inside}");
    }

    #[test]
    fn roughness_runs_from_base_to_worn() {
        let t = Imperfections {
            size: 64,
            ..Imperfections::handled(1)
        }
        .roughness_map(0.1, 0.5);
        let g: Vec<u8> = t.data.chunks(4).map(|p| p[1]).collect();
        let (lo, hi) = (*g.iter().min().unwrap(), *g.iter().max().unwrap());
        assert_eq!(lo, (0.1f32 * 255.0 + 0.5) as u8);
        assert!(
            hi > lo + 40 && hi <= (0.5f32 * 255.0 + 0.5) as u8,
            "{lo}..{hi}"
        );
    }

    #[test]
    fn gobos_pass_some_light_and_stop_some() {
        for g in [
            Gobo::Blinds {
                slats: 8,
                open: 0.5,
                softness: 0.1,
                angle: 0.3,
            },
            Gobo::Dapple {
                cover: 0.5,
                seed: 3,
            },
        ] {
            let t = gobo(64, g);
            let lit = t.data.chunks(4).filter(|p| p[0] > 200).count() as f32 / (64.0 * 64.0);
            assert!(lit > 0.1 && lit < 0.6, "{g:?}: {lit}");
            // The rim is dark.
            assert_eq!(t.data[0], 0);
        }
    }

    #[test]
    fn reliefs_make_unit_normals_that_lean_both_ways() {
        for r in [
            Relief::Knurl {
                pitch: 12,
                angle: 0.5,
            },
            Relief::Weave { threads: 8 },
            Relief::Brushed { seed: 2 },
        ] {
            let t = relief_normal_map(64, r, 8.0);
            let dec = |b: u8| b as f32 / 255.0 * 2.0 - 1.0;
            let (mut left, mut right) = (0, 0);
            for p in t.data.chunks(4) {
                let n = [dec(p[0]), dec(p[1]), dec(p[2])];
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                assert!((l - 1.0).abs() < 0.02 && n[2] > 0.0, "{r:?}: {n:?}");
                if n[0] < -0.05 {
                    left += 1
                }
                if n[0] > 0.05 {
                    right += 1
                }
            }
            assert!(left > 0 && right > 0, "{r:?}: flat");
        }
    }

    #[test]
    fn an_emboss_rises_where_the_mask_is() {
        let n = 32usize;
        let mask: Vec<f32> = (0..n * n)
            .map(|i| {
                if (i % n) > 8 && (i % n) < 24 && (i / n) > 8 && (i / n) < 24 {
                    1.0
                } else {
                    0.0
                }
            })
            .collect();
        let h = emboss_height(&mask, n as u32, 1.5, 1.0);
        assert!(h[16 * n + 16] > 0.9 && h[2 * n + 2] < 0.01);
        let d = emboss_height(&mask, n as u32, 1.5, -1.0);
        assert!(d[16 * n + 16] < -0.9);
    }

    #[test]
    fn stone_and_paper_vary_but_stay_near_their_base() {
        for maps in [
            travertine(64, 3, [0.62, 0.56, 0.48]),
            paper(64, 3, [0.6, 0.6, 0.6], 0.8),
        ] {
            let px: Vec<&[u8]> = maps.color.data.chunks(4).collect();
            let (lo, hi) = px
                .iter()
                .fold((255u8, 0u8), |(a, b), p| (a.min(p[1]), b.max(p[1])));
            assert!(hi > lo + 3, "flat colour {lo}..{hi}");
            assert!(hi < 245 && lo > 40, "too far from its base {lo}..{hi}");
            assert_eq!(maps.roughness.width, 64);
            assert_eq!(maps.normal.width, 64);
        }
    }

    #[test]
    fn a_radial_softbox_is_bright_in_the_middle() {
        let t = softbox_gradient(64, SoftboxFalloff::default());
        let at = |x: usize, y: usize| t.data[(y * 64 + x) * 4];
        assert_eq!(at(32, 32), 255);
        assert!(at(63, 32) < 110 && at(63, 32) > 80, "{}", at(63, 32));
        let strip = softbox_gradient(
            16,
            SoftboxFalloff::Linear {
                start: 1.0,
                end: 0.2,
            },
        );
        assert!(strip.data[0] > strip.data[15 * 16 * 4] + 150);
    }
}
