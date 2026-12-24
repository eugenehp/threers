//! Gaussian splats on the native Metal renderer, which translates the splat
//! shader to MSL itself: drawn against the wgpu backend, splat for splat. A
//! shader Metal could not translate would come out as the material's flat
//! fallback colour, nothing like the Gaussians.
//!
//! Skips without a Metal device or a wgpu adapter.

#![cfg(metal_backend)]

use threers::math::Matrix4;
use threers::metal::MetalHeadlessRenderer;
use threers::prelude::*;
use threers::splats::{splat_group, splat_object, GaussianSplats, SplatOptions};

const N: u32 = 128;

/// A small cloud of overlapping splats of every shape, at SH degree 2, its
/// colours up to `bright` (past 1: brighter than white, which the
/// premultiplied blend keeps).
fn splats(bright: f32) -> GaussianSplats {
    let mut s = GaussianSplats {
        sh_degree: 2,
        ..Default::default()
    };
    let mut seed = 7u32;
    let mut rnd = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1 << 24) as f32
    };
    for _ in 0..300 {
        let p = Vector3::new(rnd() * 2.0 - 1.0, rnd() * 2.0 - 1.0, rnd() * 2.0 - 1.0);
        let scale = [
            0.02 + rnd() * 0.15,
            0.02 + rnd() * 0.15,
            0.02 + rnd() * 0.05,
        ];
        let q = [rnd() - 0.5, rnd() - 0.5, rnd() - 0.5, rnd() - 0.5];
        s.push(
            p,
            scale,
            q,
            0.3 + rnd() * 0.7,
            [rnd() * bright, rnd() * bright, rnd() * bright],
        );
    }
    let n = s.sh.len();
    s.sh = (0..n).map(|k| ((k as f32) * 0.71).sin() * 0.15).collect();
    s
}

#[test]
fn metal_draws_the_splats_wgpu_draws() {
    compare(|scene| {
        let (mut object, sorter) = splat_object(&splats(1.0), &SplatOptions::default()).unwrap();
        // A turned, non-uniformly scaled object: the transform and the SH frame.
        object.set_rotation_from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 0.6);
        object.scale = Vector3::new(1.2, 0.8, 1.0);
        (scene.add(object), sorter)
    });
}

/// A group of two sets, one moved through the other by its part matrix,
/// with colours past white: the part matrices and the premultiplied blend
/// (Metal's encoded variant reads the framebuffer) as wgpu has them.
#[test]
fn metal_draws_a_bright_group_as_wgpu_does() {
    compare(|scene| {
        let (a, b) = (splats(1.4), splats(0.8));
        let (object, mut sorter) = splat_group(&[&a, &b], &SplatOptions::default()).unwrap();
        let mut m = Matrix4::translation(Vector3::new(0.4, -0.2, 0.3));
        m = m.multiply(&Matrix4::scale(Vector3::new(0.7, 0.7, 0.7)));
        sorter.set_part_matrix(1, &m);
        (scene.add(object), sorter)
    });
}

/// The depth twin on Metal: a transparent plane drawn after the splats is
/// hidden where they are solid, as on wgpu.
#[test]
fn metal_writes_splat_depth_as_wgpu_does() {
    compare(|scene| {
        let (object, sorter) = splat_object(&splats(1.0), &SplatOptions::default()).unwrap();
        let id = scene.add(object);
        scene.add_to(id, sorter.depth_object(0.5));
        let mut green = BasicMaterial::new(Color::new(0.0, 1.0, 0.0));
        green.transparent = true;
        green.opacity = 0.9;
        let mut plane = Object3D::mesh(Mesh::new(
            PlaneGeometry::new(6.0, 6.0),
            Material::Basic(green),
        ));
        plane.render_order = 2;
        scene.add(plane);
        (id, sorter)
    });
}

fn compare(build: impl Fn(&mut Scene) -> (threers::core::ObjectId, threers::splats::SplatSorter)) {
    let Ok(mut metal) = MetalHeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no Metal device");
        return;
    };
    let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no wgpu adapter");
        return;
    };
    let mut cam = PerspectiveCamera::new(50.0, 1.0, 0.1, 50.0);
    cam.position = Vector3::new(1.5, 1.0, 3.5);
    cam.look_at(Vector3::ZERO);
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let (id, mut sorter) = build(&mut scene);
    sorter.update(&mut scene, id, &cam);

    let m = metal.render_to_rgba(&mut scene, &cam).unwrap();
    let w = hr.render_to_rgba(&mut scene, &cam);
    let (mut lit, mut total_diff, mut worst) = (0u32, 0u64, 0u8);
    for (a, b) in m.as_chunks::<4>().0.iter().zip(w.as_chunks::<4>().0) {
        lit += (b[0] as u32 + b[1] as u32 + b[2] as u32 > 30) as u32;
        for ch in 0..3 {
            let d = a[ch].abs_diff(b[ch]);
            total_diff += d as u64;
            worst = worst.max(d);
        }
    }
    let mean = total_diff as f64 / (N * N * 3) as f64;
    eprintln!("lit {lit}, mean diff {mean:.3}, worst {worst}");
    assert!(lit > N * N / 20, "wgpu drew little: {lit} lit pixels");
    assert!(
        mean < 1.0 && worst <= 12,
        "Metal differs: mean {mean:.3}, worst {worst}"
    );
}
