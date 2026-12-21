//! Light-path AOVs: a path-traced product shot split into its render passes,
//! the way a VFX artist takes a V-Ray or Arnold render into Nuke.
//!
//! A chrome can, a glass and a matte red ball on a grey sweep, lit by a key
//! light and a softbox. With `RaytraceSettings::light_aovs` on, the film keeps
//! the beauty pass split seven ways by how light reached the camera —
//! emission, then direct and indirect light through the diffuse, glossy and
//! transmission lobes — and the seven add up to the beauty pass exactly.
//!
//! Writes, into `out/`:
//!
//! - `light_aovs.exr` — the beauty pass and the seven passes as layers
//!   (`DiffDir.R`, `GlossInd.G`, …), ready for a compositor;
//! - `light_aovs.png` — a contact sheet: beauty, then Emit, DiffDir, DiffInd,
//!   GlossDir, GlossInd, TransDir, TransInd, left to right and top to bottom;
//! - `light_aovs_regraded.png` — the frame put back together from its passes
//!   with the reflections warmed and the indirect diffuse lifted, a grade no
//!   single beauty image allows without masks;
//! - `light_groups.png` — the light groups (`RaytraceSettings::light_groups`):
//!   the key light's share, the softbox's, and the ID mattes
//!   (`RaytraceSettings::mattes`) of the can, glass and ball as red, green
//!   and blue.
//!
//! ```text
//! cargo run --release --example light_aovs --features raytrace,parallel
//! GPU=1 cargo run --release --example light_aovs --features raytrace   # compute shader
//! ```

use threers::lights::{Light, PointLight};
use threers::raytrace::{
    encode_exr_layers, BackgroundMode, LightAov, RaytraceRenderer, RaytraceSettings,
};
use threers::{
    encode_png, Color, CylinderGeometry, Material, Mesh, Object3D, PerspectiveCamera,
    PhysicalMaterial, PlaneGeometry, Scene, SphereGeometry, StandardMaterial, Vector3,
};

const W: u32 = 480;
const H: u32 = 320;

fn scene() -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x1a1d22);

    let mut key = Object3D::light(Light::Point(PointLight::new(
        Color::from_hex(0xfff2e0),
        90.0,
    )));
    key.position = Vector3::new(-3.0, 5.0, 4.0);
    key.name = "key".into();
    s.add(key);
    // The softbox: an unlit panel above and behind, which the path tracer
    // treats as an emitter — and which the chrome reflects.
    let mut softbox = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(5.0, 2.0),
        Material::Basic(threers::BasicMaterial::new(Color::from_hex(0xdfe8ff))),
    ));
    softbox.position = Vector3::new(1.5, 4.5, -2.5);
    softbox.look_at(Vector3::new(0.0, 0.5, 0.0));
    softbox.name = "softbox".into();
    s.add(softbox);

    let mut can = Object3D::mesh(Mesh::new(
        CylinderGeometry::new(0.55, 0.55, 1.7, 96, 1, false, 0.0, std::f32::consts::TAU),
        StandardMaterial::new(Color::from_hex(0xd8d8dc))
            .with_roughness(0.12)
            .with_metalness(1.0)
            .into(),
    ));
    can.position = Vector3::new(0.0, 0.85, 0.0);
    can.name = "can".into();
    s.add(can);

    let mut glass = Object3D::mesh(Mesh::new(
        SphereGeometry::new(0.6, 64, 32),
        Material::Physical(
            PhysicalMaterial::new(Color::WHITE)
                .with_roughness(0.0)
                .with_transmission(1.0, 1.5, 1.2),
        ),
    ));
    glass.position = Vector3::new(1.45, 0.6, 0.5);
    glass.name = "glass".into();
    s.add(glass);

    let mut ball = Object3D::mesh(Mesh::new(
        SphereGeometry::new(0.5, 64, 32),
        StandardMaterial::new(Color::from_hex(0xb8281e))
            .with_roughness(0.9)
            .with_metalness(0.0)
            .into(),
    ));
    ball.position = Vector3::new(-1.4, 0.5, 0.6);
    ball.name = "ball".into();
    s.add(ball);

    let mut sweep = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(30.0, 30.0),
        StandardMaterial::new(Color::from_hex(0x9a9a9a))
            .with_roughness(0.8)
            .with_metalness(0.0)
            .into(),
    ));
    sweep.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(sweep);
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(35.0, W as f32 / H as f32, 0.1, 100.0);
    c.position = Vector3::new(0.6, 2.2, 6.2);
    c.look_at(Vector3::new(0.0, 0.7, 0.0));
    c
}

/// Linear RGBA to display bytes: exposure, Reinhard, sRGB.
fn display(hdr: &[f32]) -> Vec<u8> {
    let enc = |c: f32| {
        let c = (c / (1.0 + c)).clamp(0.0, 1.0);
        let s = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round() as u8
    };
    hdr.chunks(4)
        .flat_map(|p| [enc(p[0] * 1.6), enc(p[1] * 1.6), enc(p[2] * 1.6), 255])
        .collect()
}

fn main() {
    let mut r = if std::env::var("GPU").is_ok() {
        let backend = threers::raytrace::gpu::GpuBackend::headless().expect("a GPU adapter");
        RaytraceRenderer::with_backend(W, H, Box::new(backend))
    } else {
        RaytraceRenderer::new(W, H)
    };
    r.set_settings(RaytraceSettings {
        samples_per_pixel: std::env::var("SPP")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(256),
        max_bounces: 8,
        background: BackgroundMode::Color,
        light_aovs: true,
        // A pass for each light, and a matte for each object.
        light_groups: vec!["key".into(), "softbox".into()],
        mattes: vec!["can".into(), "glass".into(), "ball".into()],
        denoise: true,
        ..Default::default()
    });
    let mut s = scene();
    let t = std::time::Instant::now();
    r.render(&mut s, &camera()).expect("render");
    println!(
        "traced in {:.1} s on the {} backend",
        t.elapsed().as_secs_f32(),
        r.backend_name()
    );

    std::fs::create_dir_all("out").unwrap();
    let beauty = r.resolve_hdr();
    let passes: Vec<(LightAov, Vec<f32>)> = r
        .resolve_light_aovs_denoised(true)
        .expect("light_aovs is on");

    // The EXR, every pass a layer.
    let mut layers: Vec<(&str, &[f32])> = vec![("", &beauty)];
    layers.extend(passes.iter().map(|(a, hdr)| (a.label(), &hdr[..])));
    std::fs::write(
        "out/light_aovs.exr",
        encode_exr_layers(W, H, &layers).unwrap(),
    )
    .unwrap();

    // The contact sheet: four across, two down.
    let tiles: Vec<&[f32]> = std::iter::once(&beauty[..])
        .chain(passes.iter().map(|(_, h)| &h[..]))
        .collect();
    let (sw, sh) = (W * 4, H * 2);
    let mut sheet = vec![0u8; (sw * sh * 4) as usize];
    for (t, hdr) in tiles.iter().enumerate() {
        let (ox, oy) = ((t as u32 % 4) * W, (t as u32 / 4) * H);
        let px = display(hdr);
        for y in 0..H {
            let src = (y * W * 4) as usize;
            let dst = (((oy + y) * sw + ox) * 4) as usize;
            sheet[dst..dst + (W * 4) as usize].copy_from_slice(&px[src..src + (W * 4) as usize]);
        }
    }
    std::fs::write("out/light_aovs.png", encode_png(sw, sh, &sheet)).unwrap();

    // A per-pass grade: warm reflections, lifted bounce light. Rebuilding with
    // every weight 1 gives the beauty pass back.
    let weight = |a: LightAov| match a {
        LightAov::GlossyDirect | LightAov::GlossyIndirect => [1.25, 1.1, 0.85],
        LightAov::DiffuseIndirect => [1.6, 1.6, 1.6],
        _ => [1.0, 1.0, 1.0],
    };
    let mut graded = vec![0.0f32; beauty.len()];
    for (a, hdr) in &passes {
        let w = weight(*a);
        for (i, v) in hdr.iter().enumerate() {
            graded[i] += if i % 4 == 3 { 0.0 } else { v * w[i % 4] };
        }
    }
    for i in (3..graded.len()).step_by(4) {
        graded[i] = beauty[i];
    }
    std::fs::write(
        "out/light_aovs_regraded.png",
        encode_png(W, H, &display(&graded)),
    )
    .unwrap();

    // The light groups side by side, and the three mattes as red, green and
    // blue: the key light alone, the softbox alone, and the cut-outs.
    let key = r.resolve_light_group(0).unwrap();
    let softbox = r.resolve_light_group(1).unwrap();
    let mattes: Vec<Vec<f32>> = (0..3).map(|k| r.resolve_matte(k).unwrap()).collect();
    let matte_rgba: Vec<f32> = (0..(W * H) as usize)
        .flat_map(|i| [mattes[0][i], mattes[1][i], mattes[2][i], 1.0])
        .collect();
    let mut row = vec![0u8; (W * 3 * H * 4) as usize];
    for (t, px) in [display(&key), display(&softbox), {
        // Mattes are coverage, not light: shown as they are.
        matte_rgba
            .iter()
            .map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8)
            .collect()
    }]
    .iter()
    .enumerate()
    {
        for y in 0..H as usize {
            let src = y * W as usize * 4;
            let dst = (y * W as usize * 3 + t * W as usize) * 4;
            row[dst..dst + W as usize * 4].copy_from_slice(&px[src..src + W as usize * 4]);
        }
    }
    std::fs::write("out/light_groups.png", encode_png(W * 3, H, &row)).unwrap();
    // The EXR again, now with every pass: the light groups as `LG_key`,
    // `LG_softbox` and the mattes as `Matte_can`, … beside the AOVs.
    std::fs::write("out/light_aovs.exr", r.encode_exr().unwrap()).unwrap();
    println!("wrote out/light_aovs.exr, out/light_aovs.png, out/light_aovs_regraded.png and out/light_groups.png");
}
