//! The sky stays behind everything, however far away it is and whichever is
//! drawn first. It is pinned to the far plane in the vertex stage, as
//! three.js's `Sky` is (`gl_Position.z = gl_Position.w`); pinned at 0.999 of
//! the depth range instead, an object 400 units out (camera 0.1 to 1000) lay
//! behind it, and a sky drawn after it painted over it.

use threers::{
    BasicMaterial, BoxGeometry, Color, HeadlessRenderer, Material, Mesh, Object3D,
    PerspectiveCamera, Scene, Vector3,
};

#[test]
fn a_far_object_shows_in_front_of_the_sky_in_either_order() {
    let Ok(mut r) = HeadlessRenderer::builder()
        .size(64, 32)
        .color_format(threers::wgpu::TextureFormat::Rgba8Unorm)
        .build()
    else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    r.set_msaa(1);
    for reversed in [false, true] {
        r.renderer().set_reversed_z(reversed);
        for sky_first in [true, false] {
            let mut scene = Scene::new();
            let sky = || {
                Object3D::mesh(Mesh::new(
                    BoxGeometry::new(150.0, 150.0, 150.0),
                    Material::Sky(Default::default()),
                ))
            };
            if sky_first {
                scene.add(sky());
            }
            let mut far = Object3D::mesh(Mesh::new(
                BoxGeometry::new(120.0, 120.0, 1.0),
                Material::Basic(BasicMaterial::new(Color::new(1.0, 0.0, 0.0))),
            ));
            far.position = Vector3::new(0.0, 0.0, -400.0);
            scene.add(far);
            if !sky_first {
                scene.add(sky());
            }
            let mut cam = PerspectiveCamera::new(60.0, 2.0, 0.1, 1000.0);
            cam.look_at(Vector3::new(0.0, 0.0, -1.0));
            scene.update_world();
            let px = r.render_to_rgba(&mut scene, &cam);
            let i = ((16 * 64 + 32) * 4) as usize;
            assert_eq!(
                &px[i..i + 3],
                &[255, 0, 0],
                "reversed {reversed}, sky first {sky_first}: the box should cover the sky"
            );
        }
    }
}
