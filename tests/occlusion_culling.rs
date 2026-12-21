//! `Renderer::set_occlusion_culling`: meshes behind others left out. The
//! reference is the same view with it off, which every pixel has to match; the
//! counts say that something really was left out.
#![cfg(feature = "occlusion")]

use std::sync::Arc;
use threers::lights::Light;
use threers::prelude::*;

const W: u32 = 160;
const H: u32 = 96;

fn basic(hex: u32) -> Material {
    Material::Basic(BasicMaterial::new(Color::from_hex(hex)))
}

/// A street: two walls with a gap between them, and 300 small boxes behind,
/// some peeping over the top, some seen through the gap, and a sun that throws
/// the hidden ones' shadows out into view.
fn street() -> Scene {
    let mut s = Scene::new();
    let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
    sun.direction = Vector3::new(0.1, -1.0, 1.2).normalize();
    sun.cast_shadow = true;
    sun.shadow.camera_size = 24.0;
    s.add(Object3D::light(Light::Directional(sun)));
    let white = || Material::Lambert(LambertMaterial::new(Color::WHITE));
    let mut floor = Object3D::mesh(Mesh::new(PlaneGeometry::new(60.0, 60.0), white()));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.receive_shadow = true;
    s.add(floor);
    for x in [-6.2, 6.2] {
        let mut wall = Object3D::mesh(Mesh::new(BoxGeometry::new(12.0, 3.0, 0.4), basic(0x885533)));
        wall.position = Vector3::new(x, 1.5, 0.0);
        s.add(wall);
    }
    let shape = Arc::new(BoxGeometry::new(0.5, 0.5, 0.5));
    let paint = [0xff0000, 0x00ff00, 0x2222ff].map(|c| Arc::new(basic(c)));
    for i in 0..300usize {
        let mut o = Object3D::mesh(Mesh::from_arc(shape.clone(), paint[i % 3].clone()));
        let row = (i / 60) as f32;
        o.position = Vector3::new(
            (i % 30) as f32 * 0.8 - 11.6,
            0.4 + ((i / 30) % 2) as f32,
            -1.5 - row * 1.5,
        );
        if i % 37 == 0 {
            o.position.y = 3.4;
        }
        o.cast_shadow = true;
        s.add(o);
    }
    // A one-sided sheet with its back to the camera: not drawn, hides nothing.
    let mut sheet = Object3D::mesh(Mesh::new(PlaneGeometry::new(30.0, 10.0), basic(0xff00ff)));
    sheet.position = Vector3::new(0.0, 2.0, 2.0);
    sheet.rotate_y(std::f32::consts::PI);
    s.add(sheet);
    s
}

fn camera(from: Vector3, to: Vector3) -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(50.0, W as f32 / H as f32, 0.1, 100.0);
    c.position = from;
    c.look_at(to);
    c
}

#[test]
fn what_is_left_out_was_not_to_be_seen() {
    let Ok(mut hr) = HeadlessRenderer::builder().size(W, H).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let mut s = street();
    let views = [
        (
            camera(Vector3::new(0.0, 1.6, 9.0), Vector3::new(0.0, 1.5, 0.0)),
            150,
        ),
        // Off to one side, the gap between the walls at a slant.
        (
            camera(Vector3::new(5.0, 1.0, 6.0), Vector3::new(-2.0, 1.2, 0.0)),
            100,
        ),
        // From above nothing much is hidden, from behind the boxes nothing is.
        (
            camera(Vector3::new(0.0, 14.0, 9.0), Vector3::new(0.0, 0.0, -3.0)),
            0,
        ),
        (camera(Vector3::new(0.0, 1.5, -14.0), Vector3::ZERO), 0),
    ];
    for (v, (cam, least)) in views.iter().enumerate() {
        for batched in [false, true] {
            hr.renderer().set_auto_instancing(batched);
            hr.renderer().set_occlusion_culling(false);
            let all = hr.render_to_rgba(&mut s, cam);
            let (drawn, culled) = hr.renderer().cull_stats();

            hr.renderer().set_occlusion_culling(true);
            let some = hr.render_to_rgba(&mut s, cam);
            let hidden = hr.renderer().occluded();
            eprintln!("view {v}, batched {batched}: {hidden} of {drawn} in view are hidden");
            assert!(hidden >= *least, "view {v}: only {hidden} hidden");
            assert_eq!(
                hr.renderer().cull_stats(),
                (drawn - hidden, culled + hidden),
                "view {v}"
            );
            let wrong = all
                .chunks(4)
                .zip(some.chunks(4))
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(wrong, 0, "view {v}, batched {batched}: pixels changed");
        }
    }
}
