//! A macro look-dev shot made entirely from generated assets, still and
//! animated: a strawberry poison dart frog (red body, blue legs, black
//! flecks) on a mossy branch among broad leaves, with a shallow depth of
//! field — and, over four seconds, breathing, blinking, a hop along the
//! branch and a look at the camera, with the motion around it simulated.
//!
//! **The assets**, all built here from code:
//!
//! - **the frog**: a signed distance field — body, head, eye sockets,
//!   jointed legs, toe pads, smooth-blended — meshed by surface nets; vertex colours painted by which part a
//!   point is nearest and by noise for the flecks; wet clearcoat over
//!   subsurface scattering;
//! - **the eyes**: glossy black spheres in their sockets;
//! - **the branch**: a cylinder with bark ridges and a knot, mossy on top;
//! - **the moss**: thousands of instanced tufts scattered over its upper
//!   side;
//! - **the plants**: one procedural leaf (bent, folded along its midrib),
//!   instanced into broad-leaf plants;
//! - **the textures**: procedural and tiling, baked at the quality's size —
//!   the frog's skin (granules and pores as a normal map, a colour detail
//!   map over its vertex colours, wetter crevices in a roughness map), bark
//!   (ridges, cracks, lichen) and the leaf (veins raised, glossy blade) —
//!   on UVs box-projected onto the generated meshes
//!   (`geometries::box_project_uvs`);
//! - **the canopy**: specks of light far behind, which the lens turns into
//!   bokeh.
//!
//! **The animation** is keyed (breathing, blinks, the hop's timing, the turn
//! of the head, the camera's push-in, focus kept on the eye); **the
//! dynamics** are simulated, frame by frame: the frog's flight a ballistic
//! arc, its squash and stretch a damped spring, the branch a damped
//! cantilever pushed down at take-off and landing, every leaf a damped
//! spring in gusty wind, every moss tuft one too, shaken by the wind and by
//! the branch.
//!
//! **Quality** (`QUALITY`): `draft` (480×320, 32 samples, coarse meshes,
//! 2 s), `standard` (the default: 960×640, 256 samples, 4 s) or `final`
//! (1920×1280, 1024 samples, the finest meshes, 4 s).
//!
//! ```text
//! cargo run --release --example dart_frog --features raytrace,parallel,native-codec
//! QUALITY=draft cargo run --release --example dart_frog --features raytrace,parallel,native-codec
//! GPU=1 ANIM=pt cargo run --release --example dart_frog --features raytrace,native-codec  # path-traced animation
//! ANIM=0 cargo run --release --example dart_frog --features raytrace,parallel             # stills only
//! ```
//!
//! Writes, into `out/`: `dart_frog_raster.png`, `dart_frog.png` (path
//! traced, denoised), `dart_frog_graded.png` (graded, the frog keyed out by
//! its Cryptomatte ID), `dart_frog.exr` (beauty, light-path passes, light
//! groups, Cryptomatte, utility passes), and the animation as
//! `dart_frog.mp4` (with `native-codec`) and `dart_frog_frames.png`, a
//! contact sheet of it.

use std::sync::Arc;
use threers::compositing::{cryptomatte_matte, Grade, Plate};
use threers::core::{BufferAttribute, ObjectId, ObjectKind};
use threers::geometries::{scatter_matrices, ConeGeometry, ScatterOptions, SphereGeometry};
use threers::lights::{HemisphereLight, Light, RectAreaLight, SpotLight};
use threers::math::{Matrix4, Quaternion};
use threers::raytrace::cryptomatte::crypto_id;
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};
use threers::sdf::{self, d3, Sdf3};
use threers::textures::{Texture, TextureFormat};
use threers::{
    encode_png, BasicMaterial, BufferGeometry, Color, InstancedMesh, Material, Mesh, Object3D,
    PerspectiveCamera, PhysicalMaterial, Scene, StandardMaterial, Vector3,
};

// ---------------------------------------------------------------- quality

#[derive(Debug, Clone, Copy)]
struct Quality {
    name: &'static str,
    width: u32,
    height: u32,
    /// Samples a pixel for the stills, and for a path-traced animation.
    spp: u32,
    anim_spp: u32,
    /// The frog's and the branch's mesh cells, world units.
    frog_cell: f32,
    branch_cell: f32,
    /// Moss tufts and leaves per plant, scaled.
    moss: f32,
    /// The side of the procedural textures.
    texture: u32,
    seconds: f32,
    fps: u32,
}

fn quality() -> Quality {
    match std::env::var("QUALITY").as_deref() {
        Ok("draft") => Quality {
            name: "draft",
            width: 480,
            height: 320,
            spp: 32,
            anim_spp: 8,
            frog_cell: 0.01,
            branch_cell: 0.03,
            moss: 0.5,
            texture: 512,
            seconds: 2.0,
            fps: 24,
        },
        Ok("final") => Quality {
            name: "final",
            width: 1920,
            height: 1280,
            spp: 1024,
            anim_spp: 128,
            frog_cell: 0.0045,
            branch_cell: 0.014,
            moss: 1.6,
            texture: 2048,
            seconds: 4.0,
            fps: 30,
        },
        _ => Quality {
            name: "standard",
            width: 960,
            height: 640,
            spp: 256,
            anim_spp: 32,
            frog_cell: 0.0065,
            branch_cell: 0.02,
            moss: 1.0,
            texture: 1024,
            seconds: 4.0,
            fps: 24,
        },
    }
}

// ---------------------------------------------------------------- noise

fn hash3(x: i32, y: i32, z: i32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^ (h >> 15)
}

fn rand3(x: i32, y: i32, z: i32, k: u32) -> f32 {
    (hash3(x, y, z).wrapping_add(k.wrapping_mul(0x9e37_79b9)) >> 8) as f32 / (1u32 << 24) as f32
}

/// Smooth value noise in about [-1, 1].
fn noise(p: Vector3) -> f32 {
    let (fx, fy, fz) = (p.x.floor(), p.y.floor(), p.z.floor());
    let (ix, iy, iz) = (fx as i32, fy as i32, fz as i32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v, w) = (s(p.x - fx), s(p.y - fy), s(p.z - fz));
    let c = |dx: i32, dy: i32, dz: i32| rand3(ix + dx, iy + dy, iz + dz, 0) * 2.0 - 1.0;
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    lerp(
        lerp(
            lerp(c(0, 0, 0), c(1, 0, 0), u),
            lerp(c(0, 1, 0), c(1, 1, 0), u),
            v,
        ),
        lerp(
            lerp(c(0, 0, 1), c(1, 0, 1), u),
            lerp(c(0, 1, 1), c(1, 1, 1), u),
            v,
        ),
        w,
    )
}

fn fbm(p: Vector3, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut q) = (0.0, 0.5, p);
    for _ in 0..octaves {
        sum += amp * noise(q);
        q = q * 2.03 + Vector3::new(1.7, 9.2, 3.1);
        amp *= 0.5;
    }
    sum
}

// ---------------------------------------------------------------- textures

/// Value noise that tiles every `period` cells.
fn pnoise(x: f32, y: f32, period: i32) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (ix, iy) = (fx as i32, fy as i32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v) = (s(x - fx), s(y - fy));
    let c = |dx: i32, dy: i32| {
        rand3(
            (ix + dx).rem_euclid(period),
            (iy + dy).rem_euclid(period),
            period,
            0,
        ) * 2.0
            - 1.0
    };
    let a = c(0, 0) + (c(1, 0) - c(0, 0)) * u;
    let b = c(0, 1) + (c(1, 1) - c(0, 1)) * u;
    a + (b - a) * v
}

/// Fractal sums of `pnoise`, each octave tiling too.
fn pfbm(x: f32, y: f32, period: i32, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut f) = (0.0, 0.5, 1);
    for _ in 0..octaves {
        sum += amp * pnoise(x * f as f32, y * f as f32, period * f);
        f *= 2;
        amp *= 0.5;
    }
    sum
}

/// Worley F1 on a grid of `period` cells that tiles.
fn pworley(x: f32, y: f32, period: i32) -> f32 {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let mut best = f32::MAX;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (cx, cy) = (ix + dx, iy + dy);
            let (wx, wy) = (cx.rem_euclid(period), cy.rem_euclid(period));
            let q = (
                cx as f32 + rand3(wx, wy, 0, 1),
                cy as f32 + rand3(wx, wy, 0, 2),
            );
            best = best.min((q.0 - x).powi(2) + (q.1 - y).powi(2));
        }
    }
    best.sqrt()
}

/// A texture `size` square from `f(u, v)` (v up, as UVs are), linear RGBA
/// in 0–1, stored sRGB-encoded (`srgb`, for colour) or as it is (data), set
/// to tile.
fn bake(size: u32, srgb: bool, f: impl Fn(f32, f32) -> [f32; 4] + Sync) -> Arc<Texture> {
    let enc = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        let c = if srgb {
            if c <= 0.003_130_8 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            }
        } else {
            c
        };
        (c * 255.0).round() as u8
    };
    let mut data = vec![0u8; (size * size * 4) as usize];
    for (y, row) in data.chunks_mut((size * 4) as usize).enumerate() {
        for x in 0..size as usize {
            let (u, v) = (
                (x as f32 + 0.5) / size as f32,
                1.0 - (y as f32 + 0.5) / size as f32,
            );
            let c = f(u, v);
            row[x * 4..x * 4 + 4].copy_from_slice(&[
                enc(c[0]),
                enc(c[1]),
                enc(c[2]),
                (c[3].clamp(0.0, 1.0) * 255.0).round() as u8,
            ]);
        }
    }
    let mut t = Texture::new(
        size,
        size,
        if srgb {
            TextureFormat::Rgba8UnormSrgb
        } else {
            TextureFormat::Rgba8Unorm
        },
        data,
    );
    t.wrap_s = threers::textures::TextureWrap::Repeat;
    t.wrap_t = threers::textures::TextureWrap::Repeat;
    Arc::new(t)
}

/// A tangent-space normal map (OpenGL convention, as three.js reads them)
/// from a height field `h(u, v)` that tiles, `strength` its slope's scale.
fn normal_map(size: u32, strength: f32, h: impl Fn(f32, f32) -> f32 + Sync) -> Arc<Texture> {
    let e = 1.0 / size as f32;
    bake(size, false, |u, v| {
        let du = (h(u + e, v) - h(u - e, v)) / (2.0 * e);
        let dv = (h(u, v + e) - h(u, v - e)) / (2.0 * e);
        let n = Vector3::new(
            -du * strength * e * size as f32 / 64.0,
            -dv * strength * e * size as f32 / 64.0,
            1.0,
        )
        .normalize();
        [n.x * 0.5 + 0.5, n.y * 0.5 + 0.5, n.z * 0.5 + 0.5, 1.0]
    })
}

/// The frog's skin, a tile 0.25 units across: low granules on a cell
/// pattern, fine pores between; wetter (glossier) down in the crevices.
struct SkinMaps {
    color: Arc<Texture>,
    normal: Arc<Texture>,
    roughness: Arc<Texture>,
}

fn skin_height(u: f32, v: f32) -> f32 {
    let cells = 9;
    let f1 = pworley(u * cells as f32, v * cells as f32, cells);
    let granule = (1.0 - (f1 * 1.15).min(1.0)).powf(1.4);
    let pores = pfbm(u * 32.0, v * 32.0, 32, 2);
    granule * 0.85 + pores * 0.08
}

fn skin_maps(size: u32) -> SkinMaps {
    SkinMaps {
        // A multiplier of the vertex colours: near white, a little lighter on
        // the granules' tops, darker in the pores, mottled.
        color: bake(size, true, |u, v| {
            let h = skin_height(u, v);
            let mottle = pfbm(u * 6.0, v * 6.0, 6, 3);
            let k = (0.86 + 0.18 * h + 0.1 * mottle).clamp(0.0, 1.2);
            [k, k * 0.98, k * 0.96, 1.0]
        }),
        normal: normal_map(size, 2.2, skin_height),
        // Green channel, as three.js's `roughnessMap`.
        roughness: bake(size, false, |u, v| {
            let r = 0.22 + 0.28 * skin_height(u, v) + 0.06 * pfbm(u * 12.0, v * 12.0, 12, 2);
            [r, r, r, 1.0]
        }),
    }
}

/// Bark, a tile 0.8 units across with the grain along U (the branch's
/// length): ridges broken by cracks, flecked with pale lichen.
fn bark_height(u: f32, v: f32) -> f32 {
    let warp = pfbm(u * 2.0, v * 4.0, 4, 3) * 1.5;
    let ridges = (1.0 - (((v * 7.0 + warp) * std::f32::consts::PI).sin()).abs()).powf(0.6);
    let cracks = (pworley(u * 3.0, v * 10.0, 10) * 2.0).min(1.0);
    ridges * 0.7 + cracks * 0.3 + pfbm(u * 24.0, v * 24.0, 24, 2) * 0.1
}

fn bark_maps(size: u32) -> SkinMaps {
    SkinMaps {
        color: bake(size, true, |u, v| {
            let h = bark_height(u, v);
            let lichen = (pfbm(u * 5.0, v * 5.0, 5, 4) * 2.2 - 0.25).clamp(0.0, 1.0);
            let base = 0.75 + 0.5 * h;
            let c = [base * 1.0, base * 0.92, base * 0.82];
            let pale = [1.6, 1.75, 1.45];
            [
                c[0] + (pale[0] - c[0]) * lichen * 0.6,
                c[1] + (pale[1] - c[1]) * lichen * 0.6,
                c[2] + (pale[2] - c[2]) * lichen * 0.6,
                1.0,
            ]
        }),
        normal: normal_map(size, 3.0, bark_height),
        roughness: bake(size, false, |u, v| {
            let r = 0.7 + 0.25 * bark_height(u, v);
            [r, r, r, 1.0]
        }),
    }
}

// ---------------------------------------------------------------- the frog

/// The frog's parts, in its own space: head toward +X, up +Y, sitting on
/// y = 0. `body` is the trunk and head; `limbs` the legs and toes.
struct FrogParts {
    body: f32,
    limbs: f32,
}

fn mirror(p: Vector3) -> Vector3 {
    Vector3::new(p.x, p.y, p.z.abs())
}

/// Where the eyes sit (the +Z one; mirrored), and how big they are.
const EYE: (f32, f32, f32, f32) = (0.57, 0.73, 0.29, 0.12);

fn frog_parts(p: Vector3) -> FrogParts {
    let q = mirror(p);
    let v = |x: f32, y: f32, z: f32| Vector3::new(x, y, z);
    // A squat trunk tipped up toward the head, which the front legs prop up.
    let tilt = |p: Vector3, c: Vector3, a: f32| {
        let d = p - c;
        Vector3::new(
            d.x * a.cos() + d.y * a.sin(),
            -d.x * a.sin() + d.y * a.cos(),
            d.z,
        )
    };
    let trunk = d3::ellipsoid(tilt(p, v(-0.12, 0.36, 0.0), 0.28), v(0.55, 0.32, 0.4));
    let head = d3::ellipsoid(p - v(0.5, 0.54, 0.0), v(0.36, 0.23, 0.37));
    let snout = d3::ellipsoid(p - v(0.8, 0.49, 0.0), v(0.16, 0.12, 0.22));
    let mut body = sdf::smooth_union(sdf::smooth_union(trunk, head, 0.2), snout, 0.12);
    // Sockets the eyes sit in, high on the sides of the head.
    let (ex, ey, ez, er) = EYE;
    body = sdf::smooth_union(
        body,
        d3::sphere(q - v(ex - 0.02, ey - 0.03, ez - 0.03), er * 1.05),
        0.07,
    );
    // Front legs, nearly straight: shoulder, elbow, wrist; four fingers with
    // round pads, spread forward.
    let mut limbs = d3::tapered_capsule(q, v(0.36, 0.36, 0.27), v(0.46, 0.17, 0.44), 0.085, 0.065);
    limbs = sdf::smooth_union(
        limbs,
        d3::tapered_capsule(q, v(0.46, 0.17, 0.44), v(0.62, 0.035, 0.47), 0.065, 0.05),
        0.05,
    );
    for k in 0..4 {
        let a = -0.9 + 0.55 * k as f32;
        let tip = v(0.62 + 0.17 * a.cos(), 0.03, 0.47 + 0.17 * a.sin());
        limbs = sdf::smooth_union(
            limbs,
            d3::capsule(q, v(0.62, 0.035, 0.47), tip, 0.02),
            0.025,
        );
        limbs = sdf::smooth_union(limbs, d3::sphere(q - tip, 0.036), 0.015);
    }
    // Hind legs, folded: thigh forward and out, shin back, a long foot.
    limbs = sdf::smooth_union(
        limbs,
        d3::tapered_capsule(q, v(-0.5, 0.26, 0.3), v(-0.12, 0.2, 0.64), 0.13, 0.085),
        0.06,
    );
    limbs = sdf::smooth_union(
        limbs,
        d3::tapered_capsule(q, v(-0.12, 0.2, 0.64), v(-0.58, 0.09, 0.6), 0.085, 0.05),
        0.05,
    );
    limbs = sdf::smooth_union(
        limbs,
        d3::tapered_capsule(q, v(-0.58, 0.09, 0.6), v(-0.36, 0.03, 0.82), 0.05, 0.035),
        0.04,
    );
    for k in 0..5 {
        let a = -0.25 + 0.36 * k as f32;
        let tip = v(-0.36 + 0.26 * a.cos(), 0.03, 0.82 + 0.26 * a.sin());
        limbs = sdf::smooth_union(
            limbs,
            d3::capsule(q, v(-0.36, 0.03, 0.82), tip, 0.018),
            0.025,
        );
        limbs = sdf::smooth_union(limbs, d3::sphere(q - tip, 0.034), 0.015);
    }
    FrogParts { body, limbs }
}

fn frog_sdf(p: Vector3) -> f32 {
    // The granular skin is in the normal map (`skin_maps`); the field is
    // the smooth form.
    let parts = frog_parts(p);
    sdf::smooth_union(parts.body, parts.limbs, 0.12)
}

/// Linear albedo at a point of the frog's skin.
fn frog_color(p: Vector3) -> Vector3 {
    let parts = frog_parts(p);
    let red = Vector3::new(0.62, 0.025, 0.018);
    let blue = Vector3::new(0.006, 0.02, 0.5);
    // Legs blue, blending into the red over a short band at the hips.
    let t = ((parts.body - parts.limbs) * 14.0 + 0.5).clamp(0.0, 1.0);
    let mut c = red * (1.0 - t) + blue * t;
    // Black flecks, scattered: denser on the legs.
    let fleck = fbm(p * 7.0, 3) + 0.15 * t;
    if fleck > 0.32 {
        let k = ((fleck - 0.32) * 12.0).clamp(0.0, 1.0);
        c = c * (1.0 - 0.9 * k);
    }
    // A lighter, warmer belly.
    if p.y < 0.2 && t < 0.5 {
        c = c * 1.15 + Vector3::new(0.04, 0.01, 0.0);
    }
    c
}

fn frog_geometry(cell: f32) -> BufferGeometry {
    let field = |p: Vector3| frog_sdf(p);
    let nets = field.to_surface_nets(
        cell,
        Vector3::new(-1.0, -0.05, -1.15),
        Vector3::new(1.05, 0.95, 1.15),
    );
    let mut g = nets.to_geometry();
    let colors: Vec<f32> = g
        .get_attribute("position")
        .unwrap()
        .array
        .chunks(3)
        .flat_map(|v| {
            let c = frog_color(Vector3::new(v[0], v[1], v[2]));
            [c.x, c.y, c.z]
        })
        .collect();
    g.set_attribute("color", BufferAttribute::new(colors, 3));
    // UVs for the skin's tiling maps: four tiles a unit.
    threers::geometries::box_project_uvs(&mut g, 4.0);
    g
}

/// How much each vertex of the frog breathes: the throat (under the head,
/// fast) and the flanks (slow). Two weights a vertex.
fn breath_weights(g: &BufferGeometry) -> Vec<[f32; 2]> {
    g.get_attribute("position")
        .unwrap()
        .array
        .chunks(3)
        .map(|v| {
            let p = Vector3::new(v[0], v[1], v[2]);
            let throat = {
                let r = p - Vector3::new(0.55, 0.3, 0.0);
                let d = Vector3::new(r.x / 0.26, r.y / 0.16, r.z / 0.28);
                (1.0 - d.length()).max(0.0).powi(2) * if p.y < 0.45 { 1.0 } else { 0.0 }
            };
            let flank = {
                let r = p - Vector3::new(-0.15, 0.35, 0.0);
                let d = Vector3::new(r.x / 0.55, r.y / 0.35, r.z / 0.42);
                (1.2 - d.length()).clamp(0.0, 1.0)
            };
            [throat, flank]
        })
        .collect()
}

// ---------------------------------------------------------------- the branch

fn branch_sdf(p: Vector3) -> f32 {
    // Along X, top at y = 0, sagging a little; bark ridges run along it.
    let sag = 0.05 * (p.x * 0.4).sin();
    let r = 0.38 + 0.02 * (p.x * 0.7).sin();
    let c = Vector3::new(0.0, -r + sag, 0.0);
    let radial = ((p.y - c.y).powi(2) + p.z.powi(2)).sqrt();
    let angle = p.z.atan2(p.y - c.y);
    let ridges = 0.012 * (angle * 14.0 + fbm(Vector3::new(p.x * 0.8, angle, 0.0), 2) * 3.0).sin()
        + 0.02 * fbm(Vector3::new(p.x * 3.0, angle * 2.0, 1.0), 3);
    let d = radial - r - ridges;
    // A knot.
    let knot = d3::ellipsoid(
        p - Vector3::new(-1.6, -0.12, -0.33),
        Vector3::new(0.18, 0.14, 0.14),
    );
    sdf::smooth_union(d, knot, 0.1).max(p.x.abs() - 4.5)
}

fn branch_geometry(cell: f32) -> BufferGeometry {
    let field = |p: Vector3| branch_sdf(p);
    let mut g = field
        .to_surface_nets(
            cell,
            Vector3::new(-4.6, -1.0, -0.55),
            Vector3::new(4.6, 0.12, 0.55),
        )
        .to_geometry();
    // Bark brown, with moss on top: the more a point faces up, the greener,
    // broken up by noise.
    let pos = g.get_attribute("position").unwrap().array.clone();
    let nrm = g.get_attribute("normal").unwrap().array.clone();
    let colors: Vec<f32> = pos
        .chunks(3)
        .zip(nrm.chunks(3))
        .flat_map(|(v, n)| {
            let p = Vector3::new(v[0], v[1], v[2]);
            let bark = Vector3::new(0.09, 0.06, 0.04) * (0.7 + 0.5 * (fbm(p * 6.0, 3) + 0.5));
            let moss = Vector3::new(0.08, 0.16, 0.03) * (0.8 + 0.4 * fbm(p * 9.0, 2));
            let m = ((n[1] - 0.35) * 3.0 + fbm(p * 2.5, 3) * 2.0).clamp(0.0, 1.0);
            let c = bark * (1.0 - m) + moss * m;
            [c.x, c.y, c.z]
        })
        .collect();
    g.set_attribute("color", BufferAttribute::new(colors, 3));
    // UVs for the bark's tiling maps: a tile every 0.8 units.
    threers::geometries::box_project_uvs(&mut g, 1.25);
    g
}

// ---------------------------------------------------------------- the plants

/// A broad leaf, 1 long and about 0.42 wide: tip at +Y, folded along its
/// midrib and drooping toward the tip, UVs across (u) and along (v).
fn leaf_geometry() -> BufferGeometry {
    let (nu, nv) = (8usize, 24usize);
    let (mut pos, mut uv, mut index) = (Vec::new(), Vec::new(), Vec::new());
    for j in 0..=nv {
        let t = j as f32 / nv as f32;
        // Wide near the base, to a point: a broad lance.
        let half = 0.21
            * (std::f32::consts::PI * t.powf(0.75))
                .sin()
                .max(0.0)
                .powf(0.8);
        let droop = 0.25 * t * t;
        for i in 0..=nu {
            let s = i as f32 / nu as f32 * 2.0 - 1.0;
            let x = s * half;
            let fold = 0.12 * s.abs() * half;
            pos.extend([x, t, fold - droop]);
            uv.extend([i as f32 / nu as f32, t]);
        }
    }
    let row = (nu + 1) as u32;
    for j in 0..nv as u32 {
        for i in 0..nu as u32 {
            let (a, b) = (j * row + i, (j + 1) * row + i);
            index.extend([a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(pos, 3));
    g.set_attribute("uv", BufferAttribute::new(uv, 2));
    g.set_index(index);
    threers::utils::compute_vertex_normals(&mut g);
    g
}

/// How raised the leaf's veins are at `(u, v)` (u across, v along): the
/// midrib, the veins off it toward the margin, finer ones between.
fn leaf_veins(u: f32, v: f32) -> f32 {
    let across = (u - 0.5).abs() * 2.0;
    let midrib = (1.0 - across * 30.0).clamp(0.0, 1.0);
    let phase = v * 14.0 - across * 3.0;
    let vein =
        (1.0 - (phase - phase.round()).abs() * 14.0).clamp(0.0, 1.0) * (1.0 - across).powf(0.5);
    let fine = (pfbm(u * 40.0, v * 60.0, 40, 2) * 3.0).abs().min(1.0);
    (midrib + 0.6 * vein + 0.12 * (1.0 - fine)).min(1.0)
}

/// The leaf's maps: green, lighter along its veins and yellowing a little at
/// the margin; veins raised; a glossy blade with rougher veins.
fn leaf_maps(size: u32) -> SkinMaps {
    SkinMaps {
        color: bake(size, true, |u, v| {
            let across = (u - 0.5).abs() * 2.0;
            let mottle = 0.5 + 0.5 * pfbm(u * 12.0, v * 20.0, 12, 3);
            let light = leaf_veins(u, v);
            let edge = (across - 0.8).clamp(0.0, 0.2) * 2.0;
            [
                0.05 + 0.03 * mottle + light * 0.1 + edge * 0.1,
                0.15 + 0.07 * mottle + light * 0.16 + edge * 0.06,
                0.03 + light * 0.04,
                1.0,
            ]
        }),
        normal: normal_map(size, 1.5, leaf_veins),
        roughness: bake(size, false, |u, v| {
            let r = 0.32 + 0.3 * leaf_veins(u, v);
            [r, r, r, 1.0]
        }),
    }
}

/// Linear to display bytes: Reinhard, sRGB.
fn display(hdr: &[f32]) -> Vec<u8> {
    let enc = |c: f32| {
        let c = (c / (1.0 + c)).clamp(0.0, 1.0);
        let s = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round() as u8
    };
    hdr.chunks(4)
        .flat_map(|p| [enc(p[0]), enc(p[1]), enc(p[2]), 255])
        .collect()
}

// ---------------------------------------------------------------- the shot

/// The frog's place on the branch at rest, in the branch's space, and which
/// way it faces (about +Y).
const FROG_AT: Vector3 = Vector3 {
    x: 0.1,
    y: -0.02,
    z: 0.0,
};
const HEADING: f32 = 0.2;
/// The branch's root, which it bends about: its far left end.
const PIVOT: Vector3 = Vector3 {
    x: -4.4,
    y: -0.35,
    z: 0.0,
};

/// One leaf of the plants: where its plant stands, its turn about the stem,
/// its lean out, its size, and how fast it sways.
struct Leaf {
    base: Vector3,
    around: f32,
    lean: f32,
    size: f32,
    hz: f32,
}

impl Leaf {
    fn matrix(&self, pitch: f32, roll: f32) -> Matrix4 {
        let q = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), self.around)
            .multiply(Quaternion::from_axis_angle(
                Vector3::new(1.0, 0.0, 0.0),
                -self.lean + pitch,
            ))
            .multiply(Quaternion::from_axis_angle(
                Vector3::new(0.0, 0.0, 1.0),
                roll,
            ));
        Matrix4::compose(self.base, q, Vector3::new(self.size, self.size, self.size))
    }
}

/// The scene, and what moves in it.
struct Shot {
    scene: Scene,
    pivot: ObjectId,
    frog: ObjectId,
    eyes: [ObjectId; 2],
    frog_base: Arc<BufferGeometry>,
    breath: Vec<[f32; 2]>,
    moss: Vec<(ObjectId, Vec<Matrix4>)>,
    plants: ObjectId,
    leaves: Vec<Leaf>,
}

fn build(q: &Quality) -> Shot {
    let mut s = Scene::new();
    s.background = Color::new(0.012, 0.03, 0.018);
    // Rainforest light: a soft key from a gap in the canopy, a green-tinted
    // sky and ground, a warm rim from behind for the leaves and the frog's
    // edge.
    let mut sky = Object3D::light(Light::Hemisphere(HemisphereLight::new(
        Color::new(0.55, 0.7, 0.6),
        Color::new(0.04, 0.06, 0.03),
        0.9,
    )));
    sky.name = "sky".into();
    s.add(sky);
    let mut key = Object3D::light(Light::RectArea(RectAreaLight::new(
        Color::from_hex(0xfff4e6),
        9.0,
        3.0,
        2.0,
    )));
    key.position = Vector3::new(1.5, 4.0, 2.0);
    key.look_at(Vector3::new(0.2, 0.4, 0.0));
    key.name = "key".into();
    s.add(key);
    let mut rim = SpotLight::new(Color::from_hex(0xffd9a0), 260.0);
    rim.angle = 0.6;
    rim.penumbra = 0.5;
    rim.cast_shadow = true;
    let from = Vector3::new(-3.0, 3.0, -4.0);
    rim.direction = (Vector3::new(0.0, 0.3, 0.0) - from).normalize();
    let mut rim = Object3D::light(Light::Spot(rim));
    rim.position = from;
    rim.name = "rim".into();
    s.add(rim);

    // The branch, bending about its root: the branch, its moss and the frog
    // all hang off this.
    let mut pivot = Object3D::group();
    pivot.position = PIVOT;
    pivot.name = "perch".into();
    let pivot = s.add(pivot);
    let child = |s: &mut Scene, mut o: Object3D| {
        o.position = o.position - PIVOT;
        let id = s.arena.insert(o);
        s.arena.add_child(pivot, id);
        id
    };
    let branch_g = branch_geometry(q.branch_cell);
    let bark = bark_maps(q.texture);
    let mut bark_mat = StandardMaterial::new(Color::WHITE)
        .with_roughness(1.0)
        .with_metalness(0.0);
    bark_mat.map = Some(bark.color);
    bark_mat.normal_map = Some(bark.normal);
    bark_mat.roughness_map = Some(bark.roughness);
    let mut branch = Object3D::mesh(Mesh::new(branch_g.clone(), bark_mat.into()));
    branch.name = "branch".into();
    branch.cast_shadow = true;
    branch.receive_shadow = true;
    child(&mut s, branch);

    let mut moss = Vec::new();
    for (count, seed, color, height) in [
        (2600usize, 11u64, 0x3f6a1c, 0.07f32),
        (900, 23, 0x6d8a22, 0.04),
    ] {
        let at = scatter_matrices(
            &branch_g,
            Matrix4::identity(),
            &ScatterOptions {
                count: (count as f32 * q.moss) as usize,
                seed,
                max_slope: 0.9,
                min_spacing: 0.012 / q.moss.sqrt(),
                scale: (0.5, 1.4),
                tilt: 0.35,
                align_to_normal: 0.7,
                smooth_normals: true,
                ..Default::default()
            },
        );
        let mut im = InstancedMesh::new(
            ConeGeometry::new(0.012, height, 5, 1, false, 0.0, std::f32::consts::TAU),
            StandardMaterial::new(Color::from_hex(color))
                .with_roughness(0.9)
                .with_metalness(0.0)
                .into(),
            at.len(),
        );
        for (i, m) in at.iter().enumerate() {
            im.set_matrix_at(i, *m);
        }
        let mut o = Object3D::instanced_mesh(im);
        o.name = "moss".into();
        o.cast_shadow = true;
        o.receive_shadow = true;
        moss.push((child(&mut s, o), at));
    }

    // The frog: wet skin over flesh light goes into — a clear coat, and
    // subsurface scattering at a frog's scale, red going deepest, so the
    // thin toes glow.
    let maps = skin_maps(q.texture);
    let mut skin = PhysicalMaterial::new(Color::WHITE)
        .with_roughness(1.0)
        .with_metalness(0.0)
        .with_clearcoat(0.6, 0.1)
        .with_subsurface(0.4, Vector3::new(0.07, 0.022, 0.016));
    skin.map = Some(maps.color);
    skin.normal_map = Some(maps.normal);
    skin.roughness_map = Some(maps.roughness);
    let frog_g = frog_geometry(q.frog_cell);
    let breath = breath_weights(&frog_g);
    let frog_base = Arc::new(frog_g);
    let mut mesh = Mesh::new((*frog_base).clone(), Material::Physical(skin));
    mesh.geometry = frog_base.clone();
    let mut frog = Object3D::mesh(mesh);
    frog.position = FROG_AT;
    frog.quaternion = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), HEADING);
    frog.name = "frog".into();
    frog.cast_shadow = true;
    frog.receive_shadow = true;
    let frog = child(&mut s, frog);
    let eye_mat = PhysicalMaterial::new(Color::new(0.008, 0.008, 0.01))
        .with_roughness(0.05)
        .with_clearcoat(1.0, 0.02);
    let (ex, ey, ez, er) = EYE;
    let eyes = [ez, -ez].map(|z| {
        let mut e = Object3D::mesh(Mesh::new(
            SphereGeometry::new(er, 48, 24),
            Material::Physical(eye_mat.clone()),
        ));
        e.position = Vector3::new(ex, ey, z);
        e.name = "eyes".into();
        let id = s.arena.insert(e);
        s.arena.add_child(frog, id);
        id
    });

    // The plants: behind the branch at several heights and depths, so the
    // background is foliage out of focus; one in front, nearer than the
    // focus.
    let mut leaf_mat = PhysicalMaterial::new(Color::WHITE)
        .with_roughness(1.0)
        .with_metalness(0.0)
        // Thin and a little translucent, rough: a backlit leaf glows rather
        // than shows what is behind it.
        .with_transmission(0.3, 1.4, 0.0);
    let leaf = leaf_maps(q.texture);
    leaf_mat.map = Some(leaf.color);
    leaf_mat.normal_map = Some(leaf.normal);
    leaf_mat.roughness_map = Some(leaf.roughness);
    leaf_mat.side = 2; // double-sided
    let stands = [
        (Vector3::new(-2.6, -1.4, -2.6), 2.4f32, 0.3f32),
        (Vector3::new(1.2, -1.6, -3.6), 2.9, 1.7),
        (Vector3::new(3.4, -1.3, -1.8), 2.0, 2.6),
        (Vector3::new(-0.6, -1.6, -5.0), 3.2, 4.0),
        (Vector3::new(-4.2, -0.2, -4.4), 3.0, 0.9),
        (Vector3::new(-1.8, 0.6, -6.5), 3.6, 2.2),
        (Vector3::new(1.6, 0.3, -6.0), 3.4, 3.3),
        (Vector3::new(4.6, 0.0, -4.8), 3.2, 5.6),
        (Vector3::new(6.2, -1.0, -2.6), 2.6, 1.2),
        (Vector3::new(-5.5, -1.2, -1.8), 2.2, 4.6),
        (Vector3::new(4.4, -0.6, 2.4), 1.6, 5.1),
    ];
    let mut leaves = Vec::new();
    for (k, &(base, size, turn)) in stands.iter().enumerate() {
        let n = ((7 + k % 3) as f32 * q.moss.sqrt()).round().max(5.0) as usize;
        for i in 0..n {
            let r = |c: u32| rand3(k as i32, i as i32, 0, c);
            leaves.push(Leaf {
                base,
                around: turn + std::f32::consts::TAU * i as f32 / n as f32 + 0.3 * r(4),
                lean: 0.55 + 0.5 * r(5),
                size: size * (0.75 + 0.35 * r(6)),
                hz: 0.9 + 0.7 * r(7),
            });
        }
    }
    let mut im = InstancedMesh::new(leaf_geometry(), Material::Physical(leaf_mat), leaves.len());
    for (i, l) in leaves.iter().enumerate() {
        im.set_matrix_at(i, l.matrix(0.0, 0.0));
    }
    let mut plants = Object3D::instanced_mesh(im);
    plants.name = "plants".into();
    plants.cast_shadow = true;
    plants.receive_shadow = true;
    let plants = s.add(plants);

    // Specks of sky through the canopy, far behind: out of focus, each is a
    // disc of light the shape of the lens.
    let specks = 140usize;
    let mut im = InstancedMesh::new(
        SphereGeometry::new(0.1, 10, 6),
        Material::Basic(BasicMaterial::new(Color::new(5.0, 5.0, 4.4))),
        specks,
    );
    for i in 0..specks {
        let r = |c: u32| rand3(i as i32, 7, 3, c);
        // Spread over what the lens sees behind the frog, a few in clumps.
        let (x, y) = (-11.0 + 20.0 * r(1), -1.5 + 6.0 * r(2).powf(0.8));
        im.set_matrix_at(
            i,
            Matrix4::translation(Vector3::new(x, y, -9.0 - 5.0 * r(3))),
        );
    }
    im.colors = (0..specks)
        .map(|i| {
            let g = rand3(i as i32, 9, 1, 4);
            Color::new(0.8 + 0.2 * g, 1.0, 0.75 + 0.15 * g)
        })
        .collect();
    let mut canopy = Object3D::instanced_mesh(im);
    canopy.name = "canopy".into();
    canopy.cast_shadow = false;
    s.add(canopy);

    Shot {
        scene: s,
        pivot,
        frog,
        eyes,
        frog_base,
        breath,
        moss,
        plants,
        leaves,
    }
}

// ---------------------------------------------------------------- the motion

/// When things happen, seconds.
const CROUCH: f32 = 1.15;
const TAKE_OFF: f32 = 1.45;
const FLIGHT: f32 = 0.5;
const BLINKS: [f32; 2] = [0.8, 3.1];
const LOOK: (f32, f32) = (2.6, 3.4);
/// The hop: how far along the frog's heading, and gravity (in this scene's
/// units, a frog being some eighty times life size).
const HOP: f32 = 0.75;
const GRAVITY: f32 = 12.0;

fn smooth(a: f32, b: f32, t: f32) -> f32 {
    let x = ((t - a) / (b - a)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// A damped spring, `x'' = -ω²x - 2ζωx' + f`.
#[derive(Clone, Copy, Default)]
struct Spring {
    x: f32,
    v: f32,
}

impl Spring {
    fn step(&mut self, hz: f32, zeta: f32, force: f32, dt: f32) -> f32 {
        let w = std::f32::consts::TAU * hz;
        let a = -w * w * self.x - 2.0 * zeta * w * self.v + force;
        self.v += a * dt;
        self.x += self.v * dt;
        a
    }
}

/// Wind at `p` and time `t`: gusts that move through the scene.
fn wind(p: Vector3, t: f32) -> f32 {
    0.7 * fbm(
        Vector3::new(t * 0.45 + p.x * 0.12, p.z * 0.15, 3.0 + p.y * 0.1),
        3,
    ) + 0.25 * (t * 1.3 + p.x * 0.7).sin()
}

/// What the simulation carries from one step to the next.
struct Sim {
    t: f32,
    branch: Spring,
    branch_accel: f32,
    squash: Spring,
    landed: bool,
    took_off: bool,
    leaves: Vec<[Spring; 2]>,
    moss: Vec<Vec<[Spring; 2]>>,
}

/// The pose at a moment: what the shot is set to before a render.
struct Pose {
    branch_angle: f32,
    frog_at: Vector3,
    heading: f32,
    squash: f32,
    throat: f32,
    flank: f32,
    blink: f32,
}

impl Sim {
    fn new(shot: &Shot) -> Self {
        Self {
            t: 0.0,
            branch: Spring::default(),
            branch_accel: 0.0,
            squash: Spring::default(),
            landed: false,
            took_off: false,
            leaves: vec![[Spring::default(); 2]; shot.leaves.len()],
            moss: shot
                .moss
                .iter()
                .map(|(_, m)| vec![[Spring::default(); 2]; m.len()])
                .collect(),
        }
    }

    /// Step to time `to`, a few substeps a frame.
    fn advance(&mut self, shot: &Shot, to: f32) {
        let dt = 1.0 / 240.0;
        while self.t + dt * 0.5 < to {
            self.t += dt;
            let t = self.t;
            // Take-off and landing kick the branch down and the frog's
            // squash spring: a stretch as it leaves, a squash as it lands.
            if !self.took_off && t >= TAKE_OFF {
                self.took_off = true;
                self.branch.v -= 0.06;
                self.squash.v += 2.2;
            }
            if !self.landed && t >= TAKE_OFF + FLIGHT {
                self.landed = true;
                self.branch.v -= 0.1;
                self.squash.v -= 3.0;
            }
            // The crouch before the hop draws the squash down by hand.
            let crouch = if t > CROUCH && t < TAKE_OFF {
                -0.12 * smooth(CROUCH, TAKE_OFF, t)
            } else {
                0.0
            };
            if crouch != 0.0 {
                self.squash.x = crouch;
                self.squash.v = 0.0;
            } else {
                self.squash.step(4.0, 0.3, 0.0, dt);
            }
            self.branch_accel = self.branch.step(2.2, 0.07, 0.0, dt);
            for (l, s) in shot.leaves.iter().zip(self.leaves.iter_mut()) {
                let w = wind(
                    l.base + Vector3::new(l.around.cos(), 0.0, l.around.sin()),
                    t,
                );
                s[0].step(l.hz, 0.12, 2.2 * w, dt);
                s[1].step(l.hz * 1.3, 0.12, 1.4 * w * (l.around * 3.0).sin(), dt);
            }
            for ((_, base), springs) in shot.moss.iter().zip(self.moss.iter_mut()) {
                for (m, s) in base.iter().zip(springs.iter_mut()) {
                    let e = &m.elements;
                    let p = Vector3::new(e[12], e[13], e[14]);
                    // The wind, and the branch's swing thrown back at each
                    // tuft by its distance from the root.
                    let push = 3.0 * wind(p * 2.0, t) - 0.4 * self.branch_accel * (p.x - PIVOT.x);
                    s[0].step(3.0, 0.2, push, dt);
                    s[1].step(3.4, 0.2, 0.6 * push * (p.z * 9.0).sin(), dt);
                }
            }
        }
    }

    fn pose(&self) -> Pose {
        let t = self.t;
        let dir = Vector3::new(HEADING.cos(), 0.0, -HEADING.sin());
        let flying = (TAKE_OFF..TAKE_OFF + FLIGHT).contains(&t);
        let frog_at = if t < TAKE_OFF {
            FROG_AT
        } else if flying {
            // A ballistic arc: up at g·T/2, down under gravity.
            let tau = t - TAKE_OFF;
            let up = GRAVITY * FLIGHT * 0.5 * tau - 0.5 * GRAVITY * tau * tau;
            FROG_AT + dir * (HOP * tau / FLIGHT) + Vector3::new(0.0, up, 0.0)
        } else {
            FROG_AT + dir * HOP
        };
        let blink = BLINKS
            .iter()
            .map(|b| (1.0 - ((t - b) / 0.08).abs()).max(0.0))
            .fold(0.0, f32::max);
        Pose {
            branch_angle: self.branch.x,
            frog_at,
            heading: HEADING + 0.3 * smooth(LOOK.0, LOOK.1, t),
            squash: self.squash.x,
            // The throat pumps at about 2.4 Hz, held while in the air.
            throat: if flying {
                0.0
            } else {
                0.5 + 0.5 * (t * std::f32::consts::TAU * 2.4).sin()
            },
            flank: (t * std::f32::consts::TAU * 0.7).sin(),
            blink,
        }
    }

    /// Set the shot to the current pose.
    fn apply(&self, shot: &mut Shot) {
        let pose = self.pose();
        let s = &mut shot.scene;
        if let Some(o) = s.arena.get_mut(shot.pivot) {
            o.quaternion =
                Quaternion::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), pose.branch_angle);
        }
        // Breathing: the throat and flanks move out along their normals.
        let base = &shot.frog_base;
        let pos = &base.get_attribute("position").unwrap().array;
        let nrm = &base.get_attribute("normal").unwrap().array;
        let mut moved = pos.clone();
        for (i, w) in shot.breath.iter().enumerate() {
            let d = 0.032 * w[0] * pose.throat + 0.007 * w[1] * pose.flank;
            for c in 0..3 {
                moved[i * 3 + c] += nrm[i * 3 + c] * d;
            }
        }
        let mut g = (**base).clone();
        g.set_attribute("position", BufferAttribute::new(moved, 3));
        if let Some(o) = s.arena.get_mut(shot.frog) {
            o.position = pose.frog_at - PIVOT;
            o.quaternion = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), pose.heading);
            // Squash and stretch, keeping about the volume.
            let k = pose.squash;
            o.scale = Vector3::new(1.0 - 0.5 * k, 1.0 + k, 1.0 - 0.5 * k);
            if let ObjectKind::Mesh(m) = &mut o.kind {
                m.geometry = Arc::new(g);
            }
        }
        for e in shot.eyes {
            if let Some(o) = s.arena.get_mut(e) {
                o.scale = Vector3::new(1.0, 1.0 - 0.85 * pose.blink, 1.0);
            }
        }
        for ((id, base), springs) in shot.moss.iter().zip(&self.moss) {
            if let Some(ObjectKind::InstancedMesh(im)) = s.arena.get_mut(*id).map(|o| &mut o.kind) {
                for (i, (m, sp)) in base.iter().zip(springs).enumerate() {
                    let sway = Quaternion::from_euler_xyz(sp[0].x * 0.6, 0.0, sp[1].x * 0.6);
                    im.set_matrix_at(
                        i,
                        m.multiply(&Matrix4::compose(Vector3::ZERO, sway, Vector3::ONE)),
                    );
                }
            }
        }
        if let Some(ObjectKind::InstancedMesh(im)) =
            s.arena.get_mut(shot.plants).map(|o| &mut o.kind)
        {
            for (i, (l, sp)) in shot.leaves.iter().zip(&self.leaves).enumerate() {
                im.set_matrix_at(i, l.matrix(0.05 * sp[0].x, 0.04 * sp[1].x));
            }
        }
    }

    /// The near eye, in the world: what the camera keeps in focus.
    fn eye(&self) -> Vector3 {
        let pose = self.pose();
        let pivot = Matrix4::compose(
            PIVOT,
            Quaternion::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), pose.branch_angle),
            Vector3::ONE,
        );
        let k = pose.squash;
        let frog = Matrix4::compose(
            pose.frog_at - PIVOT,
            Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), pose.heading),
            Vector3::new(1.0 - 0.5 * k, 1.0 + k, 1.0 - 0.5 * k),
        );
        Vector3::new(EYE.0, EYE.1, EYE.2).apply_matrix4(&pivot.multiply(&frog))
    }
}

/// The camera at time `t` of a clip `length` long: a slow push in, keeping
/// the frog's eye a little left of centre.
fn camera(q: &Quality, eye: Vector3, t: f32, length: f32) -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(30.0, q.width as f32 / q.height as f32, 0.05, 100.0);
    let away = Vector3::new(2.55, 0.33, 2.95);
    let push = 1.12 - 0.12 * smooth(0.0, length.max(1e-3), t);
    let look = eye + Vector3::new(-0.42, -0.4, 0.0);
    c.position = look + away * push;
    c.look_at(look);
    c
}

// ---------------------------------------------------------------- rendering

fn path_tracer(q: &Quality, spp: u32, focus: f32, passes: bool) -> RaytraceRenderer {
    let mut r = if std::env::var("GPU").is_ok() {
        let backend = threers::raytrace::gpu::GpuBackend::headless().expect("a GPU adapter");
        RaytraceRenderer::with_backend(q.width, q.height, Box::new(backend))
    } else {
        RaytraceRenderer::new(q.width, q.height)
    };
    r.set_settings(RaytraceSettings {
        samples_per_pixel: spp,
        max_bounces: 10,
        background: BackgroundMode::Color,
        // A wide lens, as macro photography's: the canopy behind melts
        // into discs.
        aperture: 0.07,
        focus_distance: focus,
        denoise: true,
        clamp_indirect: 2.0,
        light_aovs: passes,
        light_groups: if passes {
            vec!["key".into(), "rim".into(), "sky".into()]
        } else {
            Vec::new()
        },
        cryptomatte: passes,
        utility_passes: passes,
        ..Default::default()
    });
    r
}

/// Half-size copies of some frames, three across: the animation at a glance.
fn contact_sheet(q: &Quality, frames: &[Vec<u8>]) -> (u32, u32, Vec<u8>) {
    let (w, h) = (q.width / 2, q.height / 2);
    let cols = 3u32;
    let rows = (frames.len() as u32).div_ceil(cols);
    let (sw, sh) = (w * cols, h * rows);
    let mut sheet = vec![0u8; (sw * sh * 4) as usize];
    for (k, f) in frames.iter().enumerate() {
        let (ox, oy) = ((k as u32 % cols) * w, (k as u32 / cols) * h);
        for y in 0..h {
            for x in 0..w {
                let s = (((y * 2) * q.width + x * 2) * 4) as usize;
                let d = (((oy + y) * sw + ox + x) * 4) as usize;
                sheet[d..d + 4].copy_from_slice(&f[s..s + 4]);
            }
        }
    }
    (sw, sh, sheet)
}

fn main() {
    std::fs::create_dir_all("out").unwrap();
    let q = quality();
    println!(
        "quality {}: {}×{}, {} samples a pixel",
        q.name, q.width, q.height, q.spp
    );
    let t0 = std::time::Instant::now();
    let mut shot = build(&q);
    println!(
        "generated the assets in {:.1} s",
        t0.elapsed().as_secs_f32()
    );

    // ---- the stills: the frog sitting, mid-breath.
    let still = 0.6f32;
    let mut sim = Sim::new(&shot);
    sim.advance(&shot, still);
    sim.apply(&mut shot);
    let eye = sim.eye();
    let cam = camera(&q, eye, 0.0, q.seconds);
    let mut raster = threers::HeadlessRenderer::builder()
        .size(q.width, q.height)
        .build()
        .ok();
    if let Some(hr) = &mut raster {
        let px = hr.render_to_rgba(&mut shot.scene, &cam);
        std::fs::write(
            "out/dart_frog_raster.png",
            encode_png(q.width, q.height, &px),
        )
        .unwrap();
        println!("wrote out/dart_frog_raster.png");
    }
    let mut r = path_tracer(&q, q.spp, eye.distance_to(cam.position), true);
    let t = std::time::Instant::now();
    r.render(&mut shot.scene, &cam).expect("render");
    println!(
        "path traced in {:.1} s on the {} backend",
        t.elapsed().as_secs_f32(),
        r.backend_name()
    );
    let beauty = r.resolve_hdr();
    std::fs::write(
        "out/dart_frog.png",
        encode_png(q.width, q.height, &display(&beauty)),
    )
    .unwrap();
    let exr = r.encode_exr().unwrap();
    std::fs::write("out/dart_frog.exr", &exr).unwrap();

    // The grade: a touch warmer and deeper overall; the frog, keyed out by its
    // Cryptomatte ID, lifted and saturated over it.
    let plate = Plate::from_exr(&exr, "").unwrap();
    let rest = plate.grade(&Grade {
        gain: [1.02, 0.98, 0.9],
        gamma: [0.95; 3],
        ..Default::default()
    });
    let frog_matte = cryptomatte_matte(&exr, "CryptoObject", crypto_id("frog")).unwrap();
    let frog = plate.saturation(1.25).grade(&Grade {
        gain: [1.12, 1.05, 1.05],
        ..Default::default()
    });
    let graded = frog.keymix(&rest, &frog_matte);
    std::fs::write(
        "out/dart_frog_graded.png",
        encode_png(q.width, q.height, &display(&graded.rgba)),
    )
    .unwrap();
    println!("wrote out/dart_frog.png, out/dart_frog_graded.png and out/dart_frog.exr");

    // ---- the animation.
    let mode = std::env::var("ANIM").unwrap_or_else(|_| "raster".into());
    if mode == "0" {
        return;
    }
    let frames = (q.seconds * q.fps as f32).round() as usize;
    let mut sim = Sim::new(&shot);
    let mut pt = (mode == "pt").then(|| path_tracer(&q, q.anim_spp, 1.0, false));
    if pt.is_none() && raster.is_none() {
        println!("no raster renderer here; ANIM=pt path traces the animation");
        return;
    }
    let keep_every = (frames / 6).max(1);
    let mut kept = Vec::new();
    let t = std::time::Instant::now();
    let mut render = |i: usize| -> Vec<u8> {
        let time = i as f32 / q.fps as f32;
        sim.advance(&shot, time);
        sim.apply(&mut shot);
        let eye = sim.eye();
        let cam = camera(&q, eye, time, q.seconds);
        let px = match &mut pt {
            Some(r) => {
                let mut s = r.settings().clone();
                s.focus_distance = eye.distance_to(cam.position);
                r.set_settings(s);
                r.render_to_rgba(&mut shot.scene, &cam)
            }
            None => raster
                .as_mut()
                .unwrap()
                .render_to_rgba(&mut shot.scene, &cam),
        };
        if i.is_multiple_of(keep_every) && kept.len() < 6 {
            kept.push(px.clone());
        }
        px
    };
    #[cfg(feature = "native-codec")]
    {
        use threers::codec::hevc::Yuv420Frame;
        let mp4 = threers::codec::h264::encode_mp4_streaming(
            q.width,
            q.height,
            q.fps,
            frames,
            None,
            |i| Yuv420Frame::from_rgba(q.width, q.height, &render(i)),
        );
        std::fs::write("out/dart_frog.mp4", mp4).unwrap();
        println!("wrote out/dart_frog.mp4: {frames} frames at {} fps", q.fps);
    }
    #[cfg(not(feature = "native-codec"))]
    for i in 0..frames {
        render(i);
    }
    println!(
        "rendered {frames} frames ({mode}) in {:.1} s",
        t.elapsed().as_secs_f32()
    );
    let (sw, sh, sheet) = contact_sheet(&q, &kept);
    std::fs::write("out/dart_frog_frames.png", encode_png(sw, sh, &sheet)).unwrap();
    println!("wrote out/dart_frog_frames.png");
}
