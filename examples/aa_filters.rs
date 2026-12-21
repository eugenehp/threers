//! Box against Blackman-Harris for accumulated samples: noise, shimmer and
//! softness on thin wires panning across the frame.
//!
//! ```sh
//! cargo run --release --example aa_filters
//! ```
//!
//! For each filter, ten frames with the camera moved a quarter pixel each,
//! drawn with 8 and 16 samples, against the same frames drawn with 256
//! samples *of the same filter* — its own converged picture:
//! - `noise`: how far a frame is from converged, mean |frame − converged|.
//! - `shimmer`: how far the change from one frame to the next is from the
//!   converged change, mean |Δframe − Δconverged| — the flicker the eye sees.
//! - `softness`: the converged frame against the converged box, mean |a − b|:
//!   what the wider filter costs in sharpness.
//!
//! All in 8-bit steps of the red channel, at 128×128.
use threers::prelude::*;
use threers::PixelFilter;

const N: u32 = 128;
const FRAMES: usize = 10;

fn scene() -> Scene {
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    for i in 0..16 {
        let mut wire = Object3D::mesh(Mesh::new(
            BoxGeometry::new(0.012, 2.4, 0.012),
            Material::Basic(BasicMaterial::new(Color::WHITE)),
        ));
        wire.position = Vector3::new(-1.2 + i as f32 * 0.16, 0.0, 0.0);
        wire.rotate_z(0.15);
        scene.add(wire);
    }
    scene
}

fn frames(filter: PixelFilter, samples: u32) -> Vec<Vec<u8>> {
    let mut scene = scene();
    let mut hr = HeadlessRenderer::builder()
        .size(N, N)
        .pixel_filter(filter)
        .build()
        .unwrap();
    // A pixel is 2·3·tan(25°)/128 ≈ 0.0219 units across at the wires.
    let px = 2.0 * 3.0 * 25f32.to_radians().tan() / N as f32;
    (0..FRAMES)
        .map(|k| {
            let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 50.0);
            c.position = Vector3::new(k as f32 * 0.25 * px, 0.0, 3.0);
            c.look_at(Vector3::new(k as f32 * 0.25 * px, 0.0, 0.0));
            hr.render_accumulated(&mut scene, &c, samples);
            hr.read_rgba_resolved()
        })
        .collect()
}

fn mean_abs(a: &[u8], b: &[u8]) -> f64 {
    a.iter()
        .zip(b)
        .step_by(4)
        .map(|(x, y)| x.abs_diff(*y) as f64)
        .sum::<f64>()
        / (a.len() / 4) as f64
}

fn shimmer(f: &[Vec<u8>], r: &[Vec<u8>]) -> f64 {
    let mut sum = 0.0;
    for k in 1..f.len() {
        let mut s = 0.0;
        for i in (0..f[k].len()).step_by(4) {
            let df = f[k][i] as f64 - f[k - 1][i] as f64;
            let dr = r[k][i] as f64 - r[k - 1][i] as f64;
            s += (df - dr).abs();
        }
        sum += s / (f[k].len() / 4) as f64;
    }
    sum / (f.len() - 1) as f64
}

fn main() {
    let filters = [
        ("box", PixelFilter::Box),
        (
            "blackman-harris 1.5",
            PixelFilter::BlackmanHarris { width: 1.5 },
        ),
        (
            "blackman-harris 2.0",
            PixelFilter::BlackmanHarris { width: 2.0 },
        ),
    ];
    let converged: Vec<Vec<Vec<u8>>> = filters.iter().map(|(_, f)| frames(*f, 256)).collect();
    println!(
        "{:<22}{:>8}{:>10}{:>10}{:>10}",
        "filter", "samples", "noise", "shimmer", "softness"
    );
    for ((name, f), conv) in filters.iter().zip(&converged) {
        let soft = (0..FRAMES)
            .map(|k| mean_abs(&conv[k], &converged[0][k]))
            .sum::<f64>()
            / FRAMES as f64;
        for samples in [8, 16] {
            let fr = frames(*f, samples);
            let noise =
                (0..FRAMES).map(|k| mean_abs(&fr[k], &conv[k])).sum::<f64>() / FRAMES as f64;
            println!(
                "{name:<22}{samples:>8}{noise:>10.2}{:>10.2}{soft:>10.2}",
                shimmer(&fr, conv)
            );
        }
    }
}
