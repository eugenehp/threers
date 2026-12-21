//! threers's own post-processing, the fourth set, one scene sixteen ways:
//! as rendered, a wide shot rectilinear and through a Panini projection, a
//! fisheye, a datamosh on a pan, Game Boy and PICO-8 palettes, rain with
//! drops on the lens, snow, a pencil sketch, stained glass, pointillism,
//! selective colour, ASCII, a red/cyan anaglyph, and a real lens's
//! vignetting. Written to `out/looks_and_weather.png`, four across and four
//! down.
//!
//! ```bash
//! cargo run --release --example looks_and_weather
//! ```

use threers::lights::Light;
use threers::postprocessing::{
    DatamoshPass, EffectComposer, OutputPass, ParamValue, Pass, PencilSketchPass,
    PrecipitationPass, RenderPass, ShaderKind, ShaderPass, StereoPass,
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

fn main() {
    let mut hr = HeadlessRenderer::builder()
        .size(W, H)
        .color_format(FORMAT)
        .build()
        .expect("a GPU adapter");
    let f = ParamValue::Float;
    let i = ParamValue::Int;

    // Each panel: its passes, the camera's vertical field of view, and how
    // many frames it runs (a pan moves the camera across them).
    type Chain = Box<dyn Fn() -> Vec<Box<dyn Pass>>>;
    let panels: Vec<(&str, Chain, f32, usize)> = vec![
        ("as rendered", Box::new(Vec::new), 45.0, 1),
        ("110° rectilinear", Box::new(Vec::new), 110.0, 1),
        (
            "110° Panini",
            Box::new(move || vec![shader(ShaderKind::Panini, &[("fov", f(110.0))])]),
            110.0,
            1,
        ),
        (
            "fisheye",
            Box::new(move || {
                vec![shader(
                    ShaderKind::Panini,
                    &[("mode", i(1)), ("fov", f(110.0)), ("fisheye", f(170.0))],
                )]
            }),
            110.0,
            1,
        ),
        (
            "datamosh, panning",
            Box::new(move || {
                let mut p = DatamoshPass::new(0, 0);
                p.set("refresh", f(0.01));
                vec![Box::new(p) as Box<dyn Pass>]
            }),
            45.0,
            12,
        ),
        (
            "Game Boy",
            Box::new(move || vec![shader(ShaderKind::Palette, &[("pixel", f(2.0))])]),
            45.0,
            1,
        ),
        (
            "PICO-8",
            Box::new(move || {
                vec![shader(
                    ShaderKind::Palette,
                    &[("palette", i(2)), ("pixel", f(3.0))],
                )]
            }),
            45.0,
            1,
        ),
        (
            "rain, lens drops",
            Box::new(move || {
                let mut p = PrecipitationPass::new(0, 0);
                p.set("intensity", f(0.7));
                p.set("lensDrops", f(0.3));
                vec![Box::new(p) as Box<dyn Pass>]
            }),
            45.0,
            8,
        ),
        (
            "snow",
            Box::new(move || {
                let mut p = PrecipitationPass::new(0, 0);
                p.set("mode", i(1));
                p.set("intensity", f(0.6));
                p.set("color", ParamValue::Color([0.9, 0.92, 0.95]));
                vec![Box::new(p) as Box<dyn Pass>]
            }),
            45.0,
            8,
        ),
        (
            "pencil sketch",
            Box::new(|| vec![Box::new(PencilSketchPass::new()) as Box<dyn Pass>]),
            45.0,
            1,
        ),
        (
            "stained glass",
            Box::new(move || vec![shader(ShaderKind::Mosaic, &[("cell", f(14.0))])]),
            45.0,
            1,
        ),
        (
            "pointillism",
            Box::new(move || {
                vec![shader(
                    ShaderKind::Mosaic,
                    &[("mode", i(1)), ("cell", f(6.0))],
                )]
            }),
            45.0,
            1,
        ),
        (
            "selective colour",
            Box::new(move || vec![shader(ShaderKind::SelectiveColor, &[("hue", f(10.0))])]),
            45.0,
            1,
        ),
        (
            "ASCII",
            Box::new(move || {
                vec![shader(
                    ShaderKind::Ascii,
                    &[("colored", ParamValue::Bool(true))],
                )]
            }),
            45.0,
            1,
        ),
        (
            "anaglyph",
            Box::new(move || {
                let mut p = StereoPass::new(0, 0);
                p.set("separation", f(0.025));
                p.set("convergence", f(7.0));
                vec![Box::new(p) as Box<dyn Pass>]
            }),
            45.0,
            1,
        ),
        (
            "lens vignette",
            Box::new(move || {
                vec![shader(
                    ShaderKind::LensVignette,
                    &[("fov", f(90.0)), ("breathing", f(1.04))],
                )]
            }),
            45.0,
            1,
        ),
    ];

    let cols = 4u32;
    let rows = (panels.len() as u32).div_ceil(cols);
    let mut sheet = vec![0u8; (W * cols * H * rows * 4) as usize];
    for (n, (name, chain, fov, count)) in panels.iter().enumerate() {
        let (mut s, _) = scene();
        let mut composer = EffectComposer::with_size(W, H);
        composer.set_screen_format(FORMAT);
        composer.add_pass(RenderPass::new());
        for pass in chain() {
            composer.add_boxed(pass);
        }
        composer.add_pass(OutputPass::new());
        let mut px = Vec::new();
        for frame in 0..*count {
            let pan = if name.contains("panning") {
                0.12 * frame as f32
            } else {
                0.0
            };
            let mut camera = PerspectiveCamera::new(*fov, W as f32 / H as f32, 0.1, 60.0);
            let back = if *fov > 90.0 { 0.45 } else { 1.0 };
            camera.position = Vector3::new(2.4 * back + pan, 2.6 * back.max(0.7), 6.8 * back);
            camera.look_at(Vector3::new(-0.2 + pan, 0.7, -0.6));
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
        "out/looks_and_weather.png",
        encode_png(W * cols, H * rows, &sheet),
    )
    .unwrap();
    println!("wrote out/looks_and_weather.png");
}
