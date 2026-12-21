//! `Renderer::set_auto_instancing`: identical opaque meshes drawn as one
//! instanced draw. The reference is the renderer with it off, which draws each
//! mesh by itself; the counts say that batching really happened.

use std::sync::Arc;
use threers::lights::Light;
use threers::prelude::*;

const W: u32 = 128;
const H: u32 = 96;

fn renderer() -> Option<HeadlessRenderer> {
    match HeadlessRenderer::builder().size(W, H).build() {
        Ok(r) => Some(r),
        Err(_) => {
            eprintln!("skipping: no GPU adapter");
            None
        }
    }
}

fn standard(hex: u32) -> Arc<Material> {
    let mut m = StandardMaterial::new(Color::from_hex(hex));
    m.roughness = 0.5;
    Arc::new(Material::Standard(m))
}

/// A floor, a casting sun, and 200 meshes: boxes and spheres in two materials,
/// turned and stretched unevenly (so a wrong normal shows), a few behind the
/// camera casting into view, some casting no shadow, and one transparent pair.
fn scene() -> Scene {
    let mut s = Scene::new();
    s.add_light(AmbientLight::new(Color::WHITE, 0.2));
    let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
    sun.direction = Vector3::new(-0.4, -1.0, -0.6).normalize();
    sun.cast_shadow = true;
    sun.shadow.camera_size = 24.0;
    s.add(Object3D::light(Light::Directional(sun)));
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(40.0, 40.0),
        Material::Standard(StandardMaterial::new(Color::from_hex(0xbbbbbb))),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.receive_shadow = true;
    s.add(floor);

    let shapes = [
        Arc::new(BoxGeometry::new(0.6, 0.6, 0.6)),
        Arc::new(SphereGeometry::new(0.4, 16, 10)),
    ];
    let materials = [standard(0xcc5533), standard(0x3366cc)];
    for i in 0..200usize {
        let mut o = Object3D::mesh(Mesh::from_arc(
            shapes[i % 2].clone(),
            materials[(i / 2) % 2].clone(),
        ));
        o.position = Vector3::new((i % 20) as f32 - 9.5, 0.6, (i / 20) as f32 * 1.6 - 5.0);
        o.rotate_x(i as f32 * 0.37);
        o.rotate_y(i as f32 * 0.21);
        o.scale = Vector3::new(1.0, 1.0 + (i % 3) as f32 * 0.6, 0.7);
        o.cast_shadow = i % 5 != 0;
        o.receive_shadow = true;
        s.add(o);
    }
    let mut glass = StandardMaterial::new(Color::from_hex(0x22ff88));
    glass.opacity = 0.5;
    glass.transparent = Some(true);
    let glass = Arc::new(Material::Standard(glass));
    for x in [-1.0, 1.0] {
        let mut o = Object3D::mesh(Mesh::from_arc(shapes[0].clone(), glass.clone()));
        o.position = Vector3::new(x, 2.0, 2.0);
        s.add(o);
    }
    s
}

fn camera(from: Vector3, to: Vector3) -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(50.0, W as f32 / H as f32, 0.1, 100.0);
    c.position = from;
    c.look_at(to);
    c
}

/// Pixels that differ by more than `tolerance` in some channel.
fn differing(a: &[u8], b: &[u8], tolerance: u8) -> usize {
    a.chunks(4)
        .zip(b.chunks(4))
        .filter(|(p, q)| p.iter().zip(*q).any(|(x, y)| x.abs_diff(*y) > tolerance))
        .count()
}

/// Both halves share a renderer: on a software GPU, compiling its pipelines is
/// nearly all of the time.
#[test]
fn batching_does_not_change_the_picture() {
    let Some(mut hr) = renderer() else { return };
    still_views(&mut hr);
    a_mesh_that_moves(&mut hr);
}

fn still_views(hr: &mut HeadlessRenderer) {
    let mut s = scene();
    let views = [
        camera(Vector3::new(0.0, 8.0, 14.0), Vector3::ZERO),
        // Among them: most of every batch is out of view, some of it behind.
        camera(Vector3::new(1.0, 2.5, 3.0), Vector3::new(-6.0, 0.5, -3.0)),
        // Nothing but empty sky in view.
        camera(Vector3::new(0.0, 5.0, 0.0), Vector3::new(0.0, 50.0, 1.0)),
    ];
    for (v, cam) in views.iter().enumerate() {
        hr.renderer().set_auto_instancing(false);
        let single = hr.render_to_rgba(&mut s, cam);
        let counts = hr.renderer().cull_stats();
        assert_eq!(hr.renderer().auto_instancing_stats(), (0, 0));

        hr.renderer().set_auto_instancing(true);
        let batched = hr.render_to_rgba(&mut s, cam);
        // Two shapes, two materials, casting or not: eight batches of all 200.
        assert_eq!(hr.renderer().auto_instancing_stats(), (8, 200), "view {v}");
        assert_eq!(
            hr.renderer().cull_stats(),
            counts,
            "view {v}: the same meshes are in view"
        );
        let wrong = differing(&single, &batched, 2);
        assert!(wrong <= 4, "view {v}: {wrong} pixels differ");
    }
}

/// A moved mesh moves in the next frame, with its shadow.
fn a_mesh_that_moves(hr: &mut HeadlessRenderer) {
    let mut s = scene();
    let cam = camera(Vector3::new(0.0, 8.0, 14.0), Vector3::ZERO);
    hr.renderer().set_auto_instancing(true);
    let before = hr.render_to_rgba(&mut s, &cam);

    let geo = Arc::new(BoxGeometry::new(2.0, 2.0, 2.0));
    let mat = standard(0xffffff);
    let ids: Vec<ObjectId> = (0..2)
        .map(|i| {
            let mut o = Object3D::mesh(Mesh::from_arc(geo.clone(), mat.clone()));
            o.position = Vector3::new(i as f32 * 4.0 - 2.0, 3.0, 4.0);
            o.cast_shadow = true;
            s.add(o)
        })
        .collect();
    let placed = hr.render_to_rgba(&mut s, &cam);
    assert_eq!(hr.renderer().auto_instancing_stats(), (9, 202));
    assert!(
        differing(&before, &placed, 8) > 100,
        "the two new boxes show"
    );
    s.arena.get_mut(ids[0]).expect("just added").position.x = -5.0;
    let moved = hr.render_to_rgba(&mut s, &cam);
    assert_eq!(hr.renderer().auto_instancing_stats(), (9, 202));
    assert!(differing(&placed, &moved, 8) > 100, "the box moved");

    hr.renderer().set_auto_instancing(false);
    let reference = hr.render_to_rgba(&mut s, &cam);
    assert!(differing(&moved, &reference, 2) <= 4);
}
