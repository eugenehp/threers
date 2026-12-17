//! A kagome basket — the triaxial bamboo weave — rendered headless to a PNG.
//!
//! Three families of flat strips run at 60° to one another and leave the
//! kagome pattern: hexagonal holes ringed by triangles, every strip going over,
//! under, over, under. [`KagomeBasket`] builds each family and the two rims;
//! the browser demo (`web/examples/kagome-basket.html`) uses the same one.
//!
//! ```text
//! cargo run --release --example kagome_basket          # out/kagome_basket.png
//! cargo run --release --example kagome_basket -- out/basket.png
//! ```

use std::f32::consts::FRAC_PI_2;

use threers::{
    encode_png, AmbientLight, BufferGeometry, Color, DirectionalLight, Euler, HeadlessRenderer,
    KagomeBasket, Mesh, Object3D, PerspectiveCamera, PlaneGeometry, Scene, StandardMaterial,
    Vector3,
};

fn main() {
    let out = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .unwrap_or_else(|| "out/kagome_basket.png".into());

    // Sizes in cm.
    let basket = KagomeBasket::default();
    let rounds_cane = Color::new(0.58, 0.36, 0.17);
    let cane = Color::new(0.86, 0.68, 0.42);

    let mut scene = Scene::new();
    scene.background = Color::new(0.11, 0.12, 0.13);
    // The horizontal rounds in a darker cane than the diagonals.
    scene.add(part(basket.strips(0), rounds_cane));
    scene.add(part(basket.strips(1), cane));
    scene.add(part(basket.strips(2), cane));
    scene.add(part(basket.rim(true), rounds_cane));
    scene.add(part(basket.rim(false), rounds_cane));

    let mut ground = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(600.0, 600.0),
        StandardMaterial::new(Color::new(0.52, 0.5, 0.47))
            .with_roughness(0.85)
            .with_metalness(0.0)
            .into(),
    ));
    ground.quaternion = Euler::new(-FRAC_PI_2, 0.0, 0.0).to_quaternion();
    ground.receive_shadow = true;
    scene.add(ground);

    scene.add_light(AmbientLight::new(Color::WHITE, 0.35));
    let mut sun = Object3D::light({
        let mut l = DirectionalLight::new(Color::new(1.0, 0.96, 0.9), 2.8);
        l.cast_shadow = true;
        l.shadow.camera_size = 30.0;
        l.shadow.camera_near = 1.0;
        l.shadow.camera_far = 120.0;
        l.shadow.map_size = 4096;
        l
    });
    sun.position = Vector3::new(34.0, 40.0, 6.0);
    scene.add(sun);

    let (w, h) = (1600u32, 1200u32);
    let mut renderer = match HeadlessRenderer::builder()
        .size(w, h)
        .supersample(2)
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("headless renderer unavailable ({e}) — needs a GPU adapter.");
            std::process::exit(2);
        }
    };
    let (rw, rh) = renderer.render_size();
    let mut camera = PerspectiveCamera::new(32.0, w as f32 / h as f32, 1.0, 400.0);
    camera.position = Vector3::new(30.0, 34.0, 42.0);
    camera.look_at(Vector3::new(0.0, 5.0, 0.0));
    scene.update_world();
    let rgba = renderer.render_to_rgba(&mut scene, &camera);
    if let Some(dir) = std::path::Path::new(&out).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&out, encode_png(rw, rh, &rgba)).expect("write png");
    println!("wrote {out} ({rw}x{rh})");
}

fn part(geometry: BufferGeometry, color: Color) -> Object3D {
    let mut mesh = Object3D::mesh(Mesh::new(
        geometry,
        StandardMaterial::new(color)
            .with_roughness(0.55)
            .with_metalness(0.0)
            .into(),
    ));
    mesh.cast_shadow = true;
    mesh.receive_shadow = true;
    mesh
}
