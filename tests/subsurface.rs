//! Subsurface scattering in the path tracer (`PhysicalMaterial::subsurface`):
//! a random walk under the surface, measured against what it must do.
//!
//! - **Albedo.** A slab far thicker than the mean free path, under a uniform
//!   white sky, reflects about its base colour in all — that is what the
//!   albedo inversion (Chiang, Kutz and Burley 2016) is fitted to give. So
//!   the slab with `subsurface = 1` must look as bright as the same slab with
//!   none, in every colour, and never brighter than the sky.
//! - **Translucency.** A sheet thinner than the mean free path, lit from
//!   behind, lets light through to the side the camera sees; without
//!   subsurface scattering that side is black.
//! - **Colour.** With red's mean free path long and blue's short, the light
//!   that gets through is red.
//!
//! CPU and GPU backends both.

use threers::prelude::*;
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};

const N: u32 = 24;

fn settings() -> RaytraceSettings {
    RaytraceSettings {
        samples_per_pixel: 256,
        max_bounces: 16,
        min_bounces: 4,
        background: BackgroundMode::Color,
        adaptive_threshold: 0.0,
        denoise: false,
        clamp_indirect: 0.0,
        ..Default::default()
    }
}

/// The camera, straight down at the middle of a surface at height `y`.
fn camera_above(y: f32) -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(10.0, 1.0, 0.01, 100.0);
    c.position = Vector3::new(0.0, y + 3.0, 0.0);
    c.look_at(Vector3::new(0.0, y, 0.0));
    c
}

fn material(color: Color, subsurface: f32, radius: Vector3) -> Material {
    let mut m = PhysicalMaterial::new(color)
        .with_roughness(1.0)
        .with_metalness(0.0)
        .with_subsurface(subsurface, radius);
    // No specular layer: the comparison is between the two diffuse models.
    m.specular_intensity = 0.0;
    Material::Physical(m)
}

/// Mean linear RGB over the frame.
fn mean(hdr: &[f32]) -> Vector3 {
    let n = (hdr.len() / 4) as f32;
    let s = hdr
        .chunks(4)
        .fold(Vector3::ZERO, |a, p| a + Vector3::new(p[0], p[1], p[2]));
    s * (1.0 / n)
}

fn render(r: &mut RaytraceRenderer, scene: &mut Scene, camera: &PerspectiveCamera) -> Vector3 {
    r.set_settings(settings());
    r.render(scene, camera).unwrap();
    mean(&r.resolve_hdr())
}

/// A thick slab under a uniform white sky.
fn slab(color: Color, subsurface: f32) -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    s.add_light(AmbientLight::new(Color::WHITE, 1.0));
    let mut box_ = Object3D::mesh(Mesh::new(
        BoxGeometry::new(40.0, 10.0, 40.0),
        material(color, subsurface, Vector3::new(0.05, 0.05, 0.05)),
    ));
    box_.position = Vector3::new(0.0, -5.0, 0.0);
    s.add(box_);
    s
}

/// A thin sheet with a lamp under it and nothing else, seen from above.
fn backlit_sheet(subsurface: f32, radius: Vector3) -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let mut sheet = Object3D::mesh(Mesh::new(
        BoxGeometry::new(6.0, 0.05, 6.0),
        material(Color::new(0.9, 0.9, 0.9), subsurface, radius),
    ));
    sheet.position = Vector3::ZERO;
    s.add(sheet);
    // An emissive panel below, facing up.
    let mut lamp = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(6.0, 6.0),
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    lamp.rotate_x(-std::f32::consts::FRAC_PI_2);
    lamp.position = Vector3::new(0.0, -0.5, 0.0);
    s.add(lamp);
    s
}

fn check(r: &mut RaytraceRenderer, backend: &str) {
    for grey in [0.2f32, 0.5, 0.8] {
        let c = Color::new(grey, grey, grey);
        let lambert = render(r, &mut slab(c, 0.0), &camera_above(0.0));
        let walked = render(r, &mut slab(c, 1.0), &camera_above(0.0));
        let ratio = walked.y / lambert.y;
        eprintln!(
            "{backend}: base {grey}: diffuse {:.3}, subsurface {:.3} (×{ratio:.3})",
            lambert.y, walked.y
        );
        assert!(
            (ratio - 1.0).abs() < 0.12,
            "{backend}: a thick slab of base {grey} under a white sky reflects {:.3} with subsurface \
             scattering and {:.3} without",
            walked.y,
            lambert.y
        );
        assert!(
            walked.y < 1.0,
            "{backend}: the slab reflects more than the sky gives it"
        );
    }

    let radius = Vector3::new(0.5, 0.5, 0.5);
    let opaque = render(r, &mut backlit_sheet(0.0, radius), &camera_above(0.025));
    let through = render(r, &mut backlit_sheet(1.0, radius), &camera_above(0.025));
    eprintln!(
        "{backend}: backlit sheet, top side: {:.4} without, {:.4} with",
        opaque.y, through.y
    );
    assert!(
        opaque.y < 1e-3,
        "{backend}: light through an opaque sheet ({})",
        opaque.y
    );
    assert!(
        through.y > 0.05,
        "{backend}: no light through a translucent sheet ({})",
        through.y
    );

    let reddish = render(
        r,
        &mut backlit_sheet(1.0, Vector3::new(1.0, 0.01, 0.002)),
        &camera_above(0.025),
    );
    eprintln!("{backend}: red-deep sheet lets through {reddish:?}");
    assert!(
        reddish.x > 2.0 * reddish.y && reddish.y > reddish.z,
        "{backend}: the light through is not red, though red goes deepest: {reddish:?}"
    );
}

#[test]
fn subsurface_scattering_keeps_albedo_and_lets_light_through() {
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

/// How noisy the walk is: the slab, evenly lit and seen straight on, should
/// be one flat value, so its pixels' spread at 16 samples is all noise. With
/// the path's branch (walk exit or BSDF) a fixed half share it was 4.1
/// relative here — paths sent off a BSDF with nothing left in it — and 0.16
/// with the branch chosen by what each carries on.
fn noise(r: &mut RaytraceRenderer, backend: &str) {
    r.set_settings(RaytraceSettings {
        samples_per_pixel: 16,
        ..settings()
    });
    let mut s = slab(Color::new(0.9, 0.5, 0.2), 1.0);
    r.render(&mut s, &camera_above(0.0)).unwrap();
    let l: Vec<f32> = r
        .resolve_hdr()
        .chunks(4)
        .map(|p| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2])
        .collect();
    let m = l.iter().sum::<f32>() / l.len() as f32;
    let sd = (l.iter().map(|v| (v - m) * (v - m)).sum::<f32>() / l.len() as f32).sqrt();
    eprintln!("{backend}: slab at 16 spp: relative noise {:.3}", sd / m);
    assert!(
        sd / m < 0.21,
        "{backend}: the walk is noisier than it was ({:.3})",
        sd / m
    );
}

#[test]
fn the_walk_is_no_noisier_than_it_was() {
    let mut cpu = RaytraceRenderer::new(48, 48);
    noise(&mut cpu, "cpu");
    if let Ok(backend) = threers::raytrace::gpu::GpuBackend::headless() {
        let mut gpu = RaytraceRenderer::with_backend(48, 48, Box::new(backend));
        noise(&mut gpu, "gpu");
    }
}

#[test]
fn the_albedo_inversion_brackets_its_ends() {
    use threers::raytrace::sss_single_scatter_albedo as alpha;
    assert!(alpha(0.0) < 1e-4);
    assert!(alpha(1.0) > 0.999);
    // Monotone: a brighter colour scatters more and absorbs less.
    let mut last = -1.0;
    for i in 0..=100 {
        let a = alpha(i as f32 / 100.0);
        assert!(a >= last);
        last = a;
    }
}

/// Light through a slab sixteen mean free paths thick, lit from behind by a
/// point far below: rare walks carry it, a few in a hundred samples. Adaptive
/// sampling at its default threshold stopped such pixels before any walk
/// arrived — every sample so far black, no variance, "converged" — and the
/// transmitted light came out at a third of its value. It must agree with the
/// same render sampled to the full budget.
fn adaptive_keeps_rare_light(r: &mut RaytraceRenderer, backend: &str) {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let mut slab = Object3D::mesh(Mesh::new(
        BoxGeometry::new(3.0, 0.4, 3.0),
        material(
            Color::new(0.999, 0.999, 0.999),
            1.0,
            Vector3::new(0.025, 0.025, 0.025),
        ),
    ));
    slab.position = Vector3::ZERO;
    s.add(slab);
    let mut lamp = Object3D::light(Light::Point(PointLight::new(Color::WHITE, 1e4)));
    lamp.position = Vector3::new(0.0, -100.0, 0.0);
    s.add(lamp);
    let mut camera = PerspectiveCamera::new(5.0, 1.0, 0.05, 100.0);
    camera.position = Vector3::new(0.0, 3.0, 0.0);
    camera.look_at(Vector3::new(0.0, 0.0, 0.0));
    let base = RaytraceSettings {
        samples_per_pixel: 512,
        background: BackgroundMode::Transparent,
        ..settings()
    };
    r.set_settings(base.clone());
    r.render(&mut s, &camera).unwrap();
    let full = mean(&r.resolve_hdr()).y;
    r.set_settings(RaytraceSettings {
        adaptive_threshold: 0.01,
        adaptive_min_samples: 16,
        ..base
    });
    r.render(&mut s, &camera).unwrap();
    let adaptive = mean(&r.resolve_hdr()).y;
    eprintln!("{backend}: back-lit thick slab: full budget {full:.4}, adaptive {adaptive:.4}");
    assert!(full > 0.0);
    assert!(
        (adaptive / full - 1.0).abs() < 0.12,
        "{backend}: adaptive sampling lost the rare light through a thick slab: {adaptive:.4} against {full:.4}"
    );
}

#[test]
fn adaptive_sampling_keeps_rare_subsurface_light() {
    let mut cpu = RaytraceRenderer::new(16, 16);
    adaptive_keeps_rare_light(&mut cpu, "cpu");
    match threers::raytrace::gpu::GpuBackend::headless() {
        Ok(backend) => {
            let mut gpu = RaytraceRenderer::with_backend(16, 16, Box::new(backend));
            adaptive_keeps_rare_light(&mut gpu, "gpu");
        }
        Err(e) => eprintln!("skipping the GPU backend: {e:?}"),
    }
}
