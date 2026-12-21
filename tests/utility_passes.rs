//! Utility passes (`RaytraceSettings::utility_passes`): `Z`, `P`, `N` and
//! `albedo` of the first visible surface, written into the EXR beside the
//! beauty pass for a compositor.
//!
//! A tilted plane in front of the camera has all four known: its position is
//! where the pixel's ray meets the plane, its distance from the camera plane
//! is that point's along the view axis, its normal is the plane's, its albedo
//! its colour. Where the frame shows sky, `Z` is infinite. And they read back
//! from the EXR.
//!
//! CPU and GPU backends both.

use threers::loaders::ExrLoader;
use threers::prelude::*;
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};

const N: u32 = 48;

fn plane_normal() -> Vector3 {
    Vector3::new(0.3, 0.2, 1.0).normalize()
}

fn scene() -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    s.add_light(AmbientLight::new(Color::WHITE, 1.0));
    let mut o = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(3.0, 3.0),
        StandardMaterial::new(Color::new(0.8, 0.4, 0.2))
            .with_roughness(1.0)
            .with_metalness(0.0)
            .into(),
    ));
    // PlaneGeometry faces +Z: turn it to face along `plane_normal`.
    o.quaternion = Quaternion::from_unit_vectors(Vector3::new(0.0, 0.0, 1.0), plane_normal());
    o.position = Vector3::new(0.1, -0.1, -1.0);
    s.add(o);
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(60.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 0.0, 4.0);
    c.look_at(Vector3::new(0.0, 0.0, 0.0));
    c
}

fn check(r: &mut RaytraceRenderer, backend: &str) {
    r.set_settings(RaytraceSettings {
        samples_per_pixel: 4,
        background: BackgroundMode::Color,
        adaptive_threshold: 0.0,
        denoise: false,
        utility_passes: true,
        ..Default::default()
    });
    r.render(&mut scene(), &camera()).unwrap();
    let u = r.utility_passes().expect("rendered");
    let (n, centre) = (plane_normal(), Vector3::new(0.1, -0.1, -1.0));
    let (mut on_plane, mut sky) = (0, 0);
    for i in 0..(N * N) as usize {
        let p = Vector3::new(
            u.position[i * 3],
            u.position[i * 3 + 1],
            u.position[i * 3 + 2],
        );
        if !u.z[i].is_finite() {
            sky += 1;
            continue;
        }
        // Pixels along the plane's edge mix plane and sky: skip them.
        let local = p - centre;
        if local.length() > 1.3 {
            continue;
        }
        on_plane += 1;
        // The film keeps the mean distance over the pixel's jittered samples;
        // along its centre ray that lands a hair off a tilted plane.
        assert!(
            local.dot(n).abs() < 6e-3,
            "{backend}: P is {:.4} off the plane",
            local.dot(n)
        );
        // Z: distance from the camera plane, which is z = 4 looking down -z.
        assert!(
            (u.z[i] - (4.0 - p.z)).abs() < 1e-3,
            "{backend}: Z {} at depth {}",
            u.z[i],
            4.0 - p.z
        );
        let nn = Vector3::new(u.normal[i * 3], u.normal[i * 3 + 1], u.normal[i * 3 + 2]);
        assert!(nn.dot(n) > 0.999, "{backend}: N {nn:?}, the plane's {n:?}");
        let a = &u.albedo[i * 3..i * 3 + 3];
        assert!(
            (a[0] - 0.8).abs() < 0.02 && (a[1] - 0.4).abs() < 0.02 && (a[2] - 0.2).abs() < 0.02,
            "{backend}: albedo {a:?}"
        );
    }
    eprintln!("{backend}: {on_plane} pixels on the plane checked, {sky} of sky");
    assert!(on_plane > 250 && sky > 100);

    // The EXR carries them, P and N as full floats beside the beauty.
    let exr = r.encode_exr().unwrap();
    let layers = ExrLoader::layers(&exr).unwrap();
    for l in ["", "P", "N", "albedo"] {
        assert!(
            layers.iter().any(|x| x == l),
            "{backend}: no {l:?} layer in {layers:?}"
        );
    }
    let t = ExrLoader::parse_layer_hdr(&exr, "P").unwrap();
    let half = |k: usize| {
        threers::math::float::f16_to_f32(u16::from_le_bytes([t.data[k * 2], t.data[k * 2 + 1]]))
    };
    let mid = (N / 2 * N + N / 2) as usize;
    for c in 0..3 {
        let want = u.position[mid * 3 + c];
        assert!(
            (half(mid * 4 + c) - want).abs() < 2e-3 * want.abs().max(1.0),
            "{backend}: P read back wrong"
        );
    }
}

#[test]
fn utility_passes_hold_the_first_surface() {
    let mut cpu = RaytraceRenderer::new(N, N);
    check(&mut cpu, "cpu");
    if let Ok(backend) = threers::raytrace::gpu::GpuBackend::headless() {
        let mut gpu = RaytraceRenderer::with_backend(N, N, Box::new(backend));
        check(&mut gpu, "gpu");
    }
}
