//! The GPU path tracer on the ray-tracing hardware (`GpuBackend::headless_hardware_rt`,
//! wgpu's ray queries) against the same kernel walking its own BVH: the same
//! integrator and random numbers, so the same image but for where the two
//! traversals' arithmetic puts a hit a rounding apart — glass, instances, a
//! sun through cut-out leaves. Skipped, saying so, without ray queries —
//! which includes Apple GPUs, where the constructor refuses (see it).
//!
//! The rest of the GPU suite runs on the hardware with `THREERS_GPU_RT=1`.

use std::sync::Arc;
use threers::lights::{DirectionalLight, Light};
use threers::prelude::*;
use threers::raytrace::gpu::GpuBackend;
use threers::raytrace::{RaytraceRenderer, RaytraceSettings};
use threers::textures::{Texture, TextureFormat};

const N: u32 = 64;

fn scene() -> Scene {
    let mut s = Scene::new();
    s.background = Color::new(0.4, 0.5, 0.7);
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(10.0, 10.0),
        StandardMaterial::new(Color::new(0.7, 0.7, 0.7)).into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    let mut glass = PhysicalMaterial::new(Color::WHITE);
    glass.transmission = 1.0;
    glass.roughness = 0.0;
    glass.ior = 1.5;
    glass.thickness = 1.0;
    let mut g = Object3D::mesh(Mesh::new(
        SphereGeometry::new(0.6, 48, 24),
        Material::Physical(glass),
    ));
    g.position = Vector3::new(-0.8, 0.6, 0.0);
    s.add(g);
    let mut im = InstancedMesh::new(
        BoxGeometry::new(0.3, 0.3, 0.3),
        StandardMaterial::new(Color::from_hex(0x30a0c0)).into(),
        12,
    );
    for k in 0..12 {
        let q =
            threers::math::Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), k as f32 * 0.3);
        let p = Vector3::new(
            0.6 + (k % 4) as f32 * 0.4,
            0.15 + (k / 4) as f32 * 0.35,
            -0.5,
        );
        im.set_matrix_at(k, threers::math::Matrix4::compose(p, q, Vector3::ONE));
    }
    s.add(Object3D::instanced_mesh(im));
    // A cut-out leaf: the sun's shadow rays ask it texel by texel.
    let data: Vec<u8> = (0..32 * 32)
        .flat_map(|i| {
            if (i % 32 / 4 + i / 32 / 4) % 2 == 0 {
                [40, 160, 40, 255]
            } else {
                [0, 0, 0, 0]
            }
        })
        .collect();
    let mut leaf_mat = StandardMaterial::new(Color::WHITE);
    leaf_mat.map = Some(Arc::new(Texture::new(
        32,
        32,
        TextureFormat::Rgba8UnormSrgb,
        data,
    )));
    leaf_mat.alpha_test = 0.5;
    let mut leaf = Object3D::mesh(Mesh::new(PlaneGeometry::new(1.2, 1.2), leaf_mat.into()));
    leaf.position = Vector3::new(0.3, 1.6, 0.6);
    leaf.rotate_x(-1.3);
    s.add(leaf);
    let mut sun = DirectionalLight::new(Color::WHITE, 3.0);
    sun.direction = Vector3::new(-0.3, -1.0, -0.4).normalize();
    s.add(Object3D::light(Light::Directional(sun)));
    s
}

fn render(backend: GpuBackend, spp: u32) -> (Vec<f32>, f32) {
    let mut r = RaytraceRenderer::with_backend(N, N, Box::new(backend));
    r.set_settings(RaytraceSettings {
        samples_per_pixel: spp,
        max_bounces: 6,
        adaptive_threshold: 0.0,
        denoise: false,
        ..Default::default()
    });
    let mut cam = PerspectiveCamera::new(45.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(0.0, 2.2, 4.0);
    cam.look_at(Vector3::new(0.0, 0.5, 0.0));
    let _ = r.render_to_hdr(&mut scene(), &cam);
    r.reset_film();
    let t = std::time::Instant::now();
    let img = r.render_to_hdr(&mut scene(), &cam);
    (img, t.elapsed().as_secs_f32())
}

#[test]
fn hardware_ray_queries_trace_what_the_bvh_traces() {
    let rt = match GpuBackend::headless_hardware_rt() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("no ray queries ({e}): skipped");
            return;
        }
    };
    assert!(rt.uses_hardware_rt());
    let (a, ta) = render(GpuBackend::headless().unwrap(), 256);
    let (b, tb) = render(rt, 256);
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let off = a
        .chunks(4)
        .zip(b.chunks(4))
        .filter(|(x, y)| (0..3).any(|c| (x[c] - y[c]).abs() > 0.02 * x[c].max(y[c]).max(0.05)))
        .count();
    eprintln!("mean {:.5} bvh, {:.5} hardware; {off} of {} pixels differ by over 2 %; {ta:.3} s vs {tb:.3} s", mean(&a), mean(&b), N * N);
    assert!(
        (mean(&a) - mean(&b)).abs() < 0.005 * mean(&a),
        "{} vs {}",
        mean(&a),
        mean(&b)
    );
    assert!(off < (N * N / 100) as usize, "{off} pixels differ");
}

/// Speed on a scene big enough for traversal to matter: 400 000 triangles.
#[test]
#[ignore]
fn hardware_rt_speed() {
    let Ok(rt) = GpuBackend::headless_hardware_rt() else {
        return;
    };
    let heavy = || {
        let mut s = Scene::new();
        s.background = Color::new(0.4, 0.5, 0.7);
        for k in 0..16 {
            let mut o = Object3D::mesh(Mesh::new(
                SphereGeometry::new(0.35, 160, 80),
                StandardMaterial::new(Color::from_hex(0x9050c0)).into(),
            ));
            o.position = Vector3::new((k % 4) as f32 * 0.8 - 1.2, 0.35, (k / 4) as f32 * 0.8 - 1.2);
            s.add(o);
        }
        let mut sun = DirectionalLight::new(Color::WHITE, 3.0);
        sun.direction = Vector3::new(-0.3, -1.0, -0.4).normalize();
        s.add(Object3D::light(Light::Directional(sun)));
        s
    };
    let time = |b: GpuBackend| {
        let mut r = RaytraceRenderer::with_backend(256, 256, Box::new(b));
        r.set_settings(RaytraceSettings {
            samples_per_pixel: 64,
            max_bounces: 4,
            adaptive_threshold: 0.0,
            denoise: false,
            ..Default::default()
        });
        let mut cam = PerspectiveCamera::new(45.0, 1.0, 0.1, 100.0);
        cam.position = Vector3::new(0.0, 2.5, 3.5);
        cam.look_at(Vector3::ZERO);
        let _ = r.render_to_hdr(&mut heavy(), &cam);
        r.reset_film();
        let t = std::time::Instant::now();
        let img = r.render_to_hdr(&mut heavy(), &cam);
        (
            t.elapsed().as_secs_f32(),
            img.iter().sum::<f32>() / img.len() as f32,
        )
    };
    let (a, ma) = time(GpuBackend::headless().unwrap());
    let (b, mb) = time(rt);
    eprintln!("400k triangles, 256² at 64 spp: bvh {a:.2} s (mean {ma:.4}), hardware {b:.2} s (mean {mb:.4}): {:.2}×", a / b);
}

