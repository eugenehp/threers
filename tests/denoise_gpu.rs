//! The trained denoiser on the GPU (`raytrace::denoise_gpu`) against its CPU
//! forward pass (`raytrace::denoise_net`): a network of random weights at the
//! widths the shipped ones use, a frame that is not a multiple of eight, and
//! the same tile plan — the two must agree to float rounding.

use threers::raytrace::denoise_gpu::GpuDenoiser;
use threers::raytrace::denoise_net::{Denoiser, TilePlan};

/// A checkpoint in `rlx-denoise`'s format (`RLXDW004`) with weights of about
/// He scale, so activations neither vanish nor blow up through twelve
/// layers.
fn checkpoint(inputs: u32, widths: [u32; 4], seed: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"RLXDW004");
    for v in [
        inputs, widths[0], widths[1], widths[2], widths[3], 0, 0, 1, 0, 12,
    ] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    let [w0, w1, w2, w3] = widths;
    let shapes = [
        (w0, inputs),
        (w1, w0),
        (w2, w1),
        (w3, w2),
        (w3, w3),
        (w2, w3),
        (w2, w2 * 2),
        (w1, w2),
        (w1, w1 * 2),
        (w0, w1),
        (w0, w0 * 2),
        (3, w0),
    ];
    let mut s = seed;
    for (oc, ic) in shapes {
        let n = oc * ic * 9;
        b.extend_from_slice(&n.to_le_bytes());
        let scale = (2.0 / (ic * 9) as f32).sqrt();
        for _ in 0..n {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let u = s as f32 / u32::MAX as f32 * 2.0 - 1.0;
            b.extend_from_slice(&(u * scale * 1.7).to_le_bytes());
        }
    }
    b
}

fn frame(inputs: usize, w: usize, h: usize) -> Vec<f32> {
    let mut s = 7u32;
    (0..inputs * w * h)
        .map(|i| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            // Smooth structure plus noise, like a render.
            let (x, y) = ((i % w) as f32, ((i / w) % h) as f32);
            0.5 + 0.3 * (x * 0.07).sin() * (y * 0.05).cos()
                + 0.2 * (s as f32 / u32::MAX as f32 - 0.5)
        })
        .collect()
}

#[test]
fn gpu_and_cpu_denoise_the_same() {
    let net = Denoiser::from_bytes(&checkpoint(9, [16, 24, 32, 48], 3)).unwrap();
    let gpu = match GpuDenoiser::headless(&net) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("no GPU ({e}): skipped");
            return;
        }
    };
    let (w, h) = (203, 141);
    let input = frame(9, w, h);
    let plan = TilePlan::new(w, h, 64, 16);
    let cpu = net.denoise_frame(&input, w, h, &plan).unwrap();
    let out = gpu.denoise_frame(&input, w, h, &plan).unwrap();
    let mut worst = 0.0f32;
    let mut scale = 0.0f32;
    for (a, b) in cpu.iter().zip(&out) {
        worst = worst.max((a - b).abs());
        scale = scale.max(a.abs());
    }
    eprintln!(
        "{} tiles: worst |gpu − cpu| {worst:.2e} of values up to {scale:.2}",
        plan.tiles.len()
    );
    assert!(
        worst < 1e-4 * scale.max(1.0),
        "the GPU pass differs by {worst}"
    );
}

/// How much faster, on a frame of a real size and the wide preset.
#[test]
#[ignore]
fn gpu_denoise_speed() {
    let net = Denoiser::from_bytes(&checkpoint(9, [32, 48, 64, 96], 5)).unwrap();
    let gpu = GpuDenoiser::headless(&net).unwrap();
    let (w, h) = (1920, 1080);
    let input = frame(9, w, h);
    let mut g = f32::MAX;
    for tile in [256, 512, 1024] {
        let plan = TilePlan::new(w, h, tile, 32);
        let _ = gpu.denoise_frame(&input, w, h, &plan).unwrap();
        let t = std::time::Instant::now();
        let _ = gpu.denoise_frame(&input, w, h, &plan).unwrap();
        let s = t.elapsed().as_secs_f32();
        eprintln!("tiles of {tile}: {s:.3} s");
        g = g.min(s);
    }
    let small = TilePlan::new(256, 256, 256, 32);
    let crop = frame(9, 256, 256);
    let t = std::time::Instant::now();
    let _ = net.denoise_frame(&crop, 256, 256, &small).unwrap();
    let c = t.elapsed().as_secs_f32() * (w * h) as f32 / (256.0 * 256.0);
    eprintln!(
        "1920×1080, wide: GPU {g:.2} s, CPU one core ≈ {c:.1} s ({:.0}×)",
        c / g
    );
}
