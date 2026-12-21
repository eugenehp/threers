//! A volume among other things: the same cloud twice, each with a glowing
//! glass ball and an opaque post inside it — on the left drawn as one box
//! (`volume_mesh`), on the right as bricks (`volume_objects`).
//!
//! One box sorts against the ball as one transparent object: the ball is
//! wholly in front of the cloud or wholly behind it, and the post, being
//! opaque, cuts the box's far side away entirely, so no fog lies over the
//! post's lower half. As bricks the cloud sorts piece by piece: the fog in
//! front of the ball and post covers them, the fog behind stays behind.
//!
//! Written to `out/geometry_nodes_volume_sorting.png`.
//!
//! ```bash
//! cargo run --release --example geometry_nodes_volume_sorting
//! ```

use threers::geometry_nodes::{nodes, Field, VolumeLook};
use threers::lights::Light;
use threers::postprocessing::{EffectComposer, OutputPass, RenderPass};
use threers::prelude::*;

const W: u32 = 1280;
const H: u32 = 640;
const FORMAT: threers::wgpu::TextureFormat = threers::wgpu::TextureFormat::Rgba8Unorm;

fn standard(hex: u32, roughness: f32, metalness: f32) -> StandardMaterial {
    let mut m = StandardMaterial::new(Color::from_hex(hex));
    m.roughness = roughness;
    m.metalness = metalness;
    m
}

fn main() {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x1b1f27);
    s.add_light(HemisphereLight::new(
        Color::from_hex(0xc8d8ff),
        Color::from_hex(0x2a241c),
        0.8,
    ));
    let mut sun = DirectionalLight::new(Color::from_hex(0xfff2e0), 2.4);
    sun.cast_shadow = true;
    sun.shadow.camera_size = 10.0;
    sun.shadow.normal_bias = 0.02;
    let mut l = Object3D::light(Light::Directional(sun));
    l.position = Vector3::new(-5.0, 9.0, 6.0);
    s.add(l);
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(30.0, 30.0),
        standard(0x6c6a66, 0.9, 0.0).into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.position.y = -1.0;
    floor.receive_shadow = true;
    s.add(floor);

    let density = Field::formula(
        "clamp((0.9 - length(P * vec(0.8, 1.2, 0.8))) * 2.5 + (noise(P * 2.5) - 0.5) * 1.2, 0, 1)",
    )
    .unwrap();
    let cloud = nodes::volume_cube(
        &density,
        Vector3::new(-1.3, -0.9, -1.3),
        Vector3::new(1.3, 0.9, 1.3),
        72,
    )
    .unwrap();
    let look = VolumeLook {
        density: 3.0,
        ..Default::default()
    };

    for (k, x) in [-1.8f32, 1.8].into_iter().enumerate() {
        let at = Vector3::new(x, 0.0, 0.0);
        if k == 0 {
            let mut o = Object3D::mesh(cloud.volume_mesh(&look).unwrap());
            o.position = at;
            s.add(o);
        } else {
            for o in cloud.volume_objects(&look, 8, at) {
                s.add(o);
            }
        }
        for shell in cloud.volume_shadow_casters(&look, 4) {
            let mut c = Object3D::mesh(shell);
            c.position = at;
            c.cast_shadow = true;
            s.add(c);
        }
        // A glowing glass ball inside the cloud, a little toward the camera.
        let mut glass = standard(0xff8a3d, 0.2, 0.0);
        glass.transparent = Some(true);
        glass.opacity = 0.65;
        glass.emissive = Color::from_hex(0xff6a1a);
        glass.emissive_intensity = 1.5;
        let mut ball = Object3D::mesh(Mesh::new(SphereGeometry::new(0.35, 32, 16), glass.into()));
        ball.position = at + Vector3::new(0.25, 0.1, 0.3);
        s.add(ball);
        // An opaque post through the cloud, behind the ball.
        let mut post = Object3D::mesh(Mesh::new(
            BoxGeometry::new(0.18, 2.2, 0.18),
            standard(0x3a7bd5, 0.5, 0.0).into(),
        ));
        post.position = at + Vector3::new(-0.35, 0.1, -0.25);
        post.cast_shadow = true;
        s.add(post);
    }

    let mut camera = PerspectiveCamera::new(38.0, W as f32 / H as f32, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 1.6, 6.5);
    camera.look_at(Vector3::new(0.0, 0.0, 0.0));
    let mut hr = HeadlessRenderer::builder()
        .size(W, H)
        .color_format(FORMAT)
        .build()
        .expect("a GPU adapter");
    let mut composer = EffectComposer::with_size(W, H);
    composer.set_screen_format(FORMAT);
    composer.add_pass(RenderPass::new());
    composer.add_pass(OutputPass::new());
    let px = hr.compose(&mut composer, &mut s, &camera);
    std::fs::create_dir_all("out").unwrap();
    std::fs::write(
        "out/geometry_nodes_volume_sorting.png",
        encode_png(W, H, &px),
    )
    .unwrap();
    println!("wrote out/geometry_nodes_volume_sorting.png");
}
