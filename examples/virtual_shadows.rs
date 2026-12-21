//! Virtual shadow maps: an avenue of columns running 400 units from the
//! camera, under one sun. Above, its shadow in four cascades of 2048²; below,
//! in a virtual shadow map whose pages all fit one of them. The virtual one is
//! as sharp at the far columns as at the near, and what it keeps between frames is printed as the camera walks and as one post moves. Written to
//! `out/virtual_shadows.png`.
//!
//! ```bash
//! cargo run --release --example virtual_shadows
//! ```

use threers::lights::Light;
use threers::prelude::*;

const W: u32 = 960;
const H: u32 = 400;

fn standard(hex: u32) -> Material {
    let mut m = StandardMaterial::new(Color::from_hex(hex));
    m.roughness = 0.9;
    m.metalness = 0.0;
    Material::Standard(m)
}

fn scene(virtual_map: bool) -> (Scene, threers::core::ObjectId) {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x9fb8d0);
    s.add_light(HemisphereLight::new(
        Color::from_hex(0xbcd4ff),
        Color::from_hex(0x3a3028),
        0.6,
    ));
    let mut sun = DirectionalLight::new(Color::from_hex(0xfff1dc), 3.0);
    sun.direction = Vector3::new(0.5, -1.0, 0.9).normalize();
    sun.cast_shadow = true;
    sun.shadow.cascades = 4;
    sun.shadow.cascade_distance = 420.0;
    sun.shadow.normal_bias = 0.01;
    sun.shadow.map_size = 2048;
    sun.shadow.virtual_map = virtual_map.then(VirtualShadow::default);
    s.add(Object3D::light(Light::Directional(sun)));

    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(1000.0, 1000.0),
        standard(0xd8d2c8),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.receive_shadow = true;
    s.add(floor);

    // Posts with three thin rails on each: what a coarse map loses. A page
    // follows the instances over it, not the mesh, so moving one post draws
    // only its own pages.
    let mut posts = InstancedMesh::new(BoxGeometry::new(0.35, 3.0, 0.35), standard(0xc8553d), 120);
    let mut rails = InstancedMesh::new(BoxGeometry::new(1.6, 0.06, 0.06), standard(0xc8553d), 360);
    for i in 0..120 {
        let x = if i % 2 == 0 { -3.5 } else { 3.5 };
        let z = -((i / 2) as f32) * 6.5;
        posts.set_matrix_at(i, Matrix4::translation(Vector3::new(x, 1.5, z)));
        for (k, y) in [2.0, 2.4, 2.8].into_iter().enumerate() {
            rails.set_matrix_at(i * 3 + k, Matrix4::translation(Vector3::new(x, y, z)));
        }
    }
    let [posts, _] = [posts, rails].map(|im| {
        let mut o = Object3D::instanced_mesh(im);
        o.cast_shadow = true;
        o.receive_shadow = true;
        s.add(o)
    });
    (s, posts)
}

fn camera(walked: f32) -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(35.0, W as f32 / H as f32, 0.1, 1000.0);
    c.position = Vector3::new(0.5, 7.0, 14.0 - walked);
    c.look_at(Vector3::new(0.0, 0.0, -16.0 - walked));
    c
}

fn main() {
    let mut hr = HeadlessRenderer::builder()
        .size(W, H)
        .lazy(true)
        .build()
        .expect("a GPU adapter");
    if !hr.renderer().supports_virtual_shadows() {
        println!("no virtual shadow maps on this device: both halves are cascades");
    }
    let mut sheet = hr.render_to_rgba(&mut scene(false).0, &camera(0.0));
    let (mut s, posts) = scene(true);
    sheet.extend(hr.render_to_rgba(&mut s, &camera(0.0)));
    let say = |what: &str, hr: &mut HeadlessRenderer| {
        let s = hr.renderer().virtual_shadow_stats();
        println!(
            "{what}: {} pages needed, {} drawn (the pool holds {}, {} levels coarser than asked)",
            s.needed, s.drawn, s.capacity, s.coarsened
        );
    };
    say("the first frame", &mut hr);
    hr.render(&mut s, &camera(0.0));
    say("the same again", &mut hr);
    hr.render(&mut s, &camera(0.2));
    say("a step forward", &mut hr);
    if let ObjectKind::InstancedMesh(im) = &mut s.get_mut(posts).expect("in the scene").kind {
        im.set_matrix_at(0, Matrix4::translation(Vector3::new(-3.0, 1.5, 0.0)));
    }
    hr.render(&mut s, &camera(0.2));
    say("a post moved", &mut hr);

    std::fs::create_dir_all("out").unwrap();
    std::fs::write("out/virtual_shadows.png", encode_png(W, H * 2, &sheet)).unwrap();
    println!("wrote out/virtual_shadows.png (cascades above, virtual below)");
}
