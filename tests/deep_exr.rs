//! Deep output (`RaytraceRenderer::render_deep`, `raytrace::deep`).
//!
//! - Flattened, a deep render is the flat render over a transparent
//!   background, for the same samples — the samples' alphas compose.
//! - Its edges are deep: pixels where a near box partly covers a far one
//!   hold two samples at the two depths.
//! - It encodes as a deep scanline EXR.

use threers::lights::{DirectionalLight, Light};
use threers::prelude::*;
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};

const W: u32 = 40;
const H: u32 = 30;

fn scene() -> Scene {
    let mut s = Scene::new();
    let m = |c: u32| -> Material {
        StandardMaterial::new(Color::from_hex(c))
            .with_roughness(0.6)
            .into()
    };
    let mut near = Object3D::mesh(Mesh::new(BoxGeometry::new(1.0, 1.0, 1.0), m(0xd04020)));
    near.position = Vector3::new(-0.4, 0.0, 1.0);
    s.add(near);
    let mut far = Object3D::mesh(Mesh::new(BoxGeometry::new(2.0, 2.0, 0.5), m(0x3070d0)));
    far.position = Vector3::new(0.5, 0.2, -2.0);
    s.add(far);
    let mut sun = DirectionalLight::new(Color::WHITE, 3.0);
    sun.direction = Vector3::new(-0.3, -1.0, -0.6).normalize();
    s.add(Object3D::light(Light::Directional(sun)));
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(45.0, W as f32 / H as f32, 0.1, 100.0);
    c.position = Vector3::new(0.0, 0.5, 5.0);
    c.look_at(Vector3::ZERO);
    c
}

fn renderer() -> RaytraceRenderer {
    let mut r = RaytraceRenderer::new(W, H);
    r.set_settings(RaytraceSettings {
        samples_per_pixel: 16,
        max_bounces: 3,
        background: BackgroundMode::Transparent,
        adaptive_threshold: 0.0,
        sample_redistribution: false,
        denoise: false,
        ..Default::default()
    });
    r
}

#[test]
fn deep_flattens_to_the_flat_render_and_encodes() {
    let flat = renderer().render_to_hdr(&mut scene(), &camera());
    let deep = renderer().render_deep(&mut scene(), &camera(), 16);
    let flattened = deep.flatten();
    let worst = flat
        .iter()
        .zip(&flattened)
        .map(|(a, b)| (a - b).abs() / a.abs().max(0.05))
        .fold(0.0f32, f32::max);
    let two = deep.pixels.iter().filter(|p| p.len() >= 2).count();
    eprintln!("flattened against flat: worst {worst:.2e}; {two} pixels with two or more samples, at most {}", deep.max_samples());
    assert!(worst < 1e-4, "{worst}");
    assert!(two >= 3, "no deep edges ({two})");
    // A two-sample pixel's samples are the two boxes, near then far.
    let p = deep.pixels.iter().find(|p| p.len() == 2).unwrap();
    assert!(p[0].z < 5.0 && p[1].z > 6.0, "{p:?}");

    let exr = deep.encode_exr();
    assert!(exr.starts_with(&[0x76, 0x2f, 0x31, 0x01]), "not an EXR");
}
