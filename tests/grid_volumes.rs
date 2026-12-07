//! Voxel volumes (`Scene::volumes`): smoke, fire, clouds.
//!
//! - A pure absorber seen against a white panel keeps `exp(−τ)`, where τ is
//!   the grid's own optical depth along the ray — a ramp, so a tracker that
//!   treated it as constant fails.
//! - A sunlit floor under a grid slab is dimmed by the slab's transmittance
//!   along the shadow rays.
//! - A constant grid is the homogeneous medium: a spot light's shaft in each
//!   renders the same, multiple scattering included. Two different
//!   estimators (closed-form distance sampling, and delta tracking against
//!   brick majorants) agreeing is the check on both.
//! - An emitting, non-absorbing volume shows its emission times the chord.
//!
//! CPU and GPU backends both.

use threers::grid_volume::{GridVolume, VoxelGrid};
use threers::lights::{DirectionalLight, Light, SpotLight};
use threers::prelude::*;
use threers::raytrace::{BackgroundMode, Medium, RaytraceRenderer, RaytraceSettings};

const N: u32 = 32;

fn settings(spp: u32) -> RaytraceSettings {
    RaytraceSettings {
        samples_per_pixel: spp,
        max_bounces: 6,
        background: BackgroundMode::Color,
        adaptive_threshold: 0.0,
        denoise: false,
        clamp_indirect: 0.0,
        ..Default::default()
    }
}

fn mean(hdr: &[f32], x0: u32, x1: u32, y0: u32, y1: u32) -> Vector3 {
    let mut s = Vector3::ZERO;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * N + x) * 4) as usize;
            s = s + Vector3::new(hdr[i], hdr[i + 1], hdr[i + 2]);
        }
    }
    s * (1.0 / ((x1 - x0) * (y1 - y0)) as f32)
}

fn front_camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(10.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 0.0, 4.0);
    c.look_at(Vector3::ZERO);
    c
}

/// A slab between z = −0.5 and 0.5, wide in x and y, density `f(z)` with
/// `z` in [0, 1] through it.
fn slab(scale: f32, albedo: f32, f: impl Fn(f32) -> f32) -> GridVolume {
    GridVolume::new(
        VoxelGrid::from_fn([4, 4, 29], |p| f(p.z)),
        Vector3::new(-50.0, -50.0, -0.5),
        Vector3::new(50.0, 50.0, 0.5),
        scale,
    )
    .with_albedo(Vector3::new(albedo, albedo, albedo))
}

fn check(make: &dyn Fn() -> RaytraceRenderer, backend: &str) {
    // 1. Absorption through a ramp: τ = scale · ∫ reconstruction dz.
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let mut panel = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(20.0, 20.0),
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    panel.position = Vector3::new(0.0, 0.0, -2.0);
    s.add(panel);
    for scale in [0.8f32, 2.5] {
        let v = slab(scale, 0.0, |z| z);
        let tau: f32 = (0..10_000)
            .map(|i| {
                v.density
                    .sample(Vector3::new(0.5, 0.5, (i as f32 + 0.5) / 10_000.0))
            })
            .sum::<f32>()
            / 10_000.0
            * scale;
        s.volumes = vec![v];
        let mut r = make();
        r.set_settings(settings(64));
        let hdr = r.render_to_hdr(&mut s, &front_camera());
        let got = mean(&hdr, 12, 20, 12, 20).x;
        let want = (-tau).exp();
        eprintln!("{backend}: absorbing ramp τ {tau:.3}: {got:.4} of the light, exp(−τ) {want:.4}");
        assert!(
            (got - want).abs() < 0.02,
            "{backend}: τ {tau} lets through {got}, not {want}"
        );
    }

    // 2. Shadow rays: a floor at z = −1 lit by a sun at 45° through the slab,
    // seen from just under it.
    let lit = |volume: Option<GridVolume>| {
        let mut s = Scene::new();
        s.background = Color::BLACK;
        let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
        sun.direction = Vector3::new(0.0, -1.0, -1.0).normalize();
        let mut o = Object3D::light(Light::Directional(sun));
        o.position = Vector3::new(0.0, 10.0, 10.0);
        s.add(o);
        let mut floor = Object3D::mesh(Mesh::new(
            PlaneGeometry::new(20.0, 20.0),
            StandardMaterial::new(Color::WHITE)
                .with_roughness(1.0)
                .with_metalness(0.0)
                .into(),
        ));
        floor.position = Vector3::new(0.0, 0.0, -1.0);
        s.add(floor);
        s.volumes = volume.into_iter().collect();
        let mut r = make();
        r.set_settings(settings(16));
        let mut c = PerspectiveCamera::new(10.0, 1.0, 0.01, 100.0);
        c.position = Vector3::new(0.0, 0.0, -0.6);
        c.look_at(Vector3::new(0.0, 0.0, -1.0));
        let hdr = r.render_to_hdr(&mut s, &c);
        mean(&hdr, 4, 28, 4, 28).x
    };
    let (clear, hazy) = (lit(None), lit(Some(slab(0.8, 0.0, |_| 1.0))));
    let want = (-0.8f32 / std::f32::consts::FRAC_1_SQRT_2).exp();
    eprintln!(
        "{backend}: sunlit floor through the grid keeps {:.4}, exp(−σL/cos θ) {want:.4}",
        hazy / clear
    );
    assert!(
        (hazy / clear - want).abs() < 0.015,
        "{backend}: shadow rays through the grid: {} not {want}",
        hazy / clear
    );

    // 3. A constant grid against the homogeneous medium: a spot's shaft,
    // forward scattering, coloured albedo, multiple scattering. Also as two
    // overlapping grids of half the density, which is the same medium by
    // way of the integrator combining volumes.
    //
    // The light sits half a unit above the volume. Inside it, scattering
    // points come arbitrarily close to a point light and next-event
    // estimation's 1/r² has infinite variance: the means wandered by 10 %
    // at 16k samples, and looked like a bias.
    let shaft = |kind: u32| {
        let mut s = Scene::new();
        s.background = Color::BLACK;
        let mut spot = SpotLight::new(Color::WHITE, 200.0);
        spot.angle = 0.25;
        spot.penumbra = 0.0;
        spot.direction = Vector3::new(0.0, -1.0, 0.05).normalize();
        let mut o = Object3D::light(Light::Spot(spot));
        o.position = Vector3::new(0.0, 3.0, 0.0);
        s.add(o);
        let (lo, hi) = (Vector3::new(-3.0, -3.0, -3.0), Vector3::new(3.0, 2.5, 3.0));
        let albedo = Vector3::new(0.7, 0.5, 0.3);
        let grid = |scale: f32| {
            GridVolume::new(VoxelGrid::constant([24, 24, 24], 1.0), lo, hi, scale)
                .with_albedo(albedo)
                .with_anisotropy(0.4)
        };
        match kind {
            0 => {
                s.medium = Some(Medium {
                    density: 0.3,
                    albedo,
                    anisotropy: 0.4,
                    bounds: Some((lo, hi)),
                })
            }
            1 => s.volumes = vec![grid(0.3)],
            _ => s.volumes = vec![grid(0.15), grid(0.15)],
        }
        let mut r = make();
        r.set_settings(settings(8192));
        let mut c = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
        c.position = Vector3::new(0.0, 0.0, 6.0);
        c.look_at(Vector3::ZERO);
        r.render_to_hdr(&mut s, &c)
    };
    let reference = shaft(0);
    for (kind, label) in [(1, "constant grid"), (2, "two half grids")] {
        let b = shaft(kind);
        for (name, x0, x1) in [("shaft", 14, 18), ("beside it", 4, 10)] {
            let (ma, mb) = (mean(&reference, x0, x1, 6, 26), mean(&b, x0, x1, 6, 26));
            eprintln!("{backend}: {name}: medium {ma:?}, {label} {mb:?}");
            for (p, q) in [(ma.x, mb.x), (ma.y, mb.y), (ma.z, mb.z)] {
                assert!(
                    (p - q).abs() <= 0.04 * p.max(q) + 1e-4,
                    "{backend}: {name}: medium {ma:?} vs {label} {mb:?}"
                );
            }
        }
    }

    // 4. Emission: a non-absorbing glowing box 1 deep shows e · 1.
    let mut s = Scene::new();
    s.background = Color::BLACK;
    s.volumes = vec![GridVolume::new(
        VoxelGrid::constant([8, 8, 8], 0.0),
        Vector3::new(-5.0, -5.0, -0.5),
        Vector3::new(5.0, 5.0, 0.5),
        0.0,
    )
    .with_emission(
        VoxelGrid::constant([8, 8, 8], 1.0),
        Vector3::new(1.0, 0.5, 0.25),
        0.8,
    )];
    let mut r = make();
    r.set_settings(settings(16));
    let hdr = r.render_to_hdr(&mut s, &front_camera());
    let got = mean(&hdr, 12, 20, 12, 20);
    eprintln!("{backend}: glowing slab {got:?}, want (0.8, 0.4, 0.2)");
    assert!(
        (got.x - 0.8).abs() < 0.01 && (got.y - 0.4).abs() < 0.01 && (got.z - 0.2).abs() < 0.01,
        "{backend}: {got:?}"
    );
}

#[test]
fn cpu_backend() {
    check(&|| RaytraceRenderer::new(N, N), "cpu");
}

/// A fireball: a lumpy smoke density, a temperature grid and a flame grid
/// at their own resolutions, a rotated box, forward scattering, lit by a sun
/// and seen against a grey sky. Nothing in it has a closed form, so the two
/// backends are held to each other, region by region.
fn fireball() -> Scene {
    let noise = |p: Vector3| {
        let f = |x: f32, y: f32, z: f32| {
            (x * 7.1 + 1.3).sin() * (y * 5.3 + 0.7).sin() * (z * 6.7 + 2.1).sin()
        };
        0.5 + 0.5 * f(p.x, p.y, p.z)
    };
    let c = Vector3::new(0.5, 0.5, 0.5);
    let density = VoxelGrid::from_fn([40, 33, 27], |p| {
        let r = (p - c).length();
        ((0.45 - r) * 6.0).clamp(0.0, 1.0) * noise(p)
    });
    let kelvin = VoxelGrid::from_fn([17, 23, 19], |p| {
        let r = (p - c).length();
        800.0 + 1400.0 * ((0.3 - r) / 0.3).clamp(0.0, 1.0)
    });
    let flame = VoxelGrid::from_fn([12, 12, 12], |p| {
        ((0.2 - (p - c).length()) * 5.0).clamp(0.0, 1.0)
    });
    let q = Quaternion::from_axis_angle(Vector3::new(0.3, 1.0, 0.2).normalize(), 0.6);
    let t = Matrix4::compose(Vector3::ZERO, q, Vector3::new(2.2, 2.0, 1.8))
        .multiply(&Matrix4::translation(Vector3::new(-0.5, -0.5, -0.5)));
    let mut s = Scene::new();
    s.background = Color::new(0.2, 0.22, 0.25);
    s.volumes = vec![GridVolume::new(density, Vector3::ZERO, Vector3::ONE, 2.0)
        .with_transform(t)
        .with_albedo(Vector3::new(0.8, 0.75, 0.7))
        .with_anisotropy(0.5)
        .with_temperature(kelvin, 2.0)
        .with_emission(flame, Vector3::new(1.0, 0.6, 0.2), 1.5)];
    let mut sun = DirectionalLight::new(Color::WHITE, 3.0);
    sun.direction = Vector3::new(-0.4, -1.0, -0.3).normalize();
    s.add(Object3D::light(Light::Directional(sun)));
    s
}

#[test]
fn gpu_matches_cpu_on_a_fireball() {
    let Ok(_) = threers::raytrace::gpu::GpuBackend::headless() else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    let mut cam = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(0.0, 0.5, 5.0);
    cam.look_at(Vector3::ZERO);
    let render = |mut r: RaytraceRenderer| {
        r.set_settings(RaytraceSettings {
            background: BackgroundMode::Environment,
            ..settings(1024)
        });
        r.render_to_hdr(&mut fireball(), &cam)
    };
    let cpu = render(RaytraceRenderer::new(N, N));
    let gpu = render(RaytraceRenderer::with_backend(
        N,
        N,
        Box::new(threers::raytrace::gpu::GpuBackend::headless().unwrap()),
    ));
    let core = mean(&cpu, 13, 19, 13, 19);
    // The core glows red-orange well above the grey sky: the emission is
    // there at all.
    let sky = mean(&cpu, 0, 3, 0, 32);
    assert!(
        core.x > 1.5 * sky.x && core.x > core.z * 2.0,
        "cpu core {core:?}, sky {sky:?}"
    );
    for (name, x0, x1, y0, y1) in [
        ("core", 13, 19, 13, 19),
        ("rim", 6, 11, 8, 24),
        ("top", 10, 22, 4, 9),
        ("sky", 0, 3, 0, 32),
        ("whole", 0, 32, 0, 32),
    ] {
        let (a, b) = (mean(&cpu, x0, x1, y0, y1), mean(&gpu, x0, x1, y0, y1));
        eprintln!("fireball {name}: cpu {a:?}, gpu {b:?}");
        for (p, q) in [(a.x, b.x), (a.y, b.y), (a.z, b.z)] {
            assert!(
                (p - q).abs() <= 0.03 * p.max(q) + 2e-3,
                "fireball {name}: cpu {a:?} gpu {b:?}"
            );
        }
    }
}

#[test]
fn gpu_backend() {
    let Ok(_) = threers::raytrace::gpu::GpuBackend::headless() else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    check(
        &|| {
            RaytraceRenderer::with_backend(
                N,
                N,
                Box::new(threers::raytrace::gpu::GpuBackend::headless().unwrap()),
            )
        },
        "gpu",
    );
}
