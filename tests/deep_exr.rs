//! Deep output (`RaytraceRenderer::render_deep`, `raytrace::deep`).
//!
//! - Flattened, a deep render is the flat render over a transparent
//!   background, for the same samples — the samples' alphas compose.
//! - Its edges are deep: pixels where a near box partly covers a far one
//!   hold two samples at the two depths.
//! - OpenEXR reads the file back sample for sample: `tests/deep_exr/read_deep.cpp`
//!   is compiled against the installed OpenEXR (skipped, saying so, when there
//!   is none).

use threers::lights::{DirectionalLight, Light};
use threers::prelude::*;
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};

const W: u32 = 40;
const H: u32 = 30;

fn scene() -> Scene {
    let mut s = Scene::new();
    let m = |c: u32| -> Material {
        StandardMaterial::new(Color::from_hex(c))
            .with_roughness(0.6)
            .into()
    };
    let mut near = Object3D::mesh(Mesh::new(BoxGeometry::new(1.0, 1.0, 1.0), m(0xd04020)));
    near.position = Vector3::new(-0.4, 0.0, 1.0);
    s.add(near);
    let mut far = Object3D::mesh(Mesh::new(BoxGeometry::new(2.0, 2.0, 0.5), m(0x3070d0)));
    far.position = Vector3::new(0.5, 0.2, -2.0);
    s.add(far);
    let mut sun = DirectionalLight::new(Color::WHITE, 3.0);
    sun.direction = Vector3::new(-0.3, -1.0, -0.6).normalize();
    s.add(Object3D::light(Light::Directional(sun)));
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(45.0, W as f32 / H as f32, 0.1, 100.0);
    c.position = Vector3::new(0.0, 0.5, 5.0);
    c.look_at(Vector3::ZERO);
    c
}

fn renderer() -> RaytraceRenderer {
    let mut r = RaytraceRenderer::new(W, H);
    r.set_settings(RaytraceSettings {
        samples_per_pixel: 16,
        max_bounces: 3,
        background: BackgroundMode::Transparent,
        adaptive_threshold: 0.0,
        sample_redistribution: false,
        denoise: false,
        ..Default::default()
    });
    r
}

#[test]
fn deep_flattens_to_the_flat_render_and_reads_back_in_openexr() {
    let flat = renderer().render_to_hdr(&mut scene(), &camera());
    let deep = renderer().render_deep(&mut scene(), &camera(), 16);
    let flattened = deep.flatten();
    let worst = flat
        .iter()
        .zip(&flattened)
        .map(|(a, b)| (a - b).abs() / a.abs().max(0.05))
        .fold(0.0f32, f32::max);
    let two = deep.pixels.iter().filter(|p| p.len() >= 2).count();
    eprintln!("flattened against flat: worst {worst:.2e}; {two} pixels with two or more samples, at most {}", deep.max_samples());
    assert!(worst < 1e-4, "{worst}");
    assert!(two >= 3, "no deep edges ({two})");
    // A two-sample pixel's samples are the two boxes, near then far.
    let p = deep.pixels.iter().find(|p| p.len() == 2).unwrap();
    assert!(p[0].z < 5.0 && p[1].z > 6.0, "{p:?}");

    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let exr = dir.join("deep.exr");
    std::fs::write(&exr, deep.encode_exr()).unwrap();
    let reader = dir.join("read_deep");
    let flags = |arg: &str| {
        std::process::Command::new("pkg-config")
            .args([arg, "OpenEXR"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .split_whitespace()
                    .map(String::from)
                    .collect::<Vec<_>>()
            })
    };
    let (Some(cflags), Some(libs)) = (flags("--cflags"), flags("--libs")) else {
        eprintln!("no OpenEXR (pkg-config): the read-back check is skipped");
        return;
    };
    let src = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/deep_exr/read_deep.cpp");
    let built = std::process::Command::new("c++")
        .arg("-std=c++17")
        .args(&cflags)
        .arg(src)
        .args(&libs)
        .arg("-o")
        .arg(&reader)
        .status()
        .unwrap();
    assert!(built.success(), "compiling the OpenEXR reader failed");
    let out = std::process::Command::new(&reader)
        .arg(&exr)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "OpenEXR refused the file: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    let mut lines = text.lines();
    assert_eq!(lines.next().unwrap(), format!("{W} {H}"));
    let mut samples = 0;
    for (i, line) in lines.enumerate() {
        let v: Vec<f32> = line
            .split_whitespace()
            .map(|x| x.parse().unwrap())
            .collect();
        let px = &deep.pixels[i];
        assert_eq!(v[0] as usize, px.len(), "pixel {i}: sample count");
        for (k, s) in px.iter().enumerate() {
            let got = &v[1 + k * 6..1 + k * 6 + 6];
            let want = [s.rgba[3], s.rgba[2], s.rgba[1], s.rgba[0], s.z, s.z_back];
            assert_eq!(got, want, "pixel {i} sample {k}");
            samples += 1;
        }
    }
    eprintln!(
        "OpenEXR {} read back all {samples} samples exactly",
        String::from_utf8_lossy(
            &std::process::Command::new("pkg-config")
                .args(["--modversion", "OpenEXR"])
                .output()
                .unwrap()
                .stdout
        )
        .trim()
    );
}
