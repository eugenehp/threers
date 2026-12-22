//! Opaque draws that can never discard run a discard-free twin of the main
//! shader (#10): Apple GPUs keep hidden-surface removal off for a pipeline
//! whose fragment shader might discard, taken or not. The twin must draw the
//! same picture as the shader it stands in for, and must not stand in where a
//! draw does discard (alpha test, clip plane; `tests/alpha_test.rs` and
//! `tests/clip_plane.rs` check those still cut).
//!
//! Skipped without a GPU adapter.

use threers::lights::{DirectionalLight, Light, PointLight};
use threers::math::Plane;
use threers::prelude::*;

const N: u32 = 128;

/// Overlapping opaque surfaces of several kinds, lit and shadowed: a floor,
/// a box in front of a sphere, a torus knot, all hiding parts of each other.
fn opaque_scene() -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x101820);
    let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
    sun.direction = Vector3::new(-0.4, -1.0, -0.3).normalize();
    sun.cast_shadow = true;
    sun.shadow.camera_size = 12.0;
    let mut sun = Object3D::light(Light::Directional(sun));
    sun.position = Vector3::new(4.0, 10.0, 3.0);
    s.add(sun);
    let mut lamp = Object3D::light(Light::Point(PointLight::new(
        Color::from_hex(0xffaa66),
        30.0,
    )));
    lamp.position = Vector3::new(-2.0, 3.0, 2.0);
    s.add(lamp);

    let mut floor_m = StandardMaterial::new(Color::from_hex(0x88aa88));
    floor_m.roughness = 0.8;
    let mut floor = Object3D::mesh(Mesh::new(PlaneGeometry::new(20.0, 20.0), floor_m.into()));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.receive_shadow = true;
    s.add(floor);

    let mut sphere = Object3D::mesh(Mesh::new(
        SphereGeometry::new(1.2, 32, 16),
        PhongMaterial::new(Color::from_hex(0xcc4444)).into(),
    ));
    sphere.position = Vector3::new(0.5, 1.2, -1.5);
    sphere.cast_shadow = true;
    sphere.receive_shadow = true;
    s.add(sphere);

    let mut cube_m = StandardMaterial::new(Color::from_hex(0x4466cc));
    cube_m.metalness = 0.5;
    cube_m.roughness = 0.3;
    let mut cube = Object3D::mesh(Mesh::new(BoxGeometry::new(1.4, 1.4, 1.4), cube_m.into()));
    cube.position = Vector3::new(-0.3, 0.7, 0.6);
    cube.cast_shadow = true;
    s.add(cube);

    let mut back = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 2.0, 1.0),
        LambertMaterial::new(Color::from_hex(0xdddd55)).into(),
    ));
    back.position = Vector3::new(2.2, 1.0, -0.5);
    back.cast_shadow = true;
    s.add(back);
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(3.0, 4.0, 7.0);
    c.look_at(Vector3::new(0.0, 0.8, 0.0));
    c
}

#[test]
fn opaque_draws_run_the_discard_free_twin_and_draw_the_same() {
    for msaa in [1, 4] {
        let build = || threers::HeadlessRenderer::builder().size(N, N).build();
        let (Ok(mut solid), Ok(mut stock)) = (build(), build()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        solid.set_msaa(msaa);
        stock.set_msaa(msaa);
        stock.renderer().force_discarding_shaders(true);

        let a = solid.render_to_rgba(&mut opaque_scene(), &camera());
        let b = stock.render_to_rgba(&mut opaque_scene(), &camera());
        assert!(
            solid.renderer().solid_shader_count() > 0,
            "msaa {msaa}: no opaque draw ran the discard-free twin"
        );
        assert_eq!(stock.renderer().solid_shader_count(), 0);
        // Single-sampled, the twin is the same shader arithmetic and draws the
        // same bytes. Multisampled on Apple GPUs (M4 Pro, 2026-12), a handful of
        // pixels on the sphere move by up to 3 steps, most likely as
        // hidden-surface removal (now on) treats their samples. Two stock
        // renderers agree there exactly, so the bound is the twin's.
        let worst = a
            .iter()
            .zip(&b)
            .map(|(p, q)| p.abs_diff(*q))
            .max()
            .unwrap_or(0);
        let differing = a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| p != q).count();
        let (most, steps) = if msaa == 1 {
            (0, 0)
        } else {
            ((N * N / 1000) as usize, 4)
        };
        assert!(
            differing <= most && worst <= steps,
            "msaa {msaa}: {differing} pixels differ between the twin and the stock shader, \
             by up to {worst}"
        );
        // Something was drawn, not two empty frames.
        let lit = a.chunks(4).filter(|p| p[0] > 120 || p[2] > 120).count();
        assert!(
            lit > (N * N / 8) as usize,
            "msaa {msaa}: only {lit} lit pixels"
        );
    }
}

#[test]
fn draws_that_discard_keep_the_shader_that_can() {
    let Ok(mut r) = threers::HeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let mut s = Scene::new();
    s.add(Object3D::light(Light::Directional(DirectionalLight::new(
        Color::WHITE,
        1.0,
    ))));
    let mut cut = StandardMaterial::new(Color::WHITE);
    cut.alpha_test = 0.5;
    s.add(Object3D::mesh(Mesh::new(
        SphereGeometry::new(1.0, 16, 8),
        cut.into(),
    )));
    let mut clipped = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        StandardMaterial::new(Color::WHITE).into(),
    ));
    clipped.clip_plane = Some(Plane::new(Vector3::new(1.0, 0.0, 0.0), 0.0));
    s.add(clipped);
    r.render_to_rgba(&mut s, &camera());
    assert_eq!(r.renderer().solid_shader_count(), 0);
}
