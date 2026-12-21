//! A participating medium (`Scene::medium`): haze the lights
//! scatter in.
//!
//! - Seen through a slab of pure absorber (albedo 0), a white emitter keeps
//!   `exp(-density · thickness)` of its light: the distance sampling is
//!   right.
//! - A floor lit by the sun through the same slab is dimmed by
//!   `exp(-density · thickness / cos θ)`: shadow rays carry the medium too.
//! - A spot light in scattering haze lights the air in its cone and not
//!   outside it — a shaft — and through a half-black cookie, half a shaft.
//!
//! CPU and GPU backends both.

use std::sync::Arc;
use threers::lights::{DirectionalLight, Light, SpotLight};
use threers::prelude::*;
use threers::raytrace::{BackgroundMode, Medium, RaytraceRenderer, RaytraceSettings};
use threers::textures::{Texture, TextureFormat};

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

/// A slab between z = -0.5 and 0.5, the camera at z = 4 looking down -z.
fn slab(density: f32, albedo: f32) -> Medium {
    Medium {
        density,
        albedo: Vector3::new(albedo, albedo, albedo),
        anisotropy: 0.0,
        bounds: Some((
            Vector3::new(-50.0, -50.0, -0.5),
            Vector3::new(50.0, 50.0, 0.5),
        )),
    }
}

fn front_camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(10.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 0.0, 4.0);
    c.look_at(Vector3::ZERO);
    c
}

fn check(make: &dyn Fn() -> RaytraceRenderer, backend: &str) {
    // 1. Absorption: a white panel behind the slab.
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let mut panel = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(20.0, 20.0),
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    panel.position = Vector3::new(0.0, 0.0, -2.0);
    s.add(panel);
    for density in [0.5f32, 1.5] {
        let mut r = make();
        r.set_settings(settings(64));
        s.medium = Some(slab(density, 0.0));
        let hdr = r.render_to_hdr(&mut s, &front_camera());
        // The rays cross the slab nearly head-on (a 10° field): length ≈ 1.
        let got = mean(&hdr, 12, 20, 12, 20).x;
        let want = (-density).exp();
        eprintln!(
            "{backend}: absorbing slab σ {density}: {got:.4} of the light, exp(-σ) {want:.4}"
        );
        assert!(
            (got - want).abs() < 0.02,
            "{backend}: σ {density} lets through {got}, not {want}"
        );
    }

    // 2. Shadow rays: a floor under the slab (turned to lie at z = -1, facing
    // the camera), lit by a sun at 45° through it.
    let lit = |medium: Option<Medium>| {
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
        s.medium = medium;
        let mut r = make();
        r.set_settings(settings(16));
        // The camera inside the slab's far side would see the slab too:
        // look from below it, z = -0.6.
        let mut c = PerspectiveCamera::new(10.0, 1.0, 0.01, 100.0);
        c.position = Vector3::new(0.0, 0.0, -0.6);
        c.look_at(Vector3::new(0.0, 0.0, -1.0));
        let hdr = r.render_to_hdr(&mut s, &c);
        mean(&hdr, 4, 28, 4, 28).x
    };
    let (clear, hazy) = (lit(None), lit(Some(slab(0.8, 0.0))));
    let want = (-0.8f32 / std::f32::consts::FRAC_1_SQRT_2).exp();
    eprintln!(
        "{backend}: sunlit floor through the slab keeps {:.4}, exp(-σL/cos θ) {want:.4}",
        hazy / clear
    );
    assert!(
        (hazy / clear - want).abs() < 0.01,
        "{backend}: shadow rays through the medium: {} not {want}",
        hazy / clear
    );

    // 3. A shaft: a spot straight down through haze, seen from the side
    // against black.
    let shaft = |cookie: Option<Arc<Texture>>| {
        let mut s = Scene::new();
        s.background = Color::BLACK;
        let mut spot = SpotLight::new(Color::WHITE, 200.0);
        spot.angle = 0.25;
        spot.penumbra = 0.0;
        // Tipped a hair toward the camera, so the cookie's horizontal axis
        // (from looking along the beam with +Y up) is the world's X.
        spot.direction = Vector3::new(0.0, -1.0, 0.05).normalize();
        spot.map = cookie;
        let mut o = Object3D::light(Light::Spot(spot));
        o.position = Vector3::new(0.0, 3.0, 0.0);
        s.add(o);
        s.medium = Some(Medium {
            density: 0.3,
            // Half absorbed, so light scattered many times (which does
            // fill the air round a shaft) does not wash the shaft out.
            albedo: Vector3::new(0.5, 0.5, 0.5),
            anisotropy: 0.0,
            bounds: Some((Vector3::new(-3.0, -3.0, -3.0), Vector3::new(3.0, 3.0, 3.0))),
        });
        let mut r = make();
        r.set_settings(settings(64));
        let mut c = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
        c.position = Vector3::new(0.0, 0.0, 6.0);
        c.look_at(Vector3::ZERO);
        r.render_to_hdr(&mut s, &c)
    };
    let hdr = shaft(None);
    // The cone is about 0.5 wide at y 1, 1.5 at y -2: the frame's middle
    // columns, the frame's edges outside it.
    let inside = mean(&hdr, 14, 18, 8, 24).x;
    let outside = (mean(&hdr, 1, 5, 8, 24).x + mean(&hdr, 27, 31, 8, 24).x) * 0.5;
    eprintln!("{backend}: shaft {inside:.4}, beside it {outside:.4}");
    assert!(inside > 0.01, "{backend}: no shaft ({inside})");
    assert!(
        outside < 0.15 * inside,
        "{backend}: the air outside the cone is lit ({outside} against {inside})"
    );

    // Through a cookie black on one half: one side of the shaft, seen from the
    // camera, goes dark.
    let half = {
        let side = 16u32;
        let data: Vec<u8> = (0..side * side)
            .flat_map(|i| {
                if i % side < side / 2 {
                    [255, 255, 255, 255]
                } else {
                    [0, 0, 0, 255]
                }
            })
            .collect();
        Arc::new(Texture::new(side, side, TextureFormat::Rgba8Unorm, data))
    };
    let cut = shaft(Some(half));
    let (l, r) = (mean(&cut, 12, 16, 8, 24).x, mean(&cut, 16, 20, 8, 24).x);
    eprintln!("{backend}: through a half-black cookie, the shaft's halves {l:.4} and {r:.4}");
    assert!(
        l.min(r) < 0.25 * l.max(r),
        "{backend}: the cookie does not cut the shaft ({l}, {r})"
    );
}

#[test]
fn a_medium_absorbs_shadows_and_shows_shafts() {
    check(&|| RaytraceRenderer::new(N, N), "cpu");
    if threers::raytrace::gpu::GpuBackend::headless().is_ok() {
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
}

/// Without a medium, nothing changes: the setting off renders as before.
#[test]
fn no_medium_is_clear_air() {
    let m = Medium::default();
    assert_eq!(
        m.transmittance(Vector3::ZERO, Vector3::new(1.0, 0.0, 0.0), 0.0),
        1.0
    );
    let bounded = Medium {
        bounds: Some((Vector3::new(1.0, -1.0, -1.0), Vector3::new(2.0, 1.0, 1.0))),
        ..m
    };
    // Through the box, one unit inside it.
    let t = bounded.transmittance(Vector3::ZERO, Vector3::new(1.0, 0.0, 0.0), 10.0);
    assert!((t - (-m.density).exp()).abs() < 1e-6);
    // Beside it, none.
    assert_eq!(
        bounded.transmittance(
            Vector3::new(0.0, 5.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0
        ),
        1.0
    );
    // Phase sampling: the mean cosine is the anisotropy.
    let g = Medium {
        anisotropy: 0.6,
        ..m
    };
    let mut sum = 0.0;
    let n = 20000;
    for i in 0..n {
        let u1 = (i as f32 + 0.5) / n as f32;
        let u2 = ((i * 7919) % n) as f32 / n as f32;
        sum += g.sample_phase(Vector3::new(0.0, 0.0, 1.0), u1, u2).z;
    }
    assert!(
        (sum / n as f32 - 0.6).abs() < 0.01,
        "mean cosine {}",
        sum / n as f32
    );
}

/// The raster renderers (wgpu, Metal) march the same medium along each
/// surface's view ray: a wall behind an absorbing slab dims by `exp(-σL)`, and a spot
/// in haze shows a shaft against a dark wall, cut by its cookie.
fn raster(who: &str, render: &mut dyn FnMut(&mut Scene, &PerspectiveCamera) -> Vec<u8>) {
    let lin = |b: u8| {
        let c = b as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let mean_px = |px: &[u8], x0: u32, x1: u32, y0: u32, y1: u32| {
        let mut s = 0.0;
        for y in y0..y1 {
            for x in x0..x1 {
                s += lin(px[((y * N + x) * 4) as usize]);
            }
        }
        s / ((x1 - x0) * (y1 - y0)) as f32
    };

    // Absorption: a mid-grey unlit wall, then the slab in front of it.
    let wall = |medium: Option<Medium>| {
        let mut s = Scene::new();
        s.background = Color::BLACK;
        let mut w = Object3D::mesh(Mesh::new(
            PlaneGeometry::new(20.0, 20.0),
            Material::Basic(BasicMaterial::new(Color::new(0.5, 0.5, 0.5))),
        ));
        w.position = Vector3::new(0.0, 0.0, -2.0);
        s.add(w);
        s.medium = medium;
        s
    };
    let clear = mean_px(&render(&mut wall(None), &front_camera()), 12, 20, 12, 20);
    let hazy = mean_px(
        &render(&mut wall(Some(slab(1.0, 0.0))), &front_camera()),
        12,
        20,
        12,
        20,
    );
    let want = (-1.0f32).exp();
    eprintln!(
        "{who}: absorbing slab keeps {:.4}, exp(-σ) {want:.4}",
        hazy / clear
    );
    assert!(
        (hazy / clear - want).abs() < 0.03,
        "{who}: the slab keeps {} not {want}",
        hazy / clear
    );

    // A shaft against a dark wall the spot does not reach.
    let mut shaft = |cookie: Option<Arc<Texture>>| {
        let mut s = Scene::new();
        s.background = Color::BLACK;
        let mut spot = SpotLight::new(Color::WHITE, 200.0);
        spot.angle = 0.25;
        spot.penumbra = 0.0;
        spot.direction = Vector3::new(0.0, -1.0, 0.05).normalize();
        spot.map = cookie;
        let mut o = Object3D::light(Light::Spot(spot));
        o.position = Vector3::new(0.0, 3.0, 0.0);
        s.add(o);
        let mut w = Object3D::mesh(Mesh::new(
            PlaneGeometry::new(20.0, 20.0),
            Material::Basic(BasicMaterial::new(Color::new(0.02, 0.02, 0.02))),
        ));
        w.position = Vector3::new(0.0, 0.0, -3.0);
        s.add(w);
        s.medium = Some(Medium {
            density: 0.3,
            albedo: Vector3::new(0.5, 0.5, 0.5),
            anisotropy: 0.0,
            bounds: Some((Vector3::new(-3.0, -3.0, -2.9), Vector3::new(3.0, 3.0, 3.0))),
        });
        let mut c = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
        c.position = Vector3::new(0.0, 0.0, 6.0);
        c.look_at(Vector3::ZERO);
        render(&mut s, &c)
    };
    let px = shaft(None);
    let inside = mean_px(&px, 14, 18, 8, 24);
    let outside = (mean_px(&px, 1, 5, 8, 24) + mean_px(&px, 27, 31, 8, 24)) * 0.5;
    eprintln!("{who}: shaft {inside:.4}, beside it {outside:.4}");
    assert!(
        inside > 2.0 * outside + 0.005,
        "{who}: no shaft ({inside} against {outside})"
    );
    let half = {
        let side = 16u32;
        let data: Vec<u8> = (0..side * side)
            .flat_map(|i| {
                if i % side < side / 2 {
                    [255, 255, 255, 255]
                } else {
                    [0, 0, 0, 255]
                }
            })
            .collect();
        Arc::new(Texture::new(side, side, TextureFormat::Rgba8Unorm, data))
    };
    let cut = shaft(Some(half));
    let (l, r) = (
        mean_px(&cut, 12, 16, 8, 24) - outside,
        mean_px(&cut, 16, 20, 8, 24) - outside,
    );
    eprintln!(
        "{who}: through a half-black cookie, the shaft's halves {l:.4} and {r:.4} over the wall"
    );
    assert!(
        l.min(r) < 0.3 * l.max(r),
        "{who}: the cookie does not cut the shaft ({l}, {r})"
    );
}

#[test]
fn the_raster_renderers_march_the_medium() {
    if let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() {
        hr.renderer()
            .set_tone_mapping(threers::renderer::ToneMapping::None, 1.0);
        raster("wgpu", &mut |s, c| hr.render_to_rgba(s, c));
    }
    #[cfg(metal_backend)]
    {
        use threers::metal::{MetalError, MetalHeadlessRenderer};
        match MetalHeadlessRenderer::builder().size(N, N).build() {
            Ok(mut r) => {
                r.renderer()
                    .set_tone_mapping(threers::ToneMapping::None, 1.0);
                raster("metal", &mut |s, c| r.render_to_rgba(s, c).unwrap());
            }
            Err(MetalError::NoDevice) => {}
            Err(e) => panic!("metal renderer: {e:?}"),
        }
    }
}
