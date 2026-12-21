//! Light groups and ID mattes (`RaytraceSettings::light_groups`, `mattes`).
//!
//! A key light and a rim light, each named, light two balls on a floor; one
//! ball is named for a matte, the other sits under a named group object.
//!
//! - With every light in a group and a black sky, the groups add up to the
//!   beauty pass; each group alone is what the scene with only that light
//!   gives (same seed, same paths).
//! - A matte is 1 inside its object's silhouette, 0 outside, and fractional
//!   only along the edge; a matte named for a parent covers its children.
//!
//! CPU and GPU backends both.

use threers::lights::{Light, PointLight};
use threers::prelude::*;
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};

const N: u32 = 64;

fn scene(key: bool, rim: bool) -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let add_light = |name: &str, at: Vector3, power: f32, on: bool, s: &mut Scene| {
        let mut o = Object3D::light(Light::Point(PointLight::new(
            Color::WHITE,
            if on { power } else { 0.0 },
        )));
        o.name = name.into();
        o.position = at;
        s.add(o);
    };
    add_light("key", Vector3::new(3.0, 4.0, 3.0), 60.0, key, &mut s);
    add_light("rim", Vector3::new(-3.0, 2.5, -3.0), 40.0, rim, &mut s);
    let m = |c: u32| -> Material {
        StandardMaterial::new(Color::from_hex(c))
            .with_roughness(0.7)
            .with_metalness(0.0)
            .into()
    };
    let mut a = Object3D::mesh(Mesh::new(SphereGeometry::new(0.7, 48, 24), m(0xc04030)));
    a.name = "ball".into();
    a.position = Vector3::new(-0.9, 0.7, 0.0);
    s.add(a);
    // A group named "props", with an unnamed ball under it.
    let mut group = Object3D::group();
    group.name = "props".into();
    let gid = s.add(group);
    let mut b = Object3D::mesh(Mesh::new(SphereGeometry::new(0.5, 48, 24), m(0x3060c0)));
    b.position = Vector3::new(1.0, 0.5, 0.3);
    let bid = s.add(b);
    s.arena.add_child(gid, bid);
    let mut floor = Object3D::mesh(Mesh::new(PlaneGeometry::new(20.0, 20.0), m(0x909090)));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 2.5, 5.0);
    c.look_at(Vector3::new(0.0, 0.5, 0.0));
    c
}

fn settings() -> RaytraceSettings {
    RaytraceSettings {
        samples_per_pixel: 32,
        max_bounces: 4,
        background: BackgroundMode::Color,
        adaptive_threshold: 0.0,
        denoise: false,
        light_groups: vec!["key".into(), "rim".into()],
        mattes: vec!["ball".into(), "props".into()],
        ..Default::default()
    }
}

fn check(r: &mut RaytraceRenderer, backend: &str) {
    r.set_settings(settings());
    r.render(&mut scene(true, true), &camera()).unwrap();
    let beauty = r.resolve_hdr();
    let key = r.resolve_light_group(0).unwrap();
    let rim = r.resolve_light_group(1).unwrap();
    assert!(r.resolve_light_group(2).is_none());
    let mut worst = 0.0f32;
    for i in (0..beauty.len()).filter(|i| i % 4 != 3) {
        worst = worst.max((key[i] + rim[i] - beauty[i]).abs() / beauty[i].abs().max(1e-2));
    }
    eprintln!("{backend}: groups sum to the beauty within {worst:.2e}");
    assert!(
        worst < 1e-3,
        "{backend}: key + rim = beauty only within {worst}"
    );

    // The key alone, rendered on its own with the same seed: the same paths,
    // so the same light, to float rounding. Path for path only when the
    // choice of light does not depend on how bright each is: the light tree
    // never picks the rim at zero, so with it the two agree only on average
    // (as the converged test below checks).
    r.set_settings(RaytraceSettings {
        light_tree: false,
        ..settings()
    });
    r.render(&mut scene(true, true), &camera()).unwrap();
    let key = r.resolve_light_group(0).unwrap();
    r.render(&mut scene(true, false), &camera()).unwrap();
    let alone = r.resolve_hdr();
    let mut off = 0.0f32;
    for i in (0..alone.len()).filter(|i| i % 4 != 3) {
        off = off.max((alone[i] - key[i]).abs() / alone[i].abs().max(1e-2));
    }
    eprintln!("{backend}: the key group against the key alone: {off:.2e}");
    assert!(
        off < 1e-3,
        "{backend}: the key group is not the key light's ({off})"
    );

    r.render(&mut scene(true, true), &camera()).unwrap();
    for (k, (what, centre, radius)) in [
        ("ball", Vector3::new(-0.9, 0.7, 0.0), 0.7f32),
        ("props", Vector3::new(1.0, 0.5, 0.3), 0.5),
    ]
    .into_iter()
    .enumerate()
    {
        let matte = r.resolve_matte(k).unwrap();
        let cam = camera();
        let (mut inside, mut outside, mut edge) = (Vec::new(), Vec::new(), 0usize);
        for y in 0..N {
            for x in 0..N {
                let ndc = Vector3::new(
                    (x as f32 + 0.5) / N as f32 * 2.0 - 1.0,
                    1.0 - (y as f32 + 0.5) / N as f32 * 2.0,
                    0.5,
                );
                let dir = (ndc.unproject(&cam.view_matrix(), &cam.projection_matrix())
                    - cam.position)
                    .normalize();
                let to = centre - cam.position;
                let miss = (to - dir * to.dot(dir)).length() - radius;
                let m = matte[(y * N + x) as usize];
                // A pixel is about 0.06 across at this distance.
                if miss < -0.08 {
                    inside.push(m);
                } else if miss > 0.08 {
                    outside.push(m);
                } else if m > 0.02 && m < 0.98 {
                    edge += 1;
                }
            }
        }
        let min_in = inside.iter().cloned().fold(1.0f32, f32::min);
        let max_out = outside.iter().cloned().fold(0.0f32, f32::max);
        eprintln!("{backend}: matte {what}: {} px inside ≥ {min_in}, outside ≤ {max_out}, {edge} fractional at the edge", inside.len());
        assert!(inside.len() > 30, "{backend}: {what} barely in view");
        assert!(
            min_in > 0.99,
            "{backend}: matte {what} not solid inside ({min_in})"
        );
        assert!(
            max_out < 0.01,
            "{backend}: matte {what} spills outside ({max_out})"
        );
        assert!(
            edge > 5,
            "{backend}: matte {what} has a hard edge — not antialiased"
        );
    }
}

#[test]
fn light_groups_split_the_light_and_mattes_cut_out_objects() {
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

/// Denoised light groups (`resolve_light_groups_denoised`): each group,
/// filtered, is nearer the converged light of its own than the raw group is,
/// by about as much as the frame is nearer its own;
/// and with every light in a group they add up to the denoised frame.
fn denoised_groups(
    r: &mut RaytraceRenderer,
    make_reference: &mut dyn FnMut() -> RaytraceRenderer,
    backend: &str,
) {
    // The rim light in no group: the groups then do not cover the frame,
    // and the rest is filtered and reconciled beside them.
    r.set_settings(RaytraceSettings {
        samples_per_pixel: 8,
        denoise: true,
        light_groups: vec!["key".into()],
        ..settings()
    });
    r.render(&mut scene(true, true), &camera()).unwrap();
    let raw = r.resolve_light_groups_denoised(false).unwrap().remove(0);
    let filtered = r.resolve_light_groups_denoised(true).unwrap().remove(0);
    let mut reference = make_reference();
    reference.set_settings(RaytraceSettings {
        samples_per_pixel: 512,
        ..settings()
    });
    let truth = reference.render_to_hdr(&mut scene(true, false), &camera());
    let rmse = |h: &[f32]| {
        let e: f64 = h
            .iter()
            .zip(&truth)
            .enumerate()
            .filter(|(i, _)| i % 4 != 3)
            .map(|(_, (a, b))| ((a - b) as f64).powi(2))
            .sum();
        (e / (h.len() as f64 * 0.75)).sqrt()
    };
    let (before, after) = (rmse(&raw), rmse(&filtered));
    // What the denoiser does for the whole frame here is the measure: a group
    // should gain about as much (an 8-sample 64² frame gains about a fifth).
    let frame_gain = {
        let mut full = make_reference();
        full.set_settings(RaytraceSettings {
            samples_per_pixel: 512,
            ..settings()
        });
        let all = full.render_to_hdr(&mut scene(true, true), &camera());
        let rm = |h: &[f32]| {
            let e: f64 = h
                .iter()
                .zip(&all)
                .enumerate()
                .filter(|(i, _)| i % 4 != 3)
                .map(|(_, (a, b))| ((a - b) as f64).powi(2))
                .sum();
            (e / (h.len() as f64 * 0.75)).sqrt()
        };
        rm(&r.resolve_hdr_denoised(true)) / rm(&r.resolve_hdr_denoised(false))
    };
    eprintln!(
        "{backend}: key group against the key alone converged: rmse {before:.4} raw, {after:.4} denoised (×{:.2}; the frame ×{frame_gain:.2})",
        after / before
    );
    assert!(
        after / before < 0.9 && after / before < frame_gain + 0.1,
        "{backend}: denoising the group gained less than the frame ({before:.4} -> {after:.4}, frame ×{frame_gain:.2})"
    );

    // Both lights in groups: the denoised groups are the denoised frame.
    r.set_settings(RaytraceSettings {
        samples_per_pixel: 8,
        denoise: true,
        ..settings()
    });
    r.render(&mut scene(true, true), &camera()).unwrap();
    let groups = r.resolve_light_groups_denoised(true).unwrap();
    let frame = r.resolve_hdr_denoised(true);
    let worst = (0..frame.len())
        .filter(|i| i % 4 != 3)
        .map(|i| (groups[0][i] + groups[1][i] - frame[i]).abs() / frame[i].abs().max(1.0))
        .fold(0.0f32, f32::max);
    eprintln!("{backend}: denoised groups sum to the denoised frame within {worst:.1e}");
    assert!(
        worst < 1e-4,
        "{backend}: the denoised groups miss the frame by {worst}"
    );
}

#[test]
fn denoised_light_groups_are_nearer_and_add_up() {
    let mut cpu = RaytraceRenderer::new(N, N);
    denoised_groups(&mut cpu, &mut || RaytraceRenderer::new(N, N), "cpu");
    if let Ok(backend) = threers::raytrace::gpu::GpuBackend::headless() {
        let mut gpu = RaytraceRenderer::with_backend(N, N, Box::new(backend));
        denoised_groups(
            &mut gpu,
            &mut || {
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
