//! Editable subsurface scattering on a Radiant Foam (`threers::foam::jade`):
//! a soap bar with a thin fin built from a signed distance field. Top row:
//! front-lit, then back-lit with its extinction scaled ×¼ and ×1. Bottom row:
//! ×4, only the inside recoloured, and a point light inside the soap. Each
//! edit changes a number and solves the diffusion again; nothing is
//! retrained.
//!
//! ```text
//! cargo run --release --features foam --example jade_render
//! ```
//!
//! Writes `out/jade_render.png`, and `out/jade_models.png`: the two models
//! of multiple scattering side by side — the volume diffusion through the
//! inside cells (top) and the dipole profile summed over the surface
//! (bottom), front-lit and back-lit. The dipole needs nothing of the inside
//! and carries no light through the body or the thin fin.
mod jade_shapes;

use std::time::Instant;
use threers::encode_png;
use threers::foam::jade::{from_sdf, sample_sites, Camera, Medium, MultipleScattering, PointLight};
use threers::foam::V3;

fn tonemap(v: f32) -> u8 {
    let x = v.max(0.0);
    let x = x / (1.0 + x);
    let s = if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

fn main() {
    let (w, h) = (320u32, 240u32);
    let t = Instant::now();
    let sites = sample_sites(
        jade_shapes::soap,
        jade_shapes::SOAP_LO,
        jade_shapes::SOAP_HI,
        30_000,
        60_000,
        0.05,
        3,
    );
    let mut j = from_sdf(
        jade_shapes::soap,
        &sites,
        Medium {
            sigma_t: [6.0, 12.0, 30.0],
            g: 0.2,
            eta: 1.4,
        },
    );
    j.surface.base_color.fill([0.85, 0.7, 0.45]);
    j.surface
        .rough_logits
        .iter_mut()
        .for_each(|l| *l = [2.0, 0.0, 0.0, 0.0]);
    j.diffuse_share = 0.1;
    println!(
        "foam {} cells, {} inside, {} walls, built in {:.1?}",
        j.foam.len(),
        j.num_inside(),
        j.walls.len(),
        t.elapsed()
    );
    let cam = Camera::look_at(
        V3::new(0.6, 1.4, 3.4),
        V3::new(0.0, 0.15, 0.0),
        V3::new(0.0, 1.0, 0.0),
        35.0,
        w,
        h,
    );
    let front = PointLight {
        position: V3::new(2.0, 3.0, 3.0),
        intensity: [20.0; 3],
    };
    let back = PointLight {
        position: V3::new(-0.5, 1.2, -3.0),
        intensity: [20.0; 3],
    };
    let base = j.medium.sigma_t;

    let mut frames = Vec::new();
    let inside = PointLight {
        position: V3::new(0.35, 0.0, 0.1),
        intensity: [0.6; 3],
    };
    for (light, scale, ruby) in [
        (front, 1.0, false),
        (back, 0.25, false),
        (back, 1.0, false),
        (back, 4.0, false),
        (back, 1.0, true),
        (inside, 1.0, false),
    ] {
        j.medium.sigma_t = base.map(|v| v * scale);
        j.albedo_override = ruby.then(|| vec![[0.95, 0.35, 0.3]; j.foam.len()]);
        let t = Instant::now();
        let ls = j.light(light);
        let (img, _) = j.render_spp(&ls, &cam, 4);
        println!(
            "σt ×{scale}{}: {:.1?} ({} CG iterations)",
            if ruby { ", inside recoloured" } else { "" },
            t.elapsed(),
            ls.cg_iterations
        );
        frames.push(img);
    }

    let (cols, rows) = (3u32, 2u32);
    let mut out = vec![0u8; (cols * w * rows * h * 4) as usize];
    for (k, img) in frames.iter().enumerate() {
        let (cx, cy) = (k % cols as usize, k / cols as usize);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let o = ((cy * h as usize + y) * (cols * w) as usize + cx * w as usize + x) * 4;
                for c in 0..3 {
                    out[o + c] = tonemap(img[y * w as usize + x][c] * 2.0);
                }
                out[o + 3] = 255;
            }
        }
    }
    std::fs::create_dir_all("out").unwrap();
    std::fs::write("out/jade_render.png", encode_png(cols * w, rows * h, &out)).unwrap();
    println!("wrote out/jade_render.png");

    // The two models of multiple scattering, same parameters.
    j.medium.sigma_t = base;
    j.albedo_override = None;
    let mut models = Vec::new();
    for model in [
        MultipleScattering::VolumeDiffusion,
        MultipleScattering::Dipole,
    ] {
        j.multiple_scattering = model;
        for light in [front, back] {
            let t = Instant::now();
            let ls = j.light(light);
            let solve = t.elapsed();
            models.push(j.render_spp(&ls, &cam, 4).0);
            println!("{model:?}: light {solve:.1?}");
        }
    }
    let (cols, rows) = (2u32, 2u32);
    let mut out = vec![0u8; (cols * w * rows * h * 4) as usize];
    for (k, img) in models.iter().enumerate() {
        let (cx, cy) = (k % cols as usize, k / cols as usize);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let o = ((cy * h as usize + y) * (cols * w) as usize + cx * w as usize + x) * 4;
                for c in 0..3 {
                    out[o + c] = tonemap(img[y * w as usize + x][c] * 2.0);
                }
                out[o + 3] = 255;
            }
        }
    }
    std::fs::write("out/jade_models.png", encode_png(cols * w, rows * h, &out)).unwrap();
    println!("wrote out/jade_models.png");
}
