//! GlarePass, threers's own: the light a camera's aperture diffracts,
//! convolved over the frame through an FFT.
//!
//! The point spread function is the aperture's own: the squared magnitude
//! of its Fourier transform, worked out in closed form for a polygon of
//! straight blades (or a circle), a central obstruction and spider vanes,
//! then scaled by wavelength — red spreads further than blue — and summed
//! into RGB through the CIE 1931 observer. Its transform is the kernel; the
//! frame, scaled down into a power-of-two grid, is transformed on the GPU
//! (radix-2 Stockham passes, rows then columns, in 32-bit float targets),
//! multiplied by it and transformed back. The core of the PSF — inside the
//! first dark ring, or a grid cell if that is smaller — is left to the frame
//! itself, which already holds it at full resolution; what is added is the
//! rest: the rings, the spikes and any scatter.
//!
//! Where the PSF of a star in a photograph comes from, rather than bloom's
//! blur of what passes a threshold: every pixel diffracts, by its own
//! brightness, and a source a thousand times brighter throws spikes a
//! thousand times brighter, so they reach further across the frame.

use std::f64::consts::PI;

use super::basic::{out, Uniforms};
use crate::math::Color;
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext};
use crate::postprocessing::params::ParamValue;
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::{ensure, Target, INTERMEDIATE_FORMAT};
use crate::renderer::PostFxBlend;
use crate::utils::fft::{fft, fft2};

// ---- the aperture and its PSF (CPU) -----------------------------------------

/// A camera aperture: what [`glare_psf`] diffracts light through. Lengths
/// are in units of the aperture's radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aperture {
    /// Straight blades; below 3, a circle.
    pub blades: u32,
    /// The blades' turn, radians: a vertex at this angle.
    pub rotation: f32,
    /// A central obstruction's radius (a reflecting telescope's secondary
    /// mirror), 0 for none.
    pub obstruction: f32,
    /// Spider vanes holding the obstruction, evenly spaced from `rotation`.
    pub vanes: u32,
    pub vane_width: f32,
}

impl Default for Aperture {
    fn default() -> Self {
        Self {
            blades: 6,
            rotation: 0.0,
            obstruction: 0.0,
            vanes: 0,
            vane_width: 0.02,
        }
    }
}

/// The first zero of J1: a circle's first dark ring is at |k| R = this.
const AIRY_ZERO: f64 = 3.831_705_970_207_512;

/// Bessel J1, by the rational approximations of Numerical Recipes (§6.5),
/// good to 1e-8.
fn bessel_j1(x: f64) -> f64 {
    let ax = x.abs();
    if ax < 8.0 {
        let y = x * x;
        let a = x
            * (72362614232.0
                + y * (-7895059235.0
                    + y * (242396853.1
                        + y * (-2972611.439 + y * (15704.48260 + y * (-30.16036606))))));
        let b = 144725228442.0
            + y * (2300535178.0 + y * (18583304.74 + y * (99447.43394 + y * (376.9991397 + y))));
        a / b
    } else {
        let z = 8.0 / ax;
        let y = z * z;
        let xx = ax - 3.0 * std::f64::consts::FRAC_PI_4;
        let p = 1.0
            + y * (0.183105e-2
                + y * (-0.3516396496e-4 + y * (0.2457520174e-5 + y * (-0.240337019e-6))));
        let q = 0.04687499995
            + y * (-0.2002690873e-3
                + y * (0.8449199096e-5 + y * (-0.88228987e-6 + y * 0.105787412e-6)));
        let v = (std::f64::consts::FRAC_2_PI / ax).sqrt() * (xx.cos() * p - z * xx.sin() * q);
        if x < 0.0 {
            -v
        } else {
            v
        }
    }
}

/// A centred circle of radius `r`'s Fourier transform at |k|: 2π r² J1(kr)/(kr).
fn circle_ft(k: f64, r: f64) -> f64 {
    let x = k * r;
    if x < 1e-6 {
        PI * r * r
    } else {
        2.0 * PI * r * r * bessel_j1(x) / x
    }
}

/// A convex polygon's Fourier transform ∫ e^(−ik·x) dA at k ≠ 0, from the
/// divergence theorem: (i/|k|²) Σ_edges (k × e) e^(−ik·a) (1 − e^(−ik·e))/(ik·e)
/// for the edge e from a (counter-clockwise).
fn polygon_ft(verts: &[[f64; 2]], kx: f64, ky: f64) -> (f64, f64) {
    let k2 = kx * kx + ky * ky;
    let (mut re, mut im) = (0.0, 0.0);
    for j in 0..verts.len() {
        let a = verts[j];
        let b = verts[(j + 1) % verts.len()];
        let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
        let cross = kx * ey - ky * ex;
        let phi = kx * ex + ky * ey;
        let (er, ei) = if phi.abs() < 1e-6 {
            (1.0, -phi / 2.0)
        } else {
            (phi.sin() / phi, (phi.cos() - 1.0) / phi)
        };
        let pa = -(kx * a[0] + ky * a[1]);
        let (pr, pi) = (pa.cos(), pa.sin());
        re += cross * (pr * er - pi * ei);
        im += cross * (pr * ei + pi * er);
    }
    (-im / k2, re / k2)
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-6 {
        1.0
    } else {
        x.sin() / x
    }
}

impl Aperture {
    fn vertices(&self) -> Vec<[f64; 2]> {
        let n = self.blades;
        (0..n)
            .map(|j| {
                let t = self.rotation as f64 + 2.0 * PI * j as f64 / n as f64;
                [t.cos(), t.sin()]
            })
            .collect()
    }

    /// The opening's area.
    pub fn area(&self) -> f64 {
        self.transform(0.0, 0.0).0
    }

    /// The aperture's Fourier transform at k (radians per aperture radius).
    pub fn transform(&self, kx: f64, ky: f64) -> (f64, f64) {
        let k = (kx * kx + ky * ky).sqrt();
        let polygon = self.blades >= 3;
        let verts = if polygon { self.vertices() } else { Vec::new() };
        let (mut re, mut im) = if !polygon {
            (circle_ft(k, 1.0), 0.0)
        } else if k < 1e-9 {
            // The area: n/2 sin(2π/n) for a regular polygon in the unit circle.
            let n = self.blades as f64;
            (0.5 * n * (2.0 * PI / n).sin(), 0.0)
        } else {
            polygon_ft(&verts, kx, ky)
        };
        let ro = self.obstruction.clamp(0.0, 0.95) as f64;
        if ro > 0.0 {
            re -= circle_ft(k, ro);
        }
        // Vanes: rectangles from the obstruction out to the blades' inner
        // edge, subtracted (their crossings near the centre counted twice,
        // a vane-width squared each — too little to see).
        let outer = if polygon {
            (PI / self.blades as f64).cos()
        } else {
            1.0
        };
        let w = self.vane_width.max(0.0) as f64;
        if self.vanes > 0 && w > 0.0 && outer > ro {
            let len = outer - ro;
            let mid = 0.5 * (outer + ro);
            for j in 0..self.vanes {
                let t = self.rotation as f64 + 2.0 * PI * j as f64 / self.vanes as f64;
                let (dx, dy) = (t.cos(), t.sin());
                let along = kx * dx + ky * dy;
                let across = -kx * dy + ky * dx;
                let mag = len * w * sinc(along * len / 2.0) * sinc(across * w / 2.0);
                let phase = -(along * mid);
                re -= mag * phase.cos();
                im -= mag * phase.sin();
            }
        }
        (re, im)
    }
}

/// Wavelengths the PSF is summed over (nm), and each one's linear sRGB
/// weight for light of equal energy at every wavelength (the CIE 1931
/// observer, Wyman, Sloan and Shirley's fit), negative lobes clipped and
/// each channel then normalised to sum to 1.
fn spectral_weights(samples: usize) -> Vec<(f64, [f64; 3])> {
    let lobe = |x: f64, mu: f64, s1: f64, s2: f64| {
        let t = (x - mu) / if x < mu { s1 } else { s2 };
        (-0.5 * t * t).exp()
    };
    let mut out: Vec<(f64, [f64; 3])> = (0..samples)
        .map(|i| {
            let l = 400.0 + (i as f64 + 0.5) * 300.0 / samples as f64;
            let x = 1.056 * lobe(l, 599.8, 37.9, 31.0) + 0.362 * lobe(l, 442.0, 16.0, 26.7)
                - 0.065 * lobe(l, 501.1, 20.4, 26.2);
            let y = 0.821 * lobe(l, 568.8, 46.9, 40.5) + 0.286 * lobe(l, 530.9, 16.3, 31.1);
            let z = 1.217 * lobe(l, 437.0, 11.8, 36.0) + 0.681 * lobe(l, 459.0, 26.0, 13.8);
            let rgb = [
                3.2404542 * x - 1.5371385 * y - 0.4985314 * z,
                -0.9692660 * x + 1.8760108 * y + 0.0415560 * z,
                0.0556434 * x - 0.2040259 * y + 1.0572252 * z,
            ];
            (l, rgb.map(|c| c.max(0.0)))
        })
        .collect();
    for c in 0..3 {
        let sum: f64 = out.iter().map(|(_, w)| w[c]).sum();
        for (_, w) in &mut out {
            w[c] /= sum.max(1e-12);
        }
    }
    out
}

/// What shapes a [`glare_psf`]: the aperture, the first dark ring's radius
/// at 550 nm in grid cells (`size`), whether red spreads further than blue
/// (`spectral`), and how much of the light dust and haze scatter into a
/// broad halo (`scatter`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlareShape {
    pub aperture: Aperture,
    pub size: f32,
    pub spectral: bool,
    pub scatter: f32,
}

/// The cell `i` of an `n`-point grid as a displacement from cell 0, which
/// the grid wraps around: 0, 1, …, n/2 − 1, −n/2, …, −1.
fn wrap(i: usize, n: usize) -> f64 {
    if i < n / 2 {
        i as f64
    } else {
        i as f64 - n as f64
    }
}

/// The PSF on an `n × n` grid (n a power of two), centred on cell (0, 0)
/// and wrapping, as linear RGB: each channel of the whole PSF sums to 1,
/// and `core` — the part inside the first dark ring, or a cell if that is
/// smaller — is taken out, so what is returned sums to the share of the
/// light outside it. Row-major.
pub fn glare_psf(shape: &GlareShape, n: usize) -> Vec<[f32; 3]> {
    let s = (shape.size as f64).max(0.05);
    let ap = &shape.aperture;
    // k per cell at 550 nm: the first dark ring at `s` cells. A polygon's is
    // within a few percent of its circumscribed circle's.
    let k_per_cell = AIRY_ZERO / s;
    // Sub-cell samples while the core is smaller than two cells, so its
    // energy lands in the right cells rather than being point-sampled: all of
    // them near the core, where the light is; two a side out to 64 cells; one
    // beyond, where the rings are faint enough that their aliasing is lost.
    let sub_core = if s < 2.0 {
        (4.0 / s).ceil().min(8.0) as usize
    } else {
        1
    };
    let mut mono = vec![0.0f64; n * n];
    // The PSF is centrosymmetric (|F(−k)| = |F(k)| for a real aperture):
    // evaluate half the grid and mirror it.
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (wrap(x, n), wrap(y, n));
            let mirror = ((n - x) % n, (n - y) % n);
            let mirror_index = mirror.1 * n + mirror.0;
            let index = y * n + x;
            if mirror_index < index {
                mono[index] = mono[mirror_index];
                continue;
            }
            let r2 = dx * dx + dy * dy;
            let sub = if r2 < 64.0 {
                sub_core
            } else if r2 < 4096.0 {
                sub_core.min(2)
            } else {
                1
            };
            let mut acc = 0.0;
            for sy in 0..sub {
                for sx in 0..sub {
                    let ox = (sx as f64 + 0.5) / sub as f64 - 0.5;
                    let oy = (sy as f64 + 0.5) / sub as f64 - 0.5;
                    let (re, im) = ap.transform((dx + ox) * k_per_cell, (dy + oy) * k_per_cell);
                    acc += re * re + im * im;
                }
            }
            mono[index] = acc / (sub * sub) as f64;
        }
    }

    // Each wavelength's PSF is the 550 nm one stretched by λ / 550 —
    // bilinear from the grid, nothing past its edge — normalised to 1.
    let lerp_at = |fx: f64, fy: f64| -> f64 {
        let half = (n / 2) as f64;
        if fx.abs() >= half - 1.0 || fy.abs() >= half - 1.0 {
            return 0.0;
        }
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let at = |x: f64, y: f64| {
            let xi = (x as i64).rem_euclid(n as i64) as usize;
            let yi = (y as i64).rem_euclid(n as i64) as usize;
            mono[yi * n + xi]
        };
        let a = at(x0, y0) * (1.0 - tx) + at(x0 + 1.0, y0) * tx;
        let b = at(x0, y0 + 1.0) * (1.0 - tx) + at(x0 + 1.0, y0 + 1.0) * tx;
        a * (1.0 - ty) + b * ty
    };
    let weights = if shape.spectral {
        spectral_weights(8)
    } else {
        vec![(550.0, [1.0, 1.0, 1.0])]
    };
    let mut rgb = vec![[0.0f64; 3]; n * n];
    let mut layer = vec![0.0f64; n * n];
    for (lambda, w) in &weights {
        let stretch = 550.0 / lambda;
        let mut sum = 0.0;
        for y in 0..n {
            for x in 0..n {
                let v = if (stretch - 1.0).abs() < 1e-9 {
                    mono[y * n + x]
                } else {
                    lerp_at(wrap(x, n) * stretch, wrap(y, n) * stretch)
                };
                layer[y * n + x] = v;
                sum += v;
            }
        }
        let norm = 1.0 / sum.max(1e-300);
        for (px, v) in rgb.iter_mut().zip(&layer) {
            for c in 0..3 {
                px[c] += v * norm * w[c];
            }
        }
    }

    // Scatter: a halo holding `scatter` of the light, falling as the inverse
    // cube of distance past a radius of a few dark rings.
    let scatter = shape.scatter.clamp(0.0, 1.0) as f64;
    if scatter > 0.0 {
        let r0 = 4.0 * s.max(1.0);
        let halo: Vec<f64> = (0..n * n)
            .map(|i| {
                let (dx, dy) = (wrap(i % n, n), wrap(i / n, n));
                (1.0 + (dx * dx + dy * dy) / (r0 * r0)).powf(-1.5)
            })
            .collect();
        let total: f64 = halo.iter().sum();
        for (px, h) in rgb.iter_mut().zip(&halo) {
            for c in px.iter_mut() {
                *c = *c * (1.0 - scatter) + scatter * h / total;
            }
        }
    }

    // Out with the core.
    let rc = s.max(1.0);
    rgb.iter()
        .enumerate()
        .map(|(i, px)| {
            let r = (wrap(i % n, n).powi(2) + wrap(i / n, n).powi(2)).sqrt();
            let t = ((r - rc) / 1.0).clamp(0.0, 1.0);
            let keep = t * t * (3.0 - 2.0 * t);
            [
                (px[0] * keep) as f32,
                (px[1] * keep) as f32,
                (px[2] * keep) as f32,
            ]
        })
        .collect()
}

/// The kernel the GPU multiplies by: [`glare_psf`]'s transform per channel,
/// real (the PSF is centrosymmetric), with the inverse transform's 1/n²
/// folded in. RGBA, alpha unused.
pub fn glare_kernel(shape: &GlareShape, n: usize) -> Vec<[f32; 4]> {
    let psf = glare_psf(shape, n);
    let mut out = vec![[0.0f32; 4]; n * n];
    let scale = 1.0 / (n * n) as f64;
    let mut grid = vec![(0.0, 0.0); n * n];
    // Two channels in one complex transform: R + iG. Both transforms are
    // real (the PSF is symmetric), so R's is the real part and G's the
    // imaginary.
    for (g, p) in grid.iter_mut().zip(&psf) {
        *g = (p[0] as f64, p[1] as f64);
    }
    fft2(&mut grid, n, false);
    for (o, g) in out.iter_mut().zip(&grid) {
        o[0] = (g.0 * scale) as f32;
        o[1] = (g.1 * scale) as f32;
    }
    for (g, p) in grid.iter_mut().zip(&psf) {
        *g = (p[2] as f64, 0.0);
    }
    fft2(&mut grid, n, false);
    for (o, g) in out.iter_mut().zip(&grid) {
        o[2] = (g.0 * scale) as f32;
    }
    out
}

// ---- the convolution (GPU) ----------------------------------------------------

const FFT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
/// The grid's format when the FFT runs as post-fx draws (Metal): 32-bit, as
/// the pipelines' grids are.
const POSTFX_GRID_FORMAT: wgpu::TextureFormat = FFT_FORMAT;
const SLOT: u64 = 256;

const FFT_WGSL: &str = r#"
struct P { n: u32, stage: u32, axis: u32, sign: f32, region: vec2<f32>, pad: vec2<f32>, };
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<uniform> p: P;
@group(0) @binding(2) var kernel: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var frame: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn cmul(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x);
}

// The frame into the grid's corner, R + iG and B + i0 per texel; zero
// padding around it, so what spreads past an edge has room before it wraps.
@fragment
fn pack(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if (pos.x > p.region.x || pos.y > p.region.y) { return vec4<f32>(0.0); }
    let c = textureSampleLevel(frame, samp, pos.xy / p.region, 0.0);
    return vec4<f32>(c.rgb, 0.0);
}

// One radix-2 Stockham stage along a row (axis 0) or column (1): two
// complex values a texel, transformed together.
@fragment
fn stage(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = vec2<u32>(pos.xy);
    let o = select(c.x, c.y, p.axis == 1u);
    let ns = 1u << p.stage;
    let jmod = o % (2u * ns);
    let k = jmod % ns;
    let j = (o / (2u * ns)) * ns + k;
    var c0 = c;
    var c1 = c;
    if (p.axis == 0u) { c0.x = j; c1.x = j + p.n / 2u; } else { c0.y = j; c1.y = j + p.n / 2u; }
    let v0 = textureLoad(src, c0, 0);
    let v1 = textureLoad(src, c1, 0);
    let a = p.sign * 6.283185307 * f32(k) / f32(2u * ns);
    let w = vec2<f32>(cos(a), sin(a));
    let t = vec4<f32>(cmul(v1.xy, w), cmul(v1.zw, w));
    return select(v0 - t, v0 + t, jmod < ns);
}

// Times the kernel, each channel by its own: R's and G's transforms are
// separated from R + iG by its symmetry, Z(k) and conj Z(−k).
@fragment
fn multiply(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = vec2<u32>(pos.xy);
    let m = (vec2<u32>(p.n) - c) % vec2<u32>(p.n);
    let z = textureLoad(src, c, 0);
    let zm = textureLoad(src, m, 0);
    let k = textureLoad(kernel, c, 0);
    let zc = vec2<f32>(zm.x, -zm.y);
    let rg = k.r * 0.5 * (z.xy + zc) + k.g * 0.5 * (z.xy - zc);
    return vec4<f32>(rg, z.zw * k.b);
}

// The grid's corner back out as RGB.
@fragment
fn unpack(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let v = textureLoad(src, vec2<u32>(pos.xy), 0);
    return vec4<f32>(max(v.x, 0.0), max(v.y, 0.0), max(v.z, 0.0), 1.0);
}
"#;

struct GlareGpu {
    n: u32,
    region: (u32, u32),
    a: wgpu::TextureView,
    b: wgpu::TextureView,
    kernel_tex: wgpu::Texture,
    kernel: wgpu::TextureView,
    layout: wgpu::BindGroupLayout,
    pack: wgpu::RenderPipeline,
    stage: wgpu::RenderPipeline,
    multiply: wgpu::RenderPipeline,
    unpack: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    sampler: wgpu::Sampler,
    /// The bind groups reading A and B, for the frame texture they were made
    /// with (by target id).
    bind: Option<(u32, wgpu::BindGroup, wgpu::BindGroup)>,
}

impl std::fmt::Debug for GlareGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlareGpu").field("n", &self.n).finish()
    }
}

/// The uniform slots: pack, multiply, unpack, then each FFT stage —
/// forward rows, forward columns, inverse rows, inverse columns.
fn slot_count(log2n: u32) -> u64 {
    3 + 4 * log2n as u64
}

fn stage_slot(log2n: u32, inverse: bool, axis: u32, stage: u32) -> u64 {
    3 + (inverse as u64 * 2 + axis as u64) * log2n as u64 + stage as u64
}

impl GlareGpu {
    fn new(device: &wgpu::Device, n: u32) -> Self {
        let tex = |label| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: n,
                    height: n,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FFT_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let a = tex("threers glare fft a").create_view(&Default::default());
        let b = tex("threers glare fft b").create_view(&Default::default());
        let kernel_tex = tex("threers glare kernel");
        let kernel = kernel_tex.create_view(&Default::default());
        let unfilterable = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("threers glare"),
            entries: &[
                unfilterable(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(32),
                    },
                    count: None,
                },
                unfilterable(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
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
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("threers glare"),
            source: wgpu::ShaderSource::Wgsl(FFT_WGSL.into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("threers glare"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("threers glare"),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let log2n = n.trailing_zeros();
        Self {
            n,
            region: (0, 0),
            a,
            b,
            kernel_tex,
            kernel,
            pack: pipeline("pack", FFT_FORMAT),
            stage: pipeline("stage", FFT_FORMAT),
            multiply: pipeline("multiply", FFT_FORMAT),
            unpack: pipeline("unpack", INTERMEDIATE_FORMAT),
            layout,
            uniforms: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("threers glare"),
                size: slot_count(log2n) * SLOT,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("threers glare"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            bind: None,
        }
    }

    fn write_uniforms(&mut self, queue: &wgpu::Queue, region: (u32, u32)) {
        if self.region == region {
            return;
        }
        self.region = region;
        let log2n = self.n.trailing_zeros();
        let mut bytes = vec![0u8; (slot_count(log2n) * SLOT) as usize];
        let mut put = |slot: u64, stage: u32, axis: u32, sign: f32| {
            let o = (slot * SLOT) as usize;
            bytes[o..o + 4].copy_from_slice(&self.n.to_le_bytes());
            bytes[o + 4..o + 8].copy_from_slice(&stage.to_le_bytes());
            bytes[o + 8..o + 12].copy_from_slice(&axis.to_le_bytes());
            bytes[o + 12..o + 16].copy_from_slice(&sign.to_le_bytes());
            bytes[o + 16..o + 20].copy_from_slice(&(region.0 as f32).to_le_bytes());
            bytes[o + 20..o + 24].copy_from_slice(&(region.1 as f32).to_le_bytes());
        };
        for slot in 0..3 {
            put(slot, 0, 0, 0.0);
        }
        for inverse in [false, true] {
            for axis in 0..2 {
                for stage in 0..log2n {
                    let sign = if inverse { 1.0 } else { -1.0 };
                    put(stage_slot(log2n, inverse, axis, stage), stage, axis, sign);
                }
            }
        }
        queue.write_buffer(&self.uniforms, 0, &bytes);
    }

    fn upload_kernel(&self, queue: &wgpu::Queue, kernel: &[[f32; 4]]) {
        let mut bytes = Vec::with_capacity(kernel.len() * 16);
        for px in kernel {
            for v in px {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.kernel_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(self.n * 16),
                rows_per_image: Some(self.n),
            },
            wgpu::Extent3d {
                width: self.n,
                height: self.n,
                depth_or_array_layers: 1,
            },
        );
    }

    fn bind_groups(&mut self, device: &wgpu::Device, frame_id: u32, frame: &wgpu::TextureView) {
        if matches!(&self.bind, Some((id, _, _)) if *id == frame_id) {
            return;
        }
        let make = |src: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("threers glare"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(src),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.uniforms,
                            offset: 0,
                            size: wgpu::BufferSize::new(32),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&self.kernel),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(frame),
                    },
                ],
            })
        };
        let ga = make(&self.a);
        let gb = make(&self.b);
        self.bind = Some((frame_id, ga, gb));
    }

    /// Convolve `frame` (scaled into the grid's `region` corner) with the
    /// kernel, into `out` (`region`-sized).
    fn run(&self, device: &wgpu::Device, queue: &wgpu::Queue, out: &wgpu::TextureView) {
        let Some((_, read_a, read_b)) = &self.bind else {
            return;
        };
        let log2n = self.n.trailing_zeros();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("threers glare"),
        });
        let draw = |enc: &mut wgpu::CommandEncoder,
                    pipeline: &wgpu::RenderPipeline,
                    bind: &wgpu::BindGroup,
                    slot: u64,
                    target: &wgpu::TextureView| {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("threers glare"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(pipeline);
            rp.set_bind_group(0, bind, &[(slot * SLOT) as u32]);
            rp.draw(0..3, 0..1);
        };
        // The frame into A (through B's bind group: A is the attachment).
        draw(&mut enc, &self.pack, read_b, 0, &self.a);
        let mut in_a = true;
        let mut fft = |enc: &mut wgpu::CommandEncoder, inverse: bool| {
            for axis in 0..2 {
                for stage in 0..log2n {
                    let (bind, target) = if in_a {
                        (read_a, &self.b)
                    } else {
                        (read_b, &self.a)
                    };
                    draw(
                        enc,
                        &self.stage,
                        bind,
                        stage_slot(log2n, inverse, axis, stage),
                        target,
                    );
                    in_a = !in_a;
                }
            }
        };
        fft(&mut enc, false);
        let (bind, target) = if in_a {
            (read_a, &self.b)
        } else {
            (read_b, &self.a)
        };
        draw(&mut enc, &self.multiply, bind, 1, target);
        in_a = !in_a;
        let mut fft = |enc: &mut wgpu::CommandEncoder| {
            for axis in 0..2 {
                for stage in 0..log2n {
                    let (bind, target) = if in_a {
                        (read_a, &self.b)
                    } else {
                        (read_b, &self.a)
                    };
                    draw(
                        enc,
                        &self.stage,
                        bind,
                        stage_slot(log2n, true, axis, stage),
                        target,
                    );
                    in_a = !in_a;
                }
            }
        };
        fft(&mut enc);
        draw(
            &mut enc,
            &self.unpack,
            if in_a { read_a } else { read_b },
            2,
            out,
        );
        queue.submit([enc.finish()]);
    }
}

// ---- the pass ---------------------------------------------------------------

/// The diffraction of the camera's aperture over the whole frame,
/// threers's own: each pixel spreads by the aperture's point spread
/// function, convolved through an FFT (see the module docs).
///
/// `blades` straight blades (below 3, round) turned by `rotation`; a central
/// `obstruction` (radius, a fraction of the aperture's) held by `vanes`
/// spider vanes `vaneWidth` wide; `size` the first dark ring's radius at
/// 550 nm, in pixels of the frame (1.22 λ N over the pixel pitch, for
/// f-number N: about 1 px at f/8 with 6 µm pixels); `spectral` spreads red
/// further than blue, as diffraction does; `scatter` the share of light
/// dust and haze spread into a broad halo. `intensity` 1 adds the light
/// outside the core as the aperture diffracts it. The FFT grid is
/// `resolution` square (a power of two, 64–2048) with the frame scaled into
/// three quarters of it. On WebGPU and native wgpu the FFT runs through the
/// pass's own pipelines; on the Metal backend, as post-fx draws (the kinds
/// `GLARE_*`); 32-bit grids either way.
#[derive(Debug)]
pub struct GlarePass {
    pub state: PassState,
    pub props: Uniforms,
    chain: Vec<Option<Target>>,
    glare: Option<Target>,
    gpu: Option<GlareGpu>,
    kernel_for: Option<(u32, GlareShape)>,
    /// The grid and the kernel on a backend without raw wgpu (Metal).
    grids: [Option<Target>; 2],
    kernel_target: Option<Target>,
}

impl Default for GlarePass {
    fn default() -> Self {
        Self::new()
    }
}

impl GlarePass {
    pub fn new() -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            props: Uniforms::from_defaults(vec![
                ("intensity", Float(1.0)),
                ("size", Float(3.0)),
                ("blades", Int(6)),
                ("rotation", Float(0.0)),
                ("obstruction", Float(0.0)),
                ("vanes", Int(0)),
                ("vaneWidth", Float(0.02)),
                ("spectral", Bool(true)),
                ("scatter", Float(0.0)),
                ("resolution", Int(512)),
            ]),
            chain: Vec::new(),
            glare: None,
            gpu: None,
            kernel_for: None,
            grids: [None, None],
            kernel_target: None,
        }
    }

    /// The PSF's shape for a frame scaled by `scale` into the grid.
    fn shape(&self, scale: f32) -> GlareShape {
        let p = &self.props;
        GlareShape {
            aperture: Aperture {
                blades: p.f("blades").round().max(0.0) as u32,
                rotation: p.f("rotation"),
                obstruction: p.f("obstruction"),
                vanes: p.f("vanes").round().max(0.0) as u32,
                vane_width: p.f("vaneWidth"),
            },
            size: p.f("size") * scale,
            spectral: p.b("spectral"),
            scatter: p.f("scatter"),
        }
    }
}

fn finish(ctx: &mut PassContext<'_, '_>, state: &PassState, fx: Fx, write: &Target) {
    let dest = out(state, write);
    if state.clear && !state.render_to_screen {
        ctx.clear(dest, Color::BLACK, 0.0);
    }
    ctx.fx(fx.blend(PostFxBlend::Overwrite), dest);
}

impl Pass for GlarePass {
    pass_common!("GlarePass");
    super::common::prop_params!();

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let k = self.props.f("intensity");
        if k <= 0.0 {
            finish(ctx, &self.state, Fx::copy(read, 1.0), write);
            return;
        }
        let n = (self.props.f("resolution").round().max(64.0) as u32)
            .next_power_of_two()
            .min(2048);
        let (w, h) = read.size();
        let scale = (0.75 * n as f32 / w.max(h) as f32).min(1.0);
        let gw = ((w as f32 * scale).round() as u32).clamp(1, n);
        let gh = ((h as f32 * scale).round() as u32).clamp(1, n);

        // Halve the frame (2×2 box filters, as bilinear copies at half size
        // are) until the next halving would pass the grid's size.
        let mut src = read.clone();
        let mut i = 0;
        while src.width() >= 2 * gw && src.height() >= 2 * gh {
            if self.chain.len() <= i {
                self.chain.push(None);
            }
            let t = ctx.target(&mut self.chain[i], src.width() / 2, src.height() / 2);
            ctx.fx(
                Fx::copy(&src, 1.0).blend(PostFxBlend::Overwrite),
                Dest::Target(&t),
            );
            src = t;
            i += 1;
        }
        let glare = ctx.target(&mut self.glare, gw, gh);

        let shape = self.shape(scale);
        let kernel =
            (self.kernel_for != Some((n, shape))).then(|| glare_kernel(&shape, n as usize));
        if ctx.renderer.wgpu().is_none() {
            self.convolve_postfx(ctx, &src, &glare, n, (gw, gh), kernel);
            self.kernel_for = Some((n, shape));
            let fx = Fx::new(kinds::ADD_SCALED)
                .input(read)
                .depth(&glare)
                .linear_aux()
                .p2([k, k, k, 0.0]);
            finish(ctx, &self.state, fx, write);
            return;
        }
        let (Some(frame_rt), Some(out_rt)) = (src.wgpu_render_target(), glare.wgpu_render_target())
        else {
            finish(ctx, &self.state, Fx::copy(read, 1.0), write);
            return;
        };
        let renderer = ctx.renderer.wgpu().expect("checked above");
        let (device, queue) = {
            let (d, q) = renderer.gpu();
            (d.clone(), q.clone())
        };
        if self.gpu.as_ref().map(|g| g.n) != Some(n) {
            self.gpu = Some(GlareGpu::new(&device, n));
        }
        let gpu = self.gpu.as_mut().expect("made above");
        if let Some(kernel) = kernel {
            gpu.upload_kernel(&queue, &kernel);
            self.kernel_for = Some((n, shape));
        }
        gpu.write_uniforms(&queue, (gw, gh));
        gpu.bind_groups(&device, src.id(), &frame_rt.color_view);
        gpu.run(&device, &queue, &out_rt.color_view);

        let fx = Fx::new(kinds::ADD_SCALED)
            .input(read)
            .depth(&glare)
            .linear_aux()
            .p2([k, k, k, 0.0]);
        finish(ctx, &self.state, fx, write);
    }
}

impl GlarePass {
    /// The convolution as post-fx draws, for a backend without raw wgpu
    /// pipelines: `src` packed into an `n`-square grid, transformed, times
    /// the kernel, transformed back and unpacked into `glare`. `kernel`, when
    /// it changed, is uploaded first, in half floats — scaled by n² (the 1/n²
    /// comes back in the unpack), so they keep its precision.
    fn convolve_postfx(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        src: &Target,
        glare: &Target,
        n: u32,
        (gw, gh): (u32, u32),
        kernel: Option<Vec<[f32; 4]>>,
    ) {
        let grids = [
            ensure(&mut self.grids[0], ctx.renderer, n, n, POSTFX_GRID_FORMAT),
            ensure(&mut self.grids[1], ctx.renderer, n, n, POSTFX_GRID_FORMAT),
        ];
        let kt = ensure(
            &mut self.kernel_target,
            ctx.renderer,
            n,
            n,
            wgpu::TextureFormat::Rgba16Float,
        );
        if let Some(kernel) = kernel {
            let n2 = (n * n) as f32;
            let scaled: Vec<[f32; 4]> = kernel
                .iter()
                .map(|t| [t[0] * n2, t[1] * n2, t[2] * n2, 0.0])
                .collect();
            ctx.renderer.upload_render_target_f16(kt.id(), &scaled);
        }
        let draw = |kind: u32| Fx::new(kind).blend(PostFxBlend::Overwrite);
        // The frame goes in scaled by 1 / (its texels), so the transform's
        // sums stay near its mean brightness; the unpack undoes that and the
        // inverse transform's n².
        let s = 1.0 / (gw * gh) as f32;
        let p3 = [gw as f32, gh as f32, 1.0 / ((n * n) as f32 * s), s];
        ctx.fx(
            draw(kinds::GLARE_PACK).input(src).p3(p3),
            Dest::Target(&grids[0]),
        );
        let log2n = n.trailing_zeros();
        let fft = |ctx: &mut PassContext<'_, '_>, at: &mut usize, sign: f32| {
            for axis in 0..2 {
                for stage in 0..log2n {
                    ctx.fx(
                        draw(kinds::GLARE_STAGE).input(&grids[*at]).p2([
                            n as f32,
                            stage as f32,
                            axis as f32,
                            sign,
                        ]),
                        Dest::Target(&grids[1 - *at]),
                    );
                    *at = 1 - *at;
                }
            }
        };
        let mut at = 0;
        fft(ctx, &mut at, -1.0);
        ctx.fx(
            draw(kinds::GLARE_MULTIPLY)
                .input(&grids[at])
                .normal(&kt)
                .p2([n as f32, 0.0, 0.0, 0.0]),
            Dest::Target(&grids[1 - at]),
        );
        at = 1 - at;
        fft(ctx, &mut at, 1.0);
        ctx.fx(
            draw(kinds::GLARE_UNPACK).input(&grids[at]).p3(p3),
            Dest::Target(glare),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_matches_the_dft() {
        let n = 16;
        let x: Vec<(f64, f64)> = (0..n)
            .map(|i| {
                (
                    (i as f64 * 1.3).sin() + i as f64 * 0.1,
                    (i as f64 * 0.7).cos(),
                )
            })
            .collect();
        let mut y = x.clone();
        fft(&mut y, false);
        for (k, yk) in y.iter().enumerate() {
            let (mut re, mut im) = (0.0, 0.0);
            for (j, xj) in x.iter().enumerate() {
                let a = -2.0 * PI * (k * j) as f64 / n as f64;
                re += xj.0 * a.cos() - xj.1 * a.sin();
                im += xj.0 * a.sin() + xj.1 * a.cos();
            }
            assert!(
                (re - yk.0).abs() < 1e-9 && (im - yk.1).abs() < 1e-9,
                "bin {k}"
            );
        }
        fft(&mut y, true);
        for (a, b) in x.iter().zip(&y) {
            assert!((a.0 - b.0 / n as f64).abs() < 1e-9);
        }
    }

    /// The closed form against the integral over the opening, summed on a
    /// fine grid: a hexagon, a round aperture with an obstruction, vanes.
    #[test]
    fn aperture_transform_matches_its_integral() {
        let cases = [
            Aperture {
                blades: 6,
                rotation: 0.3,
                obstruction: 0.0,
                vanes: 0,
                vane_width: 0.0,
            },
            Aperture {
                blades: 0,
                rotation: 0.0,
                obstruction: 0.3,
                vanes: 0,
                vane_width: 0.0,
            },
            Aperture {
                blades: 0,
                rotation: 0.2,
                obstruction: 0.25,
                vanes: 3,
                vane_width: 0.08,
            },
        ];
        for ap in cases {
            let inside = |x: f64, y: f64| -> bool {
                let r = (x * x + y * y).sqrt();
                if ap.blades >= 3 {
                    let v = ap.vertices();
                    for j in 0..v.len() {
                        let (a, b) = (v[j], v[(j + 1) % v.len()]);
                        if (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]) < 0.0 {
                            return false;
                        }
                    }
                } else if r > 1.0 {
                    return false;
                }
                if r < ap.obstruction as f64 {
                    return false;
                }
                for j in 0..ap.vanes {
                    let t = ap.rotation as f64 + 2.0 * PI * j as f64 / ap.vanes as f64;
                    let along = x * t.cos() + y * t.sin();
                    let across = -x * t.sin() + y * t.cos();
                    if along > ap.obstruction as f64 && across.abs() < ap.vane_width as f64 / 2.0 {
                        return false;
                    }
                }
                true
            };
            for (kx, ky) in [(1.3, 0.4), (3.1, -2.2), (0.0, 0.0), (6.0, 1.0)] {
                let m = 900;
                let d = 2.0 / m as f64;
                let (mut re, mut im) = (0.0, 0.0);
                for i in 0..m {
                    for j in 0..m {
                        let (x, y) = (-1.0 + (i as f64 + 0.5) * d, -1.0 + (j as f64 + 0.5) * d);
                        if inside(x, y) {
                            let a = -(kx * x + ky * y);
                            re += a.cos() * d * d;
                            im += a.sin() * d * d;
                        }
                    }
                }
                let (ar, ai) = ap.transform(kx, ky);
                assert!(
                    (ar - re).abs() < 0.01 && (ai - im).abs() < 0.01,
                    "{ap:?} at ({kx}, {ky}): closed form ({ar}, {ai}), integral ({re}, {im})"
                );
            }
        }
    }

    /// The light on a ring around the PSF's centre, by angle: peaks where
    /// the spikes are.
    fn spikes(blades: u32, vanes: u32) -> usize {
        let n = 256;
        let shape = GlareShape {
            aperture: Aperture {
                blades,
                rotation: 0.0,
                obstruction: if vanes > 0 { 0.3 } else { 0.0 },
                vanes,
                vane_width: 0.04,
            },
            size: 3.0,
            spectral: false,
            scatter: 0.0,
        };
        let psf = glare_psf(&shape, n);
        let at = |a: f64| {
            let (fx, fy) = (40.0 * a.cos(), 40.0 * a.sin());
            let (x0, y0) = (fx.floor(), fy.floor());
            let (tx, ty) = (fx - x0, fy - y0);
            let v = |x: f64, y: f64| {
                let (x, y) = (
                    (x as i64).rem_euclid(n as i64),
                    (y as i64).rem_euclid(n as i64),
                );
                psf[y as usize * n + x as usize][1] as f64
            };
            (v(x0, y0) * (1.0 - tx) + v(x0 + 1.0, y0) * tx) * (1.0 - ty)
                + (v(x0, y0 + 1.0) * (1.0 - tx) + v(x0 + 1.0, y0 + 1.0) * tx) * ty
        };
        let steps = 1440;
        let raw: Vec<f64> = (0..steps)
            .map(|i| at(2.0 * PI * i as f64 / steps as f64))
            .collect();
        // Smoothed over ±4°: a spike's rings cross it, splitting its peak.
        let ring: Vec<f64> = (0..steps)
            .map(|i| {
                (0..33)
                    .map(|d| raw[(i + steps + d - 16) % steps])
                    .sum::<f64>()
                    / 33.0
            })
            .collect();
        let max = ring.iter().cloned().fold(0.0, f64::max);
        let mean = ring.iter().sum::<f64>() / steps as f64;
        if max < 4.0 * mean {
            return 0;
        }
        // Runs above a quarter of the brightest: the spikes, not their
        // side lobes.
        let hot = |i: usize| ring[i % steps] > 0.25 * max;
        (0..steps)
            .filter(|&i| hot(i) && !hot(i + steps - 1))
            .count()
    }

    /// One spike per blade for an even count, two for an odd one; a round
    /// aperture none; four vanes four (each throws two, opposite ones overlap).
    #[test]
    fn psf_spikes_follow_the_aperture() {
        assert_eq!(spikes(6, 0), 6);
        assert_eq!(spikes(5, 0), 10);
        assert_eq!(spikes(0, 0), 0);
        assert_eq!(spikes(0, 4), 4);
    }

    /// The whole PSF sums to 1, so what is left past the core is a share of
    /// the light: most of it in the core, some outside; red spreads
    /// further than blue.
    #[test]
    fn psf_keeps_the_light_outside_the_core() {
        let shape = GlareShape {
            aperture: Aperture::default(),
            size: 2.5,
            spectral: true,
            scatter: 0.0,
        };
        let n = 256;
        let psf = glare_psf(&shape, n);
        let sum = |c: usize| psf.iter().map(|p| p[c] as f64).sum::<f64>();
        for c in 0..3 {
            let s = sum(c);
            assert!(s > 0.02 && s < 0.5, "channel {c} keeps {s}");
        }
        // Far out, the red PSF is broader: more of its light past r = 20.
        let far = |c: usize| {
            psf.iter()
                .enumerate()
                .filter(|(i, _)| wrap(i % n, n).hypot(wrap(i / n, n)) > 20.0)
                .map(|(_, p)| p[c] as f64)
                .sum::<f64>()
        };
        assert!(far(0) > far(2) * 1.2, "red {} blue {}", far(0), far(2));
        // Scatter adds light outside the core.
        let hazy = glare_psf(
            &GlareShape {
                scatter: 0.2,
                ..shape
            },
            n,
        );
        let hazy_sum: f64 = hazy.iter().map(|p| p[1] as f64).sum();
        assert!(hazy_sum > sum(1) + 0.1, "scatter {hazy_sum} vs {}", sum(1));
    }

    /// The kernel is the PSF's transform: its value at frequency 0 is what
    /// the PSF sums to.
    #[test]
    fn kernel_dc_is_the_psf_sum() {
        let shape = GlareShape {
            aperture: Aperture::default(),
            size: 3.0,
            spectral: true,
            scatter: 0.0,
        };
        let n = 128;
        let psf = glare_psf(&shape, n);
        let kernel = glare_kernel(&shape, n);
        for c in 0..3 {
            let s: f64 = psf.iter().map(|p| p[c] as f64).sum();
            let dc = kernel[0][c] as f64 * (n * n) as f64;
            assert!((dc - s).abs() < 1e-4, "channel {c}: dc {dc}, sum {s}");
        }
    }
}
