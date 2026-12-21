//! Irradiance probes (`Scene::probe_volume`): bounced light in the raster
//! renderer.
//!
//! - The shader reads the volume exactly as `ProbeVolume::irradiance` does
//!   on the CPU: a tilted Lambert plane lit by nothing but a volume of
//!   random probes, some invalid, matches the CPU's value at every pixel.
//! - Baked by the path tracer, the probes bring a raster render of a room
//!   lit by one point light most of the way to the path tracer's — the walls'
//!   colours bleed onto the floor, as in the path tracer, where without them
//!   the raster renderer has only the direct light.
//!
//! Skipped when no GPU adapter is available.

use std::sync::Arc;
use threers::lights::{Light, PointLight};
use threers::math::Quaternion;
use threers::prelude::*;
use threers::probe_volume::ProbeVolume;
use threers::raytrace::{
    bake_probe_volume, BackgroundMode, ProbeUpdater, RaytraceRenderer, RaytraceSettings,
};
use threers::{HeadlessRenderer, OrthographicCamera, ToneMapping};

fn renderer(w: u32, h: u32) -> Option<HeadlessRenderer> {
    match HeadlessRenderer::builder()
        .size(w, h)
        .supersample(1)
        .build()
    {
        Ok(mut r) => {
            r.renderer().set_tone_mapping(ToneMapping::None, 1.0);
            Some(r)
        }
        Err(e) => {
            eprintln!("skipping: {e}");
            None
        }
    }
}

fn decode(b: u8) -> f32 {
    let c = b as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn encode(l: f32) -> f32 {
    let l = l.clamp(0.0, 1.0);
    255.0
        * if l <= 0.003_130_8 {
            l * 12.92
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        }
}

/// Plain xorshift, for reproducible random probes.
fn rng(mut s: u64) -> impl FnMut() -> f32 {
    move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 40) as f32 / (1u64 << 24) as f32
    }
}

#[test]
fn shader_reads_the_volume_as_the_cpu_does() {
    const N: u32 = 64;
    let Some(mut hr) = renderer(N, N) else { return };
    let n = Vector3::new(0.3, -0.4, 1.0).normalize();
    let mut vol = ProbeVolume::new(
        Vector3::new(-2.5, -2.5, -2.0),
        Vector3::new(2.5, 2.5, 2.0),
        [5, 4, 3],
    )
    .unwrap();
    let mut r = rng(0x5eed_1234_abcd);
    for (i, p) in vol.probes.iter_mut().enumerate() {
        for ch in &mut p.sh {
            *ch = [
                0.3 + 2.1 * r(),
                0.6 * r() - 0.3,
                0.6 * r() - 0.3,
                0.6 * r() - 0.3,
            ];
        }
        p.invalid = i % 17 == 5;
    }
    let mut scene = Scene::new();
    let mut plane = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(8.0, 8.0),
        Material::Lambert(LambertMaterial::new(Color::WHITE)),
    ));
    plane.quaternion = Quaternion::from_unit_vectors(Vector3::new(0.0, 0.0, 1.0), n);
    scene.add(plane);
    scene.probe_volume = Some(Arc::new(vol.clone()));
    let mut cam = OrthographicCamera::new(-2.0, 2.0, 2.0, -2.0, 0.1, 100.0);
    cam.position = Vector3::new(0.0, 0.0, 10.0);
    cam.look_at(Vector3::ZERO);
    let img = hr.render_to_rgba(&mut scene, &cam);

    let mut worst = 0.0f32;
    for py in 0..N {
        for px in 0..N {
            let x = -2.0 + (px as f32 + 0.5) / N as f32 * 4.0;
            let y = 2.0 - (py as f32 + 0.5) / N as f32 * 4.0;
            let p = Vector3::new(x, y, -(n.x * x + n.y * y) / n.z);
            let e = vol.irradiance(p, n).unwrap_or(Vector3::ZERO) * std::f32::consts::FRAC_1_PI;
            let i = ((py * N + px) * 4) as usize;
            for (c, want) in [e.x, e.y, e.z].into_iter().enumerate() {
                let d = (img[i + c] as f32 - encode(want)).abs();
                worst = worst.max(d);
                assert!(
                    d <= 2.0,
                    "pixel ({px}, {py}) channel {c}: {} where the CPU has {:.1}",
                    img[i + c],
                    encode(want)
                );
            }
        }
    }
    eprintln!("probe volume on the GPU: worst pixel {worst:.2} levels from the CPU's");

    // Taking the volume away takes its light away.
    scene.probe_volume = None;
    let dark = hr.render_to_rgba(&mut scene, &cam);
    assert!(
        dark.chunks(4).all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0),
        "light left after removing the volume"
    );
}

/// A 3 × 3 × 3 room open at the front: white floor, ceiling and back wall,
/// red left wall, green right, one point light under the ceiling.
fn room() -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let wall = |w: f32, h: f32, color: Color, pos: Vector3, normal: Vector3| {
        let mut o = Object3D::mesh(Mesh::new(
            PlaneGeometry::new(w, h),
            Material::Lambert(LambertMaterial::new(color)),
        ));
        o.quaternion = Quaternion::from_unit_vectors(Vector3::new(0.0, 0.0, 1.0), normal);
        o.position = pos;
        o
    };
    let white = Color::new(0.8, 0.8, 0.8);
    s.add(wall(
        3.0,
        3.0,
        white,
        Vector3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    ));
    s.add(wall(
        3.0,
        3.0,
        white,
        Vector3::new(0.0, 3.0, 0.0),
        Vector3::new(0.0, -1.0, 0.0),
    ));
    s.add(wall(
        3.0,
        3.0,
        white,
        Vector3::new(0.0, 1.5, -1.5),
        Vector3::new(0.0, 0.0, 1.0),
    ));
    s.add(wall(
        3.0,
        3.0,
        Color::new(0.8, 0.1, 0.1),
        Vector3::new(-1.5, 1.5, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    ));
    s.add(wall(
        3.0,
        3.0,
        Color::new(0.1, 0.8, 0.1),
        Vector3::new(1.5, 1.5, 0.0),
        Vector3::new(-1.0, 0.0, 0.0),
    ));
    let mut light = Object3D::light(Light::Point(PointLight::new(Color::WHITE, 6.0)));
    light.position = Vector3::new(0.0, 2.6, 0.0);
    s.add(light);
    s
}

fn settings(spp: u32) -> RaytraceSettings {
    RaytraceSettings {
        samples_per_pixel: spp,
        max_bounces: 8,
        background: BackgroundMode::Color,
        adaptive_threshold: 0.0,
        denoise: false,
        clamp_indirect: 0.0,
        ..Default::default()
    }
}

#[test]
fn baked_probes_bring_the_raster_render_to_the_path_tracer() {
    const N: u32 = 48;
    let Some(mut hr) = renderer(N, N) else { return };
    let mut cam = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(0.0, 1.5, 5.5);
    cam.look_at(Vector3::new(0.0, 1.4, 0.0));

    let mut scene = room();
    let mut pt = RaytraceRenderer::new(N, N);
    pt.set_settings(settings(1024));
    let truth = pt.render_to_hdr(&mut scene, &cam);

    let raster = |hr: &mut HeadlessRenderer, scene: &mut Scene| -> Vec<f32> {
        hr.render_to_rgba(scene, &cam)
            .chunks(4)
            .flat_map(|p| [decode(p[0]), decode(p[1]), decode(p[2])])
            .collect()
    };
    let direct_only = raster(&mut hr, &mut scene);

    let (lo, hi) = (Vector3::new(-1.4, 0.1, -1.4), Vector3::new(1.4, 2.9, 1.4));
    let layout = ProbeVolume::new(lo, hi, ProbeVolume::dims_for(lo, hi)).unwrap();
    let probes = layout.probes.len();
    let t = std::time::Instant::now();
    let baked = bake_probe_volume(&mut scene, layout, 512, &settings(1));
    eprintln!(
        "baked {probes} probes in {:.2} s",
        t.elapsed().as_secs_f32()
    );
    assert!(
        baked.probes.iter().all(|p| !p.invalid),
        "a probe inside the open room was called invalid"
    );
    scene.probe_volume = Some(Arc::new(baked));
    let with_probes = raster(&mut hr, &mut scene);

    let truth: Vec<f32> = truth
        .chunks(4)
        .flat_map(|p| [p[0].min(1.0), p[1].min(1.0), p[2].min(1.0)])
        .collect();
    let error = |img: &[f32]| {
        img.iter()
            .zip(&truth)
            .map(|(a, b)| (a - b).abs())
            .sum::<f32>()
            / img.len() as f32
    };
    let (before, after) = (error(&direct_only), error(&with_probes));
    // The floor's left and right thirds: red from the left wall, green from
    // the right, as red minus green.
    let tint = |img: &[f32], x0: u32, x1: u32| {
        let mut d = 0.0;
        for y in N * 3 / 4..N * 7 / 8 {
            for x in x0..x1 {
                let i = ((y * N + x) * 3) as usize;
                d += img[i] - img[i + 1];
            }
        }
        d / ((x1 - x0) * N / 8) as f32
    };
    let (l, r) = (N * 3 / 8..N / 2, N / 2..N * 5 / 8);
    let tints = |img: &[f32]| (tint(img, l.start, l.end), tint(img, r.start, r.end));
    eprintln!(
        "mean |raster − path traced|: {before:.4} direct only, {after:.4} with probes; floor tint (left, right) truth {:?}, direct {:?}, probes {:?}",
        tints(&truth),
        tints(&direct_only),
        tints(&with_probes)
    );
    assert!(
        after < 0.4 * before,
        "probes took the raster error only from {before} to {after}"
    );
    let (tl, tr) = tints(&truth);
    let (pl, pr) = tints(&with_probes);
    assert!(
        tl > 0.0 && tr < 0.0,
        "the path tracer's floor is not tinted by the walls: {tl} {tr}"
    );
    assert!(
        pl > 0.5 * tl && pr < 0.5 * tr,
        "probes bleed ({pl}, {pr}) where the path tracer has ({tl}, {tr})"
    );
}

/// The probes' mean irradiance over six directions, per channel.
fn mean_light(v: &ProbeVolume) -> [f32; 3] {
    let mut sum = Vector3::ZERO;
    let mut n = 0.0;
    for p in v.probes.iter().filter(|p| !p.invalid) {
        for (x, y, z) in [(1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)] {
            for s in [-1.0, 1.0] {
                sum = sum + p.irradiance(Vector3::new(x * s, y * s, z * s));
                n += 1.0;
            }
        }
    }
    [sum.x / n, sum.y / n, sum.z / n]
}

/// The largest channel's relative distance between two mean lights.
fn off_by(a: &ProbeVolume, b: &ProbeVolume) -> f32 {
    let (a, b) = (mean_light(a), mean_light(b));
    let scale = b.iter().fold(1e-6f32, |m, v| m.max(*v));
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs() / scale)
        .fold(0.0, f32::max)
}

/// Updated a few at a time, the probes settle on what a bake gives; when the
/// light changes colour they follow it, and when it goes out they go dark.
#[test]
fn live_probes_follow_the_light() {
    let mut scene = room();
    let layout = ProbeVolume::new(
        Vector3::new(-1.4, 0.1, -1.4),
        Vector3::new(1.4, 2.9, 1.4),
        [4, 4, 4],
    )
    .unwrap();
    let s = settings(1);
    let lamp = {
        let mut found = None;
        scene.arena.traverse(scene.root, &mut |id, o| {
            if matches!(o.kind, ObjectKind::Light(_)) {
                found = Some(id);
            }
        });
        found.unwrap()
    };
    let mut gi = ProbeUpdater::new(layout.clone());
    gi.probes_per_update = 20;
    gi.rays_per_probe = 64;

    // 64 probes, 20 at a time: the fourth update ends the first round.
    for _ in 0..4 {
        gi.update(&mut scene, &s);
    }
    let baked = bake_probe_volume(&mut scene, layout.clone(), 1024, &s);
    let first = off_by(gi.volume(), &baked);
    for _ in 0..60 {
        gi.update(&mut scene, &s);
    }
    let settled = off_by(gi.volume(), &baked);
    eprintln!("live probes: off by {first:.3} after a round, {settled:.3} once settled");
    assert!(first < 0.2, "a round in, off by {first}");
    assert!(settled < 0.05, "settled, off by {settled}");
    let in_scene = scene.probe_volume.as_deref().expect("update puts it there");
    assert_eq!(in_scene, gi.volume());

    let set = |scene: &mut Scene, color: Color, intensity: f32| {
        let ObjectKind::Light(Light::Point(p)) = &mut scene.get_mut(lamp).unwrap().kind else {
            unreachable!()
        };
        (p.color, p.intensity) = (color, intensity);
    };
    set(&mut scene, Color::new(0.1, 0.2, 1.0), 6.0);
    for _ in 0..26 {
        gi.update(&mut scene, &s);
    }
    let blue = bake_probe_volume(&mut scene, layout, 1024, &s);
    let followed = off_by(gi.volume(), &blue);
    eprintln!("live probes: off by {followed:.3} eight rounds after a change of colour");
    assert!(
        followed < 0.12,
        "eight rounds after the change, off by {followed}"
    );

    set(&mut scene, Color::WHITE, 0.0);
    for _ in 0..400 {
        gi.update(&mut scene, &s);
    }
    assert!(mean_light(gi.volume())[2] < 0.06 * mean_light(&blue)[2]);
}
