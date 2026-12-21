use threers::geometry_nodes::{modeling, nodes, Domain, Field, Geometry};
use threers::lights::Light;
use threers::postprocessing::{EffectComposer, OutputPass, RenderPass};
use threers::prelude::*;
const W: u32 = 1280;
const H: u32 = 400;
const FORMAT: threers::wgpu::TextureFormat = threers::wgpu::TextureFormat::Rgba8Unorm;
fn main() {
    let low = modeling::decimate(&nodes::ico_sphere(0.6, 3), 0.12);
    let inset = modeling::inset(&low, &true.into(), 0.03, 0.03);
    let colour = Field::switch(
        Field::attribute("top"),
        Field::vector(0.92, 0.8, 0.35),
        Field::vector(0.2, 0.22, 0.28),
    );
    let smoothed = modeling::smooth_by_angle(&inset, 0.6);
    let variants: Vec<(&str, Geometry, bool)> = vec![
        (
            "full",
            nodes::store_named_attribute(&smoothed, Domain::Face, "color", &colour),
            true,
        ),
        ("no colour", smoothed.clone(), false),
        ("inset only", inset.clone(), false),
        ("decimated", low.clone(), false),
        (
            "flat",
            nodes::set_shade_smooth(&smoothed, &true.into(), false),
            false,
        ),
    ];
    let mut s = Scene::new();
    s.background = Color::from_hex(0x1b1f27);
    s.add_light(HemisphereLight::new(
        Color::from_hex(0xc8d8ff),
        Color::from_hex(0x2a241c),
        0.8,
    ));
    let sun = DirectionalLight::new(Color::from_hex(0xfff2e0), 2.4);
    let mut l = Object3D::light(Light::Directional(sun));
    l.position = Vector3::new(-5.0, 9.0, 6.0);
    s.add(l);
    for (i, (_, g, coloured)) in variants.iter().enumerate() {
        let mut m =
            StandardMaterial::new(Color::from_hex(if *coloured { 0xffffff } else { 0xd0c080 }));
        m.roughness = 0.55;
        let mut o = Object3D::mesh(Mesh::new(g.to_buffer_geometry(), m.into()));
        o.position = Vector3::new(-3.0 + i as f32 * 1.5, 0.0, 0.0);
        s.add(o);
    }
    let mut camera = PerspectiveCamera::new(30.0, W as f32 / H as f32, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 2.0, 9.0);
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
    std::fs::write("out/probe.png", encode_png(W, H, &px)).unwrap();
}
