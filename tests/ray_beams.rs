//! Rays traced in beams (`RaytraceScene::intersect_beam`,
//! `RaytraceSettings::camera_beams`) give the answer rays traced one by one
//! do — the same triangle at the same distance, to the bit — so a render with
//! beams is the same film as one without.

use threers::lights::{DirectionalLight, Light, PointLight};
use threers::prelude::*;
use threers::raytrace::{
    CpuBackend, Film, RayBeam, RaytraceBackend, RaytraceScene, RaytraceSettings, RenderRect,
    RtCamera, RtHit, BEAM_WIDTH,
};

/// Spheres and a floor in the world, a field of instanced boxes among them,
/// and a second floor in the first one's plane, so that many rays have two
/// surfaces at one distance.
fn scene(instanced: bool) -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x203040);
    let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
    sun.direction = Vector3::new(-0.4, -1.0, -0.3).normalize();
    s.add(Object3D::light(Light::Directional(sun)));
    let mut lamp = Object3D::light(Light::Point(PointLight::new(Color::WHITE, 8.0)));
    lamp.position = Vector3::new(1.0, 3.0, 2.0);
    s.add(lamp);
    let paint = |hex, rough| -> Material {
        StandardMaterial::new(Color::from_hex(hex))
            .with_roughness(rough)
            .with_metalness(0.0)
            .into()
    };
    for (hex, size) in [(0x808080, 12.0), (0xa08060, 5.0)] {
        let mut floor = Object3D::mesh(Mesh::new(
            PlaneGeometry::with_segments(size, size, 6, 6),
            paint(hex, 0.9),
        ));
        floor.quaternion =
            Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2);
        s.add(floor);
    }
    for i in 0..5 {
        let mut ball = Object3D::mesh(Mesh::new(
            SphereGeometry::new(0.5, 24, 16),
            paint(0xb04030, 0.1 + 0.2 * i as f32),
        ));
        ball.position = Vector3::new(i as f32 * 1.1 - 2.2, 0.5, 0.0);
        s.add(ball);
    }
    if instanced {
        let mut im = InstancedMesh::new(BoxGeometry::new(0.4, 0.4, 0.4), paint(0x3060b0, 0.5), 36);
        for k in 0..36 {
            im.set_matrix_at(
                k,
                Matrix4::compose(
                    Vector3::new((k % 6) as f32 - 2.5, 0.3, (k / 6) as f32 - 4.0),
                    Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), k as f32 * 0.4),
                    Vector3::new(1.0, 0.5 + 0.1 * (k % 7) as f32, 1.0),
                ),
            );
        }
        s.add(Object3D::instanced_mesh(im));
    }
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(50.0, 1.5, 0.1, 100.0);
    c.position = Vector3::new(1.0, 2.5, 7.0);
    c.target = Vector3::new(0.0, 0.4, 0.0);
    c
}

fn bits(h: Option<RtHit>) -> Option<(u32, u32, u32, u32, u32)> {
    h.map(|h| {
        (
            h.triangle,
            h.instance,
            h.t.to_bits(),
            h.u.to_bits(),
            h.v.to_bits(),
        )
    })
}

/// Every ray's hit in a beam is its hit alone. Returns how many hit.
fn check(rt: &RaytraceScene, rays: &[(Vector3, Vector3)], t_min: f32, t_max: f32) -> usize {
    let together = rt.intersect_rays(rays, t_min, t_max);
    assert_eq!(together.len(), rays.len());
    for (i, (&(o, d), &hit)) in rays.iter().zip(&together).enumerate() {
        let alone = rt.intersect(o, d, t_min, t_max);
        assert_eq!(bits(hit), bits(alone), "ray {i}: {o:?} -> {d:?}");
    }
    together.iter().flatten().count()
}

fn random(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed >> 8) as f32 / (1u32 << 24) as f32
}

#[test]
fn camera_rays_hit_what_they_hit_alone() {
    for instanced in [false, true] {
        let settings = RaytraceSettings::default();
        let rt = RaytraceScene::build(&mut scene(instanced), &settings);
        assert_eq!(rt.instances.is_empty(), !instanced);
        let cam = RtCamera::new(&camera(), &settings);
        let (w, h) = (240, 160);
        let rays: Vec<_> = (0..w * h)
            .map(|i| cam.pixel_ray(i % w, i / w, w, h, (0.5, 0.5), (0.5, 0.5), 0.0))
            .collect();
        let hits = check(&rt, &rays, 1e-4, f32::INFINITY);
        assert!(hits > rays.len() / 3 && hits < rays.len(), "{hits} hits");
        assert!(check(&rt, &rays, 5.0, 8.0) < hits);
    }
}

#[test]
fn unrelated_rays_hit_what_they_hit_alone() {
    let rt = RaytraceScene::build(&mut scene(true), &RaytraceSettings::default());
    let mut seed = 7;
    let mut point = |s: f32| {
        Vector3::new(
            (random(&mut seed) - 0.5) * s,
            random(&mut seed) * s * 0.5,
            (random(&mut seed) - 0.5) * s,
        )
    };
    let rays: Vec<_> = (0..20_000)
        .map(|_| {
            let (o, to) = (point(12.0), point(5.0));
            (o, (to - o).normalize())
        })
        .collect();
    assert!(check(&rt, &rays, 1e-4, f32::INFINITY) > 1000);
}

/// Straight down onto corners and edges triangles share, where which one is
/// hit hangs on the order they are tested in, and along the axes, where the
/// box test divides by zero.
#[test]
fn ties_go_to_the_triangle_a_lone_ray_picks() {
    let rt = RaytraceScene::build(&mut scene(true), &RaytraceSettings::default());
    let down = Vector3::new(0.0, -1.0, 0.0);
    let mut rays = Vec::new();
    for i in 0..=48 {
        for j in 0..=48 {
            let at = |k: i32| k as f32 * 0.25 - 6.0;
            rays.push((Vector3::new(at(i), 4.0, at(j)), down));
        }
    }
    assert!(check(&rt, &rays, 1e-4, f32::INFINITY) > 1000);
    let axes = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, -1.0),
        Vector3::new(-1.0, 0.0, 0.0),
    ];
    let rays: Vec<_> = (0..300)
        .map(|i| {
            let d = axes[i / 100];
            (
                d * -9.0 + Vector3::new(0.0, (i % 100) as f32 * 0.01, 0.0),
                d,
            )
        })
        .collect();
    assert!(check(&rt, &rays, 1e-4, f32::INFINITY) > 50);
}

#[test]
fn a_beam_may_be_part_full_and_a_scene_empty() {
    let rt = RaytraceScene::build(&mut scene(false), &RaytraceSettings::default());
    let (o, d) = (Vector3::new(0.1, 5.0, 0.2), Vector3::new(0.0, -1.0, 0.0));
    let mut beam = RayBeam::new();
    assert!(beam.is_empty());
    assert_eq!(rt.intersect_beam(&beam, 0.0, 1e9), [None; BEAM_WIDTH]);
    for n in 1..=BEAM_WIDTH {
        assert!(beam.push(o, d));
        assert_eq!(beam.len(), n);
        let hits = rt.intersect_beam(&beam, 0.0, 1e9);
        assert_eq!(hits.iter().flatten().count(), n);
        assert!(hits[..n].iter().all(Option::is_some));
    }
    assert!(!beam.push(o, d), "a full beam takes no more");
    assert_eq!(beam.ray(BEAM_WIDTH - 1), (o, d));

    let empty = RaytraceScene::build(&mut Scene::new(), &RaytraceSettings::default());
    assert_eq!(empty.intersect_beam(&beam, 0.0, 1e9), [None; BEAM_WIDTH]);
}

/// The films are equal pixel for pixel, with every sampling loop the CPU
/// backend has, extra passes, a lens, and a region whose width is no multiple
/// of a beam's.
#[test]
fn a_render_with_beams_is_the_same_film() {
    let base = RaytraceSettings {
        max_bounces: 3,
        ..RaytraceSettings::default().with_samples(12)
    };
    assert!(base.camera_beams, "beams are the default here");
    let cases = [
        ("no adaptive sampling", base.clone().with_adaptive(0.0)),
        (
            "adaptive",
            base.clone()
                .with_adaptive(0.2)
                .with_adaptive_min_samples(4)
                .with_sample_redistribution(false),
        ),
        (
            "redistributed",
            base.clone().with_adaptive(0.2).with_adaptive_min_samples(4),
        ),
        (
            "extra passes and a lens",
            RaytraceSettings {
                light_aovs: true,
                cryptomatte: true,
                ..base.clone().with_depth_of_field(0.1, 6.0)
            },
        ),
    ];
    let (w, h) = (45, 30);
    for (name, settings) in cases {
        let rt = RaytraceScene::build(&mut scene(true), &settings);
        let cam = RtCamera::new(&camera(), &settings);
        let render = |beams: bool| {
            let settings = RaytraceSettings {
                camera_beams: beams,
                ..settings.clone()
            };
            let mut film = Film::new(w, h);
            film.set_extras(settings.extra_layout());
            let mut cpu = CpuBackend::new();
            cpu.render(&rt, &cam, &settings, &mut film, 0, 8).unwrap();
            let rect = RenderRect {
                x: 7,
                y: 5,
                width: 21,
                height: 13,
            };
            cpu.render_rect(&rt, &cam, &settings, &mut film, 8, 4, rect)
                .unwrap();
            film
        };
        let (mut with, mut without) = (render(true), render(false));
        assert!(with.pixels() == without.pixels(), "{name}: films differ");
        assert!(
            with.pixels_and_extra_mut().1 == without.pixels_and_extra_mut().1,
            "{name}: extra passes differ"
        );
        let counts: Vec<u32> = with.pixels().iter().map(|p| p.samples).collect();
        assert!(counts.iter().any(|&n| n != counts[0]), "{name}");
    }
}

/// How long the two take, in this process's CPU time (this machine is rarely
/// idle): `cargo test --release --test ray_beams -- --ignored --nocapture`.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "a measurement"]
fn beam_timing() {
    unsafe extern "C" {
        fn clock_gettime_nsec_np(clock: i32) -> u64;
    }
    // CLOCK_PROCESS_CPUTIME_ID
    let cpu_ms = || unsafe { clock_gettime_nsec_np(12) } as f64 / 1e6;
    let settings = RaytraceSettings::default().with_adaptive(0.0);
    let cam = RtCamera::new(&camera(), &settings);
    let (w, h) = (480, 320);
    let mut dense = scene(false);
    dense.add(Object3D::mesh(Mesh::new(
        TorusKnotGeometry::new(1.2, 0.35, 1200, 100, 2, 3),
        StandardMaterial::new(Color::WHITE).into(),
    )));
    for (name, mut s) in [
        ("flat", scene(false)),
        ("instanced", scene(true)),
        ("240k-triangle knot", dense),
    ] {
        let rt = RaytraceScene::build(&mut s, &settings);
        let quartiles = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            let n = v.len();
            format!("{:.2} / {:.2} / {:.2} ms", v[n / 4], v[n / 2], v[3 * n / 4])
        };
        let rays: Vec<_> = (0..w * h)
            .map(|i| cam.pixel_ray(i % w, i / w, w, h, (0.5, 0.5), (0.5, 0.5), 0.0))
            .collect();
        let (mut one, mut eight) = (vec![], vec![]);
        for _ in 0..25 {
            let t = cpu_ms();
            let a: Vec<_> = rays
                .iter()
                .map(|&(o, d)| rt.intersect(o, d, 1e-4, f32::INFINITY))
                .collect();
            let u = cpu_ms();
            let b = rt.intersect_rays(&rays, 1e-4, f32::INFINITY);
            eight.push(cpu_ms() - u);
            one.push(u - t);
            assert_eq!(a.len(), b.len());
        }
        println!(
            "{name}: rays alone {}, beams {}",
            quartiles(one),
            quartiles(eight)
        );
        for bounces in [0, 6] {
            let mut times = [vec![], vec![]];
            for _ in 0..9 {
                for (beams, out) in [false, true].into_iter().zip(&mut times) {
                    let settings = RaytraceSettings {
                        camera_beams: beams,
                        max_bounces: bounces,
                        ..settings.clone()
                    };
                    let mut film = Film::new(w, h);
                    let t = cpu_ms();
                    CpuBackend::new()
                        .render(&rt, &cam, &settings, &mut film, 0, 2)
                        .unwrap();
                    out.push(cpu_ms() - t);
                }
            }
            let [off, on] = times;
            println!(
                "  render, {bounces} bounces: off {}, on {}",
                quartiles(off),
                quartiles(on)
            );
        }
    }
}
