//! The light tree (`RaytraceSettings::light_tree`) on a scene of many
//! lights: a few hundred small point lights and emitting tiles over a glossy
//! floor, and a dim sun.
//!
//! - Unbiased: converged, it renders what the global choice renders. The
//!   glossy floor sends BSDF rays into the tiles, so the MIS weights — the
//!   tree's probability recomputed from the point the ray left — are in it.
//! - Better: at equal samples its error against the converged image is a
//!   fraction of the global choice's.
//!
//! CPU and GPU backends both.

use threers::lights::{DirectionalLight, Light, PointLight};
use threers::prelude::*;
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};

const W: u32 = 48;
const H: u32 = 32;

fn scene() -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(40.0, 40.0),
        StandardMaterial::new(Color::new(0.6, 0.6, 0.6))
            .with_roughness(0.35)
            .with_metalness(0.0)
            .into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    let mut state = 0x1234_5678u32;
    let mut r = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    };
    // Point lights over the floor, of varied colour and strength.
    for _ in 0..300 {
        let c = Color::new(0.3 + r(), 0.3 + r(), 0.3 + r());
        let p = PointLight::new(c, 0.05 + 0.4 * r());
        let mut o = Object3D::light(Light::Point(p));
        o.position = Vector3::new(r() * 30.0 - 15.0, 0.2 + r() * 1.5, -r() * 30.0 + 2.0);
        s.add(o);
    }
    // Emitting tiles facing down and sideways (the material emits from both
    // faces), so the floor's reflections of them are BSDF hits.
    for _ in 0..150 {
        let e = Color::new(1.0 + 3.0 * r(), 1.0 + 2.0 * r(), 0.5 + r());
        let mut m = BasicMaterial::new(e);
        m.color = e;
        let mut tile = Object3D::mesh(Mesh::new(PlaneGeometry::new(0.3, 0.3), Material::Basic(m)));
        tile.position = Vector3::new(r() * 30.0 - 15.0, 0.4 + r() * 2.0, -r() * 30.0 + 2.0);
        tile.rotate_x(r() * 3.0);
        tile.rotate_y(r() * 3.0);
        s.add(tile);
    }
    let mut sun = DirectionalLight::new(Color::new(0.6, 0.7, 1.0), 0.05);
    sun.direction = Vector3::new(0.3, -1.0, -0.2).normalize();
    s.add(Object3D::light(Light::Directional(sun)));
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(50.0, W as f32 / H as f32, 0.1, 100.0);
    c.position = Vector3::new(0.0, 3.0, 6.0);
    c.look_at(Vector3::new(0.0, 0.0, -6.0));
    c
}

fn render(make: &dyn Fn() -> RaytraceRenderer, tree: bool, spp: u32, seed: u64) -> Vec<f32> {
    let mut r = make();
    r.set_settings(RaytraceSettings {
        samples_per_pixel: spp,
        max_bounces: 3,
        background: BackgroundMode::Color,
        adaptive_threshold: 0.0,
        denoise: false,
        clamp_direct: 0.0,
        clamp_indirect: 0.0,
        light_tree: tree,
        seed,
        ..Default::default()
    });
    r.render_to_hdr(&mut scene(), &camera())
}

/// Mean over 8×8 blocks, so noise averages down and bias does not.
fn blocks(img: &[f32]) -> Vec<f32> {
    let mut out = Vec::new();
    for by in 0..H / 8 {
        for bx in 0..W / 8 {
            let mut s = 0.0;
            for y in by * 8..by * 8 + 8 {
                for x in bx * 8..bx * 8 + 8 {
                    let i = ((y * W + x) * 4) as usize;
                    s += img[i] + img[i + 1] + img[i + 2];
                }
            }
            out.push(s / 192.0);
        }
    }
    out
}

fn rmse(a: &[f32], b: &[f32]) -> f32 {
    let mut s = 0.0f64;
    let mut n = 0;
    for i in (0..a.len()).step_by(4) {
        for c in 0..3 {
            let d = (a[i + c] - b[i + c]) as f64;
            s += d * d;
            n += 1;
        }
    }
    (s / n as f64).sqrt() as f32
}

fn check(make: &dyn Fn() -> RaytraceRenderer, backend: &str) {
    // The worst block is noise, not bias: 3.2 % at 2048 samples, 2.3 % at
    // 8192, 1.2 % at 32768 — as 1/√n.
    let on = render(make, true, 2048, 1);
    let off = render(make, false, 2048, 2);
    let (bo, bf) = (blocks(&on), blocks(&off));
    let mut worst = 0.0f32;
    for (a, b) in bo.iter().zip(&bf) {
        worst = worst.max((a - b).abs() / a.max(*b).max(1e-3));
    }
    eprintln!(
        "{backend}: converged, tree vs global choice per 8×8 block: worst {:.2} %",
        worst * 100.0
    );
    assert!(
        worst < 0.05,
        "{backend}: the tree changes the image by {worst}"
    );

    let reference: Vec<f32> = on.iter().zip(&off).map(|(a, b)| 0.5 * (a + b)).collect();
    let (e_on, e_off) = (
        rmse(&render(make, true, 16, 3), &reference),
        rmse(&render(make, false, 16, 4), &reference),
    );
    eprintln!(
        "{backend}: at 16 spp, RMSE {e_on:.4} with the tree, {e_off:.4} without ({:.1}×)",
        e_off / e_on
    );
    assert!(
        e_on < 0.6 * e_off,
        "{backend}: the tree does not help ({e_on} vs {e_off})"
    );
}

#[test]
fn cpu_backend() {
    check(&|| RaytraceRenderer::new(W, H), "cpu");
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
                W,
                H,
                Box::new(threers::raytrace::gpu::GpuBackend::headless().unwrap()),
            )
        },
        "gpu",
    );
}

/// A city at night: five thousand point lights over 200 × 200 units. The
/// global choice sends nearly every shadow ray to a light too far away to
/// matter; the tree, to the few nearby. Measured 7.6× lower error at equal
/// samples — about 58× fewer samples for the same noise.
#[test]
fn city_of_lights() {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(400.0, 400.0),
        StandardMaterial::new(Color::new(0.6, 0.6, 0.6))
            .with_roughness(0.8)
            .into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    let mut state = 99u32;
    let mut r = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    };
    for _ in 0..5000 {
        let mut o = Object3D::light(Light::Point(PointLight::new(
            Color::new(1.0, 0.8, 0.6),
            0.5,
        )));
        o.position = Vector3::new(r() * 200.0 - 100.0, 0.5 + r() * 3.0, -r() * 200.0 + 5.0);
        s.add(o);
    }
    let mut cam = PerspectiveCamera::new(60.0, W as f32 / H as f32, 0.1, 500.0);
    cam.position = Vector3::new(0.0, 4.0, 6.0);
    cam.look_at(Vector3::new(0.0, 0.0, -10.0));
    let mut go = |tree: bool, spp: u32, seed: u64| {
        let mut rr = RaytraceRenderer::new(W, H);
        rr.set_settings(RaytraceSettings {
            samples_per_pixel: spp,
            max_bounces: 1,
            background: BackgroundMode::Color,
            adaptive_threshold: 0.0,
            denoise: false,
            clamp_direct: 0.0,
            clamp_indirect: 0.0,
            light_tree: tree,
            seed,
            ..Default::default()
        });
        rr.render_to_hdr(&mut s, &cam)
    };
    let reference = go(true, 4096, 1);
    let (tree, global) = (
        rmse(&go(true, 16, 2), &reference),
        rmse(&go(false, 16, 3), &reference),
    );
    eprintln!(
        "city: at 16 spp, RMSE {tree:.5} with the tree, {global:.5} without ({:.1}×)",
        global / tree
    );
    assert!(global > 4.0 * tree, "{tree} vs {global}");
}
