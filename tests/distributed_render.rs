//! Distributed rendering: workers trace disjoint shares of one sample
//! sequence (`RaytraceSettings::sample_offset`), each film travels as
//! checkpoint bytes (`film_checkpoint().to_bytes()`), and the merged film is
//! the one a single machine tracing all of them makes.

use threers::lights::{DirectionalLight, Light};
use threers::prelude::*;
use threers::raytrace::{FilmCheckpoint, RaytraceRenderer, RaytraceSettings};

const N: u32 = 32;

fn scene() -> Scene {
    let mut s = Scene::new();
    let mut b = Object3D::mesh(Mesh::new(
        SphereGeometry::new(0.8, 32, 16),
        StandardMaterial::new(Color::from_hex(0xc05030))
            .with_roughness(0.4)
            .into(),
    ));
    b.position = Vector3::new(0.0, 0.8, 0.0);
    s.add(b);
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(10.0, 10.0),
        StandardMaterial::new(Color::new(0.7, 0.7, 0.7)).into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    let mut sun = DirectionalLight::new(Color::WHITE, 2.5);
    sun.direction = Vector3::new(-0.4, -1.0, -0.3).normalize();
    s.add(Object3D::light(Light::Directional(sun)));
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(45.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 2.0, 4.0);
    c.look_at(Vector3::new(0.0, 0.6, 0.0));
    c
}

fn settings(spp: u32, offset: u32) -> RaytraceSettings {
    RaytraceSettings {
        samples_per_pixel: spp,
        max_bounces: 4,
        adaptive_threshold: 0.0,
        denoise: false,
        sample_offset: offset,
        ..Default::default()
    }
}

#[test]
fn three_workers_merge_into_one_render() {
    let mut single = RaytraceRenderer::new(N, N);
    single.set_settings(settings(48, 0));
    let whole = single.render_to_hdr(&mut scene(), &camera());

    // Each worker: its own share, sent as bytes.
    let shares: Vec<Vec<u8>> = (0..3)
        .map(|k| {
            let mut w = RaytraceRenderer::new(N, N);
            w.set_settings(settings(16, 16 * k));
            w.render(&mut scene(), &camera()).unwrap();
            w.film_checkpoint().to_bytes()
        })
        .collect();
    let mut head = RaytraceRenderer::new(N, N);
    head.set_settings(settings(0, 0));
    head.prepare(&mut scene(), &camera());
    for bytes in &shares {
        head.merge_film_checkpoint(&FilmCheckpoint::from_bytes(bytes).unwrap())
            .unwrap();
    }
    let merged = head.resolve_hdr();
    let worst = whole
        .iter()
        .zip(&merged)
        .map(|(a, b)| (a - b).abs() / a.abs().max(0.05))
        .fold(0.0f32, f32::max);
    eprintln!("3 × 16 samples merged against 48 on one machine: worst {worst:.2e}");
    assert!(worst < 1e-4, "{worst}");

    // Without offsets the workers repeat each other: the merge is just one
    // worker's image, not 48 samples' worth.
    let mut same = RaytraceRenderer::new(N, N);
    same.set_settings(settings(16, 0));
    let one = same.render_to_hdr(&mut scene(), &camera());
    let differs = whole.iter().zip(&one).any(|(a, b)| (a - b).abs() > 1e-3);
    assert!(differs, "the scene is too simple to tell samples apart");
}
