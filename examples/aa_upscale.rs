//! Drawing at half size and scaling up: how close each way comes to the frame
//! drawn at full size.
//!
//! ```sh
//! cargo run --release --example aa_upscale                       # wgpu
//! cargo run --release --example aa_upscale --features metalfx    # + MetalFX
//! ```
//!
//! At 256×256 output from 128×128 draws, against a 256×256 reference with 4×
//! MSAA at 3× supersampling, in 8-bit steps of mean error:
//! - `bilinear`: one half-size frame stretched (the CPU does the stretch).
//! - `temporal`: `TemporalUpscalePass` at scale 0.5 — jittered half-size
//!   frames rebuilt into a full-size history — after 16 frames.
//! - `metalfx`: MetalFX's spatial scaler on the Metal backend, one frame.
//!
//! `still` scores the last of 16 frames of a still view; `moving` averages
//! the last 8 of 16 frames with a box sliding across.
use std::sync::Arc;
use threers::postprocessing::{EffectComposer, OutputPass, TemporalUpscalePass};
use threers::prelude::*;

const N: u32 = 256;
const FRAMES: usize = 16;

fn scene() -> (Scene, ObjectId) {
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let checks: Vec<u8> = (0..128 * 128)
        .flat_map(|i| {
            let v = if (i % 128 / 2 + i / 128 / 2) % 2 == 0 {
                230
            } else {
                30
            };
            [v, v, v, 255]
        })
        .collect();
    let mut floor = BasicMaterial::new(Color::WHITE);
    floor.map = Some(Arc::new(Texture::new(
        128,
        128,
        TextureFormat::Rgba8UnormSrgb,
        checks,
    )));
    let mut plane = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(3.0, 3.0),
        Material::Basic(floor),
    ));
    plane.rotate_x(-0.9);
    plane.position = Vector3::new(0.0, -0.5, 0.0);
    scene.add(plane);
    for i in 0..10 {
        let mut wire = Object3D::mesh(Mesh::new(
            BoxGeometry::new(0.015, 1.0, 0.015),
            Material::Basic(BasicMaterial::new(Color::from_hex(0xffa060))),
        ));
        wire.position = Vector3::new(-0.8 + i as f32 * 0.18, 0.6, 0.0);
        wire.rotate_z(0.25);
        scene.add(wire);
    }
    let mut cube = Object3D::mesh(Mesh::new(
        BoxGeometry::new(0.5, 0.5, 0.5),
        Material::Basic(BasicMaterial::new(Color::from_hex(0x40a0ff))),
    ));
    cube.rotate_z(0.4);
    let id = scene.add(cube);
    (scene, id)
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 50.0);
    c.position = Vector3::new(0.0, 0.0, 3.0);
    c.look_at(Vector3::ZERO);
    c
}

fn place(scene: &mut Scene, id: ObjectId, f: usize, moving: bool) {
    let x = if moving { -0.8 + f as f32 * 0.1 } else { 0.0 };
    scene.arena.get_mut(id).unwrap().position = Vector3::new(x, -0.1, 0.5);
}

fn error(a: &[u8], b: &[u8]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y) as f64)
        .sum::<f64>()
        / a.len() as f64
}

/// Bilinear 2× stretch of a `w × h` RGBA frame, pixel centres aligned.
fn stretch(px: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (ow, oh) = (w * 2, h * 2);
    let mut out = vec![0u8; ow * oh * 4];
    for y in 0..oh {
        for x in 0..ow {
            let fx = ((x as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (w - 1) as f32);
            let fy = ((y as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (h - 1) as f32);
            let (x0, y0) = (fx as usize, fy as usize);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
            for c in 0..4 {
                let p = |x: usize, y: usize| px[(y * w + x) * 4 + c] as f32;
                let v = (p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx) * (1.0 - ty)
                    + (p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx) * ty;
                out[(y * ow + x) * 4 + c] = v.round() as u8;
            }
        }
    }
    out
}

/// Each frame's reference, and the frames `draw` makes, scored over `range`.
fn score(moving: bool, mut draw: impl FnMut(&mut Scene) -> Vec<u8>) -> f64 {
    let (mut s, id) = scene();
    let (mut rs, rid) = scene();
    let mut truth = HeadlessRenderer::builder()
        .size(N, N)
        .antialias(Antialias::Custom {
            supersample: 3,
            msaa: 4,
            samples: 1,
        })
        .build()
        .unwrap();
    let range = if moving {
        FRAMES - 8..FRAMES
    } else {
        FRAMES - 1..FRAMES
    };
    let mut sum = 0.0;
    for f in 0..FRAMES {
        place(&mut s, id, f, moving);
        place(&mut rs, rid, f, moving);
        let px = draw(&mut s);
        if range.contains(&f) {
            let t = truth.render_antialiased(&mut rs, &camera());
            sum += error(&px, &t) / range.len() as f64;
        }
    }
    sum
}

fn main() {
    println!("{:<12}{:>10}{:>10}", "", "still", "moving");
    for name in ["native", "bilinear", "temporal"] {
        let mut row = Vec::new();
        for moving in [false, true] {
            let e = match name {
                "native" => {
                    let mut hr = HeadlessRenderer::builder().size(N, N).build().unwrap();
                    score(moving, |s| hr.render_antialiased(s, &camera()))
                }
                "bilinear" => {
                    let mut hr = HeadlessRenderer::builder()
                        .size(N / 2, N / 2)
                        .build()
                        .unwrap();
                    score(moving, |s| {
                        stretch(
                            &hr.render_antialiased(s, &camera()),
                            (N / 2) as usize,
                            (N / 2) as usize,
                        )
                    })
                }
                _ => {
                    let mut hr = HeadlessRenderer::builder().size(N, N).build().unwrap();
                    let mut c = EffectComposer::with_size(N, N);
                    c.add_pass(TemporalUpscalePass::new(0, 0, 0.5));
                    c.add_pass(OutputPass::new());
                    score(moving, |s| hr.compose(&mut c, s, &camera()))
                }
            };
            row.push(e);
        }
        println!("{name:<12}{:>10.2}{:>10.2}", row[0], row[1]);
    }
    #[cfg(all(feature = "metalfx", target_os = "macos"))]
    {
        use threers::metal::{MetalHeadlessRenderer, MetalUpscale};
        let mut row = Vec::new();
        for moving in [false, true] {
            let mut hr = MetalHeadlessRenderer::builder()
                .size(N, N)
                .render_scale(2)
                .upscale(MetalUpscale::MetalFx)
                .build()
                .unwrap();
            row.push(score(moving, |s| hr.render_to_rgba(s, &camera()).unwrap()));
            assert!(hr.upscales_with_metalfx(), "MetalFX did not run");
        }
        println!("{:<12}{:>10.2}{:>10.2}", "metalfx", row[0], row[1]);
    }
}
