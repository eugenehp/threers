//! MetalFX's spatial scaler behind `render_scale` (the `metalfx` feature).
//!
//! A frame drawn at half size and scaled up must come out the right way up
//! and closer to the frame drawn at full size than the bilinear stretch it
//! replaces — on thin wires and a fine texture, where a stretch smears most.
//! And it must actually be MetalFX: a device that refuses it falls back to
//! the stretch, which would pass the first check and say nothing.

#![cfg(target_os = "macos")]

use std::sync::Arc;
use threers::metal::{MetalHeadlessRenderer, MetalUpscale};
use threers::prelude::*;

const N: u32 = 256;

fn scene() -> (Scene, PerspectiveCamera) {
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let checks: Vec<u8> = (0..64 * 64)
        .flat_map(|i| {
            let v = if (i % 64 / 4 + i / 64 / 4) % 2 == 0 {
                230
            } else {
                30
            };
            [v, v, v, 255]
        })
        .collect();
    let mut floor = BasicMaterial::new(Color::WHITE);
    floor.map = Some(Arc::new(Texture::new(
        64,
        64,
        TextureFormat::Rgba8UnormSrgb,
        checks,
    )));
    let mut plane = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(3.0, 3.0),
        Material::Basic(floor),
    ));
    plane.rotate_x(-0.9);
    plane.position = Vector3::new(0.0, -0.4, 0.0);
    scene.add(plane);
    // Wires in the upper half, so up and down are told apart.
    for i in 0..12 {
        let mut wire = Object3D::mesh(Mesh::new(
            BoxGeometry::new(0.02, 1.2, 0.02),
            Material::Basic(BasicMaterial::new(Color::from_hex(0xff8040))),
        ));
        wire.position = Vector3::new(-0.9 + i as f32 * 0.16, 0.7, 0.0);
        wire.rotate_z(0.2);
        scene.add(wire);
    }
    let mut camera = PerspectiveCamera::new(50.0, 1.0, 0.1, 50.0);
    camera.position = Vector3::new(0.0, 0.0, 3.0);
    camera.look_at(Vector3::ZERO);
    (scene, camera)
}

fn frame(render_scale: u32, upscale: MetalUpscale) -> Option<(Vec<u8>, bool)> {
    let (mut scene, camera) = scene();
    let mut hr = MetalHeadlessRenderer::builder()
        .size(N, N)
        .render_scale(render_scale)
        .upscale(upscale)
        .build()
        .ok()?;
    let px = hr.render_to_rgba(&mut scene, &camera).ok()?;
    Some((px, hr.upscales_with_metalfx()))
}

fn error(a: &[u8], b: &[u8]) -> f64 {
    let sum: u64 = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as u64).sum();
    sum as f64 / a.len() as f64
}

/// Mean brightness of the top and bottom halves.
fn halves(px: &[u8]) -> (f64, f64) {
    let half = px.len() / 2;
    let mean = |s: &[u8]| s.iter().map(|&v| v as f64).sum::<f64>() / s.len() as f64;
    (mean(&px[..half]), mean(&px[half..]))
}

#[test]
fn metalfx_beats_the_bilinear_stretch() {
    let Some((native, _)) = frame(1, MetalUpscale::Bilinear) else {
        eprintln!("no Metal device; skipped");
        return;
    };
    let (bilinear, bi_fx) = frame(2, MetalUpscale::Bilinear).unwrap();
    let (fx, used) = frame(2, MetalUpscale::MetalFx).unwrap();
    assert!(!bi_fx, "the bilinear path does not claim MetalFX");
    assert!(
        used,
        "MetalFX was asked for and did not run: the stretch stood in"
    );
    assert_eq!(fx.len(), native.len(), "scaled to the output size");
    let (e_bi, e_fx) = (error(&bilinear, &native), error(&fx, &native));
    eprintln!("error against the full-size frame: bilinear {e_bi:.2}, MetalFX {e_fx:.2}");
    assert!(
        e_fx < e_bi,
        "MetalFX ({e_fx:.2}) is closer than bilinear ({e_bi:.2})"
    );
    // The wires are in the top half; a flipped frame swaps the halves.
    let (n_top, n_bottom) = halves(&native);
    let (f_top, f_bottom) = halves(&fx);
    assert_eq!(
        n_top > n_bottom,
        f_top > f_bottom,
        "MetalFX's frame is the right way up"
    );
}

/// The orbiting camera `k` steps on — slowly, so history carries over.
fn orbit(k: usize) -> PerspectiveCamera {
    let a = k as f32 * 0.02;
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 50.0);
    c.position = Vector3::new(a.sin() * 3.0, 0.3, a.cos() * 3.0);
    c.look_at(Vector3::ZERO);
    c
}

/// Mean error against the full-size frame, 4× supersampled, over the last 8
/// of 24 orbit frames.
fn orbit_error(upscale: MetalUpscale, render_scale: u32) -> Option<(f64, bool)> {
    let (mut s, _) = scene();
    let (mut full_scene, _) = scene();
    let mut hr = MetalHeadlessRenderer::builder()
        .size(N, N)
        .render_scale(render_scale)
        .upscale(upscale)
        .build()
        .ok()?;
    // Antialiased: temporal reconstruction is, and a jagged reference would
    // score it down for being smooth.
    let mut full = MetalHeadlessRenderer::builder()
        .size(N, N)
        .supersample(4)
        .build()
        .ok()?;
    let mut sum = 0.0;
    for k in 0..24 {
        let c = orbit(k);
        let px = hr.render_to_rgba(&mut s, &c).ok()?;
        if k >= 16 {
            let truth = full.render_to_rgba(&mut full_scene, &c).ok()?;
            sum += error(&px, &truth) / 8.0;
        }
    }
    Some((sum, hr.upscales_with_metalfx()))
}

/// MetalFX's temporal scaler, fed jittered frames with their depth and the
/// camera's motion, rebuilds more of the full-size frame than the spatial
/// scaler can from one frame, while the camera orbits.
#[test]
fn metalfx_temporal_beats_spatial_while_orbiting() {
    let Some((bilinear, _)) = orbit_error(MetalUpscale::Bilinear, 2) else {
        return;
    };
    let (spatial, s_fx) = orbit_error(MetalUpscale::MetalFx, 2).unwrap();
    let (temporal, t_fx) = orbit_error(MetalUpscale::MetalFxTemporal, 2).unwrap();
    eprintln!("orbiting, against full size: bilinear {bilinear:.2}, spatial {spatial:.2}, temporal {temporal:.2}");
    assert!(s_fx && t_fx, "MetalFX ran");
    assert!(
        temporal < spatial,
        "temporal ({temporal:.2}) beats spatial ({spatial:.2})"
    );
}
