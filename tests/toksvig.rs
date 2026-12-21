//! Specular antialiasing on a minified normal map, measured — and why
//! Toksvig is not in the shader.
//!
//! A glossy metal plane with a random normal map, receding under a sun,
//! against a 4× supersampled, accumulated reference. Toksvig (the variance a
//! mip hides, `(1 - |n|) / |n|`, added to roughness) was implemented and
//! measured here on 2026-12-11 (M4 Pro), and taken out again:
//!
//! - Brightness bias, mean error against the reference (off / specular AA /
//!   specular AA + Toksvig): tilt 0.25 low view 5.8 / 8.8 / 15.3; tilt 0.65
//!   low view 14.5 / 26.3 / 38.2. Widening the lobe brightens a bumpy metal
//!   the real bumps would shadow and mask, and Toksvig widens it further.
//! - Flicker under a quarter-pixel camera creep (off / AA / AA + Toksvig):
//!   tilt 0.25 2.18 / 3.00 / 3.21; tilt 0.65 6.50 / 8.04 / 7.48 — 7% less
//!   flicker for strong bumps, 7% more for gentle ones.
//!
//! The existing geometric term (`set_specular_antialiasing`) is in the same
//! position on this scene; it stays, being opt-in and three.js-divergent by
//! design. Run with `--ignored`; `TILT` and `CAM_Y` vary the scene.

use std::sync::Arc;
use threers::prelude::*;

const N: u32 = 128;

fn scene() -> (Scene, PerspectiveCamera) {
    const T: u32 = 256;
    // A random normal map: tilts up to ~40° in any direction, per texel.
    let mut seed = 0x9e37_79b9u32;
    let mut rand = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32 / u32::MAX as f32) * 2.0 - 1.0
    };
    let data: Vec<u8> = (0..T * T)
        .flat_map(|_| {
            let tilt: f32 = std::env::var("TILT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0.65);
            let (x, y) = (rand() * tilt, rand() * tilt);
            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
            let enc = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u8;
            [enc(x), enc(y), enc(z), 255]
        })
        .collect();
    let mut normal = Texture::new(T, T, TextureFormat::Rgba8Unorm, data);
    normal.mipmap_filter = Some(TextureFilter::Linear);
    let mut m = PhysicalMaterial::new(Color::from_hex(0xd0d4dc));
    m.metalness = 1.0;
    m.roughness = 0.15;
    m.normal_map = Some(Arc::new(normal));
    let mut plane = Object3D::mesh(Mesh::new(PlaneGeometry::new(8.0, 8.0), m.into()));
    plane.rotate_x(-std::f32::consts::FRAC_PI_2);
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    scene.add_light(AmbientLight::new(Color::WHITE, 0.05));
    let mut sun = DirectionalLight::new(Color::WHITE, 3.0);
    sun.direction = Vector3::new(0.0, -1.0, 3.0).normalize();
    scene.add_light(sun);
    scene.add(plane);
    let mut camera = PerspectiveCamera::new(50.0, 1.0, 0.1, 50.0);
    let height: f32 = std::env::var("CAM_Y")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.8);
    camera.position = Vector3::new(0.0, height, 3.0);
    camera.look_at(Vector3::new(0.0, 0.0, -2.0));
    (scene, camera)
}

fn frame(specular_aa: bool) -> Option<Vec<u8>> {
    let (mut s, c) = scene();
    let mut hr = HeadlessRenderer::builder().size(N, N).build().ok()?;
    hr.renderer().set_specular_antialiasing(specular_aa);
    Some(hr.render_to_rgba(&mut s, &c))
}

fn reference() -> Vec<u8> {
    let (mut s, c) = scene();
    let mut hr = HeadlessRenderer::builder()
        .size(N, N)
        .supersample(4)
        .build()
        .unwrap();
    hr.set_msaa(4);
    hr.render_accumulated(&mut s, &c, 32);
    hr.read_rgba_resolved()
}

fn error(a: &[u8], b: &[u8]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y) as f64)
        .sum::<f64>()
        / a.len() as f64
}

#[test]
#[ignore = "measurement: specular AA's brightness bias against a supersampled reference"]
fn specular_antialiasing_bias() {
    let Some(off) = frame(false) else { return };
    let on = frame(true).unwrap();
    let truth = reference();
    if let Ok(dir) = std::env::var("TOKSVIG_DUMP") {
        for (name, px) in [("off", &off), ("on", &on), ("truth", &truth)] {
            std::fs::write(
                format!("{dir}/{name}.png"),
                threers::utils::png::encode_png(N, N, px),
            )
            .unwrap();
        }
    }
    let (e_off, e_on) = (error(&off, &truth), error(&on, &truth));
    eprintln!("against the supersampled reference: specular AA off {e_off:.3}, on {e_on:.3}");
}

/// Frames with the camera crept a quarter pixel each; `on` picks specular AA.
fn creep(specular_aa: bool, reference: bool) -> Vec<Vec<u8>> {
    let (mut s, mut c) = scene();
    let mut hr = if reference {
        let mut hr = HeadlessRenderer::builder()
            .size(N, N)
            .supersample(4)
            .build()
            .unwrap();
        hr.set_msaa(4);
        hr
    } else {
        HeadlessRenderer::builder().size(N, N).build().unwrap()
    };
    hr.renderer().set_specular_antialiasing(specular_aa);
    let base = c.position;
    let px = 2.0 * 3.0 * 25f32.to_radians().tan() / N as f32;
    (0..8)
        .map(|k| {
            c.position = base + Vector3::new(k as f32 * 0.25 * px, 0.0, 0.0);
            c.look_at(Vector3::new(k as f32 * 0.25 * px, 0.0, -2.0));
            if reference {
                hr.render_accumulated(&mut s, &c, 16);
                hr.read_rgba_resolved()
            } else {
                hr.render_to_rgba(&mut s, &c)
            }
        })
        .collect()
}

/// Flicker: how far each frame-to-frame change departs from the reference's.
fn shimmer(f: &[Vec<u8>], r: &[Vec<u8>]) -> f64 {
    let mut sum = 0.0;
    for k in 1..f.len() {
        let mut s = 0.0;
        for i in 0..f[k].len() {
            let df = f[k][i] as f64 - f[k - 1][i] as f64;
            let dr = r[k][i] as f64 - r[k - 1][i] as f64;
            s += (df - dr).abs();
        }
        sum += s / f[k].len() as f64;
    }
    sum / (f.len() - 1) as f64
}

#[test]
#[ignore = "measurement: specular AA's flicker against its brightness bias"]
fn specular_antialiasing_flicker() {
    let truth = creep(false, true);
    let off = shimmer(&creep(false, false), &truth);
    let on = shimmer(&creep(true, false), &truth);
    eprintln!("flicker against the reference: specular AA off {off:.3}, on {on:.3}");
}
