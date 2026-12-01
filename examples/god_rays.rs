//! `GodRaysPass`, both ways it finds the light, each before and after: a low
//! sun behind a colonnade, where the sky lets light through, and a lamp
//! behind a slatted fence, where only the lamp does. Written to
//! `out/god_rays.png`, two across and two down.
//!
//! ```bash
//! cargo run --release --example god_rays
//! ```

use threers::lights::Light;
use threers::postprocessing::{EffectComposer, GodRaysPass, OutputPass, Pass, RenderPass};
use threers::prelude::*;

const W: u32 = 480;
const H: u32 = 320;
const FORMAT: threers::wgpu::TextureFormat = threers::wgpu::TextureFormat::Rgba8Unorm;

fn standard(hex: u32, roughness: f32) -> StandardMaterial {
    let mut m = StandardMaterial::new(Color::from_hex(hex));
    m.roughness = roughness;
    m
}

fn add_box(s: &mut Scene, size: [f32; 3], at: [f32; 3], hex: u32) -> ObjectId {
    let mut o = Object3D::mesh(Mesh::new(
        BoxGeometry::new(size[0], size[1], size[2]),
        standard(hex, 0.8).into(),
    ));
    o.position = Vector3::new(at[0], at[1], at[2]);
    o.cast_shadow = true;
    o.receive_shadow = true;
    s.add(o)
}

fn floor(s: &mut Scene, hex: u32) {
    let mut f = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(200.0, 200.0),
        standard(hex, 0.9).into(),
    ));
    f.rotate_x(-std::f32::consts::FRAC_PI_2);
    f.receive_shadow = true;
    s.add(f);
}

/// The direction toward the low sun.
fn sun_direction() -> Vector3 {
    Vector3::new(0.15, 0.22, -1.0).normalize()
}

/// A colonnade under a hazy evening sky, the sun low behind it. Returns
/// the scene and the visible sun disc, which must not block its own light.
fn colonnade() -> (Scene, ObjectId) {
    let mut s = Scene::new();
    s.background = Color::from_hex(0xc7a27a);
    s.add_light(HemisphereLight::new(
        Color::from_hex(0xd8b48c),
        Color::from_hex(0x2a2018),
        0.6,
    ));
    let mut sun = DirectionalLight::new(Color::from_hex(0xffd8a0), 2.0);
    sun.cast_shadow = true;
    sun.shadow.camera_size = 30.0;
    let mut l = Object3D::light(Light::Directional(sun));
    let d = sun_direction();
    l.position = Vector3::new(d.x * 20.0, d.y * 20.0, d.z * 20.0);
    s.add(l);
    floor(&mut s, 0x6e5a46);

    // Two rows of columns under a lintel, with a gap down the middle.
    for row in 0..6 {
        let z = -4.0 - row as f32 * 3.0;
        for x in [-4.5f32, -2.0, 2.0, 4.5] {
            add_box(&mut s, [0.7, 6.0, 0.7], [x, 3.0, z], 0x8a7a68);
        }
        add_box(&mut s, [11.0, 0.6, 0.9], [0.0, 6.3, z], 0x7a6a58);
    }
    // A broken roof of beams across the top.
    for i in 0..9 {
        add_box(
            &mut s,
            [0.35, 0.35, 18.0],
            [-4.0 + i as f32, 6.8, -11.5],
            0x6a5a48,
        );
    }

    let mut disc = Object3D::mesh(Mesh::new(
        SphereGeometry::new(3.0, 32, 16),
        BasicMaterial::new(Color::new(4.0, 3.4, 2.4)).into(),
    ));
    disc.position = Vector3::new(d.x * 80.0, d.y * 80.0, d.z * 80.0);
    let disc = s.add(disc);
    (s, disc)
}

/// A dark yard, a bright lamp behind a slatted fence. Returns the scene and
/// the lamp.
fn fence() -> (Scene, ObjectId) {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x06080c);
    s.add_light(AmbientLight::new(Color::from_hex(0x404a60), 0.4));
    floor(&mut s, 0x2a2c30);

    let mut lamp_light = PointLight::new(Color::from_hex(0xffe0b0), 40.0);
    lamp_light.distance = 30.0;
    lamp_light.cast_shadow = true;
    let mut l = Object3D::light(Light::Point(lamp_light));
    l.position = Vector3::new(0.6, 2.6, -6.0);
    s.add(l);

    let mut lamp = Object3D::mesh(Mesh::new(
        SphereGeometry::new(0.6, 32, 16),
        BasicMaterial::new(Color::new(6.0, 5.0, 3.6)).into(),
    ));
    lamp.position = Vector3::new(0.6, 2.6, -6.0);
    let lamp = s.add(lamp);

    for i in 0..15 {
        add_box(
            &mut s,
            [0.22, 4.0, 0.12],
            [-3.5 + i as f32 * 0.5, 2.0, -4.0],
            0x5a4636,
        );
    }
    for y in [0.8f32, 3.2] {
        add_box(&mut s, [8.0, 0.2, 0.15], [0.0, y, -3.9], 0x4a3828);
    }
    (s, lamp)
}

fn main() {
    let mut hr = HeadlessRenderer::builder()
        .size(W, H)
        .color_format(FORMAT)
        .build()
        .expect("a GPU adapter");

    let mut sky_camera = PerspectiveCamera::new(55.0, W as f32 / H as f32, 0.1, 200.0);
    sky_camera.position = Vector3::new(0.4, 1.7, 6.0);
    sky_camera.look_at(Vector3::new(0.0, 4.0, -20.0));
    let mut yard_camera = PerspectiveCamera::new(50.0, W as f32 / H as f32, 0.1, 100.0);
    yard_camera.position = Vector3::new(-1.2, 1.6, 4.0);
    yard_camera.look_at(Vector3::new(0.2, 2.2, -5.0));

    type Make = fn() -> (Scene, ObjectId);
    let panels: [(&str, Make, &PerspectiveCamera, bool); 4] = [
        ("colonnade, as rendered", colonnade, &sky_camera, false),
        ("colonnade, sky mode", colonnade, &sky_camera, true),
        ("fence, as rendered", fence, &yard_camera, false),
        ("fence, from the lamp", fence, &yard_camera, true),
    ];

    let cols = 2u32;
    let rows = (panels.len() as u32).div_ceil(cols);
    let mut sheet = vec![0u8; (W * cols * H * rows * 4) as usize];
    for (i, (name, make, camera, rays)) in panels.into_iter().enumerate() {
        let (mut s, light) = make();
        let mut composer = EffectComposer::with_size(W, H);
        composer.set_screen_format(FORMAT);
        composer.add_pass(RenderPass::new());
        if rays {
            let pass: Box<dyn Pass> = if i < 2 {
                let d = sun_direction();
                let mut p = GodRaysPass::directional(0, 0, [d.x, d.y, d.z]);
                p.ignore = vec![light];
                p.color = Color::from_hex(0xffd8a0);
                p.intensity = 0.9;
                p.sun_size = 0.6;
                Box::new(p)
            } else {
                let mut p = GodRaysPass::from_sources(0, 0, vec![light]);
                p.color = Color::from_hex(0xffe0b0);
                p.intensity = 0.7;
                Box::new(p)
            };
            composer.add_boxed(pass);
        }
        composer.add_pass(OutputPass::new());
        let px = hr.compose(&mut composer, &mut s, camera);
        let (cx, cy) = (i as u32 % cols, i as u32 / cols);
        for y in 0..H {
            let row = &px[(y * W * 4) as usize..((y + 1) * W * 4) as usize];
            let at = (((cy * H + y) * W * cols + cx * W) * 4) as usize;
            sheet[at..at + row.len()].copy_from_slice(row);
        }
        println!("  {name}");
    }
    std::fs::create_dir_all("out").unwrap();
    std::fs::write("out/god_rays.png", encode_png(W * cols, H * rows, &sheet)).unwrap();
    println!("wrote out/god_rays.png");
}
