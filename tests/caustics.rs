//! Caustics by photon mapping (`RaytraceSettings::caustic_photons`).
//!
//! - A glass ball under a point light. No path can hit a point light, so a
//!   path tracer gives the ball a black shadow; with photons, the light it
//!   bends lands in the shadow as a bright spot. The ball is hidden from the
//!   camera, so the floor under it is in view: summed over the floor, the
//!   light must come back but for what the glass reflects away — energy
//!   conservation, which says the photons carry the right power.
//! - The same ball under a small area light, which a path tracer can render
//!   given time: photons and a long pure path-traced render agree. Neither
//!   counts the caustic twice, nor leaves it out.

use threers::core::{PathTraceOptions, RayVisibility};
use threers::lights::{Light, PointLight};
use threers::prelude::*;
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};

const N: u32 = 48;

fn scene(ball: bool, area_light: bool) -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(12.0, 12.0),
        StandardMaterial::new(Color::new(0.8, 0.8, 0.8))
            .with_roughness(1.0)
            .with_metalness(0.0)
            .into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    if ball {
        let mut glass = PhysicalMaterial::new(Color::WHITE);
        glass.roughness = 0.0;
        glass.metalness = 0.0;
        glass.transmission = 1.0;
        glass.ior = 1.5;
        glass.thickness = 1.0;
        let mut b = Object3D::mesh(Mesh::new(
            SphereGeometry::new(0.5, 96, 48),
            Material::Physical(glass),
        ));
        b.position = Vector3::new(0.0, 1.2, 0.0);
        b.path_trace = Some(Box::new(PathTraceOptions {
            visibility: RayVisibility {
                camera: false,
                ..RayVisibility::default()
            },
            ..Default::default()
        }));
        s.add(b);
    }
    if area_light {
        let mut m = BasicMaterial::new(Color::WHITE);
        m.color = Color::new(60.0, 60.0, 60.0);
        let mut quad = Object3D::mesh(Mesh::new(
            PlaneGeometry::new(0.25, 0.25),
            Material::Basic(m),
        ));
        quad.position = Vector3::new(0.0, 3.5, 0.0);
        quad.rotate_x(std::f32::consts::FRAC_PI_2);
        // Out of the camera's view of the floor under it.
        quad.path_trace = Some(Box::new(PathTraceOptions {
            visibility: RayVisibility {
                camera: false,
                ..RayVisibility::default()
            },
            ..Default::default()
        }));
        s.add(quad);
    } else {
        let mut o = Object3D::light(Light::Point(PointLight::new(Color::WHITE, 30.0)));
        o.position = Vector3::new(0.0, 3.5, 0.0);
        s.add(o);
    }
    s
}

/// Straight down at the floor, 3 units square.
fn camera() -> OrthographicCamera {
    let mut c = OrthographicCamera::new(-1.5, 1.5, 1.5, -1.5, 0.1, 20.0);
    c.position = Vector3::new(0.0, 6.0, 0.0);
    c.up = Vector3::new(0.0, 0.0, -1.0);
    c.look_at(Vector3::ZERO);
    c
}

fn render(s: &mut Scene, photons: u32, spp: u32) -> Vec<f32> {
    let mut r = RaytraceRenderer::new(N, N);
    r.set_settings(RaytraceSettings {
        samples_per_pixel: spp,
        max_bounces: 8,
        background: BackgroundMode::Color,
        adaptive_threshold: 0.0,
        denoise: false,
        clamp_direct: 0.0,
        clamp_indirect: 0.0,
        caustic_photons: photons,
        caustic_photon_radius: 0.06,
        ..Default::default()
    });
    r.render_to_hdr(s, &camera())
}

fn sum(img: &[f32], x0: u32, x1: u32, y0: u32, y1: u32) -> f64 {
    let mut s = 0.0f64;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * N + x) * 4) as usize;
            s += (img[i] + img[i + 1] + img[i + 2]) as f64;
        }
    }
    s
}

#[test]
fn a_point_light_through_glass_conserves_energy() {
    let bare = render(&mut scene(false, false), 0, 16);
    let pt = render(&mut scene(true, false), 0, 16);
    let photons = render(&mut scene(true, false), 200_000, 16);
    // The middle of the frame: the shadow and everything the ball focuses.
    let (a, b, c) = (
        sum(&bare, 4, 44, 4, 44),
        sum(&pt, 4, 44, 4, 44),
        sum(&photons, 4, 44, 4, 44),
    );
    eprintln!(
        "floor light against no ball: {:.3} path traced, {:.3} with photons",
        b / a,
        c / a
    );
    // The caustic is a spot brighter than the floor would be without the ball.
    let (centre_bare, centre) = (sum(&bare, 22, 26, 22, 26), sum(&photons, 22, 26, 22, 26));
    eprintln!("centre: {:.2}× the bare floor", centre / centre_bare);
    assert!(
        b / a < 0.92,
        "the path tracer should miss the light the ball bends ({})",
        b / a
    );
    assert!(
        centre > 2.0 * centre_bare,
        "no caustic: {centre} vs {centre_bare}"
    );
    // Back but for Fresnel reflection off the ball, a few per cent of what it
    // intercepts.
    assert!(c / a > 0.95 && c / a < 1.01, "with photons {}", c / a);
}

#[test]
fn photons_and_path_tracing_agree_under_an_area_light() {
    let reference = render(&mut scene(true, true), 0, 8192);
    let photons = render(&mut scene(true, true), 200_000, 256);
    for (name, x0, x1, y0, y1) in [
        ("caustic", 20, 28, 20, 28),
        ("ring", 12, 36, 12, 18),
        ("floor", 0, 48, 0, 6),
        ("frame", 0, 48, 0, 48),
    ] {
        let (r, p) = (
            sum(&reference, x0, x1, y0, y1),
            sum(&photons, x0, x1, y0, y1),
        );
        eprintln!(
            "{name}: path traced {r:.2}, photons {p:.2} ({:+.1} %)",
            (p / r - 1.0) * 100.0
        );
        assert!((p / r - 1.0).abs() < 0.08, "{name}: {p} vs {r}");
    }
}
