//! threers's own post-processing, one scene twelve ways: as rendered, a lens
//! flare, lens distortion, ink edges over the frame and on paper, depth of
//! field and tilt-shift, Kuwahara, a CRT, heat haze, per-object motion blur
//! on a knot that moved, and a flare, distortion and vignette together.
//! Written to `out/camera_effects.png`, four across and three down.
//!
//! ```bash
//! cargo run --release --example camera_effects
//! ```

use threers::lights::Light;
use threers::postprocessing::{
    DepthOfFieldPass, EffectComposer, InkEdgesPass, LensFlarePass, MotionBlurPass, OutputPass,
    ParamValue, Pass, RenderPass, ShaderKind, ShaderPass,
};
use threers::prelude::*;

const W: u32 = 360;
const H: u32 = 240;
const FORMAT: threers::wgpu::TextureFormat = threers::wgpu::TextureFormat::Rgba8Unorm;

fn standard(hex: u32, roughness: f32, metalness: f32) -> StandardMaterial {
    let mut m = StandardMaterial::new(Color::from_hex(hex));
    m.roughness = roughness;
    m.metalness = metalness;
    m
}

/// Shapes receding on a floor, with two lamps bright enough to flare.
/// Returns the scene and the knot.
fn scene() -> (Scene, ObjectId) {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x0c0f14);
    s.add_light(HemisphereLight::new(
        Color::from_hex(0xa8c4ff),
        Color::from_hex(0x2c241c),
        0.7,
    ));
    let mut sun = DirectionalLight::new(Color::from_hex(0xfff2e0), 2.4);
    sun.cast_shadow = true;
    sun.shadow.camera_size = 12.0;
    sun.shadow.normal_bias = 0.02;
    let mut l = Object3D::light(Light::Directional(sun));
    l.position = Vector3::new(-4.0, 7.0, 3.0);
    s.add(l);

    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(40.0, 40.0),
        standard(0x8a8478, 0.85, 0.0).into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.receive_shadow = true;
    s.add(floor);

    let mut add = |geometry: BufferGeometry, material: StandardMaterial, at: Vector3| {
        let mut o = Object3D::mesh(Mesh::new(geometry, material.into()));
        o.position = at;
        o.cast_shadow = true;
        o.receive_shadow = true;
        s.add(o)
    };
    add(
        BoxGeometry::new(1.2, 1.2, 1.2),
        standard(0xc8553d, 0.5, 0.0),
        Vector3::new(-2.2, 0.6, 1.6),
    );
    let knot = add(
        TorusKnotGeometry::new(0.55, 0.17, 160, 24, 2, 3),
        standard(0xd8b050, 0.25, 1.0),
        Vector3::new(0.0, 1.0, 0.0),
    );
    add(
        SphereGeometry::new(0.7, 64, 32),
        standard(0x3d7fc8, 0.15, 0.0),
        Vector3::new(2.0, 0.7, -2.2),
    );
    add(
        BoxGeometry::new(0.9, 2.4, 0.9),
        standard(0x6a9a58, 0.6, 0.0),
        Vector3::new(-0.6, 1.2, -5.0),
    );
    for (x, y, z, hex) in [
        (1.6f32, 2.2f32, -1.0f32, 0xffb070),
        (-2.6, 0.28, -2.6, 0x52e0ff),
    ] {
        let mut o = Object3D::mesh(Mesh::new(
            SphereGeometry::new(0.2, 32, 16),
            BasicMaterial::new(Color::from_hex(hex).scaled(12.0)).into(),
        ));
        o.position = Vector3::new(x, y, z);
        s.add(o);
    }
    (s, knot)
}

fn shader(kind: ShaderKind, set: &[(&str, f32)]) -> Box<dyn Pass> {
    let mut p = ShaderPass::new(kind);
    for &(k, v) in set {
        p.set(k, ParamValue::Float(v));
    }
    Box::new(p)
}

fn main() {
    let mut hr = HeadlessRenderer::builder()
        .size(W, H)
        .color_format(FORMAT)
        .build()
        .expect("a GPU adapter");
    let mut camera = PerspectiveCamera::new(45.0, W as f32 / H as f32, 0.1, 60.0);
    camera.position = Vector3::new(2.4, 2.6, 6.8);
    camera.look_at(Vector3::new(-0.2, 0.7, -0.6));
    let focus = (camera.position - Vector3::new(0.0, 1.0, 0.0)).length();

    type Chain = Box<dyn Fn() -> Vec<Box<dyn Pass>>>;
    let panels: Vec<(&str, Chain)> = vec![
        ("as rendered", Box::new(Vec::new)),
        (
            "lens flare",
            Box::new(|| vec![Box::new(LensFlarePass::new())]),
        ),
        (
            "lens distortion",
            Box::new(|| {
                vec![shader(
                    ShaderKind::LensDistortion,
                    &[("k1", 0.25), ("scale", 1.25), ("chromatic", 0.03)],
                )]
            }),
        ),
        (
            "ink edges",
            Box::new(|| vec![Box::new(InkEdgesPass::new(0, 0))]),
        ),
        (
            "ink on paper",
            Box::new(|| {
                let mut p = InkEdgesPass::new(0, 0);
                p.paper = true;
                vec![Box::new(p)]
            }),
        ),
        (
            "depth of field",
            Box::new(move || {
                let mut p = DepthOfFieldPass::new(0, 0, focus);
                p.blur = 8.0;
                vec![Box::new(p)]
            }),
        ),
        (
            "tilt-shift",
            Box::new(|| {
                let mut p = DepthOfFieldPass::tilt_shift(0, 0, 0.55);
                p.blur = 8.0;
                p.band = 0.12;
                vec![Box::new(p)]
            }),
        ),
        (
            "kuwahara",
            Box::new(|| vec![shader(ShaderKind::Kuwahara, &[("radius", 4.0)])]),
        ),
        (
            "crt",
            Box::new(|| vec![shader(ShaderKind::Crt, &[("lines", 120.0)])]),
        ),
        (
            "heat haze",
            Box::new(|| {
                vec![shader(
                    ShaderKind::HeatHaze,
                    &[("strength", 0.006), ("time", 1.3)],
                )]
            }),
        ),
        (
            "per-object motion blur",
            Box::new(|| {
                let mut p = MotionBlurPass::new(0, 0);
                p.per_object = true;
                p.max_blur = 0.1;
                vec![Box::new(p)]
            }),
        ),
        (
            "flare, distortion, vignette",
            Box::new(|| {
                let mut flare = LensFlarePass::new();
                flare.intensity = 0.15;
                vec![
                    Box::new(flare),
                    shader(
                        ShaderKind::LensDistortion,
                        &[("k1", 0.12), ("scale", 1.12), ("chromatic", 0.015)],
                    ),
                    shader(ShaderKind::Vignette, &[("offset", 1.0), ("darkness", 1.2)]),
                ]
            }),
        ),
    ];

    let cols = 4u32;
    let rows = (panels.len() as u32).div_ceil(cols);
    let mut sheet = vec![0u8; (W * cols * H * rows * 4) as usize];
    for (i, (name, chain)) in panels.iter().enumerate() {
        let (mut s, knot) = scene();
        let mut composer = EffectComposer::with_size(W, H);
        composer.set_screen_format(FORMAT);
        composer.add_pass(RenderPass::new());
        for pass in chain() {
            composer.add_boxed(pass);
        }
        composer.add_pass(OutputPass::new());
        let moving = *name == "per-object motion blur";
        if moving {
            // A frame with the knot further left and turned, so the next
            // one has somewhere it came from.
            let k = s.arena.get_mut(knot).unwrap();
            k.position.x -= 0.35;
            k.rotate_y(-0.35);
            hr.compose(&mut composer, &mut s, &camera);
            let k = s.arena.get_mut(knot).unwrap();
            k.position.x += 0.35;
            k.rotate_y(0.35);
        }
        let px = hr.compose(&mut composer, &mut s, &camera);
        let (cx, cy) = (i as u32 % cols, i as u32 / cols);
        for y in 0..H {
            let row = &px[(y * W * 4) as usize..((y + 1) * W * 4) as usize];
            let at = (((cy * H + y) * W * cols + cx * W) * 4) as usize;
            sheet[at..at + row.len()].copy_from_slice(row);
        }
        println!("  {name}");
    }
    std::fs::create_dir_all("out").unwrap();
    std::fs::write(
        "out/camera_effects.png",
        encode_png(W * cols, H * rows, &sheet),
    )
    .unwrap();
    println!("wrote out/camera_effects.png");
}
