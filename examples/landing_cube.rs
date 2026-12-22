//! The Rust snippet on the site's landing page (web/index.html), kept here
//! so CI compiles it; web/scripts/landing-snippets.mjs checks the two match.
//! `cargo run --example landing_cube` writes cube.png.

use threers::prelude::*;

fn main() {
    let mut scene = Scene::new();
    scene.add(Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        Material::Standard(StandardMaterial::new(Color::from_hex(0xff8844))),
    )));
    let mut sun = DirectionalLight::new(Color::WHITE, 3.0);
    sun.direction = Vector3::new(-1.0, -2.0, -1.5).normalize();
    scene.add_light(sun);
    scene.add_light(AmbientLight::new(Color::WHITE, 0.4));

    let mut camera = PerspectiveCamera::new(50.0, 16.0 / 9.0, 0.1, 100.0);
    camera.position = Vector3::new(3.0, 2.0, 4.0);
    camera.look_at(Vector3::ZERO);

    let mut renderer = HeadlessRenderer::builder().size(1280, 720).build().unwrap();
    renderer.set_msaa(4); // antialiasing: off by default, as in three.js
    let rgba = renderer.render_to_rgba(&mut scene, &camera);
    std::fs::write("cube.png", threers::encode_png(1280, 720, &rgba)).unwrap();
}
