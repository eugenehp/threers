//! threers's own post-processing, the third set, one scene twenty ways:
//! as rendered, temporal upscaling from half size on a knot in motion,
//! hexagonal and anamorphic bokeh, diffraction starbursts, false-colour
//! scopes with a waveform and histogram, focus peaking, watercolour, cel
//! shading, risograph and newsprint print, thermal and night vision, VHS, a
//! zoom blur, letterbox with a light leak, a rolling shutter on a pan,
//! underwater, lens frost and protanopia. Written to
//! `out/lens_and_looks.png`, four across and five down.
//!
//! ```bash
//! cargo run --release --example lens_and_looks
//! ```

use threers::lights::Light;
use threers::postprocessing::{
    CelShadingPass, DepthOfFieldPass, EffectComposer, OutputPass, ParamValue, Pass, RenderPass,
    RollingShutterPass, ScopesPass, ShaderKind, ShaderPass, StarburstPass, TemporalUpscalePass,
    UnderwaterPass, WatercolorPass,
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

fn shader(kind: ShaderKind, set: &[(&str, ParamValue)]) -> Box<dyn Pass> {
    let mut p = ShaderPass::new(kind);
    for (k, v) in set {
        p.set(k, v.clone());
    }
    Box::new(p)
}

/// How a panel moves things between its frames.
#[derive(Clone, Copy, PartialEq)]
enum Motion {
    Still,
    Knot,
    Pan,
}

fn main() {
    let mut hr = HeadlessRenderer::builder()
        .size(W, H)
        .color_format(FORMAT)
        .build()
        .expect("a GPU adapter");
    let f = ParamValue::Float;
    let i = ParamValue::Int;

    // Each panel: its passes, whether the first draws the scene itself, and
    // what moves.
    type Chain = Box<dyn Fn() -> Vec<Box<dyn Pass>>>;
    let panels: Vec<(&str, Chain, bool, Motion)> = vec![
        ("as rendered", Box::new(Vec::new), false, Motion::Still),
        (
            "temporal upscale, 50%",
            Box::new(|| vec![Box::new(TemporalUpscalePass::new(0, 0, 0.5)) as Box<dyn Pass>]),
            true,
            Motion::Knot,
        ),
        (
            "hexagonal bokeh",
            Box::new(|| {
                let mut p = DepthOfFieldPass::new(0, 0, 4.0);
                p.blur = 14.0;
                p.samples = 96;
                p.blades = 6;
                p.blade_rotation = 0.3;
                vec![Box::new(p) as Box<dyn Pass>]
            }),
            false,
            Motion::Still,
        ),
        (
            "anamorphic, cat's eye",
            Box::new(|| {
                let mut p = DepthOfFieldPass::new(0, 0, 4.0);
                p.blur = 14.0;
                p.samples = 96;
                p.squeeze = 2.0;
                p.cat_eye = 0.6;
                vec![Box::new(p) as Box<dyn Pass>]
            }),
            false,
            Motion::Still,
        ),
        (
            "starburst",
            Box::new(move || {
                let mut p = StarburstPass::new();
                p.set("length", f(0.25));
                p.set("intensity", f(0.8));
                vec![Box::new(p) as Box<dyn Pass>]
            }),
            false,
            Motion::Still,
        ),
        (
            "false colour, scopes",
            Box::new(move || {
                let mut p = ScopesPass::new();
                p.set("mode", i(1));
                vec![Box::new(p) as Box<dyn Pass>]
            }),
            false,
            Motion::Still,
        ),
        (
            "focus peaking",
            Box::new(move || {
                let mut p = ScopesPass::new();
                p.set("mode", i(3));
                p.set("waveform", ParamValue::Bool(false));
                p.set("histogram", ParamValue::Bool(false));
                vec![Box::new(p) as Box<dyn Pass>]
            }),
            false,
            Motion::Still,
        ),
        (
            "watercolour",
            Box::new(|| vec![Box::new(WatercolorPass::new()) as Box<dyn Pass>]),
            false,
            Motion::Still,
        ),
        (
            "cel shading",
            Box::new(|| vec![Box::new(CelShadingPass::new(0, 0)) as Box<dyn Pass>]),
            false,
            Motion::Still,
        ),
        (
            "risograph",
            Box::new(move || vec![shader(ShaderKind::Print, &[("mode", i(1))])]),
            false,
            Motion::Still,
        ),
        (
            "newsprint",
            Box::new(move || {
                vec![shader(
                    ShaderKind::Print,
                    &[("mode", i(2)), ("dot", f(5.0))],
                )]
            }),
            false,
            Motion::Still,
        ),
        (
            "thermal",
            Box::new(move || {
                vec![shader(
                    ShaderKind::Vision,
                    &[("mode", i(1)), ("gain", f(2.0))],
                )]
            }),
            false,
            Motion::Still,
        ),
        (
            "night vision",
            Box::new(move || vec![shader(ShaderKind::Vision, &[("gain", f(6.0))])]),
            false,
            Motion::Still,
        ),
        (
            "VHS",
            Box::new(move || vec![shader(ShaderKind::Vhs, &[("time", f(4.2))])]),
            false,
            Motion::Still,
        ),
        (
            "zoom blur",
            Box::new(move || vec![shader(ShaderKind::ZoomBlur, &[("strength", f(0.2))])]),
            false,
            Motion::Still,
        ),
        (
            "letterbox, light leak",
            Box::new(move || {
                vec![
                    shader(
                        ShaderKind::LightLeak,
                        &[("amount", f(0.8)), ("time", f(2.0))],
                    ),
                    shader(ShaderKind::Letterbox, &[]),
                ]
            }),
            false,
            Motion::Still,
        ),
        (
            "rolling shutter, panning",
            Box::new(move || {
                let mut p = RollingShutterPass::new(0, 0);
                p.set("readout", f(1.0));
                vec![Box::new(p) as Box<dyn Pass>]
            }),
            false,
            Motion::Pan,
        ),
        (
            "underwater",
            Box::new(move || {
                let mut p = UnderwaterPass::new(0, 0);
                p.set("absorption", f(0.12));
                p.set("caustics", f(1.5));
                vec![Box::new(p) as Box<dyn Pass>]
            }),
            false,
            Motion::Still,
        ),
        (
            "lens frost",
            Box::new(move || vec![shader(ShaderKind::LensFrost, &[("amount", f(0.35))])]),
            false,
            Motion::Still,
        ),
        (
            "protanopia",
            Box::new(move || vec![shader(ShaderKind::ColorVision, &[("mode", i(0))])]),
            false,
            Motion::Still,
        ),
    ];

    let cols = 4u32;
    let rows = (panels.len() as u32).div_ceil(cols);
    let mut sheet = vec![0u8; (W * cols * H * rows * 4) as usize];
    for (n, (name, chain, draws_scene, motion)) in panels.iter().enumerate() {
        let (mut s, knot) = scene();
        let mut composer = EffectComposer::with_size(W, H);
        composer.set_screen_format(FORMAT);
        if !draws_scene {
            composer.add_pass(RenderPass::new());
        }
        for pass in chain() {
            composer.add_boxed(pass);
        }
        composer.add_pass(OutputPass::new());
        let count = match motion {
            Motion::Still if !draws_scene => 1,
            Motion::Pan => 2,
            _ => 24,
        };
        let mut px = Vec::new();
        for frame in 0..count {
            let mut camera = PerspectiveCamera::new(45.0, W as f32 / H as f32, 0.1, 60.0);
            let pan = if *motion == Motion::Pan {
                0.6 * frame as f32
            } else {
                0.0
            };
            camera.position = Vector3::new(2.4 + pan, 2.6, 6.8);
            camera.look_at(Vector3::new(-0.2 + pan, 0.7, -0.6));
            if *motion == Motion::Knot {
                let k = s.arena.get_mut(knot).unwrap();
                k.position.x = -0.5 + 0.03 * frame as f32;
                k.rotate_y(0.05);
            }
            px = hr.compose(&mut composer, &mut s, &camera);
        }
        let (cx, cy) = (n as u32 % cols, n as u32 / cols);
        for y in 0..H {
            let row = &px[(y * W * 4) as usize..((y + 1) * W * 4) as usize];
            let at = (((cy * H + y) * W * cols + cx * W) * 4) as usize;
            sheet[at..at + row.len()].copy_from_slice(row);
        }
        println!("  {name}");
    }
    std::fs::create_dir_all("out").unwrap();
    std::fs::write(
        "out/lens_and_looks.png",
        encode_png(W * cols, H * rows, &sheet),
    )
    .unwrap();
    println!("wrote out/lens_and_looks.png");
}
