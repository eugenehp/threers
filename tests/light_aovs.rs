//! Light-path AOVs (`RaytraceSettings::light_aovs`): the beauty pass split by
//! how light reached the camera.
//!
//! Three balls on a floor — matte red, chrome, clear glass — lit by a point
//! light, with a lamp panel in view. The parts must add up to the beauty pass,
//! pixel for pixel; each ball's light must come mostly through its own lobe
//! (diffuse, glossy, transmission); the panel the camera sees must be all
//! emission; and with a single bounce there is no indirect light at all.
//!
//! CPU and GPU backends both.

use threers::lights::{Light, PointLight};
use threers::prelude::*;
use threers::raytrace::{BackgroundMode, LightAov, RaytraceRenderer, RaytraceSettings};

const N: u32 = 96;
const EYE: Vector3 = Vector3::new(0.0, 1.6, 7.0);
const TARGET: Vector3 = Vector3::new(0.0, 0.8, 0.0);
const FOV_DEG: f32 = 40.0;
const RED: Vector3 = Vector3::new(-1.9, 0.8, 0.0);
const CHROME: Vector3 = Vector3::new(0.0, 0.8, 0.0);
const GLASS: Vector3 = Vector3::new(1.9, 0.8, 0.0);
const PANEL: Vector3 = Vector3::new(0.0, 2.9, -3.0);

fn scene() -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x203040);
    let mut lamp = Object3D::light(Light::Point(PointLight::new(Color::WHITE, 60.0)));
    lamp.position = Vector3::new(2.0, 5.0, 4.0);
    s.add(lamp);
    let ball = |m: Material, at: Vector3, s: &mut Scene| {
        let mut o = Object3D::mesh(Mesh::new(SphereGeometry::new(0.8, 48, 24), m));
        o.position = at;
        s.add(o);
    };
    ball(
        StandardMaterial::new(Color::from_hex(0xc03020))
            .with_roughness(1.0)
            .with_metalness(0.0)
            .into(),
        RED,
        &mut s,
    );
    ball(
        StandardMaterial::new(Color::from_hex(0xe0e0e0))
            .with_roughness(0.15)
            .with_metalness(1.0)
            .into(),
        CHROME,
        &mut s,
    );
    ball(
        Material::Physical(
            PhysicalMaterial::new(Color::WHITE)
                .with_roughness(0.0)
                .with_transmission(1.0, 1.5, 1.6),
        ),
        GLASS,
        &mut s,
    );
    // The lamp panel: unlit, so it is its own light.
    let mut panel = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(2.0, 0.8),
        Material::Basic(BasicMaterial::new(Color::from_hex(0xfff0d0))),
    ));
    panel.position = PANEL;
    s.add(panel);
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(30.0, 30.0),
        StandardMaterial::new(Color::from_hex(0xb0b0b0))
            .with_roughness(0.9)
            .with_metalness(0.0)
            .into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(FOV_DEG, 1.0, 0.1, 100.0);
    c.position = EYE;
    c.look_at(TARGET);
    c
}

/// The pixel `p` lands on.
fn pixel_of(p: Vector3) -> (u32, u32) {
    let f = (TARGET - EYE).normalize();
    let r = f.cross(Vector3::UP).normalize();
    let u = r.cross(f);
    let v = p - EYE;
    let h = (FOV_DEG.to_radians() * 0.5).tan();
    let (x, y) = (v.dot(r) / v.dot(f) / h, v.dot(u) / v.dot(f) / h);
    (
        ((x + 1.0) * 0.5 * N as f32) as u32,
        ((1.0 - y) * 0.5 * N as f32) as u32,
    )
}

fn settings(max_bounces: u32) -> RaytraceSettings {
    RaytraceSettings {
        samples_per_pixel: 16,
        max_bounces,
        background: BackgroundMode::Color,
        adaptive_threshold: 0.0,
        denoise: false,
        light_aovs: true,
        ..Default::default()
    }
}

/// Sum of an AOV's RGB over a 5×5 block round `(x, y)`.
fn block(img: &[f32], (x, y): (u32, u32)) -> f32 {
    let mut s = 0.0;
    for dy in 0..5 {
        for dx in 0..5 {
            let i = (((y + dy - 2) * N + x + dx - 2) * 4) as usize;
            s += img[i] + img[i + 1] + img[i + 2];
        }
    }
    s
}

fn check(r: &mut RaytraceRenderer, backend: &str) {
    r.set_settings(settings(6));
    let mut s = scene();
    r.render(&mut s, &camera()).unwrap();
    let beauty = r.resolve_hdr();
    let parts: Vec<Vec<f32>> = LightAov::ALL
        .iter()
        .map(|&a| r.resolve_light_aov(a).expect("the film keeps the AOVs"))
        .collect();

    // The parts are the beauty pass, split.
    let mut worst = 0.0f32;
    for i in 0..beauty.len() {
        if i % 4 == 3 {
            continue;
        }
        let sum: f32 = parts.iter().map(|p| p[i]).sum();
        worst = worst.max((sum - beauty[i]).abs() / beauty[i].abs().max(1e-2));
    }
    eprintln!("{backend}: AOVs sum to the beauty pass within {worst:.2e}");
    assert!(
        worst < 1e-3,
        "{backend}: the AOVs sum to the beauty pass only within {worst}"
    );

    let at = |aov: LightAov, p: Vector3| block(&parts[aov.index()], pixel_of(p));
    let diffuse = |p| at(LightAov::DiffuseDirect, p) + at(LightAov::DiffuseIndirect, p);
    let glossy = |p| at(LightAov::GlossyDirect, p) + at(LightAov::GlossyIndirect, p);
    let transmission =
        |p| at(LightAov::TransmissionDirect, p) + at(LightAov::TransmissionIndirect, p);
    eprintln!(
        "{backend}: red ball d/g/t {:.2}/{:.2}/{:.2}, chrome {:.2}/{:.2}/{:.2}, glass {:.2}/{:.2}/{:.2}",
        diffuse(RED), glossy(RED), transmission(RED),
        diffuse(CHROME), glossy(CHROME), transmission(CHROME),
        diffuse(GLASS), glossy(GLASS), transmission(GLASS),
    );
    assert!(
        diffuse(RED) > 4.0 * (glossy(RED) + transmission(RED)),
        "{backend}: the matte ball is not mostly diffuse"
    );
    assert!(
        glossy(CHROME) > 10.0 * (diffuse(CHROME) + transmission(CHROME)),
        "{backend}: the chrome ball is not glossy"
    );
    assert!(
        transmission(GLASS) > 2.0 * (diffuse(GLASS) + glossy(GLASS)),
        "{backend}: the glass ball is not mostly transmission"
    );
    // The panel, seen straight on, is emission and nothing else.
    let panel = block(&beauty, pixel_of(PANEL));
    let emit = at(LightAov::Emission, PANEL);
    assert!(
        panel > 1.0 && (emit - panel).abs() < 1e-3 * panel,
        "{backend}: the panel is {emit} emission of {panel}"
    );

    // One bounce: direct light only.
    r.set_settings(settings(1));
    r.render(&mut s, &camera()).unwrap();
    for aov in [
        LightAov::DiffuseIndirect,
        LightAov::GlossyIndirect,
        LightAov::TransmissionIndirect,
    ] {
        let img = r.resolve_light_aov(aov).unwrap();
        let total: f32 = img.chunks(4).map(|p| p[0] + p[1] + p[2]).sum();
        assert_eq!(total, 0.0, "{backend}: {aov:?} has light with one bounce");
    }
    let direct: f32 = r
        .resolve_light_aov(LightAov::DiffuseDirect)
        .unwrap()
        .chunks(4)
        .map(|p| p[0] + p[1] + p[2])
        .sum();
    assert!(
        direct > 1.0,
        "{backend}: no direct diffuse light with one bounce"
    );

    // And an EXR of it all: the beauty pass and seven layers.
    let exr = r.encode_exr().unwrap();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".scratch");
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join(format!("light_aovs_{backend}.exr")), &exr).unwrap();

    // Which threers reads back: the layers by name, summing to the beauty.
    use threers::loaders::ExrLoader;
    let layers = ExrLoader::layers(&exr).unwrap();
    let mut want = vec![String::new()];
    let mut names: Vec<String> = LightAov::ALL
        .iter()
        .map(|a| a.label().to_string())
        .collect();
    names.sort();
    want.extend(names);
    assert_eq!(layers, want, "{backend}: the EXR's layers");
    let read = |l: &str| -> Vec<f32> {
        let t = ExrLoader::parse_layer_hdr(&exr, l).unwrap();
        t.data
            .chunks(2)
            .map(|b| threers::math::float::f16_to_f32(u16::from_le_bytes([b[0], b[1]])))
            .collect()
    };
    let beauty = read("");
    let parts: Vec<Vec<f32>> = LightAov::ALL.iter().map(|a| read(a.label())).collect();
    let mut worst = 0.0f32;
    for i in (0..beauty.len()).filter(|i| i % 4 != 3) {
        let sum: f32 = parts.iter().map(|p| p[i]).sum();
        worst = worst.max((sum - beauty[i]).abs() / beauty[i].abs().max(0.05));
    }
    assert!(
        worst < 0.01,
        "{backend}: read back, the layers sum to the beauty within {worst}"
    );
}

#[test]
fn the_light_aovs_split_the_beauty_pass() {
    let mut cpu = RaytraceRenderer::new(N, N);
    check(&mut cpu, "cpu");
    match threers::raytrace::gpu::GpuBackend::headless() {
        Ok(backend) => {
            let mut gpu = RaytraceRenderer::with_backend(N, N, Box::new(backend));
            check(&mut gpu, "gpu");
        }
        Err(e) => eprintln!("skipping the GPU backend: {e:?}"),
    }
}

#[test]
fn without_light_aovs_the_film_keeps_none() {
    let mut r = RaytraceRenderer::new(16, 16);
    r.set_settings(RaytraceSettings {
        samples_per_pixel: 1,
        light_aovs: false,
        ..Default::default()
    });
    r.render(&mut scene(), &camera()).unwrap();
    assert!(r.resolve_light_aov(LightAov::Emission).is_none());
}

/// Denoised, the parts still sum to the frame — the denoised beauty pass —
/// while each is filtered on its own (they are not the raw parts).
#[test]
fn denoised_aovs_still_sum_to_the_denoised_frame() {
    let mut renderers: Vec<(&str, RaytraceRenderer)> = vec![("cpu", RaytraceRenderer::new(N, N))];
    if let Ok(b) = threers::raytrace::gpu::GpuBackend::headless() {
        renderers.push(("gpu", RaytraceRenderer::with_backend(N, N, Box::new(b))));
    }
    for (backend, mut r) in renderers {
        r.set_settings(RaytraceSettings {
            denoise: true,
            samples_per_pixel: 8,
            ..settings(6)
        });
        r.render(&mut scene(), &camera()).unwrap();
        let beauty = r.resolve_hdr();
        let parts = r.resolve_light_aovs_denoised(true).unwrap();
        let raw = r.resolve_light_aovs_denoised(false).unwrap();
        let mut worst = 0.0f32;
        for i in (0..beauty.len()).filter(|i| i % 4 != 3) {
            let sum: f32 = parts.iter().map(|(_, p)| p[i]).sum();
            worst = worst.max((sum - beauty[i]).abs() / beauty[i].abs().max(1e-2));
        }
        let moved: f32 = parts
            .iter()
            .zip(&raw)
            .flat_map(|((_, a), (_, b))| a.iter().zip(b).map(|(x, y)| (x - y).abs()))
            .sum();
        eprintln!("{backend}: denoised parts sum to the denoised frame within {worst:.2e}; filtering moved them by {moved:.1} in all");
        assert!(
            worst < 1e-4,
            "{backend}: the denoised parts sum to the frame only within {worst}"
        );
        assert!(moved > 1.0, "{backend}: the parts were not denoised");
        assert!(
            parts.iter().all(|(_, p)| p.iter().all(|v| *v >= 0.0)),
            "{backend}: a negative part"
        );
    }
}
