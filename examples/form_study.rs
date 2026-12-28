//! FormStudyPass: one coloured, lit scene as rendered and as a white model:
//! every surface near-white clay in a few soft bands under a light fixed to
//! the camera, creases darkened, silhouettes and edges inked. The panels:
//! as rendered, the white model, smooth shading (one band), a pastel tint
//! of each surface's own colour, and the bare clay with no outline and no
//! cavity. Written to `out/form_study.png`, three across and two down.
//!
//! ```bash
//! cargo run --release --example form_study
//! ```

use threers::geometries::{RoundedBoxGeometry, TeapotGeometry, TeapotOptions};
use threers::lights::Light;
use threers::postprocessing::{
    EffectComposer, FormStudyPass, OutputPass, ParamValue, Pass, RenderPass,
};
use threers::prelude::*;

const W: u32 = 480;
const H: u32 = 320;
const FORMAT: threers::wgpu::TextureFormat = threers::wgpu::TextureFormat::Rgba8Unorm;

fn standard(hex: u32, roughness: f32, metalness: f32) -> StandardMaterial {
    let mut m = StandardMaterial::new(Color::from_hex(hex));
    m.roughness = roughness;
    m.metalness = metalness;
    m
}

/// Coloured, glossy, metallic shapes on a floor, under a sun and a sky.
fn scene() -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x1a2230);
    s.add_light(HemisphereLight::new(
        Color::from_hex(0xa8c4ff),
        Color::from_hex(0x2c241c),
        0.8,
    ));
    let mut sun = DirectionalLight::new(Color::from_hex(0xfff2e0), 2.6);
    sun.cast_shadow = true;
    sun.shadow.camera_size = 12.0;
    sun.shadow.normal_bias = 0.02;
    let mut l = Object3D::light(Light::Directional(sun));
    l.position = Vector3::new(4.0, 7.0, 3.0);
    s.add(l);

    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(40.0, 40.0),
        standard(0x5a5046, 0.85, 0.0).into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.receive_shadow = true;
    s.add(floor);

    let mut add = |geometry: BufferGeometry, material: StandardMaterial, at: Vector3, yaw: f32| {
        let mut o = Object3D::mesh(Mesh::new(geometry, material.into()));
        o.position = at;
        o.rotate_y(yaw);
        o.cast_shadow = true;
        o.receive_shadow = true;
        s.add(o);
    };
    add(
        TeapotGeometry::new(TeapotOptions {
            size: 0.9,
            segments: 12,
            ..TeapotOptions::default()
        }),
        standard(0xc8553d, 0.35, 0.0),
        Vector3::new(0.0, 0.9, 0.0),
        0.6,
    );
    add(
        RoundedBoxGeometry::new(1.4, 1.4, 1.4, 4, 0.18),
        standard(0x3d7fc8, 0.5, 0.0),
        Vector3::new(-2.4, 0.7, -0.6),
        0.5,
    );
    add(
        TorusKnotGeometry::new(0.5, 0.16, 160, 24, 2, 3),
        standard(0xd8b050, 0.25, 1.0),
        Vector3::new(2.3, 1.0, -0.4),
        0.0,
    );
    add(
        CylinderGeometry::new(0.5, 0.5, 2.6, 48, 1, false, 0.0, std::f32::consts::TAU),
        standard(0x6a9a58, 0.6, 0.0),
        Vector3::new(-0.6, 1.3, -3.0),
        0.0,
    );
    add(
        SphereGeometry::new(0.55, 64, 32),
        standard(0xb070c8, 0.1, 0.0),
        Vector3::new(1.2, 0.55, 1.8),
        0.0,
    );
    add(
        BoxGeometry::new(1.0, 0.5, 1.0),
        standard(0xe0e0e0, 0.7, 0.0),
        Vector3::new(-1.6, 0.25, 1.6),
        0.8,
    );
    s
}

fn study(set: &[(&str, ParamValue)]) -> Vec<Box<dyn Pass>> {
    let mut p = FormStudyPass::new(0, 0);
    for (k, v) in set {
        assert!(p.set(k, v.clone()), "FormStudyPass has no {k}");
    }
    vec![Box::new(p)]
}

fn main() {
    let mut hr = HeadlessRenderer::builder()
        .size(W, H)
        .color_format(FORMAT)
        .build()
        .expect("a GPU adapter");
    let f = ParamValue::Float;
    let b = ParamValue::Bool;

    type Chain = Box<dyn Fn() -> Vec<Box<dyn Pass>>>;
    let panels: Vec<(&str, Chain)> = vec![
        ("as rendered", Box::new(Vec::new)),
        ("white model", Box::new(|| study(&[]))),
        (
            "smooth",
            Box::new(move || study(&[("bands", f(1.0)), ("shadow", f(0.6))])),
        ),
        ("tinted", Box::new(move || study(&[("tint", f(0.35))]))),
        (
            "warm paper",
            Box::new(move || study(&[("background", f(0.93)), ("bands", f(4.0))])),
        ),
        (
            "bare clay",
            Box::new(move || study(&[("outline", b(false)), ("cavity", f(0.0))])),
        ),
    ];

    let cols = 3u32;
    let rows = (panels.len() as u32).div_ceil(cols);
    let mut sheet = vec![0u8; (W * cols * H * rows * 4) as usize];
    for (n, (name, chain)) in panels.iter().enumerate() {
        let mut s = scene();
        let mut composer = EffectComposer::with_size(W, H);
        composer.set_screen_format(FORMAT);
        composer.add_pass(RenderPass::new());
        for pass in chain() {
            composer.add_boxed(pass);
        }
        composer.add_pass(OutputPass::new());
        let mut camera = PerspectiveCamera::new(40.0, W as f32 / H as f32, 0.1, 60.0);
        camera.position = Vector3::new(3.2, 3.6, 7.4);
        camera.look_at(Vector3::new(0.0, 0.8, -0.4));
        let px = hr.compose(&mut composer, &mut s, &camera);
        let (cx, cy) = (n as u32 % cols, n as u32 / cols);
        for y in 0..H {
            let row = &px[(y * W * 4) as usize..((y + 1) * W * 4) as usize];
            let at = (((cy * H + y) * W * cols + cx * W) * 4) as usize;
            sheet[at..at + row.len()].copy_from_slice(row);
        }
        println!("  {name}");
    }
    std::fs::create_dir_all("out").unwrap();
    std::fs::write("out/form_study.png", encode_png(W * cols, H * rows, &sheet)).unwrap();
    println!("wrote out/form_study.png");
}
