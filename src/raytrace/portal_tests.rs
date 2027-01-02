//! Light portals and the traced sky.

use super::*;
use crate::cameras::PerspectiveCamera;
use crate::core::{BufferAttribute, BufferGeometry, Mesh, Object3D};
use crate::extras::sky::{sky_environment, sky_radiance};
use crate::lights::{AmbientLight, Light, RectAreaLight};
use crate::materials::{SkyMaterial, StandardMaterial};
use crate::math::{Color, Vector3};
use crate::scene::Scene;

/// Rectangles from a corner and two sides, as triangles.
fn quads(all: &[([f32; 3], [f32; 3], [f32; 3])]) -> BufferGeometry {
    let mut p = Vec::new();
    for (o, a, b) in all {
        let at = |s: f32, t: f32| [0, 1, 2].map(|k| o[k] + a[k] * s + b[k] * t);
        for c in [(0., 0.), (1., 0.), (1., 1.), (0., 0.), (1., 1.), (0., 1.)] {
            p.extend(at(c.0, c.1));
        }
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(p, 3));
    g
}

/// A closed room two wide and two high with a hole half a unit square in its
/// ceiling, under a sky that is as bright every way.
fn room(portal: bool) -> Scene {
    let (x, y, z) = ([1., 0., 0.], [0., 1., 0.], [0., 0., 1.]);
    let by = |v: [f32; 3], s: f32| v.map(|c| c * s);
    let g = quads(&[
        ([-1., 0., -1.], by(x, 2.), by(z, 2.)),
        ([-1., 0., -1.], by(x, 2.), by(y, 2.)),
        ([-1., 0., 1.], by(x, 2.), by(y, 2.)),
        ([-1., 0., -1.], by(z, 2.), by(y, 2.)),
        ([1., 0., -1.], by(z, 2.), by(y, 2.)),
        // The ceiling, round the hole.
        ([-1., 2., -1.], by(x, 2.), by(z, 0.75)),
        ([-1., 2., 0.25], by(x, 2.), by(z, 0.75)),
        ([-1., 2., -0.25], by(x, 0.75), by(z, 0.5)),
        ([0.25, 2., -0.25], by(x, 0.75), by(z, 0.5)),
    ]);
    let mut scene = Scene::new();
    scene.background = Color::new(0.0, 0.0, 0.0);
    let mut wall = StandardMaterial::new(Color::new(0.7, 0.7, 0.7));
    wall.side = 2;
    scene.add(Object3D::mesh(Mesh::new(g, wall.into())));
    scene.add(Object3D::light(Light::Ambient(AmbientLight::new(
        Color::WHITE,
        3.0,
    ))));
    if portal {
        let mut p = Object3D::light(Light::RectArea(RectAreaLight::portal(0.5, 0.5)));
        p.position = Vector3::new(0.0, 2.0, 0.0);
        p.rotate_x(std::f32::consts::FRAC_PI_2);
        scene.add(p);
    }
    scene
}

fn traced(scene: &mut Scene, seed: u64) -> Vec<f32> {
    let mut cam = PerspectiveCamera::new(60.0, 1.0, 0.05, 50.0);
    cam.position = Vector3::new(0.0, 1.2, 0.9);
    cam.look_at(Vector3::new(0.0, 0.0, 0.0));
    let mut r = RaytraceRenderer::new(12, 12);
    r.set_settings(
        RaytraceSettings::default()
            .with_samples(24)
            .with_adaptive(0.0)
            .with_denoise(false)
            .with_seed(seed),
    );
    r.render(scene, &cam).unwrap();
    r.film().resolve_hdr()
}

#[test]
fn a_portal_is_found_and_gives_no_light_of_its_own() {
    let mut with = room(true);
    let rt = RaytraceScene::build(&mut with, &RaytraceSettings::default());
    assert_eq!(rt.world.portals.len(), 1);
    let p = rt.world.portals[0];
    assert!(p.position.distance_to(Vector3::new(0.0, 2.0, 0.0)) < 1e-5);
    assert!((p.right.length() - 0.25).abs() < 1e-5 && (p.up.length() - 0.25).abs() < 1e-5);
    // It lies in the ceiling.
    assert!(p.right.y.abs() < 1e-5 && p.up.y.abs() < 1e-5);
    let mut without = room(false);
    let bare = RaytraceScene::build(&mut without, &RaytraceSettings::default());
    assert_eq!(rt.tris.len(), bare.tris.len());
    assert!(rt.emissive.is_empty());
}

#[test]
fn the_density_through_portals_adds_up_to_one() {
    let mut world = World::default();
    world.portals = vec![
        RtPortal {
            position: Vector3::new(0.0, 1.0, 0.0),
            right: Vector3::new(1.0, 0.0, 0.0),
            up: Vector3::new(0.0, 0.0, 1.0),
        },
        RtPortal {
            position: Vector3::new(1.5, 0.5, 0.0),
            right: Vector3::new(0.0, 0.7, 0.0),
            up: Vector3::new(0.0, 0.0, 0.6),
        },
    ];
    let (point, normal) = (Vector3::new(0.1, 0.0, -0.2), Vector3::new(0.0, 1.0, 0.0));
    let mut rng = Rng::new(7, 11);
    let n = 400_000;
    let mut sum = 0.0f64;
    for _ in 0..n {
        let (u1, u2) = rng.next_2d();
        let d = uniform_sphere(u1, u2);
        sum += f64::from(world.direction_pdf_at(point, normal, d));
    }
    let whole = sum / f64::from(n) * 4.0 * std::f64::consts::PI;
    assert!((whole - 1.0).abs() < 0.02, "{whole}");
    // And what is drawn has the density it says, half of it at a portal.
    let mut through = 0;
    for _ in 0..2000 {
        let (u1, u2) = rng.next_2d();
        let (d, pdf) = world
            .sample_direction_at(point, normal, rng.next_f32(), u1, u2)
            .unwrap();
        assert!((pdf - world.direction_pdf_at(point, normal, d)).abs() <= pdf * 1e-5);
        if world.direction_pdf_at(point, normal, d) > world.direction_pdf(normal, d) * 0.5 + 1e-6 {
            through += 1;
        }
    }
    assert!(through > 900, "{through}");
}

#[test]
fn a_portal_clears_the_noise_and_keeps_the_light() {
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let noise = |a: &[f32], b: &[f32]| {
        a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>() / a.len() as f32
    };
    let (mut plain, mut aimed) = (room(false), room(true));
    let (a1, a2) = (traced(&mut plain, 1), traced(&mut plain, 2));
    let (b1, b2) = (traced(&mut aimed, 1), traced(&mut aimed, 2));
    let (light_plain, light_aimed) = (0.5 * (mean(&a1) + mean(&a2)), 0.5 * (mean(&b1) + mean(&b2)));
    assert!(light_aimed > 0.01);
    assert!(
        (light_plain - light_aimed).abs() < 0.12 * light_aimed,
        "{light_plain} against {light_aimed}"
    );
    let (rough, smooth) = (noise(&a1, &a2), noise(&b1, &b2));
    assert!(smooth < 0.6 * rough, "{smooth} against {rough}");
}

#[test]
fn a_sky_dome_is_traced_as_the_sky_it_draws() {
    let sky = SkyMaterial {
        sun_position: Vector3::new(0.3, 0.5, -0.4),
        ..Default::default()
    };
    let mut scene = Scene::new();
    scene.add(Object3D::mesh(Mesh::new(
        crate::geometries::BoxGeometry::new(1000.0, 1000.0, 1000.0),
        sky.into(),
    )));
    let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
    // The dome is no surface, and what rays that leave see.
    assert!(rt.tris.is_empty());
    assert!(rt.world.has_environment());
    assert_eq!(rt.world.mode, BackgroundMode::Environment);
    assert!(rt
        .report
        .approximated
        .iter()
        .any(|n| n.contains("SkyMaterial")));
    for d in [
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(-0.6, 0.3, 0.2),
        Vector3::new(0.1, 0.2, 0.9),
        Vector3::new(0.9, 0.1, 0.3),
        Vector3::new(-0.2, 0.05, -0.9),
    ] {
        let d = d.normalize();
        let (traced, drawn) = (rt.world.lighting_radiance(d), sky_radiance(&sky, d));
        assert!(
            traced.distance_to(drawn) < 0.03 * drawn.length() + 1e-3,
            "{traced:?} against {drawn:?} towards {d:?}"
        );
    }
    // Blue overhead, and nowhere as bright as at the sun.
    let up = sky_radiance(&sky, Vector3::new(0.0, 1.0, 0.0));
    assert!(up.z > up.x);
    let sun = sky_radiance(&sky, sky.sun_position);
    assert!(sun.x > 50.0 * up.x);
    // The sun gives the same light whatever the cube's size: its texels
    // hold means.
    let light = |size: u32| {
        let cube = sky_environment(&sky, size);
        let faces = cube.faces_f32.as_ref().unwrap();
        let mut sum = 0.0f64;
        for (f, face) in faces.iter().enumerate() {
            for (i, p) in face.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (i as u32 % size, i as u32 / size);
                let (u, v) = (
                    (x as f32 + 0.5) / size as f32,
                    (y as f32 + 0.5) / size as f32,
                );
                let d = crate::extras::sky::cube_direction(f, u, v);
                // A texel's share of the sphere.
                let (s, t) = (2.0 * u - 1.0, 2.0 * v - 1.0);
                let angle = 4.0 / (size * size) as f32 / (1.0 + s * s + t * t).powf(1.5);
                sum += f64::from(p[0] * angle * d.dot(sky.sun_position.normalize()).max(0.0));
            }
        }
        sum
    };
    let (small, large) = (light(48), light(192));
    assert!(
        (small - large).abs() < 0.08 * large,
        "{small} against {large}"
    );
    // With an environment of its own, a scene keeps it.
    scene.environment = Some(std::sync::Arc::new(sky_environment(&sky, 8)));
    let own = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
    assert!(!own.tris.is_empty());
}
