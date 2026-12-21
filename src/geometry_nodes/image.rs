//! Texture graphs, as Substance Designer builds them: images made by
//! nodes — generated (noise, cells, tiles, gradients, shapes, or any field
//! sampled over the square), filtered (levels, blur, warp, gradient maps,
//! height to normal, curvature), blended — and used: sampled as a field to
//! displace or colour geometry, or turned into a texture for a material.
//!
//! Images are the compositor's [`Plate`]s: linear RGBA floats. Every image
//! is a square tile over UV 0…1 and wraps at its edges, so filters and
//! warps tile seamlessly.

use std::sync::Arc;

use super::field::{Field, FieldContext, PointContext};
use super::geometry::{PointCloud, Value};
use crate::compositing::Plate;
use crate::math::Vector3;

/// The largest image a node makes, pixels a side.
pub const MAX_SIZE: u32 = 4096;

fn size(n: u32) -> u32 {
    n.clamp(1, MAX_SIZE)
}

/// Each pixel from `f(u, v)` (the pixel's centre, 0…1, v up) as grey or
/// colour.
pub fn generate(n: u32, f: impl Fn(f32, f32) -> [f32; 4] + Sync) -> Plate {
    let n = size(n);
    let mut p = Plate::new(n, n);
    // Each pixel alone, so rows can go to threads in any order (with the
    // `parallel` feature, off wasm): a 4096² noise is 16.7M fBm calls.
    let row = |y: usize, out: &mut [f32]| {
        let v = 1.0 - (y as f32 + 0.5) / n as f32;
        for (x, px) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *px = f((x as f32 + 0.5) / n as f32, v);
        }
    };
    let width = n as usize * 4;
    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    {
        use rayon::prelude::*;
        p.rgba
            .par_chunks_mut(width)
            .enumerate()
            .for_each(|(y, out)| row(y, out));
    }
    #[cfg(not(all(feature = "parallel", not(target_arch = "wasm32"))))]
    p.rgba
        .chunks_mut(width)
        .enumerate()
        .for_each(|(y, out)| row(y, out));
    p
}

fn grey(x: f32) -> [f32; 4] {
    [x, x, x, 1.0]
}

/// A field evaluated over the square — `P` is `(u, v, 0)` — as an image:
/// every texture, formula and falloff becomes an image generator.
pub fn from_field(field: &Field, n: u32) -> Plate {
    let n = size(n);
    let positions: Vec<Vector3> = (0..n * n)
        .map(|k| {
            let (x, y) = (k % n, k / n);
            Vector3::new(
                (x as f32 + 0.5) / n as f32,
                1.0 - (y as f32 + 0.5) / n as f32,
                0.0,
            )
        })
        .collect();
    let values = field.evaluate(&PointContext(&PointCloud {
        positions: positions.into(),
        ..Default::default()
    }));
    let mut p = Plate::new(n, n);
    for (k, v) in values.iter().enumerate() {
        let c = match v {
            Value::Vector(c) => [c.x, c.y, c.z, 1.0],
            Value::Color(c) => *c,
            other => grey(other.as_float()),
        };
        p.rgba[k * 4..k * 4 + 4].copy_from_slice(&c);
    }
    p
}

/// Tiling fractal noise, `scale` cells across, from `seed`.
pub fn noise(n: u32, scale: f32, seed: u32) -> Plate {
    let s = scale.max(1.0).round();
    let off = Vector3::new(
        super::field::hash01(seed, 1, 0) * 100.0,
        super::field::hash01(seed, 1, 1) * 100.0,
        0.0,
    );
    // Tiles by blending the four wrapped copies across the square.
    generate(n, |u, v| {
        let at = |a: f32, b: f32| super::field::fbm(Vector3::new(a * s, b * s, 0.0) + off);
        let x = at(u, v) * (1.0 - u) * (1.0 - v)
            + at(u - 1.0, v) * u * (1.0 - v)
            + at(u, v - 1.0) * (1.0 - u) * v
            + at(u - 1.0, v - 1.0) * u * v;
        grey(x)
    })
}

/// Tiling Voronoi cells: distance to the nearest of `count`² jittered
/// points (or each cell's random grey).
pub fn cells(n: u32, count: u32, seed: u32, colour: bool) -> Plate {
    let c = count.clamp(1, 256) as i32;
    generate(n, |u, v| {
        let (gx, gy) = ((u * c as f32).floor() as i32, (v * c as f32).floor() as i32);
        let mut best = (f32::MAX, 0.0);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (cx, cy) = (gx + dx, gy + dy);
                let (wx, wy) = (cx.rem_euclid(c), cy.rem_euclid(c));
                let id = (wx + wy * c) as u32;
                let px = (cx as f32 + super::field::hash01(id, seed, 0)) / c as f32;
                let py = (cy as f32 + super::field::hash01(id, seed, 1)) / c as f32;
                let d = ((u - px).powi(2) + (v - py).powi(2)).sqrt() * c as f32;
                if d < best.0 {
                    best = (d, super::field::hash01(id, seed, 2));
                }
            }
        }
        grey(if colour { best.1 } else { best.0.min(1.0) })
    })
}

/// Tile Generator: `x`×`y` tiles (bricks when `offset` shifts every other
/// row), `gap` between them as a fraction of a tile, each tile a random
/// height from `1 − variation` to 1 — Substance's workhorse.
pub fn tiles(
    n: u32,
    x: u32,
    y: u32,
    gap: f32,
    offset: f32,
    bevel: f32,
    variation: f32,
    seed: u32,
) -> Plate {
    let (cx, cy) = (x.clamp(1, 256) as f32, y.clamp(1, 256) as f32);
    generate(n, |u, v| {
        let row = (v * cy).floor();
        let shift = if (row as i64).rem_euclid(2) == 1 {
            offset
        } else {
            0.0
        };
        let tu = u * cx + shift;
        let col = tu.floor();
        let (fx, fy) = (tu - col, v * cy - row);
        let id = ((col as i64).rem_euclid(x as i64) + (row as i64) * 1000) as u32;
        let h = 1.0 - variation * super::field::hash01(id, seed, 0);
        // Distance into the tile from its nearest edge, in tile units.
        let edge = fx.min(1.0 - fx).min(fy.min(1.0 - fy)) - gap * 0.5;
        if edge <= 0.0 {
            return grey(0.0);
        }
        let b = if bevel > 0.0 {
            (edge / bevel).min(1.0)
        } else {
            1.0
        };
        grey(h * b)
    })
}

/// A gradient: along U (`radial` false) or out from the centre.
pub fn gradient(n: u32, radial: bool) -> Plate {
    generate(n, |u, v| {
        grey(if radial {
            (1.0 - ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt() * 2.0).max(0.0)
        } else {
            u
        })
    })
}

/// A soft shape in the middle: a disc, a square, a ring.
pub fn shape(n: u32, kind: &str, size_: f32, softness: f32) -> Plate {
    generate(n, |u, v| {
        let (x, y) = ((u - 0.5) * 2.0, (v - 0.5) * 2.0);
        let d = match kind {
            "Square" => x.abs().max(y.abs()),
            "Ring" => ((x * x + y * y).sqrt() - size_ * 0.8).abs() + size_ * 0.8,
            _ => (x * x + y * y).sqrt(),
        };
        let s = size_.max(1e-3);
        let soft = softness.max(1e-4) * s;
        grey(((s - d) / soft).clamp(0.0, 1.0))
    })
}

/// The pixel at wrapped coordinates.
fn at(p: &Plate, x: i64, y: i64) -> [f32; 4] {
    let (w, h) = (p.width as i64, p.height as i64);
    let (x, y) = (x.rem_euclid(w), y.rem_euclid(h));
    let k = ((y * w + x) * 4) as usize;
    [p.rgba[k], p.rgba[k + 1], p.rgba[k + 2], p.rgba[k + 3]]
}

/// The image at UV `(u, v)`, bilinear, wrapping.
pub fn sample(p: &Plate, u: f32, v: f32) -> [f32; 4] {
    let x = u * p.width as f32 - 0.5;
    let y = (1.0 - v) * p.height as f32 - 0.5;
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (x0, y0) = (x0 as i64, y0 as i64);
    let (a, b, c, d) = (
        at(p, x0, y0),
        at(p, x0 + 1, y0),
        at(p, x0, y0 + 1),
        at(p, x0 + 1, y0 + 1),
    );
    [0, 1, 2, 3].map(|i| {
        (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy
    })
}

fn map(p: &Plate, f: impl Fn([f32; 4]) -> [f32; 4]) -> Plate {
    let mut out = p.clone();
    for px in out.rgba.chunks_mut(4) {
        let c = f([px[0], px[1], px[2], px[3]]);
        px.copy_from_slice(&c);
    }
    out
}

/// Levels: `in_low`…`in_high` stretched to `out_low`…`out_high`, through
/// `gamma`, on RGB.
pub fn levels(
    p: &Plate,
    in_low: f32,
    in_high: f32,
    gamma: f32,
    out_low: f32,
    out_high: f32,
) -> Plate {
    let g = 1.0 / gamma.max(1e-3);
    map(p, |c| {
        let f = |x: f32| {
            out_low
                + (out_high - out_low)
                    * (((x - in_low) / (in_high - in_low).max(1e-6)).clamp(0.0, 1.0)).powf(g)
        };
        [f(c[0]), f(c[1]), f(c[2]), c[3]]
    })
}

/// Invert: 1 − RGB.
pub fn invert(p: &Plate) -> Plate {
    map(p, |c| [1.0 - c[0], 1.0 - c[1], 1.0 - c[2], c[3]])
}

/// Gradient Map: the image's grey through colour stops (a Color Ramp).
pub fn gradient_map(p: &Plate, stops: &[(f32, [f32; 4])]) -> Plate {
    map(p, |c| {
        let t = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        super::texture::color_ramp(stops, t)
    })
}

/// A Gaussian blur that wraps, `radius` pixels.
pub fn blur(p: &Plate, radius: f32) -> Plate {
    if radius <= 0.0 {
        return p.clone();
    }
    let sigma = radius.max(0.3);
    let r = (sigma * 3.0).ceil() as i64;
    let k: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    let pass = |src: &Plate, dx: i64, dy: i64| -> Plate {
        let mut out = src.clone();
        for y in 0..src.height as i64 {
            for x in 0..src.width as i64 {
                let mut acc = [0.0f32; 4];
                for (j, w) in k.iter().enumerate() {
                    let o = j as i64 - r;
                    let c = at(src, x + dx * o, y + dy * o);
                    for i in 0..4 {
                        acc[i] += c[i] * w;
                    }
                }
                let at = ((y * src.width as i64 + x) * 4) as usize;
                for i in 0..4 {
                    out.rgba[at + i] = acc[i] / sum;
                }
            }
        }
        out
    };
    pass(&pass(p, 1, 0), 0, 1)
}

/// Warp: each pixel read from where the slope of `by`'s grey points,
/// `intensity` (in image widths) far — Substance's Directional/Slope Warp.
pub fn warp(p: &Plate, by: &Plate, intensity: f32) -> Plate {
    let n = p.width;
    let grey = |c: [f32; 4]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let mut out = p.clone();
    for y in 0..p.height {
        for x in 0..n {
            let (u, v) = (
                (x as f32 + 0.5) / n as f32,
                1.0 - (y as f32 + 0.5) / p.height as f32,
            );
            let e = 1.0 / by.width as f32;
            let gx = grey(sample(by, u + e, v)) - grey(sample(by, u - e, v));
            let gy = grey(sample(by, u, v + e)) - grey(sample(by, u, v - e));
            let c = sample(p, u + gx * intensity * 10.0, v + gy * intensity * 10.0);
            let k = ((y * n + x) * 4) as usize;
            out.rgba[k..k + 4].copy_from_slice(&c);
        }
    }
    out
}

/// How two images blend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendMode {
    Copy,
    Add,
    Subtract,
    Multiply,
    Screen,
    Overlay,
    Max,
    Min,
    Difference,
}

impl BlendMode {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "Copy" | "Mix" => BlendMode::Copy,
            "Add" => BlendMode::Add,
            "Subtract" => BlendMode::Subtract,
            "Multiply" => BlendMode::Multiply,
            "Screen" => BlendMode::Screen,
            "Overlay" => BlendMode::Overlay,
            "Max" | "Lighten" => BlendMode::Max,
            "Min" | "Darken" => BlendMode::Min,
            "Difference" => BlendMode::Difference,
            _ => return None,
        })
    }
}

/// Blend: `foreground` over `background` by `mode`, `opacity`, and the
/// grey of `mask` where given. Sizes may differ: the result is the
/// background's, the others sampled.
pub fn blend(
    foreground: &Plate,
    background: &Plate,
    mode: BlendMode,
    opacity: f32,
    mask: Option<&Plate>,
) -> Plate {
    let (w, h) = (background.width, background.height);
    let mut out = background.clone();
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (
                (x as f32 + 0.5) / w as f32,
                1.0 - (y as f32 + 0.5) / h as f32,
            );
            let f = sample(foreground, u, v);
            let k = ((y * w + x) * 4) as usize;
            let b = [
                out.rgba[k],
                out.rgba[k + 1],
                out.rgba[k + 2],
                out.rgba[k + 3],
            ];
            let m = mask.map(|m| {
                let c = sample(m, u, v);
                0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
            });
            let a = opacity * m.unwrap_or(1.0);
            for i in 0..3 {
                let r = match mode {
                    BlendMode::Copy => f[i],
                    BlendMode::Add => b[i] + f[i],
                    BlendMode::Subtract => b[i] - f[i],
                    BlendMode::Multiply => b[i] * f[i],
                    BlendMode::Screen => 1.0 - (1.0 - b[i]) * (1.0 - f[i]),
                    BlendMode::Overlay => {
                        if b[i] < 0.5 {
                            2.0 * b[i] * f[i]
                        } else {
                            1.0 - 2.0 * (1.0 - b[i]) * (1.0 - f[i])
                        }
                    }
                    BlendMode::Max => b[i].max(f[i]),
                    BlendMode::Min => b[i].min(f[i]),
                    BlendMode::Difference => (b[i] - f[i]).abs(),
                };
                out.rgba[k + i] = b[i] + (r - b[i]) * a;
            }
        }
    }
    out
}

/// Height to Normal: a tangent-space normal map (OpenGL: green up) from
/// the grey of a height image, `strength` steep.
pub fn height_to_normal(height: &Plate, strength: f32) -> Plate {
    let (w, h) = (height.width as i64, height.height as i64);
    let g = |x: i64, y: i64| {
        let c = at(height, x, y);
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    };
    let mut out = height.clone();
    for y in 0..h {
        for x in 0..w {
            let dx = (g(x + 1, y) - g(x - 1, y)) * strength * w as f32 / 64.0;
            let dy = (g(x, y - 1) - g(x, y + 1)) * strength * h as f32 / 64.0;
            let n = Vector3::new(-dx, -dy, 1.0).normalize();
            let k = ((y * w + x) * 4) as usize;
            out.rgba[k..k + 4].copy_from_slice(&[
                n.x * 0.5 + 0.5,
                n.y * 0.5 + 0.5,
                n.z * 0.5 + 0.5,
                1.0,
            ]);
        }
    }
    out
}

/// Curvature from height: grey 0.5 flat, lighter on ridges and edges,
/// darker in hollows — for edge wear and dirt.
pub fn curvature(height: &Plate, strength: f32) -> Plate {
    let (w, h) = (height.width as i64, height.height as i64);
    let g = |x: i64, y: i64| {
        let c = at(height, x, y);
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    };
    let mut out = height.clone();
    for y in 0..h {
        for x in 0..w {
            let lap = 4.0 * g(x, y) - g(x + 1, y) - g(x - 1, y) - g(x, y + 1) - g(x, y - 1);
            let v = (0.5 + lap * strength * w as f32 / 16.0).clamp(0.0, 1.0);
            let k = ((y * w + x) * 4) as usize;
            out.rgba[k..k + 4].copy_from_slice(&grey(v));
        }
    }
    out
}

/// Building an image-sampling field.
impl Field {
    /// The image at each element's UV — the vector field `uv` (its xy) —
    /// as a colour vector: Blender's Image Texture node.
    pub fn image(image: Arc<Plate>, uv: Field) -> Field {
        Field::Image {
            image,
            uv: Arc::new(uv),
        }
    }
}

pub(super) fn evaluate_image(image: &Plate, uv: &Field, ctx: &dyn FieldContext) -> Vec<Value> {
    uv.evaluate(ctx)
        .iter()
        .map(|t| {
            let t = t.as_vector();
            let c = sample(image, t.x, t.y);
            Value::Vector(Vector3::new(c[0], c[1], c[2]))
        })
        .collect()
}

/// The image as a texture for a material's map: sRGB-encoded colour, or
/// linear data (`linear`, for normal and roughness maps).
#[cfg(feature = "render")]
pub fn to_texture(p: &Plate, linear: bool) -> crate::textures::Texture {
    let bytes: Vec<u8> = if linear {
        p.rgba
            .iter()
            .map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect()
    } else {
        p.to_srgb8(1.0)
    };
    let format = if linear {
        crate::textures::TextureFormat::Rgba8Unorm
    } else {
        crate::textures::TextureFormat::Rgba8UnormSrgb
    };
    let mut t = crate::textures::Texture::new(p.width, p.height, format, bytes);
    t.flip_y = false;
    t.wrap_s = crate::textures::TextureWrap::Repeat;
    t.wrap_t = crate::textures::TextureWrap::Repeat;
    t
}
