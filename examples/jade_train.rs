//! JADE end to end on an OLAT dataset (see `jade_dataset`): geometry, then
//! the physical appearance, then the learned correction; scores on held-out
//! lights, the recovered medium against the truth, and edits of it.
//!
//! ```text
//! cargo run --release --features foam-train --example jade_train -- out/jade-olat
//! JADE_GT_GEOMETRY=1 ...   # skip the geometry stage, use the true shape
//! JADE_DEVICE=metal ...     # rlx graphs on the GPU (build with --features foam-metal)
//! JADE_DIFFUSION=grosjean   # Grosjean's diffusion coefficient instead of the classical one
//! JADE_ALBEDO=self          # this model's own albedo inversion instead of the random walk's
//! RES_HIDDEN=64             # width of the learned correction
//! JADE_S=0                  # hold the diffuse share instead of fitting it
//! ```
mod jade_shapes;

use std::time::Instant;
use threers::encode_png;
use threers::foam::dataset::Dataset;
use threers::foam::jade::{Jade, Medium, PointLight};
use threers::foam::train::geometry::GeometryConfig;
use threers::foam::train::{
    fit_geometry, AppearanceConfig, AppearanceTrainer, Residual, ResidualInput,
};
use threers::foam::V3;

const TRUE_SIGMA_T: [f64; 3] = [6.0, 12.0, 30.0];
const TRUE_BASE: [f64; 3] = [0.85, 0.7, 0.45];

fn env(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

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

fn save(path: &str, imgs: &[Vec<[f32; 3]>], w: u32, h: u32, exposure: f32) {
    let n = imgs.len() as u32;
    let mut out = vec![0u8; (n * w * h * 4) as usize];
    for (k, img) in imgs.iter().enumerate() {
        for y in 0..h as usize {
            for x in 0..w as usize {
                let o = (y * (n * w) as usize + k * w as usize + x) * 4;
                let c = img[y * w as usize + x];
                for ch in 0..3 {
                    out[o + ch] = tonemap(c[ch] * exposure);
                }
                out[o + 3] = 255;
            }
        }
    }
    std::fs::write(path, encode_png(n * w, h, &out)).unwrap();
}

fn psnr(a: &[[f32; 3]], b: &[[f32; 3]]) -> f64 {
    let mse: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| {
            (0..3)
                .map(|c| ((x[c].clamp(0.0, 1.0) - y[c].clamp(0.0, 1.0)) as f64).powi(2))
                .sum::<f64>()
        })
        .sum::<f64>()
        / (a.len() * 3) as f64;
    10.0 * (1.0 / mse.max(1e-12)).log10()
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "out/jade-olat".into());
    let out_dir = "out/jade_train";
    std::fs::create_dir_all(out_dir).unwrap();
    let data = Dataset::load(std::path::Path::new(&dir)).expect("load dataset");
    let (w, h) = (data.width, data.height);
    // Per pose, alternate lights between training and held out, so every
    // light is trained in some pose and its power can be fitted.
    let (train, test): (Vec<usize>, Vec<usize>) = (0..data.views.len())
        .partition(|&i| (data.views[i].light_index + data.views[i].pose).is_multiple_of(2));
    println!(
        "{} views: {} train, {} held-out lights",
        data.views.len(),
        train.len(),
        test.len()
    );

    let device = threers::foam::train::device_or_cpu(
        &std::env::var("JADE_DEVICE").unwrap_or_else(|_| "cpu".into()),
    );
    println!("rlx device: {device:?}");
    let medium0 = Medium {
        sigma_t: [10.0, 10.0, 10.0],
        g: 0.0,
        eta: 1.4,
    };
    let t = Instant::now();
    let mut jade: Jade = if std::env::var("JADE_GT_GEOMETRY").is_ok() {
        let sites = threers::foam::jade::sample_sites(
            jade_shapes::soap,
            jade_shapes::SOAP_LO,
            jade_shapes::SOAP_HI,
            20_000,
            120_000,
            0.035,
            3,
        );
        threers::foam::jade::from_sdf(jade_shapes::soap, &sites, medium0)
    } else {
        let mut cfg = GeometryConfig::new(jade_shapes::SOAP_LO, jade_shapes::SOAP_HI);
        cfg.device = device;
        cfg.steps = env("GEOM_STEPS", 1500);
        cfg.refine_at = vec![cfg.steps * 2 / 5];
        let geo = fit_geometry(&data, &train, &cfg);
        // Geometry error against the true shape, at points near it.
        let probe = threers::foam::jade::sample_sites(
            jade_shapes::soap,
            jade_shapes::SOAP_LO,
            jade_shapes::SOAP_HI,
            0,
            4000,
            0.02,
            99,
        );
        let err: f64 =
            probe.iter().map(|p| geo.net.eval(*p).abs()).sum::<f64>() / probe.len() as f64;
        let hull =
            threers::foam::train::geometry::Hull::from_masks(&data, cfg.lo, cfg.hi, cfg.grid);
        let herr: f64 = probe.iter().map(|p| hull.eval(*p).abs()).sum::<f64>() / probe.len() as f64;
        println!("geometry: mean |f| on the true surface {err:.4} (visual hull alone {herr:.4})");
        // The appearance foam: a narrower, denser band than the geometry
        // stage's, so a mean free path spans more cells.
        let mut foam_cfg = cfg.clone();
        foam_cfg.band = 0.035;
        geo.to_jade(&foam_cfg, 20_000, 120_000, medium0, 11)
    };
    if std::env::var("JADE_DIFFUSION").as_deref() == Ok("grosjean") {
        jade.diffusion_model = threers::foam::jade::diffusion::DiffusionModel::Grosjean;
    }
    let self_calibrated_albedo = std::env::var("JADE_ALBEDO").as_deref() == Ok("self");
    println!(
        "model: {:?} diffusion, {} albedo map",
        jade.diffusion_model,
        if self_calibrated_albedo {
            "self-calibrated"
        } else {
            "Chiang"
        }
    );
    jade.surface.base_color.fill([0.5; 3]);
    jade.diffuse_share = 0.1;
    if let Ok(v) = std::env::var("JADE_S") {
        println!("diffuse share held at {v}");
    }
    println!(
        "foam: {} cells, {} inside, {} walls ({:.1?})",
        jade.foam.len(),
        jade.num_inside(),
        jade.walls.len(),
        t.elapsed()
    );

    // Appearance.
    let t = Instant::now();
    let fixed_diffuse_share = std::env::var("JADE_S").ok().and_then(|s| s.parse().ok());
    let cfg = AppearanceConfig {
        steps: env("APP_STEPS", 600),
        device,
        self_calibrated_albedo,
        fixed_diffuse_share,
        ..Default::default()
    };
    let mut tr = AppearanceTrainer::new(jade, &data, &train, cfg);
    println!(
        "appearance: {} recorded rays ({:.1?})",
        tr.num_samples(),
        t.elapsed()
    );
    let t = Instant::now();
    tr.train();
    println!("appearance trained in {:.1?}", t.elapsed());
    let st = tr.jade.medium.sigma_t;
    // Over the corners the training images see: the rest keep their start.
    let mean_base = tr.mean_seen_base_color();
    println!(
        "recovered σt [{:.2} {:.2} {:.2}] (true {:?}); mean base colour [{:.3} {:.3} {:.3}] (true {:?}); g {:.3}; s {:.3}; γ {:.3}",
        st[0], st[1], st[2], TRUE_SIGMA_T, mean_base[0], mean_base[1], mean_base[2], TRUE_BASE, tr.jade.medium.g, tr.jade.diffuse_share, tr.jade.gamma
    );
    let st_err = (0..3)
        .map(|c| (st[c] / TRUE_SIGMA_T[c]).ln().abs())
        .sum::<f64>()
        / 3.0;
    let chroma = |b: [f64; 3]| [b[1] / b[0], b[2] / b[0]];
    let (cf, ct) = (chroma(mean_base), chroma(TRUE_BASE));
    println!(
        "summary: σt mean |log error| {st_err:.3}; base chroma G/R {:.3} B/R {:.3} (true {:.3} {:.3})",
        cf[0], cf[1], ct[0], ct[1]
    );

    // Held-out lights, physics only.
    let mut ps = Vec::new();
    let mut shown = Vec::new();
    for (n, &vi) in test.iter().enumerate() {
        let img = tr.render_view(vi);
        let gt: Vec<[f32; 3]> = data.views[vi]
            .rgba
            .chunks(4)
            .map(|c| [c[0], c[1], c[2]])
            .collect();
        ps.push(psnr(&img, &gt));
        if n < 4 {
            shown.push(gt);
            shown.push(img);
        }
    }
    let phys_psnr = ps.iter().sum::<f64>() / ps.len() as f64;
    println!(
        "held-out lights, physics only: PSNR {phys_psnr:.2} dB over {} views",
        ps.len()
    );
    save(&format!("{out_dir}/heldout_physics.png"), &shown, w, h, 2.0);

    // Residual.
    let residual_steps = env("RES_STEPS", 3000);
    if residual_steps > 0 {
        let jade = &tr.jade;
        let center = (jade_shapes::SOAP_LO + jade_shapes::SOAP_HI) * 0.5;
        let scale = 2.0 / (jade_shapes::SOAP_HI - jade_shapes::SOAP_LO).max_elem();
        let mut lights = std::collections::HashMap::new();
        let mut inputs_for =
            |vi: usize, tr: &AppearanceTrainer| -> Vec<(usize, ResidualInput, [f32; 3])> {
                let v = &data.views[vi];
                let ls = lights
                    .entry(v.light_index)
                    .or_insert_with(|| jade.light(v.light));
                let gain = tr.gain(v.light_index, v.pose);
                let cam = &v.camera;
                let start = jade.foam.locate(cam.position, 0);
                let mut out = Vec::new();
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let d = cam.ray(x as f64 + 0.5, y as f64 + 0.5);
                        if let Some(rec) = jade.record(ls, start, cam.position, d, 1e30) {
                            let terms = jade.evaluate(ls, &rec);
                            let px = v.pixel(x, y);
                            out.push((
                                y * w as usize + x,
                                ResidualInput::new(jade, ls, &rec, &terms, gain, center, scale),
                                [px[0], px[1], px[2]],
                            ));
                        }
                    }
                }
                out
            };
        let t = Instant::now();
        let mut train_set = Vec::new();
        for &vi in &train {
            for (_, inp, tgt) in inputs_for(vi, &tr) {
                train_set.push((inp, tgt));
            }
        }
        println!(
            "residual: {} training rays ({:.1?})",
            train_set.len(),
            t.elapsed()
        );
        let mut res = Residual::new(env("RES_HIDDEN", 256), 5);
        res.device = device;
        println!("residual network: {} weights", res.num_weights());
        let t = Instant::now();
        res.fit(&train_set, residual_steps, 1024, 1e-3, 9, 500);
        println!("residual trained in {:.1?}", t.elapsed());
        let mut ps = Vec::new();
        let mut shown = Vec::new();
        for (n, &vi) in test.iter().enumerate() {
            let rays = inputs_for(vi, &tr);
            let inps: Vec<ResidualInput> = rays.iter().map(|r| r.1.clone()).collect();
            let pred = res.predict(&inps);
            let mut img = vec![[0f32; 3]; (w * h) as usize];
            for (r, p) in rays.iter().zip(pred) {
                img[r.0] = p;
            }
            let gt: Vec<[f32; 3]> = data.views[vi]
                .rgba
                .chunks(4)
                .map(|c| [c[0], c[1], c[2]])
                .collect();
            ps.push(psnr(&img, &gt));
            if n < 4 {
                shown.push(gt);
                shown.push(img);
            }
        }
        println!(
            "held-out lights, with residual: PSNR {:.2} dB (physics only {phys_psnr:.2})",
            ps.iter().sum::<f64>() / ps.len() as f64
        );
        save(
            &format!("{out_dir}/heldout_residual.png"),
            &shown,
            w,
            h,
            2.0,
        );
    }

    // Edits of the medium: extinction ×¼ … ×4, back-lit, physics only.
    let mut jade = tr.into_jade();
    let view = &data.views[test[0]];
    let cam = threers::foam::jade::Camera::look_at(
        view.camera.position,
        view.target,
        V3::new(0.0, 1.0, 0.0),
        view.fov_y,
        2 * w,
        2 * h,
    );
    let back = PointLight {
        position: view.target
            + (view.target - view.camera.position).normalize() * 3.0
            + V3::new(0.0, 0.8, 0.0),
        intensity: [20.0; 3],
    };
    let base_st = jade.medium.sigma_t;
    let mut frames = Vec::new();
    for m in [0.25, 0.5, 1.0, 2.0, 4.0] {
        jade.medium.sigma_t = base_st.map(|v| v * m);
        let ls = jade.light(back);
        frames.push(jade.render_spp(&ls, &cam, 4).0);
    }
    save(
        &format!("{out_dir}/edit_extinction.png"),
        &frames,
        2 * w,
        2 * h,
        3.0,
    );
    jade.medium.sigma_t = base_st;
    // A light inside the medium.
    let inside_light = PointLight {
        position: V3::new(0.3, 0.0, 0.0),
        intensity: [0.5; 3],
    };
    let ls = jade.light(inside_light);
    save(
        &format!("{out_dir}/edit_inside_light.png"),
        &[jade.render_spp(&ls, &cam, 4).0],
        2 * w,
        2 * h,
        3.0,
    );
    // Recolour the inside only.
    jade.albedo_override = Some(vec![[0.95, 0.3, 0.25]; jade.foam.len()]);
    let ls = jade.light(back);
    save(
        &format!("{out_dir}/edit_inside_ruby.png"),
        &[jade.render_spp(&ls, &cam, 4).0],
        2 * w,
        2 * h,
        3.0,
    );
    jade.albedo_override = None;
    std::fs::write(
        format!("{out_dir}/soap_jade.obj"),
        jade.export_mesh().to_obj(),
    )
    .unwrap();
    println!("wrote {out_dir}/*.png and soap_jade.obj");
}
