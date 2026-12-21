//! threers's own post-processing, the second set, one scene sixteen ways:
//! as rendered, temporal antialiasing on a knot in motion, CAS sharpening,
//! height fog, contact shadows, screen-space GI, subsurface scattering,
//! halation, a lens flare through a dirty lens, auto exposure, local tone
//! mapping, an oil-paint look, pixel sorting, 1-bit dithering, pen hatching
//! and drops on the lens. Written to `out/lighting_and_style.png`, four
//! across and four down.
//!
//! ```bash
//! cargo run --release --example lighting_and_style
//! ```

use std::sync::Arc;

use threers::lights::Light;
use threers::postprocessing::{
    AutoExposurePass, ContactShadowsPass, EffectComposer, HalationPass, HeightFogPass,
    LensFlarePass, LocalToneMapPass, OilPaintPass, OutputPass, ParamValue, Pass, PixelSortPass,
    RenderPass, ShaderKind, ShaderPass, SsgiPass, SubsurfacePass, TemporalAaPass,
};
use threers::prelude::*;
use threers::textures::{Texture, TextureFormat};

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

/// Smudges and specks on a lens: soft blobs and a few hard dots, grey on
/// black, from a fixed seed.
fn lens_dirt() -> Arc<Texture> {
    let n = 256u32;
    let mut seed = 0x2545f491u32;
    let mut rand = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    let blobs: Vec<(f32, f32, f32, f32)> = (0..60)
        .map(|i| {
            let r = if i < 12 {
                0.08 + 0.1 * rand()
            } else {
                0.005 + 0.015 * rand()
            };
            (rand(), rand(), r, 0.3 + 0.7 * rand())
        })
        .collect();
    let mut data = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
            let mut a = 0.08f32;
            for &(bx, by, r, k) in &blobs {
                let d = ((u - bx).powi(2) + (v - by).powi(2)).sqrt() / r;
                a += k * (1.0 - d).clamp(0.0, 1.0).powf(1.5);
            }
            let g = (a.min(1.0) * 255.0) as u8;
            let i = ((y * n + x) * 4) as usize;
            data[i..i + 4].copy_from_slice(&[g, g, g, 255]);
        }
    }
    Arc::new(Texture::new(n, n, TextureFormat::Rgba8Unorm, data))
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
    let sun = Vector3::new(-4.0, 7.0, 3.0).normalize();
    let dirt = lens_dirt();

    // Each panel: its passes, given the knot and the blue sphere, and
    // whether its first pass draws the scene itself.
    type Chain = Box<dyn Fn(ObjectId, ObjectId) -> (Vec<Box<dyn Pass>>, bool)>;
    let f = ParamValue::Float;
    let panels: Vec<(&str, Chain)> = vec![
        ("as rendered", Box::new(|_, _| (vec![], false))),
        (
            "temporal AA, knot moving",
            Box::new(|_, _| {
                (
                    vec![Box::new(TemporalAaPass::new(0, 0)) as Box<dyn Pass>],
                    true,
                )
            }),
        ),
        (
            "CAS",
            Box::new(move |_, _| {
                (
                    vec![shader(ShaderKind::Cas, &[("sharpness", f(1.0))])],
                    false,
                )
            }),
        ),
        (
            "height fog",
            Box::new(move |_, _| {
                let mut p = HeightFogPass::new(0, 0);
                p.set("density", f(0.05));
                p.set("falloff", f(0.8));
                p.set("sunDirection", ParamValue::Vec3([-0.3, 0.2, -1.0]));
                (vec![Box::new(p) as Box<dyn Pass>], false)
            }),
        ),
        (
            "contact shadows",
            Box::new(move |_, _| {
                let mut p = ContactShadowsPass::new(0, 0, [sun.x, sun.y, sun.z]);
                p.set("intensity", f(0.8));
                (vec![Box::new(p) as Box<dyn Pass>], false)
            }),
        ),
        (
            "SSGI",
            Box::new(move |_, _| {
                let mut p = SsgiPass::new(0, 0);
                p.set("intensity", f(1.5));
                p.set("rays", ParamValue::Int(16));
                (vec![Box::new(p) as Box<dyn Pass>], false)
            }),
        ),
        (
            "subsurface, sphere",
            Box::new(move |_, sphere| {
                let mut p = SubsurfacePass::new(0, 0, vec![sphere]);
                p.set("width", f(0.08));
                (vec![Box::new(p) as Box<dyn Pass>], false)
            }),
        ),
        (
            "halation",
            Box::new(|_, _| {
                let mut p = HalationPass::new();
                p.strength = 0.8;
                (vec![Box::new(p) as Box<dyn Pass>], false)
            }),
        ),
        (
            "flare, dirty lens",
            Box::new(move |_, _| {
                let mut p = LensFlarePass::new();
                p.intensity = 0.3;
                p.dirt = Some(dirt.clone());
                (vec![Box::new(p) as Box<dyn Pass>], false)
            }),
        ),
        (
            "auto exposure",
            Box::new(|_, _| {
                (
                    vec![Box::new(AutoExposurePass::new()) as Box<dyn Pass>],
                    false,
                )
            }),
        ),
        (
            "local tone map",
            Box::new(move |_, _| {
                let mut p = LocalToneMapPass::new();
                p.set("compression", f(0.7));
                p.set("detail", f(1.3));
                (vec![Box::new(p) as Box<dyn Pass>], false)
            }),
        ),
        (
            "oil paint",
            Box::new(|_, _| (vec![Box::new(OilPaintPass::new()) as Box<dyn Pass>], false)),
        ),
        (
            "pixel sort",
            Box::new(move |_, _| {
                let mut p = PixelSortPass::new();
                p.set("iterations", ParamValue::Int(240));
                p.set("low", f(0.02));
                p.set("high", f(1.0));
                p.set("vertical", ParamValue::Bool(true));
                (vec![Box::new(p) as Box<dyn Pass>], false)
            }),
        ),
        (
            "1-bit dither",
            Box::new(move |_, _| {
                (
                    vec![shader(
                        ShaderKind::Dither,
                        &[("levels", f(2.0)), ("mono", ParamValue::Bool(true))],
                    )],
                    false,
                )
            }),
        ),
        (
            "hatching",
            Box::new(move |_, _| {
                (
                    vec![shader(ShaderKind::Hatching, &[("tint", f(0.3))])],
                    false,
                )
            }),
        ),
        (
            "lens drops",
            Box::new(move |_, _| {
                (
                    vec![shader(
                        ShaderKind::LensDrops,
                        &[("amount", f(0.5)), ("time", f(3.0))],
                    )],
                    false,
                )
            }),
        ),
    ];

    let cols = 4u32;
    let rows = (panels.len() as u32).div_ceil(cols);
    let mut sheet = vec![0u8; (W * cols * H * rows * 4) as usize];
    for (i, (name, chain)) in panels.iter().enumerate() {
        let (mut s, knot) = scene();
        let sphere = s
            .arena
            .nodes
            .iter()
            .find(|(_, o)| (o.position.x - 2.0).abs() < 1e-3 && (o.position.z + 2.2).abs() < 1e-3)
            .map(|(id, _)| id)
            .expect("the sphere");
        let (passes, draws_scene) = chain(knot, sphere);
        let mut composer = EffectComposer::with_size(W, H);
        composer.set_screen_format(FORMAT);
        if !draws_scene {
            composer.add_pass(RenderPass::new());
        }
        for pass in passes {
            composer.add_boxed(pass);
        }
        composer.add_pass(OutputPass::new());
        let frames = if *name == "as rendered" { 1 } else { 12 };
        let mut px = Vec::new();
        for f in 0..frames {
            if draws_scene {
                // The knot slides right through the frames, turning.
                let k = s.arena.get_mut(knot).unwrap();
                k.position.x = -0.6 + 0.05 * f as f32;
                k.rotate_y(0.08);
            }
            px = hr.compose(&mut composer, &mut s, &camera);
        }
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
        "out/lighting_and_style.png",
        encode_png(W * cols, H * rows, &sheet),
    )
    .unwrap();
    println!("wrote out/lighting_and_style.png");
}
